//! Máquinas.
use axum::{
    Json, Router,
    extract::{Path, State, rejection::PathRejection},
    http::{StatusCode, header},
    response::IntoResponse,
    routing::{get, patch},
};
use serde_json::json;
use siurell_shared::{Host, HostCreate, HostPatch, MAX_NAME, MAX_TEXT};
use sqlx::{Row, sqlite::SqliteRow};

use super::machine;
use crate::{
    app::AppState,
    auth::Admin,
    db::{self, Db},
    error::{ApiError, ApiJson, ApiResult},
    validate,
};

type HostPath = Result<Path<String>, PathRejection>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/hosts", get(list_hosts).post(create))
        .route("/hosts/{id}", patch(update).delete(remove))
}

/// Todas las máquinas, por nombre.
pub async fn list(db: &Db) -> ApiResult<Vec<Host>> {
    let mut hosts = sqlx::query(
        "SELECT *, (SELECT COUNT(*) FROM services WHERE host_id = hosts.id) AS service_count
         FROM hosts ORDER BY id",
    )
    .try_map(from_row)
    .fetch_all(db)
    .await?;
    // NOCASE de SQLite solo entiende ASCII: separaría «Ópalo» de «ópalo».
    hosts.sort_by_cached_key(|host| host.name.to_lowercase());
    Ok(hosts)
}

async fn find(db: &Db, id: &str) -> ApiResult<Host> {
    sqlx::query(
        "SELECT *, (SELECT COUNT(*) FROM services WHERE host_id = hosts.id) AS service_count
         FROM hosts WHERE id = ?",
    )
    .bind(id)
    .try_map(from_row)
    .fetch_optional(db)
    .await?
    .ok_or_else(not_found)
}

/// El identificador de la ruta, si la máquina existe.
pub async fn exists(db: &Db, id: HostPath) -> ApiResult<String> {
    let Path(id) = id.map_err(|_| not_found())?;
    let found = sqlx::query_scalar("SELECT id FROM hosts WHERE id = ?").bind(id).fetch_optional(db).await?;
    found.ok_or_else(not_found)
}

fn from_row(row: SqliteRow) -> sqlx::Result<Host> {
    let tags: String = row.try_get("tags")?;
    Ok(Host {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        address: row.try_get("address")?,
        tags: serde_json::from_str(&tags).map_err(|err| sqlx::Error::Decode(err.into()))?,
        service_count: row.try_get("service_count")?,
        machine: None,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn not_found() -> ApiError {
    ApiError::not_found("That machine doesn't exist.")
}

async fn list_hosts(_: Admin, State(state): State<AppState>) -> ApiResult<Json<Vec<Host>>> {
    let mut hosts = list(&state.db).await?;
    machine::summarize(&state, &mut hosts).await?;
    Ok(Json(hosts))
}

async fn create(
    _: Admin,
    State(state): State<AppState>,
    ApiJson(host): ApiJson<HostCreate>,
) -> ApiResult<impl IntoResponse> {
    let host = add(&state.db, host).await?;
    Ok((StatusCode::CREATED, [(header::LOCATION, format!("/api/v1/hosts/{}", host.id))], Json(host)))
}

pub async fn add(db: &Db, host: HostCreate) -> ApiResult<Host> {
    let name = validate::required("name", host.name, MAX_NAME)?;
    let id = validate::slug(host.id, &name)?;
    let address = validate::optional("address", host.address, MAX_TEXT)?;
    let tags = validate::tags(host.tags)?;

    sqlx::query("INSERT INTO hosts (id, name, address, tags) VALUES (?, ?, ?, ?)")
        .bind(&id)
        .bind(name)
        .bind(address)
        .bind(json!(tags).to_string())
        .execute(db)
        .await
        .map_err(|err| {
            if db::is_unique_violation(&err) {
                ApiError::conflict(format!(
                    "There is already a machine with the identifier “{id}”. Choose another one."
                ))
            } else {
                err.into()
            }
        })?;
    find(db, &id).await
}

async fn update(
    _: Admin,
    State(state): State<AppState>,
    id: HostPath,
    ApiJson(patch): ApiJson<HostPatch>,
) -> ApiResult<Json<Host>> {
    let Path(id) = id.map_err(|_| not_found())?;
    let name = patch.name.map(|name| validate::required("name", name, MAX_NAME)).transpose()?;
    let address =
        patch.address.map(|address| validate::optional("address", address, MAX_TEXT)).transpose()?;
    let tags = patch.tags.map(validate::tags).transpose()?;

    let updated = sqlx::query(
        "UPDATE hosts SET
             name = COALESCE(?, name),
             address = CASE WHEN ? THEN ? ELSE address END,
             tags = COALESCE(?, tags),
             updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE id = ?",
    )
    .bind(name)
    .bind(address.is_some())
    .bind(address.flatten())
    .bind(tags.map(|tags| json!(tags).to_string()))
    .bind(&id)
    .execute(&state.db)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(not_found());
    }
    find(&state.db, &id).await.map(Json)
}

async fn remove(_: Admin, State(state): State<AppState>, id: HostPath) -> ApiResult<StatusCode> {
    let Path(id) = id.map_err(|_| not_found())?;
    // La clave foránea impide borrar una máquina con servicios. La transacción sigue abierta
    // tras ese fallo, así que nadie cambia los servicios antes de contarlos.
    let mut tx = state.db.begin().await?;
    match sqlx::query("DELETE FROM hosts WHERE id = ?").bind(&id).execute(&mut *tx).await {
        Ok(deleted) if deleted.rows_affected() == 0 => Err(not_found()),
        Ok(_) => {
            tx.commit().await?;
            state.live.forget(&id).await;
            state.memory.forget(&machine::memory_key(&id)).await;
            Ok(StatusCode::NO_CONTENT)
        }
        Err(err) if err.as_database_error().is_some_and(|e| e.is_foreign_key_violation()) => {
            let count: u32 = sqlx::query_scalar("SELECT COUNT(*) FROM services WHERE host_id = ?")
                .bind(&id)
                .fetch_one(&mut *tx)
                .await?;
            let services = if count == 1 { "1 service" } else { &format!("{count} services") };
            Err(ApiError::conflict(format!(
                "It has {services}, including archived ones. Delete them or move them to another machine first."
            )))
        }
        Err(err) => Err(err.into()),
    }
}

#[cfg(test)]
mod tests {
    use axum::{body::Body, http::Request};
    use serde_json::Value;
    use siurell_shared::CSRF_HEADER;
    use tower::ServiceExt;

    use super::*;
    use crate::{app::testing::TestApp, auth};

    const HOSTS: &str = "/api/v1/hosts";
    const ORION: &str = "/api/v1/hosts/orion";

    /// Aplicación con la máquina `orion`, creada en 2020.
    async fn with_orion() -> TestApp {
        let app = TestApp::admin().await;
        sqlx::query(
            r#"INSERT INTO hosts VALUES ('orion', 'Orion', '10.0.0.2', '["casa"]',
                '2020-01-01T00:00:00Z', '2020-01-01T00:00:00Z')"#,
        )
        .execute(&app.db)
        .await
        .unwrap();
        app
    }

    async fn add_service(app: &TestApp, id: &str) {
        sqlx::query("INSERT INTO services (host_id, id, name) VALUES ('orion', ?, 'X')")
            .bind(id)
            .execute(&app.db)
            .await
            .unwrap();
    }

    #[track_caller]
    fn assert_error((status, body): (StatusCode, Value), expected: StatusCode, code: &str) {
        assert_eq!(status, expected, "{body}");
        assert_eq!(body["error"]["code"], code);
        assert!(body["error"]["message"].is_string());
    }

    #[tokio::test]
    async fn sin_sesion_da_401() {
        let app = TestApp::new().await;
        for (method, path) in [("GET", HOSTS), ("POST", HOSTS), ("PATCH", ORION), ("DELETE", ORION)] {
            let res = app.call(method, path, Some(json!({}))).await;
            assert_error(res, StatusCode::UNAUTHORIZED, "unauthorized");
        }
    }

    #[tokio::test]
    async fn alta_con_id_generado() {
        let app = TestApp::admin().await;
        let body = json!({ "name": "NAS de casa", "address": "10.0.0.5", "tags": ["casa"] });
        let (status, host) = app.call("POST", HOSTS, Some(body)).await;
        assert_eq!(status, StatusCode::CREATED);
        let host: Host = serde_json::from_value(host).unwrap();
        assert_eq!((host.id.as_str(), host.name.as_str()), ("nas-de-casa", "NAS de casa"));
        assert_eq!(host.address.as_deref(), Some("10.0.0.5"));
        assert_eq!(host.tags, ["casa"]);
        assert_eq!(host.service_count, 0);
        assert_eq!(list(&app.db).await.unwrap(), [host]);
    }

    #[tokio::test]
    async fn alta_con_id_propio_y_location() {
        let app = TestApp::new().await;
        let (cookie, csrf) = auth::test_session(&app.db).await;
        let req = Request::post(HOSTS)
            .header(header::COOKIE, cookie)
            .header(CSRF_HEADER, csrf)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"id":"nas","name":"Otro nombre"}"#))
            .unwrap();
        let res = app.router.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        assert_eq!(res.headers()[header::LOCATION], "/api/v1/hosts/nas");
    }

    #[tokio::test]
    async fn altas_rechazadas() {
        let app = with_orion().await;
        for body in [json!({ "name": "ORION" }), json!({ "id": "orion", "name": "Otra" })] {
            assert_error(app.call("POST", HOSTS, Some(body)).await, StatusCode::CONFLICT, "conflict");
        }
        for body in [json!({}), json!({ "name": "¡!" }), json!({ "id": "Con Espacios", "name": "X" })] {
            let res = app.call("POST", HOSTS, Some(body)).await;
            assert_error(res, StatusCode::UNPROCESSABLE_ENTITY, "validation");
        }
        let res = app.call("POST", HOSTS, Some(json!({ "name": "X", "ip": "10.0.0.1" }))).await;
        assert_error(res, StatusCode::BAD_REQUEST, "invalid_payload");
        assert_eq!(list(&app.db).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn lista_por_nombre_con_numero_de_servicios() {
        let app = with_orion().await;
        for name in ["ópalo", "Ópalo 2", "beta", "Alfa"] {
            app.call("POST", HOSTS, Some(json!({ "name": name }))).await;
        }
        add_service(&app, "a").await;
        add_service(&app, "b").await;
        let (status, hosts) = app.call("GET", HOSTS, None).await;
        assert_eq!(status, StatusCode::OK);
        let hosts: Vec<Host> = serde_json::from_value(hosts).unwrap();
        let summary: Vec<_> = hosts.iter().map(|h| (h.name.as_str(), h.service_count)).collect();
        assert_eq!(summary, [("Alfa", 0), ("beta", 0), ("Orion", 2), ("ópalo", 0), ("Ópalo 2", 0)]);
    }

    #[tokio::test]
    async fn patch_distingue_omitido_de_null() {
        let app = with_orion().await;
        add_service(&app, "a").await;

        let (status, host) = app.call("PATCH", ORION, Some(json!({ "name": "Orión" }))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(host["id"], "orion");
        assert_eq!(host["name"], "Orión");
        assert_eq!(host["address"], "10.0.0.2");
        assert_eq!(host["tags"], json!(["casa"]));
        assert_eq!(host["service_count"], 1);
        assert_eq!(host["created_at"], "2020-01-01T00:00:00Z");
        assert_ne!(host["updated_at"], "2020-01-01T00:00:00Z");

        let (_, host) = app.call("PATCH", ORION, Some(json!({ "address": null, "tags": [] }))).await;
        assert_eq!(host["name"], "Orión");
        assert_eq!(host["address"], Value::Null);
        assert_eq!(host["tags"], json!([]));

        let (_, host) = app.call("PATCH", ORION, Some(json!({ "address": "en casa" }))).await;
        assert_eq!(host["address"], "en casa");
    }

    #[tokio::test]
    async fn patch_rechazado() {
        let app = with_orion().await;
        let res = app.call("PATCH", ORION, Some(json!({ "id": "otro" }))).await;
        assert_error(res, StatusCode::BAD_REQUEST, "invalid_payload");
        // %FF no es UTF-8 válido: falla el propio extractor de la ruta.
        for path in ["/api/v1/hosts/nada", "/api/v1/hosts/%FF"] {
            let res = app.call("PATCH", path, Some(json!({ "name": "X" }))).await;
            assert_error(res, StatusCode::NOT_FOUND, "not_found");
        }
    }

    #[tokio::test]
    async fn borrado() {
        let app = with_orion().await;
        assert_eq!(app.call("DELETE", ORION, None).await, (StatusCode::NO_CONTENT, Value::Null));
        for path in [ORION, "/api/v1/hosts/%FF"] {
            assert_error(app.call("DELETE", path, None).await, StatusCode::NOT_FOUND, "not_found");
        }
    }

    #[tokio::test]
    async fn no_se_borra_con_servicios() {
        let app = with_orion().await;
        for (id, expected) in [("a", "It has 1 service,"), ("b", "It has 2 services,")] {
            add_service(&app, id).await;
            let (status, body) = app.call("DELETE", ORION, None).await;
            assert!(body["error"]["message"].as_str().unwrap().starts_with(expected), "{body}");
            assert_error((status, body), StatusCode::CONFLICT, "conflict");
        }
        assert_eq!(list(&app.db).await.unwrap().len(), 1);
    }
}
