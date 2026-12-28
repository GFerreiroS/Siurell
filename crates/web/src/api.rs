//! Cliente de la API. Se usa siempre a través de `Store`, que guarda la sesión.
use gloo_net::http::{Method, RequestBuilder};
use leptos::prelude::*;
use serde::{Serialize, de::DeserializeOwned};
use siurell_shared::{CSRF_HEADER, ErrorBody, Session};
use wasm_bindgen::JsValue;
use web_sys::{AbortSignal, File};

use crate::store::Store;

/// Sin límite, un servidor colgado deja la web esperando para siempre.
const TIMEOUT_MS: u32 = 15_000;
/// Medir el disco escribe y lee 64 MiB, y otras veces el servidor pregunta fuera.
const SLOW_TIMEOUT_MS: u32 = 60_000;
/// Entrar en otra máquina e instalar.
const SSH_TIMEOUT_MS: u32 = 180_000;
/// Subir una copia por una Wi-Fi mala.
const BACKUP_TIMEOUT_MS: u32 = 1_800_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiErr {
    /// 0 si el servidor no ha respondido.
    pub status: u16,
    /// `error.code` de la respuesta. Vacío si no lo trae.
    pub code: String,
    /// Texto en español que se puede enseñar tal cual.
    pub message: String,
}

/// Tipo y contenido.
type Body = (&'static str, JsValue);

pub type ApiResult<T> = Result<T, ApiErr>;

/// Rutas relativas a `/api/v1`, con barra inicial. Una respuesta sin cuerpo (204) se lee como `()`.
impl Store {
    pub async fn get<T: DeserializeOwned>(self, path: &str) -> ApiResult<T> {
        self.call(Method::GET, path, None).await
    }
    pub async fn post<T: DeserializeOwned>(self, path: &str, body: &impl Serialize) -> ApiResult<T> {
        self.call(Method::POST, path, Some(json(body)?)).await
    }
    pub async fn put<T: DeserializeOwned>(self, path: &str, body: &impl Serialize) -> ApiResult<T> {
        self.call(Method::PUT, path, Some(json(body)?)).await
    }
    pub async fn patch<T: DeserializeOwned>(self, path: &str, body: &impl Serialize) -> ApiResult<T> {
        self.call(Method::PATCH, path, Some(json(body)?)).await
    }
    /// Envía el archivo tal cual.
    pub async fn put_file<T: DeserializeOwned>(self, path: &str, file: File) -> ApiResult<T> {
        self.call(Method::PUT, path, Some(("application/octet-stream", file.into()))).await
    }
    pub async fn delete(self, path: &str) -> ApiResult<()> {
        self.call(Method::DELETE, path, None).await
    }

    async fn call<T: DeserializeOwned>(self, method: Method, path: &str, body: Option<Body>) -> ApiResult<T> {
        let changes = method != Method::GET;
        if changes {
            self.count_change();
        }
        let mut result = self.send(&method, path, body.as_ref()).await;
        // Se ha vuelto a entrar en otra pestaña: la cookie ya es otra y falta su token.
        if result.as_ref().is_err_and(|err| err.code == "invalid_csrf")
            && let Ok(session) = self.send::<Session>(&Method::GET, "/session", None).await
        {
            self.session.set(Some(session));
            result = self.send(&method, path, body.as_ref()).await;
        }
        if changes {
            self.count_change();
        }
        result
    }

    async fn send<T: DeserializeOwned>(
        self,
        method: &Method,
        path: &str,
        body: Option<&Body>,
    ) -> ApiResult<T> {
        let slow = path.starts_with("/benchmark/")
            || path == "/discord/test"
            || (path == "/repositories" && *method == Method::POST)
            || path.starts_with("/calendar.ics")
            || path == "/weather"
            || path.starts_with("/holidays")
            || path.starts_with("/import")
            || path.starts_with("/places");
        let timeout = match path {
            "/backup" => BACKUP_TIMEOUT_MS,
            _ if path.starts_with("/ssh/") => SSH_TIMEOUT_MS,
            _ if slow => SLOW_TIMEOUT_MS,
            _ => TIMEOUT_MS,
        };
        let mut req = RequestBuilder::new(&format!("/api/v1{path}"))
            .method(method.clone())
            .abort_signal(Some(&AbortSignal::timeout_with_u32(timeout)));
        if let Some(token) = self.session.with_untracked(|s| s.as_ref().and_then(|s| s.csrf_token.clone())) {
            req = req.header(CSRF_HEADER, &token);
        }
        let res = match body {
            Some((kind, body)) => {
                req.header("content-type", kind).body(body.clone()).map_err(no_response)?.send()
            }
            None => req.build().map_err(no_response)?.send(),
        }
        .await
        .map_err(no_response)?;
        let status = res.status();
        let text = res.text().await.map_err(no_response)?;
        if res.ok() {
            if *method == Method::GET {
                self.remember(path, &text);
            }
            let json = if text.is_empty() { "null" } else { &text };
            return serde_json::from_str(json).map_err(|err| ApiErr {
                status,
                code: String::new(),
                message: format!("Unexpected response from Siurell: {err}"),
            });
        }
        // La sesión ha caducado: vuelve a la pantalla de entrada.
        if status == 401 && !path.starts_with("/login") && self.signed_in() {
            self.signed_out(false);
        }
        let (code, message) = serde_json::from_str::<ErrorBody>(&text).map_or_else(
            |_| (String::new(), format!("Siurell answered with error {status}.")),
            |body| (body.error.code, body.error.message),
        );
        Err(ApiErr { status, code, message })
    }
}

fn json(body: &impl Serialize) -> ApiResult<Body> {
    serde_json::to_string(body).map(|json| ("application/json", json.into())).map_err(|err| ApiErr {
        status: 0,
        code: String::new(),
        message: err.to_string(),
    })
}

fn no_response(_: gloo_net::Error) -> ApiErr {
    ApiErr {
        status: 0,
        code: String::new(),
        message: "Siurell isn't responding. Check the connection.".into(),
    }
}
