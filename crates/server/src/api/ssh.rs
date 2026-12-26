//! Conectar una máquina por SSH. Cómo se entra viene en cada petición y se olvida al contestarla: no va a la
//! base, ni a los registros, ni a la copia de seguridad.
use std::{env, time::Duration};

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::post,
};
use siurell_shared::{
    Found, FoundAdd, FoundReport, HostCreate, MAX_URL, SshAccess, SshAsk, SshDone, SshHello, SshInstall,
    SshLook, SshRemove, SshRemoved, SshRoot,
};
use tokio::{sync::SemaphorePermit, time::sleep};

use super::{found, hosts, machine, register};
use crate::{
    app::AppState,
    auth::Admin,
    error::{ApiError, ApiJson, ApiResult},
    memory::now,
    ssh::{self, Output, Session},
    validate,
};

const LOOK: &str = include_str!("../../../../agent/look.sh");
const AGENT: &str = include_str!("../../../../agent/agent.sh");
const INSTALL: &str = include_str!("../../../../agent/install.sh");

const QUICK: Duration = Duration::from_secs(25);
const SLOW: Duration = Duration::from_secs(60);
/// Lo que se espera a que el script recién instalado diga qué hay en marcha.
const FIRST_REPORT: Duration = Duration::from_secs(20);

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/ssh/hello", post(hello))
        .route("/ssh/look", post(look))
        .route("/ssh/install", post(install))
        .route("/ssh/remove", post(remove))
}

/// El problema está al otro lado, o en cómo se entra: se cuenta tal cual.
fn failed(message: String) -> ApiError {
    ApiError::new(StatusCode::BAD_GATEWAY, "ssh_failed", message)
}

fn start(state: &AppState) -> ApiResult<SemaphorePermit<'_>> {
    // Para quien enseña su Siurell a desconocidos.
    if env::var("SIURELL_SSH").is_ok_and(|value| value == "off") {
        return Err(ApiError::forbidden("Connecting over SSH is turned off here. Use the command instead."));
    }
    state
        .ssh
        .try_acquire()
        .map_err(|_| ApiError::conflict("Siurell is already connecting to a machine. Wait a moment."))
}

fn check(access: &mut SshAccess) -> ApiResult<()> {
    let wrong = |text: &str| Err(ApiError::validation(text));
    access.address = access.address.trim().trim_matches(['[', ']']).into();
    access.user = access.user.trim().into();
    let strange = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '/' | '@');
    if access.address.is_empty() || access.address.len() > 253 || access.address.contains(strange) {
        return wrong("Write only the name or IP of the machine.");
    }
    if access.user.is_empty() || access.user.len() > 64 || access.user.contains(|c: char| c.is_control()) {
        return wrong("Write the user you sign in with.");
    }
    if access.port == Some(0) {
        return wrong("The port goes from 1 to 65535.");
    }
    if [&access.password, &access.sudo].iter().any(|s| s.0.contains(['\n', '\r', '\0'])) {
        return wrong("A password can't have line breaks.");
    }
    Ok(())
}

/// Va dentro de un script: solo los caracteres que acepta el instalador.
fn dashboard(url: String) -> ApiResult<String> {
    let url = validate::http_url("dashboard", Some(url))?.unwrap_or_default();
    let url = url.trim_end_matches('/').to_string();
    let plain = |c: char| c.is_ascii_alphanumeric() || ":/._~@%[]-".contains(c);
    if url.is_empty() || url.len() > MAX_URL || !url.chars().all(plain) {
        return Err(ApiError::validation("Write the address of Siurell as that machine sees it."));
    }
    Ok(url)
}

async fn hello(
    _: Admin,
    State(state): State<AppState>,
    ApiJson(mut access): ApiJson<SshAccess>,
) -> ApiResult<Json<SshHello>> {
    let _turn = start(&state)?;
    check(&mut access)?;
    ssh::hello(&access).await.map(Json).map_err(failed)
}

/// Cómo se consigue ser root en esa máquina.
enum Root {
    Already,
    Free,
    Password(String),
    /// Hay `sudo`, pero pide una contraseña que no tenemos.
    Asks,
    No,
}

impl Root {
    /// La orden que lee un script de su entrada, y lo que va delante de él.
    fn shell(&self) -> (&'static str, String) {
        match self {
            Self::Free => ("sudo -n sh -s", String::new()),
            // Solo si `sudo` la pide seguro: si no, sería la primera línea del script.
            Self::Password(password) => ("sudo -k -S -p '' sh -s", format!("{password}\n")),
            Self::Already | Self::Asks | Self::No => ("sh -s", String::new()),
        }
    }
}

struct Seen {
    look: SshLook,
    root: Root,
}

/// Pasa sus datos a un script como si fueran argumentos, sin que se vean en la lista de procesos.
fn with_args(script: &str, args: &[&str]) -> String {
    let args: Vec<_> = args.iter().map(|arg| format!("'{}'", arg.replace('\'', r"'\''"))).collect();
    format!("set -- {}\n{script}", args.join(" "))
}

async fn see(session: &Session, access: &SshAccess, dashboard: &str) -> ssh::Result<Seen> {
    let output = session.run("sh -s", with_args(LOOK, &[dashboard]), QUICK).await?;
    let mut look = SshLook::default();
    let mut root = Root::No;
    for (name, value) in output.out.lines().filter_map(|line| line.split_once('\t')) {
        let value = value.trim();
        match name {
            "name" => look.name = value.chars().take(100).collect(),
            "system" => look.system = value.chars().take(100).collect(),
            "systemd" => look.systemd = true,
            "docker" => look.docker = true,
            "installed" => look.installed = true,
            "reaches" => look.reaches = true,
            "missing" => look.missing.push(value.into()),
            "root" => {
                root = match value {
                    "yes" => Root::Already,
                    "free" => Root::Free,
                    "password" => Root::Asks,
                    _ => Root::No,
                }
            }
            _ => {}
        }
    }
    if output.out.is_empty() {
        return Err(complaint("It let you in, but it doesn't run commands.", &output));
    }
    let password = if access.sudo.0.is_empty() { &access.password.0 } else { &access.sudo.0 };
    if matches!(root, Root::Asks) && !password.is_empty() {
        // Se prueba aparte y una sola vez: con el script detrás, `sudo` lo tomaría por más intentos.
        let tried = session.run("sudo -k -S -p '' true", format!("{password}\n"), QUICK).await?;
        if tried.ok() {
            root = Root::Password(password.clone());
        } else if !access.sudo.0.is_empty() {
            return Err(format!("sudo doesn't accept that password for {}.", access.user));
        }
    }
    look.root = match root {
        Root::Already | Root::Free | Root::Password(_) => SshRoot::Yes,
        Root::Asks => SshRoot::Password,
        Root::No => SshRoot::No,
    };
    Ok(Seen { look, root })
}

fn complaint(what: &str, output: &Output) -> String {
    let said = if output.err.trim().is_empty() { &output.out } else { &output.err };
    let said: String = said.trim().chars().take(600).collect();
    if said.is_empty() { what.into() } else { format!("{what} It said: {said}") }
}

/// La máquina del dashboard que tiene esa dirección.
async fn known(state: &AppState, asked: Option<String>, address: &str) -> ApiResult<Option<String>> {
    let hosts = hosts::list(&state.db).await?;
    if let Some(id) = asked {
        let found = hosts.iter().any(|host| host.id == id);
        return if found { Ok(Some(id)) } else { Err(ApiError::validation("That machine doesn't exist.")) };
    }
    let same = |own: &String| own.trim_matches(['[', ']']).eq_ignore_ascii_case(address);
    Ok(hosts.into_iter().find(|host| host.address.as_ref().is_some_and(same)).map(|host| host.id))
}

/// Mira qué hay, sin instalar nada.
async fn look(
    _: Admin,
    State(state): State<AppState>,
    ApiJson(mut ask): ApiJson<SshAsk>,
) -> ApiResult<Json<SshLook>> {
    let _turn = start(&state)?;
    check(&mut ask.access)?;
    let dashboard = dashboard(ask.dashboard)?;
    let host = known(&state, ask.host_id, &ask.access.address).await?;
    let session = ssh::enter(&ask.access).await.map_err(failed)?;
    let work = async {
        let Seen { look, root } = see(&session, &ask.access, &dashboard).await?;
        let mut services: Vec<Found> = Vec::new();
        if look.missing.is_empty() {
            let (command, before) = root.shell();
            let script = before + &with_args(AGENT, &["--services", "--show"]);
            let output = session.run(command, script, SLOW).await?;
            let report = output.out.trim().lines().last().unwrap_or_default();
            services = serde_json::from_str::<FoundReport>(report)
                .map_err(|_| complaint("It wasn't possible to see what it runs.", &output))?
                .services;
        }
        Ok((look, services))
    };
    let result = work.await;
    session.close().await;
    let (mut look, services) = result.map_err(failed)?;
    look.services = found::preview(&state.db, host.as_deref(), &ask.access.address, services).await?;
    look.host_id = host;
    Ok(Json(look))
}

/// En su propia tarea: si se cierra el navegador a medias, acaba igual.
async fn install(
    _: Admin,
    headers: HeaderMap,
    State(state): State<AppState>,
    ApiJson(ask): ApiJson<SshInstall>,
) -> ApiResult<Json<SshDone>> {
    let work = async move {
        let _turn = start(&state)?;
        set_up(&state, &headers, ask).await
    };
    tokio::spawn(work).await.map_err(ApiError::internal)?.map(Json)
}

async fn set_up(state: &AppState, headers: &HeaderMap, mut ask: SshInstall) -> ApiResult<SshDone> {
    check(&mut ask.access)?;
    let dashboard = dashboard(ask.dashboard)?;
    let host = known(state, ask.host_id, &ask.access.address).await?;
    let session = ssh::enter(&ask.access).await.map_err(failed)?;
    let ready = async {
        let Seen { look, root } = see(&session, &ask.access, &dashboard).await?;
        match look.root {
            SshRoot::Yes => Ok(root),
            SshRoot::Password => Err("sudo didn't accept that password.".to_string()),
            SshRoot::No => Err(format!("{} can't become root on that machine.", ask.access.user)),
        }
    };
    let root = match ready.await {
        Ok(root) => root,
        Err(err) => {
            session.close().await;
            return Err(failed(err));
        }
    };

    let is_new = host.is_none();
    let host = match host {
        Some(host) => host,
        None => {
            let address = Some(ask.access.address.clone());
            hosts::add(&state.db, HostCreate { name: ask.name, address, ..HostCreate::default() }).await?.id
        }
    };
    let token = register::new_token(&state.db, &host).await?;
    let began = now();
    let (command, before) = root.shell();
    let secret = token.secret.unwrap_or_default();
    let script = before + &with_args(INSTALL, &[&dashboard, &secret]);
    let output = session.run(command, script, SLOW).await;
    session.close().await;
    let problem = match output {
        Ok(output) if output.ok() => {
            let added = add(state, headers, &host, ask.add, began).await;
            return Ok(SshDone { host_id: host, added, log: output.out.trim().into() });
        }
        Ok(output) => complaint("The installer didn't finish.", &output),
        Err(err) => err,
    };
    // Que no quede nada a medias en el dashboard. La clave se va con la máquina.
    let (sql, id) = match is_new {
        true => ("DELETE FROM hosts WHERE id = ?", host),
        false => ("DELETE FROM tokens WHERE id = ?", token.id.to_string()),
    };
    sqlx::query(sql).bind(id).execute(&state.db).await?;
    Err(failed(problem.replace(&secret, "…")))
}

/// Añade lo elegido en cuanto la máquina diga por sí misma que lo tiene.
async fn add(state: &AppState, headers: &HeaderMap, host: &str, keys: Vec<String>, began: i64) -> usize {
    let mut waited = Duration::ZERO;
    let step = Duration::from_millis(500);
    while !keys.is_empty() && waited < FIRST_REPORT && !found::reported(state, host, began).await {
        sleep(step).await;
        waited += step;
    }
    let mut added = 0;
    for key in keys {
        // Lo que ya no esté, se queda sin añadir: se puede hacer luego desde Servicios.
        let chosen = FoundAdd { host_id: host.into(), key };
        added += usize::from(found::add_found(state, headers, chosen).await.is_ok());
    }
    added
}

async fn remove(
    _: Admin,
    State(state): State<AppState>,
    ApiJson(mut ask): ApiJson<SshRemove>,
) -> ApiResult<Json<SshRemoved>> {
    let _turn = start(&state)?;
    check(&mut ask.access)?;
    let session = ssh::enter(&ask.access).await.map_err(failed)?;
    let work = async {
        let Seen { look, root } = see(&session, &ask.access, "").await?;
        if look.root != SshRoot::Yes {
            return Err("It takes root to remove it, and sudo didn't work with that password.".to_string());
        }
        if !look.installed {
            return Ok("The script isn't on that machine.".to_string());
        }
        let (command, before) = root.shell();
        let output = session.run(command, before + &with_args(INSTALL, &["--remove"]), SLOW).await?;
        if output.ok() { Ok(output.out.trim().into()) } else { Err(complaint("It wasn't removed.", &output)) }
    };
    let result = work.await;
    session.close().await;
    let log = result.map_err(failed)?;
    if let Some(host) = ask.host_id {
        machine::disconnect(&state, &host).await?;
    }
    Ok(Json(SshRemoved { log }))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::app::testing::TestApp;

    #[test]
    fn los_argumentos_no_se_escapan_del_script() {
        assert_eq!(with_args("x", &["a'b; rm", "c"]), "set -- 'a'\\''b; rm' 'c'\nx");
        assert!(dashboard("http://10.0.0.1:8080/".into()).is_ok_and(|url| url == "http://10.0.0.1:8080"));
        for url in ["http://a/$(x)", "http://a/'x", "ftp://a", ""] {
            assert!(dashboard(url.into()).is_err(), "{url}");
        }
    }

    #[test]
    fn la_contrasena_solo_va_delante_si_sudo_la_pide() {
        assert_eq!(Root::Password("p".into()).shell().1, "p\n");
        for root in [Root::Already, Root::Free, Root::Asks, Root::No] {
            assert_eq!(root.shell().1, "");
        }
    }

    #[tokio::test]
    async fn rechaza_lo_que_no_es_una_maquina() {
        let app = TestApp::admin().await;
        for (address, user) in [("", "ana"), ("a b", "ana"), ("ana@casa", "ana"), ("casa", " ")] {
            let body = json!({ "address": address, "user": user });
            let (status, _) = app.call("POST", "/api/v1/ssh/hello", Some(body)).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{address:?} {user:?}");
        }
        // Sin haber aceptado la huella no se entra.
        let body = json!({ "access": { "address": "127.0.0.1", "user": "ana", "password": "x" }, "dashboard": "http://a" });
        let (status, body) = app.call("POST", "/api/v1/ssh/look", Some(body)).await;
        assert_eq!(status, StatusCode::BAD_GATEWAY);
        assert!(body["error"]["message"].as_str().unwrap().contains("fingerprint"));
    }
}
