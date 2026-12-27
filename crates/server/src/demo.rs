//! `SIURELL_DEMO=1`: una demo pública. Cada visitante entra solo, sin contraseña, en una copia de la base que nadie
//! más ve y que se borra al irse. Nada de aquí sale a la red.
use std::{
    env, fs,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{ConnectInfo, FromRequestParts, Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    response::{Html, IntoResponse, Response},
};
use tokio::sync::Mutex;

use crate::{
    app::{self, AppState},
    auth::{self, Client},
    db::{self, Db},
    error::{ApiError, ApiResult},
    memory::Memory,
    today,
};

const MAX_VISITORS: usize = 40;
/// Desde una misma dirección. La siguiente ocupa el sitio de la más antigua.
const MAX_PER_ADDRESS: usize = 4;
const IDLE: Duration = Duration::from_secs(20 * 60);
/// Con todo lleno, quien lleve este rato sin hacer nada deja su sitio.
const IDLE_IF_FULL: Duration = Duration::from_secs(2 * 60);
const LONGEST: Duration = Duration::from_secs(2 * 60 * 60);
const MAX_REPORT: usize = 64 * 1024;

/// Lo que tocaría la máquina de verdad o saldría a la red.
const CLOSED: [&str; 13] = [
    "/api/v1/backup",
    "/api/v1/ssh",
    "/api/v1/system",
    "/api/v1/components",
    "/api/v1/update",
    "/api/v1/benchmark",
    "/api/v1/discord",
    "/api/v1/repositories",
    "/api/v1/weather",
    "/api/v1/places",
    "/api/v1/holidays",
    "/api/v1/setup",
    "/api/v1/passkeys",
];

pub fn on() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| env::var("SIURELL_DEMO").as_deref() == Ok("1"));
    *ON
}

struct Visitor {
    address: IpAddr,
    since: Instant,
    seen: Instant,
    /// El valor de su cookie de sesión: con ella se le reconoce.
    token: String,
    router: Router,
    db: Db,
    file: PathBuf,
}

pub struct Demo {
    base: AppState,
    /// La de la base, que recibe lo que envían las máquinas inventadas.
    router: Router,
    web: PathBuf,
    folder: PathBuf,
    visitors: Mutex<Vec<Visitor>>,
}

pub fn router(base: AppState, web: PathBuf, folder: PathBuf) -> std::io::Result<Router> {
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder)?;
    let router = app::router(base.clone(), &web);
    let demo = Arc::new(Demo { base, router, web, folder, visitors: Mutex::default() });
    let cleaning = demo.clone();
    tokio::spawn(async move {
        loop {
            today::invent(&cleaning.base).await;
            tokio::time::sleep(Duration::from_secs(60)).await;
            cleaning.leave(|v| v.seen.elapsed() > IDLE || v.since.elapsed() > LONGEST).await;
        }
    });
    Ok(Router::new().fallback(serve).with_state(demo))
}

async fn serve(State(demo): State<Arc<Demo>>, req: Request) -> Response {
    demo.answer(req).await.unwrap_or_else(IntoResponse::into_response)
}

impl Demo {
    async fn answer(&self, req: Request) -> ApiResult<Response> {
        let path = req.uri().path();
        if let Some(name) = path.strip_prefix("/example/") {
            return Ok(example(name).into_response());
        }
        if !path.starts_with("/api/") {
            return Ok(call(&self.router, req).await);
        }
        let inside = |closed: &str| {
            path.strip_prefix(closed).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        // Leer se puede casi todo: lo que no, es lo que habla de la máquina de verdad.
        let private =
            ["/api/v1/backup", "/api/v1/system", "/api/v1/components"].iter().any(|closed| inside(closed));
        if private || (req.method() != Method::GET && CLOSED.iter().any(|closed| inside(closed))) {
            return Err(ApiError::forbidden("This isn't available in the demo."));
        }
        if req.headers().contains_key(header::AUTHORIZATION) {
            return self.report(req).await;
        }
        let token = auth::session_token(req.headers()).unwrap_or_default().to_owned();
        if let Some(router) = self.visitor(&token).await {
            return Ok(call(&router, req).await);
        }
        if path != "/api/v1/session" {
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Your copy of the demo is gone. Reload the page for a new one.",
            ));
        }
        self.welcome(req).await
    }

    /// Las máquinas inventadas están en este mismo equipo. Lo suyo llega a la base y a cada visitante.
    async fn report(&self, req: Request) -> ApiResult<Response> {
        let local =
            req.extensions().get::<ConnectInfo<SocketAddr>>().is_some_and(|peer| peer.0.ip().is_loopback());
        if !local || req.headers().contains_key("x-forwarded-for") {
            return Err(ApiError::forbidden("This isn't available in the demo."));
        }
        let (parts, body) = req.into_parts();
        let body = to_bytes(body, MAX_REPORT).await.map_err(ApiError::internal)?;
        let routers: Vec<_> = self.visitors.lock().await.iter().map(|v| v.router.clone()).collect();
        for router in routers {
            // Quien haya borrado esa máquina ya no la espera.
            call(&router, Request::from_parts(parts.clone(), Body::from(body.clone()))).await;
        }
        Ok(call(&self.router, Request::from_parts(parts, Body::from(body))).await)
    }

    async fn visitor(&self, token: &str) -> Option<Router> {
        let mut visitors = self.visitors.lock().await;
        let visitor = visitors.iter_mut().find(|v| !token.is_empty() && v.token == token)?;
        visitor.seen = Instant::now();
        Some(visitor.router.clone())
    }

    /// Una copia nueva, con la sesión ya abierta.
    async fn welcome(&self, req: Request) -> ApiResult<Response> {
        let (mut parts, body) = req.into_parts();
        let client = Client::from_request_parts(&mut parts, &self.base).await?;
        self.make_room(client.ip).await?;

        static NEXT: AtomicU64 = AtomicU64::new(0);
        let file = self.folder.join(format!("{}.db", NEXT.fetch_add(1, Ordering::Relaxed)));
        let db = db::open_copy(&self.base.db, &file).await?;
        let state = AppState {
            db: db.clone(),
            signals: db.clone(),
            memory: Arc::new(Memory::new(0)),
            live: Arc::new(self.base.live.copy().await),
            seen: Arc::default(),
            ..self.base.clone()
        };
        let (token, cookie) = auth::enter_demo(&db, &client).await?;
        let router = app::router(state, &self.web);
        parts.headers.insert(header::COOKIE, HeaderValue::try_from(&cookie.0).map_err(ApiError::internal)?);
        let mut response = call(&router, Request::from_parts(parts, body)).await;
        response
            .headers_mut()
            .append(header::SET_COOKIE, HeaderValue::try_from(cookie.1).map_err(ApiError::internal)?);
        let now = Instant::now();
        let new = Visitor { address: client.ip, since: now, seen: now, token, router, db, file };
        self.visitors.lock().await.push(new);
        Ok(response)
    }

    async fn make_room(&self, address: IpAddr) -> ApiResult<()> {
        let oldest = {
            let visitors = self.visitors.lock().await;
            let same = visitors.iter().filter(|v| v.address == address);
            if same.clone().count() >= MAX_PER_ADDRESS {
                same.min_by_key(|v| v.seen).map(|v| v.token.clone())
            } else if visitors.len() >= MAX_VISITORS {
                let idle = visitors.iter().filter(|v| v.seen.elapsed() > IDLE_IF_FULL).min_by_key(|v| v.seen);
                let idle = idle.ok_or_else(|| {
                    ApiError::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "demo_full",
                        "The demo is full right now. Try again in a few minutes.",
                    )
                })?;
                Some(idle.token.clone())
            } else {
                None
            }
        };
        if let Some(token) = oldest {
            self.leave(|v| v.token == token).await;
        }
        Ok(())
    }

    async fn leave(&self, gone: impl Fn(&Visitor) -> bool) {
        let left: Vec<_> = self.visitors.lock().await.extract_if(.., |v| gone(v)).collect();
        for visitor in left {
            // Espera a lo que esté a medias.
            visitor.db.close().await;
            let _ = fs::remove_file(&visitor.file);
        }
    }
}

async fn call(router: &Router, req: Request) -> Response {
    use tower::ServiceExt;
    match router.clone().oneshot(req).await {
        Ok(response) => response,
        Err(never) => match never {},
    }
}

/// Lo que se abre al pulsar un servicio.
fn example(name: &str) -> Html<String> {
    let name: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(40).collect();
    Html(format!(
        "<!doctype html><html lang=\"en\"><meta name=\"viewport\" content=\"width=device-width\"><title>{name}</title>\
         <h1>{name}</h1><p>In your Siurell, this would open the real one. <a href=\"/\">Back to the demo</a></p></html>"
    ))
}

#[cfg(test)]
mod tests {
    use axum::extract::connect_info::MockConnectInfo;
    use http_body_util::BodyExt;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::*;
    use crate::app::testing::TestApp;

    #[tokio::test]
    async fn cada_visitante_tiene_su_copia() {
        let folder = env::temp_dir().join(format!("siurell-prueba-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let db = db::open(&folder.join("base.db")).await.unwrap();
        let state = AppState { db: db.clone(), signals: db.clone(), ..TestApp::new().await.state };
        auth::set_password(&db, "contraseña larga").await.unwrap();
        sqlx::query("INSERT INTO hosts (id, name) VALUES ('orion', 'Orion')").execute(&db).await.unwrap();
        let copies = folder.join("copias");
        let router = router(state, "/no-existe".into(), copies.clone()).unwrap();
        let from = |ip: [u8; 4]| router.clone().layer(MockConnectInfo(SocketAddr::from((ip, 40000))));
        let call = async |ip: [u8; 4], method: &str, path: &str, session: &(String, String), body: Value| {
            let req = Request::builder().method(method).uri(path).header("content-type", "application/json");
            let req = req.header("cookie", &session.0).header("x-csrf-token", &session.1);
            let res = from(ip).oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap();
            let (status, cookie) = (res.status(), res.headers().get("set-cookie").cloned());
            let body = res.into_body().collect().await.unwrap().to_bytes();
            (status, cookie, serde_json::from_slice::<Value>(&body).unwrap_or_default())
        };
        let nobody = (String::new(), String::new());
        let enter = async |ip: [u8; 4]| {
            let (status, cookie, session) = call(ip, "GET", "/api/v1/session", &nobody, Value::Null).await;
            assert_eq!((status, &session["authenticated"]), (StatusCode::OK, &json!(true)));
            let cookie = cookie.unwrap().to_str().unwrap().split(';').next().unwrap().to_owned();
            (cookie, session["csrf_token"].as_str().unwrap().to_owned())
        };
        let hosts = async |session: &(String, String)| {
            let (status, _, hosts) = call([10, 0, 0, 1], "GET", "/api/v1/hosts", session, Value::Null).await;
            (status, hosts.as_array().map(Vec::len))
        };

        assert_eq!(hosts(&nobody).await.0, StatusCode::UNAUTHORIZED);
        let (ana, luis) = (enter([10, 0, 0, 1]).await, enter([10, 0, 0, 1]).await);
        let added = call([10, 0, 0, 1], "POST", "/api/v1/hosts", &ana, json!({"name": "De Ana"})).await;
        assert_eq!(added.0, StatusCode::CREATED);
        assert_eq!((hosts(&ana).await.1, hosts(&luis).await.1), (Some(2), Some(1)));

        // Nada que toque la máquina de verdad, aunque se tenga sesión.
        for (method, path) in [
            ("GET", "/api/v1/backup"),
            ("PUT", "/api/v1/backup"),
            ("GET", "/api/v1/system"),
            ("POST", "/api/v1/ssh/look"),
            ("POST", "/api/v1/benchmark/disk"),
            ("PUT", "/api/v1/discord"),
        ] {
            let (status, ..) = call([10, 0, 0, 1], method, path, &ana, json!({})).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}");
        }

        // La quinta copia desde un sitio ocupa el de la más antigua. Otros sitios no lo notan.
        let other = enter([10, 0, 0, 2]).await;
        for _ in 0..3 {
            enter([10, 0, 0, 1]).await;
        }
        assert_eq!(hosts(&luis).await.0, StatusCode::OK);
        assert_eq!(hosts(&ana).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(hosts(&other).await.0, StatusCode::OK);
        assert_eq!(fs::read_dir(&copies).unwrap().count(), 5);
        fs::remove_dir_all(folder).unwrap();
    }
}
