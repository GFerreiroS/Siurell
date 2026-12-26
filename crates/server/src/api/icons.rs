//! Imagen de cada servicio: la envía el propio servicio o la sube la persona.
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, FromRequest, Path, RawQuery, Request, State, rejection::PathRejection},
    http::{HeaderValue, StatusCode, header},
    response::IntoResponse,
    routing::{get, put},
};
use siurell_shared::MAX_IMAGE;
use tokio::time::timeout;

use super::{
    forgotten,
    services::{self, Key},
};
use crate::{
    app::AppState,
    auth::{Admin, Machine, sha256_hex},
    error::{ApiError, ApiResult, BODY_TIMEOUT, too_slow},
};

/// Un SVG abierto en su propia pestaña no puede ejecutar nada ni pedir nada fuera.
const CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; sandbox";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/icon/{id}", put(send))
        .route("/services/{host}/{id}/icon", get(show).put(choose).delete(remove))
        .layer(DefaultBodyLimit::max(MAX_IMAGE))
}

/// Una imagen reconocida por su contenido: lo que diga `Content-Type` da igual.
pub struct Image {
    pub kind: &'static str,
    pub data: Bytes,
}

impl Image {
    /// `None` si no es una imagen conocida.
    pub fn new(data: Vec<u8>) -> Option<Self> {
        Some(Self { kind: kind(&data)?, data: data.into() })
    }
}

/// Con el límite de cada ruta: `DefaultBodyLimit`.
impl<S: Send + Sync> FromRequest<S> for Image {
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, ApiError> {
        let Ok(body) = timeout(BODY_TIMEOUT, Bytes::from_request(req, state)).await else {
            return Err(too_slow());
        };
        let data = body.map_err(|err| {
            if err.status() == StatusCode::PAYLOAD_TOO_LARGE {
                ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "too_large", "That image is too big.")
            } else {
                ApiError::bad_request("The image didn't arrive in full.")
            }
        })?;
        let kind = kind(&data).ok_or_else(|| {
            ApiError::validation("That isn't an image the dashboard knows: SVG, PNG, WebP, JPEG, GIF or ICO.")
        })?;
        Ok(Self { kind, data })
    }
}

fn kind(data: &[u8]) -> Option<&'static str> {
    Some(match data {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => "image/png",
        [0xff, 0xd8, 0xff, ..] => "image/jpeg",
        [b'G', b'I', b'F', b'8', ..] => "image/gif",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp",
        [0, 0, 1, 0, count, ..] if *count > 0 => "image/x-icon",
        _ => {
            let text = str::from_utf8(data).ok()?.trim_start_matches('\u{feff}').trim_start();
            // Una página de error también puede llevar un <svg> dentro.
            let starts =
                ["<svg", "<?xml", "<!--", "<!DOCTYPE svg"].iter().any(|start| text.starts_with(start));
            (starts && text.contains("<svg") && !text.contains("<html")).then_some("image/svg+xml")?
        }
    })
}

/// La envía la máquina. Si la persona ha subido otra, se queda la de la persona.
async fn send(
    machine: Machine,
    id: Result<Path<String>, PathRejection>,
    State(state): State<AppState>,
    image: Image,
) -> ApiResult<StatusCode> {
    let Path(id) = id.map_err(|_| ApiError::bad_request("The service path isn't valid."))?;
    let key = Key { host: machine.host_id, id };
    if forgotten::still_sent(&mut *state.signals.acquire().await?, &key).await? {
        return Ok(StatusCode::NO_CONTENT);
    }
    save(&state, &key, image, false).await
}

async fn choose(_: Admin, key: Key, State(state): State<AppState>, image: Image) -> ApiResult<StatusCode> {
    save(&state, &key, image, true).await
}

pub async fn save(state: &AppState, key: &Key, image: Image, by_person: bool) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    services::find(&mut tx, &key.host, &key.id).await?;
    sqlx::query(
        "INSERT INTO service_images (host_id, service_id, by_person, version, type, data)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT (host_id, service_id) DO UPDATE SET by_person = excluded.by_person,
            version = excluded.version, type = excluded.type, data = excluded.data
         WHERE excluded.by_person >= by_person AND (version, by_person) <> (excluded.version, excluded.by_person)",
    )
    .bind(&key.host)
    .bind(&key.id)
    .bind(by_person)
    .bind(&sha256_hex(&image.data)[..16])
    .bind(image.kind)
    .bind(&image.data[..])
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Quita la que haya, sea de quien sea.
async fn remove(_: Admin, key: Key, State(state): State<AppState>) -> ApiResult<StatusCode> {
    sqlx::query("DELETE FROM service_images WHERE host_id = ? AND service_id = ?")
        .bind(&key.host)
        .bind(&key.id)
        .execute(&state.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `?v=` es la versión que se espera: si es la actual, el navegador puede quedársela.
async fn show(
    _: Admin,
    key: Key,
    RawQuery(query): RawQuery,
    State(state): State<AppState>,
) -> ApiResult<impl IntoResponse> {
    let image: Option<(String, String, Vec<u8>)> =
        sqlx::query_as("SELECT version, type, data FROM service_images WHERE host_id = ? AND service_id = ?")
            .bind(&key.host)
            .bind(&key.id)
            .fetch_optional(&state.db)
            .await?;
    let (version, kind, data) = image.ok_or_else(|| ApiError::not_found("That service has no image."))?;
    let current = query.as_deref().and_then(|q| q.strip_prefix("v=")) == Some(&version);
    let cache = if current { "private, max-age=31536000, immutable" } else { "no-store" };
    let kind = HeaderValue::try_from(kind).map_err(ApiError::internal)?;
    Ok((
        [
            (header::CONTENT_TYPE, kind),
            (header::CACHE_CONTROL, HeaderValue::from_static(cache)),
            (header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP)),
        ],
        data,
    ))
}

#[cfg(test)]
mod tests {
    use axum::{
        body::Body,
        http::{HeaderMap, Method},
    };
    use http_body_util::BodyExt;
    use siurell_shared::Service;
    use tower::ServiceExt;

    use super::*;
    use crate::app::testing::TestApp;

    const ICON: &str = "/api/v1/services/orion/crawler/icon";
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nuno";
    const SVG: &[u8] = b"<?xml version=\"1.0\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\"/>";

    async fn app() -> (TestApp, String) {
        let app = TestApp::admin().await;
        for sql in [
            "INSERT INTO hosts (id, name) VALUES ('orion', 'Orion'), ('vega', 'Vega')",
            "INSERT INTO services (host_id, id, name) VALUES ('orion', 'crawler', 'Crawler'), ('vega', 'web', 'Web')",
        ] {
            sqlx::query(sql).execute(&app.db).await.unwrap();
        }
        let body = Some(serde_json::json!({"host_id": "orion"}));
        let (_, token) = app.call("POST", "/api/v1/tokens", body).await;
        (app, token["secret"].as_str().unwrap().into())
    }

    async fn call(
        app: &TestApp,
        method: Method,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> (StatusCode, HeaderMap, Bytes) {
        let mut req = Request::builder().method(method).uri(path);
        for (name, value) in headers {
            req = req.header(*name, *value);
        }
        let res = app.router.clone().oneshot(req.body(Body::from(body.to_vec())).unwrap()).await.unwrap();
        let (status, headers) = (res.status(), res.headers().clone());
        (status, headers, res.into_body().collect().await.unwrap().to_bytes())
    }

    async fn send(app: &TestApp, token: &str, id: &str, body: &[u8]) -> StatusCode {
        let bearer = format!("Bearer {token}");
        let headers = [("authorization", bearer.as_str())];
        call(app, Method::PUT, &format!("/api/v1/icon/{id}"), &headers, body).await.0
    }

    async fn service(app: &TestApp) -> Service {
        let (_, body) = app.call("GET", "/api/v1/services/orion/crawler", None).await;
        serde_json::from_value(body).unwrap()
    }

    #[tokio::test]
    async fn la_de_la_persona_manda_sobre_la_del_servicio() {
        let (app, token) = app().await;
        let (cookie, csrf) = crate::auth::test_session(&app.db).await;
        let session = [("cookie", cookie.as_str()), (siurell_shared::CSRF_HEADER, csrf.as_str())];
        assert_eq!(service(&app).await.image, None);
        assert_eq!(send(&app, &token, "crawler", SVG).await, StatusCode::NO_CONTENT);
        let first = service(&app).await.image.unwrap();

        let (status, headers, body) =
            call(&app, Method::GET, &format!("{ICON}?v={first}"), &session, b"").await;
        assert_eq!((status, &body[..]), (StatusCode::OK, SVG));
        assert_eq!(headers[header::CONTENT_TYPE], "image/svg+xml");
        assert_eq!(headers[header::CONTENT_SECURITY_POLICY], CSP);
        assert_eq!(headers.get_all(header::CONTENT_SECURITY_POLICY).iter().count(), 1);
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert!(headers[header::CACHE_CONTROL].to_str().unwrap().contains("immutable"));
        let (_, headers, _) = call(&app, Method::GET, &format!("{ICON}?v=otra"), &session, b"").await;
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");

        assert_eq!(call(&app, Method::PUT, ICON, &session, PNG).await.0, StatusCode::NO_CONTENT);
        let chosen = service(&app).await.image.unwrap();
        assert_ne!(chosen, first);
        assert_eq!(send(&app, &token, "crawler", SVG).await, StatusCode::NO_CONTENT);
        assert_eq!(service(&app).await.image, Some(chosen));

        assert_eq!(app.call("DELETE", ICON, None).await.0, StatusCode::NO_CONTENT);
        assert_eq!(service(&app).await.image, None);
        assert_eq!(app.call("GET", ICON, None).await.0, StatusCode::NOT_FOUND);
        assert_eq!(send(&app, &token, "crawler", SVG).await, StatusCode::NO_CONTENT);
        assert!(service(&app).await.image.is_some());

        // Va con el servicio a otra máquina.
        let body = Some(serde_json::json!({"host_id": "vega"}));
        let (_, moved) = app.call("PATCH", "/api/v1/services/orion/crawler", body).await;
        assert!(moved["image"].is_string());
    }

    #[tokio::test]
    async fn lo_que_no_vale() {
        let (app, token) = app().await;
        assert_eq!(send(&app, "mala", "crawler", PNG).await, StatusCode::UNAUTHORIZED);
        // Es de otra máquina.
        assert_eq!(send(&app, &token, "web", PNG).await, StatusCode::NOT_FOUND);
        for body in [&b""[..], b"hola", b"<!DOCTYPE html><html><svg></svg></html>", b"\0\0\x01\0\0"] {
            assert_eq!(send(&app, &token, "crawler", body).await, StatusCode::UNPROCESSABLE_ENTITY);
        }
        let mut big = PNG.to_vec();
        big.resize(MAX_IMAGE, 0);
        assert_eq!(send(&app, &token, "crawler", &big).await, StatusCode::NO_CONTENT);
        big.push(0);
        assert_eq!(send(&app, &token, "crawler", &big).await, StatusCode::PAYLOAD_TOO_LARGE);
        // Sin sesión no se ve.
        assert_eq!(call(&app, Method::GET, ICON, &[], b"").await.0, StatusCode::UNAUTHORIZED);
    }
}
