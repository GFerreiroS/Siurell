//! Estado compartido y montaje del router.
use std::{path::Path, sync::Arc};

use axum::{Router, extract::DefaultBodyLimit, routing::get};
use tokio::sync::Semaphore;
use tower_http::services::{ServeDir, ServeFile};

use crate::{
    api::{self, found::Seen, machine::Live},
    db::Db,
    headers,
    memory::Memory,
    system::Sampler,
    today,
};

/// Tamaño máximo del cuerpo de una petición.
const MAX_BODY: usize = 16 << 10;

#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    /// Para lo que envían los servicios: confirma sin esperar a la SD.
    pub signals: Db,
    /// Historial de los servicios.
    pub memory: Arc<Memory>,
    /// Estado de las máquinas en la última hora.
    pub live: Arc<Live>,
    /// Lo que cada máquina tiene en marcha.
    pub seen: Arc<Seen>,
    pub sampler: Arc<Sampler>,
    /// El tiempo.
    pub today: Arc<today::Cache>,
    /// Un solo benchmark a la vez.
    pub bench: Arc<Semaphore>,
    /// Una sola conexión SSH a la vez.
    pub ssh: Arc<Semaphore>,
    /// Ocupado mientras se pregunta por las últimas versiones.
    pub versions: Arc<Semaphore>,
}

impl AppState {
    pub fn new(db: Db, signals: Db, memory: Arc<Memory>, sampler: Arc<Sampler>) -> Self {
        Self {
            db,
            signals,
            memory,
            live: Arc::default(),
            seen: Arc::default(),
            sampler,
            today: Arc::default(),
            bench: Arc::new(Semaphore::new(1)),
            ssh: Arc::new(Semaphore::new(1)),
            versions: Arc::new(Semaphore::new(1)),
        }
    }
}

pub fn router(state: AppState, web_dir: &Path) -> Router {
    // Las rutas de la web (/hosts, /system…) las resuelve el navegador.
    let web =
        ServeDir::new(web_dir).precompressed_gzip().fallback(ServeFile::new(web_dir.join("index.html")));
    let router = Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/registration.md", get(api::register::guide))
        .route("/openapi.yaml", get(api::register::openapi))
        .route("/agent.sh", get(api::machine::script))
        .route("/install.sh", get(api::machine::installer))
        .route("/look.sh", get(api::machine::looker))
        .nest("/api/v1", api::routes())
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .with_state(state)
        .fallback_service(web);
    headers::apply(router, web_dir)
}

/// Aplicación completa con base de datos en memoria.
#[cfg(test)]
pub mod testing {
    use std::net::SocketAddr;

    use axum::{
        body::Body,
        extract::connect_info::MockConnectInfo,
        http::{Request, StatusCode, header},
    };
    use http_body_util::BodyExt;
    use serde_json::Value;
    use siurell_shared::CSRF_HEADER;
    use tower::ServiceExt;

    use super::*;
    use crate::{auth, db};

    pub struct TestApp {
        pub db: Db,
        pub memory: Arc<Memory>,
        pub live: Arc<Live>,
        pub router: Router,
        pub state: AppState,
        session: Option<(String, String)>,
    }

    impl TestApp {
        /// Sin sesión iniciada.
        pub async fn new() -> Self {
            let db = db::memory().await;
            let memory = Arc::new(Memory::new(0));
            let sampler = Arc::new(Sampler::new("/".into()));
            let state = AppState::new(db.clone(), db.clone(), memory.clone(), sampler);
            let live = state.live.clone();
            let router = router(state.clone(), Path::new("/no-existe"))
                .layer(MockConnectInfo(SocketAddr::from(([127, 0, 0, 1], 40000))));
            Self { db, memory, live, router, state, session: None }
        }

        /// Con sesión de administrador: añade la cookie y el token CSRF.
        pub async fn admin() -> Self {
            let mut app = Self::new().await;
            app.session = Some(auth::test_session(&app.db).await);
            app
        }

        /// Envía algo con la clave de una máquina.
        pub async fn with_token(&self, token: &str, path: &str, body: Value) -> StatusCode {
            let req = Request::post(path)
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            self.router.clone().oneshot(req).await.unwrap().status()
        }

        /// Hace una petición y devuelve el estado y el JSON (`Null` si no hay cuerpo JSON).
        pub async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
            let mut req = Request::builder().method(method).uri(path);
            if let Some((cookie, csrf)) = &self.session {
                req = req.header(header::COOKIE, cookie).header(CSRF_HEADER, csrf);
            }
            let body = match body {
                Some(json) => {
                    req = req.header(header::CONTENT_TYPE, "application/json");
                    Body::from(json.to_string())
                }
                None => Body::empty(),
            };
            let res = self.router.clone().oneshot(req.body(body).unwrap()).await.unwrap();
            let status = res.status();
            let bytes = res.into_body().collect().await.unwrap().to_bytes();
            (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use siurell_shared::Access;

    use super::testing::TestApp;

    #[tokio::test]
    async fn healthz_es_publico_y_la_api_no() {
        let app = TestApp::new().await;
        assert_eq!(app.call("GET", "/healthz", None).await.0, StatusCode::OK);
        for path in ["/api/v1/overview", "/api/v1/system", "/api/v1/benchmark/payload"] {
            assert_eq!(app.call("GET", path, None).await.0, StatusCode::UNAUTHORIZED, "{path}");
        }
    }

    #[tokio::test]
    async fn lo_que_lista_la_pagina_api_existe() {
        let app = TestApp::new().await;
        let openapi = include_str!("../../../docs/openapi.yaml");
        for e in siurell_shared::ENDPOINTS {
            let path = e.path.replace("{host}", "a").replace("{id}", "1").replace("{test}", "cpu");
            let path = path.replace("{owner}", "a").replace("{name}", "b");
            let (status, _) = app.call(e.method, &path, None).await;
            // Sin sesión ni cuerpo: basta con que la ruta y el método existan y pidan lo que dicen.
            let expected = match e.access {
                Access::Public => [StatusCode::OK, StatusCode::BAD_REQUEST],
                _ => [StatusCode::UNAUTHORIZED; 2],
            };
            assert!(expected.contains(&status), "{} {}: {status}", e.method, e.path);
            if let Some(path) = e.path.strip_prefix("/api/v1") {
                assert!(openapi.contains(&format!("\n  {path}:\n")), "falta {path} en openapi.yaml");
            }
        }
    }

    #[tokio::test]
    async fn api_desconocida_da_404_en_json() {
        let (status, body) = TestApp::new().await.call("GET", "/api/v1/nada", None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"]["code"], "not_found");
    }
}
