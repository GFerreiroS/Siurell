//! Los contenedores de esta máquina, preguntando a Docker. Solo lee.
use std::{
    collections::HashMap,
    env, fs, io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::body::Bytes;
use http_body_util::{BodyExt, Empty, Limited};
use hyper::{Request, client::conn::http1, header};
use hyper_util::rt::TokioIo;
use serde_json::Value;
use siurell_shared::{App, Found, FoundKind, FoundReport, Labels, MAX_FOUND, app_of_image};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpStream, UnixStream},
    time::timeout,
};

use crate::http;

const SOCKET: &str = "/var/run/docker.sock";
const MAX_ANSWER: usize = 8 << 20;
/// Lo que se recuerda cómo se entra a un puerto. Si no contesta puede estar arrancando.
const KNOWN: Duration = Duration::from_secs(3600);
const RETRY: Duration = Duration::from_secs(300);
/// Puertos que nunca son una página, por si no se puede probar.
const NOT_WEB: &[u16] = &[
    21, 22, 25, 53, 110, 123, 143, 465, 587, 853, 993, 995, 1433, 1521, 1883, 2222, 3306, 5432, 5672, 6379,
    6881, 8883, 11211, 22000, 25565, 27017, 51413,
];
const HTTPS: &[u16] = &[443, 8006, 8007, 8443, 9443];

enum Place {
    Socket(PathBuf),
    /// `host:puerto`, para quien pone delante un intermediario.
    Tcp(String),
}

pub struct Docker {
    place: Place,
    /// Dónde están los puertos publicados, visto desde aquí.
    host: IpAddr,
    ports: Mutex<HashMap<u16, (Instant, Web)>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Web {
    Yes(&'static str),
    No,
    /// No se llega: puede ser el cortafuegos.
    Unknown,
}

impl Docker {
    /// `SIURELL_DOCKER`: la ruta del socket o `tcp://host:puerto`. Vacío: no se pregunta a Docker.
    pub fn from_env() -> Option<Self> {
        let place = env::var("SIURELL_DOCKER").unwrap_or_else(|_| SOCKET.into());
        let place = place.trim_start_matches("unix://");
        let place = match place.strip_prefix("tcp://").or_else(|| place.strip_prefix("http://")) {
            _ if place.is_empty() => return None,
            Some(address) => Place::Tcp(address.trim_end_matches('/').into()),
            None if Path::new(place).exists() => Place::Socket(place.into()),
            None => return None,
        };
        Some(Self { place, host: published_at(), ports: Mutex::default() })
    }

    async fn get(&self, path: &str) -> io::Result<Value> {
        let work = async {
            match &self.place {
                Place::Socket(socket) => ask(UnixStream::connect(socket).await?, path).await,
                Place::Tcp(address) => ask(TcpStream::connect(address).await?, path).await,
            }
        };
        timeout(Duration::from_secs(15), work).await?
    }

    /// Cómo se llama la máquina y qué sistema lleva: dentro de un contenedor no se ve.
    pub async fn machine(&self) -> Option<(String, String)> {
        let info = self.get("/info").await.ok()?;
        let text = |name: &str| info[name].as_str().filter(|text| !text.is_empty()).map(String::from);
        Some((text("Name")?, text("OperatingSystem").unwrap_or_default()))
    }

    pub async fn look(&self) -> io::Result<FoundReport> {
        let answer = self.get("/containers/json").await?;
        let mut services = Vec::new();
        for container in answer.as_array().into_iter().flatten().filter_map(Container::read).take(MAX_FOUND) {
            // El propio dashboard no se propone a sí mismo.
            if container.image.contains("siurell") {
                continue;
            }
            let web = self.web(&container).await;
            services.push(Found {
                kind: FoundKind::Docker,
                name: container.name,
                about: container.image,
                unhealthy: container.unhealthy,
                scheme: web.map(|(scheme, _)| scheme.into()),
                port: web.map(|(_, port)| port),
                labels: container.labels,
            });
        }
        Ok(FoundReport { checked: vec![FoundKind::Docker], services })
    }

    /// Por dónde se entra a su página, si tiene.
    async fn web(&self, container: &Container) -> Option<(&'static str, u16)> {
        if !container.labels.href.is_empty() {
            return None;
        }
        for (public, private) in container.doors(app_of_image(&container.image)) {
            let known = self.ports.lock().unwrap().get(&public).copied();
            let web = match known {
                Some((until, web)) if Instant::now() < until => web,
                _ => {
                    let web = self.try_port(public).await;
                    let keep = if matches!(web, Web::Yes(_)) { KNOWN } else { RETRY };
                    self.ports.lock().unwrap().insert(public, (Instant::now() + keep, web));
                    web
                }
            };
            match web {
                Web::Yes(scheme) => return Some((scheme, public)),
                Web::Unknown if !NOT_WEB.contains(&private) => {
                    return Some((if HTTPS.contains(&private) { "https" } else { "http" }, public));
                }
                _ => {}
            }
        }
        None
    }

    async fn try_port(&self, port: u16) -> Web {
        let address = SocketAddr::new(self.host, port);
        if !matches!(timeout(Duration::from_secs(2), TcpStream::connect(address)).await, Ok(Ok(_))) {
            return Web::Unknown;
        }
        for scheme in ["https", "http"] {
            if http::page(format!("{scheme}://{address}/"), 0).await.is_some() {
                return Web::Yes(scheme);
            }
        }
        Web::No
    }
}

async fn ask(stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static, path: &str) -> io::Result<Value> {
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream)).await.map_err(io::Error::other)?;
    tokio::spawn(connection);
    let request = Request::get(path).header(header::HOST, "docker").body(Empty::<Bytes>::new());
    let response = sender.send_request(request.map_err(io::Error::other)?).await.map_err(io::Error::other)?;
    if !response.status().is_success() {
        return Err(io::Error::other(format!("Docker answered {}", response.status())));
    }
    let body = Limited::new(response.into_body(), MAX_ANSWER).collect().await.map_err(io::Error::other)?;
    serde_json::from_slice(&body.to_bytes()).map_err(io::Error::other)
}

/// En un contenedor con su propia red, los puertos publicados están en la puerta de enlace.
fn published_at() -> IpAddr {
    let own_network = in_container() && !Path::new("/sys/class/net/docker0").exists();
    let routes = fs::read_to_string("/proc/net/route").unwrap_or_default();
    match gateway(&routes).filter(|_| own_network) {
        Some(gateway) => gateway.into(),
        None => Ipv4Addr::LOCALHOST.into(),
    }
}

pub fn in_container() -> bool {
    Path::new("/.dockerenv").exists() || Path::new("/run/.containerenv").exists()
}

fn gateway(routes: &str) -> Option<Ipv4Addr> {
    let mut default = routes.lines().map(|line| line.split_whitespace().skip(1));
    let gateway = default.find_map(|mut line| (line.next()? == "00000000").then(|| line.next())?)?;
    // El kernel lo escribe con los bytes en el orden de la máquina.
    Some(Ipv4Addr::from(u32::from_str_radix(gateway, 16).ok()?.to_ne_bytes()))
}

struct Container {
    name: String,
    image: String,
    unhealthy: bool,
    host_network: bool,
    /// Puerto publicado y puerto dentro del contenedor.
    ports: Vec<(u16, u16)>,
    labels: Labels,
}

impl Container {
    fn read(value: &Value) -> Option<Self> {
        let port = |value: &Value| value.as_u64().and_then(|port| u16::try_from(port).ok());
        let ports = value["Ports"].as_array().into_iter().flatten().filter(|p| {
            // Lo que solo atiende a la propia máquina no se puede abrir desde fuera.
            p["Type"] == "tcp" && !p["IP"].as_str().is_some_and(|ip| ip.starts_with("127.") || ip == "::1")
        });
        let mut ports: Vec<_> =
            ports.filter_map(|p| Some((port(&p["PublicPort"])?, port(&p["PrivatePort"])?))).collect();
        ports.sort_unstable();
        ports.dedup();
        Some(Self {
            name: value["Names"][0].as_str()?.trim_start_matches('/').into(),
            image: value["Image"].as_str().unwrap_or_default().into(),
            unhealthy: value["Status"].as_str().is_some_and(|status| status.contains("(unhealthy)")),
            host_network: value["HostConfig"]["NetworkMode"] == "host",
            ports,
            labels: labels(&value["Labels"]),
        })
    }

    /// Por dónde probar, lo más probable primero.
    fn doors(&self, app: Option<&App>) -> Vec<(u16, u16)> {
        let own = app.and_then(|app| app.port);
        if self.host_network {
            return own.map(|port| (port, port)).into_iter().collect();
        }
        if app.is_some() && own.is_none() {
            return Vec::new();
        }
        let mut doors = self.ports.clone();
        doors.sort_by_key(|(_, private)| (Some(*private) != own, NOT_WEB.contains(private)));
        doors.truncate(4);
        doors
    }
}

/// `siurell.name`, o lo mismo para Homepage. Sin dirección, vale la que use Traefik.
fn labels(value: &Value) -> Labels {
    let text = |name: &str| {
        let label =
            |of: &str| value[format!("{of}.{name}")].as_str().map(str::trim).filter(|t| !t.is_empty());
        label("siurell").or_else(|| label("homepage")).unwrap_or_default().chars().take(500).collect()
    };
    let mut labels = Labels {
        name: text("name"),
        href: text("href"),
        description: text("description"),
        icon: text("icon"),
        group: text("group"),
    };
    if labels.href.is_empty()
        && let Some(all) = value.as_object()
    {
        labels.href = traefik(all).unwrap_or_default();
    }
    labels
}

/// ``traefik.http.routers.x.rule = Host(`x.example.com`)`` → `https://x.example.com`.
fn traefik(labels: &serde_json::Map<String, Value>) -> Option<String> {
    if labels.get("traefik.enable").is_some_and(|on| on == "false") {
        return None;
    }
    let routers = labels.iter().filter(|(name, _)| name.starts_with("traefik.http.routers."));
    let hosts = routers.filter_map(|(name, rule)| {
        let router = name.strip_suffix(".rule")?;
        let host = rule.as_str()?.split_once("Host(")?.1.split(['`', '"', '\'']).nth(1)?;
        let own = |end: &str| labels.get(&format!("{router}.{end}")).and_then(Value::as_str).unwrap_or("");
        let secure = labels.keys().any(|label| label.starts_with(&format!("{router}.tls")))
            || own("entrypoints").contains("secure")
            || own("entrypoints").contains("https");
        Some((secure, host))
    });
    let (secure, host) = hosts.max_by_key(|(secure, _)| *secure)?;
    Some(format!("http{}://{host}", if secure { "s" } else { "" }))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, UnixListener},
    };

    use super::*;

    fn container(value: Value) -> Container {
        Container::read(&value).unwrap()
    }

    #[test]
    fn por_donde_se_entra() {
        let ports = json!([
            {"IP": "0.0.0.0", "PrivatePort": 6881, "PublicPort": 6881, "Type": "tcp"},
            {"IP": "0.0.0.0", "PrivatePort": 8080, "PublicPort": 9000, "Type": "tcp"},
            {"IP": "::", "PrivatePort": 8080, "PublicPort": 9000, "Type": "tcp"},
            {"IP": "127.0.0.1", "PrivatePort": 1, "PublicPort": 2, "Type": "tcp"},
            {"PrivatePort": 6881, "Type": "udp"}
        ]);
        let own = container(json!({"Names": ["/qb"], "Image": "linuxserver/qbittorrent", "Ports": ports,
            "Status": "Up 2 days (unhealthy)"}));
        assert!(own.unhealthy && own.name == "qb");
        assert_eq!(own.doors(app_of_image(&own.image)), [(9000, 8080), (6881, 6881)]);
        // Sin conocerlo, primero lo que puede ser una página.
        assert_eq!(own.doors(None), [(9000, 8080), (6881, 6881)]);
        assert_eq!(own.doors(app_of_image("redis")), []);
        let host = container(json!({"Names": ["/ha"], "Image": "x", "HostConfig": {"NetworkMode": "host"}}));
        assert_eq!(host.doors(app_of_image("home-assistant")), [(8123, 8123)]);
        assert_eq!(host.doors(None), []);
    }

    #[test]
    fn etiquetas() {
        let read = |value: Value| labels(&value);
        let own = read(json!({"homepage.name": "Cine", "siurell.name": "Mi cine", "homepage.group": "Ocio"}));
        assert_eq!((own.name.as_str(), own.group.as_str(), own.href.as_str()), ("Mi cine", "Ocio", ""));
        let rule = "Host(`cine.example.com`) && PathPrefix(`/a`)";
        let plain = json!({"traefik.http.routers.a.rule": rule});
        assert_eq!(read(plain).href, "http://cine.example.com");
        let secure =
            json!({"traefik.http.routers.a.rule": rule, "traefik.http.routers.a.tls.certresolver": "le"});
        assert_eq!(read(secure).href, "https://cine.example.com");
        let off = json!({"traefik.enable": "false", "traefik.http.routers.a.rule": rule});
        assert_eq!(read(off).href, "");
        assert!(read(Value::Null).is_empty());
    }

    #[test]
    fn puerta_de_enlace() {
        let routes = "Iface\tDestination\tGateway\nbr\t0001A8C0\t00000000\neth0\t00000000\t010011AC\t0003\n";
        let expected = if cfg!(target_endian = "little") { [172, 17, 0, 1] } else { [1, 0, 17, 172] };
        assert_eq!(gateway(routes), Some(expected.into()));
        assert_eq!(gateway(""), None);
    }

    #[tokio::test]
    async fn pregunta_a_docker_y_prueba_la_puerta() {
        let page = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = page.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut conn, _)) = page.accept().await {
                tokio::spawn(async move {
                    let mut start = [0; 1];
                    let _ = conn.read(&mut start).await;
                    // Un saludo TLS no empieza por una letra.
                    if start == *b"G" {
                        let _ = conn.write_all(b"HTTP/1.1 401 X\r\ncontent-length: 0\r\n\r\n").await;
                    }
                });
            }
        });
        let list = json!([
            {"Names": ["/cine"], "Image": "jellyfin", "Status": "Up",
                "Ports": [{"PrivatePort": 8096, "PublicPort": port, "Type": "tcp"}]},
            {"Names": ["/yo"], "Image": "ghcr.io/x/siurell:1"}
        ]);
        let place = env::temp_dir().join(format!("siurell-docker-{port}.sock"));
        let socket = UnixListener::bind(&place).unwrap();
        tokio::spawn(async move {
            let (mut conn, _) = socket.accept().await.unwrap();
            let _ = conn.read(&mut [0; 1024]).await;
            let body = list.to_string();
            let answer = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{body}", body.len());
            conn.write_all(answer.as_bytes()).await.unwrap();
        });
        let docker = Docker {
            place: Place::Socket(place.clone()),
            host: Ipv4Addr::LOCALHOST.into(),
            ports: Mutex::default(),
        };
        let report = docker.look().await.unwrap();
        fs::remove_file(place).unwrap();
        assert_eq!(report.checked, [FoundKind::Docker]);
        let [cine] = &report.services[..] else { panic!("{report:?}") };
        assert_eq!((cine.scheme.as_deref(), cine.port), (Some("http"), Some(port)));
    }
}
