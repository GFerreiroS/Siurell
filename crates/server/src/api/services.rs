//! Servicios de cada máquina, junto con las preferencias del administrador.
use axum::{
    Json, Router,
    extract::{FromRequestParts, Path, State},
    http::{StatusCode, request::Parts},
    routing::{get, post, put},
};
use serde_json::json;
use siurell_shared::{
    Layout, MAX_NAME, MAX_NETWORK, MAX_SECTION, MAX_SLUG, MAX_TEXT, Service, ServiceCreate, ServicePatch,
    Source,
};
use sqlx::{AssertSqlSafe, Row, SqliteConnection, sqlite::SqliteRow};

use super::found;
use crate::{
    app::AppState,
    auth::Admin,
    db::{self, Db},
    error::{ApiError, ApiJson, ApiResult},
    logos, validate,
};

/// La fila de preferencias no existe hasta que se cambia alguna.
/// El estado depende de la hora: una señal caducada no confirma nada.
const SELECT: &str = "SELECT s.*, p.alias, i.version AS image,
        CASE WHEN s.ttl_seconds IS NULL THEN 'unknown'
             WHEN unixepoch(s.last_seen) + s.ttl_seconds < unixepoch() THEN 'stale'
             ELSE s.status END AS current_status,
        COALESCE(p.favorite, 0) AS favorite,
        COALESCE(p.archived, 0) AS archived,
        COALESCE(p.maintenance, 0) AS maintenance,
        COALESCE(p.off_home, 0) AS off_home,
        COALESCE(p.sort_order, 0) AS sort_order, p.section, p.card,
        (SELECT COALESCE(sum(o.count), 0) FROM service_opens o
            WHERE o.host_id = s.host_id AND o.service_id = s.id AND o.day > unixepoch() / 86400 - 30) AS opens
    FROM services s
    LEFT JOIN service_preferences p ON p.host_id = s.host_id AND p.service_id = s.id
    LEFT JOIN service_images i ON i.host_id = s.host_id AND i.service_id = s.id";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/services", get(index).post(create))
        .route("/layout", put(arrange))
        .route("/services/{host}/{id}", get(show).patch(update).delete(remove))
        .route("/services/{host}/{id}/open", post(opened))
}

/// Todos los servicios, archivados incluidos, en el orden en que se enseñan.
pub async fn list(db: &Db) -> ApiResult<Vec<Service>> {
    let sql = AssertSqlSafe(format!("{SELECT} ORDER BY s.host_id, s.id"));
    let mut services = sqlx::query(sql).try_map(from_row).fetch_all(db).await?;
    // Se ordena aquí porque SQLite solo iguala mayúsculas y minúsculas en ASCII.
    services.sort_by_cached_key(|s| (s.sort_order == 0, s.sort_order, s.title().to_lowercase()));
    Ok(services)
}

/// Máquina e identificador de la ruta.
pub struct Key {
    pub host: String,
    pub id: String,
}

impl<S: Send + Sync> FromRequestParts<S> for Key {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let Path((host, id)) = Path::from_request_parts(parts, state)
            .await
            .map_err(|_| ApiError::bad_request("The service path isn't valid."))?;
        Ok(Self { host, id })
    }
}

async fn index(_: Admin, State(state): State<AppState>) -> ApiResult<Json<Vec<Service>>> {
    list(&state.db).await.map(Json)
}

async fn show(_: Admin, key: Key, State(state): State<AppState>) -> ApiResult<Json<Service>> {
    let mut conn = state.db.acquire().await?;
    find(&mut conn, &key.host, &key.id).await.map(Json)
}

async fn create(
    _: Admin,
    State(state): State<AppState>,
    ApiJson(new): ApiJson<ServiceCreate>,
) -> ApiResult<(StatusCode, Json<Service>)> {
    let host = validate::required("machine", new.host_id, MAX_SLUG)?;
    let name = validate::required("name", new.name, MAX_NAME)?;
    let id = validate::slug(new.id, &name)?;

    let mut tx = state.db.begin().await?;
    sqlx::query(
        "INSERT INTO services (host_id, id, name, url, description, icon, version, repository, docs_url,
            tags, network)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&host)
    .bind(&id)
    .bind(name)
    .bind(validate::http_url("URL", new.url)?)
    .bind(validate::optional("description", new.description, MAX_TEXT)?)
    .bind(validate::icon(new.icon)?)
    .bind(validate::optional("version", new.version, MAX_NAME)?)
    .bind(validate::repository(new.repository)?)
    .bind(validate::http_url("documentation", new.docs_url)?)
    .bind(json!(validate::tags(new.tags)?).to_string())
    .bind(validate::optional("network", new.network, MAX_NETWORK)?)
    .execute(&mut *tx)
    .await
    .map_err(|err| write_error(err, &host, &id))?;
    if new.favorite {
        sqlx::query("INSERT INTO service_preferences (host_id, service_id, favorite) VALUES (?, ?, 1)")
            .bind(&host)
            .bind(&id)
            .execute(&mut *tx)
            .await?;
    }
    let service = find(&mut tx, &host, &id).await?;
    tx.commit().await?;
    logos::dress(&state, Key { host, id }, Vec::new());
    Ok((StatusCode::CREATED, Json(service)))
}

async fn update(
    _: Admin,
    key: Key,
    State(state): State<AppState>,
    ApiJson(mut patch): ApiJson<ServicePatch>,
) -> ApiResult<Json<Service>> {
    // IMMEDIATE: se lee antes de escribir, y nadie más debe escribir entre medias.
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    let current = find(&mut tx, &key.host, &key.id).await?;

    let mut service = current.clone();
    if let Some(host) = patch.host_id.take() {
        service.host_id = validate::required("machine", host, MAX_SLUG)?;
    }
    describe(&mut service, &mut patch)?;
    if service.tags != current.tags {
        sqlx::query("UPDATE services SET own_tags = 1 WHERE host_id = ? AND id = ?")
            .bind(&key.host)
            .bind(&key.id)
            .execute(&mut *tx)
            .await?;
    }
    if service != current {
        save_service(&mut tx, &key, &service).await?;
    }

    let mut preferred = service.clone();
    if let Some(alias) = patch.alias {
        preferred.alias = validate::optional("alias", alias, MAX_NAME)?;
    }
    preferred.favorite = patch.favorite.unwrap_or(service.favorite);
    preferred.archived = patch.archived.unwrap_or(service.archived);
    preferred.maintenance = patch.maintenance.unwrap_or(service.maintenance);
    preferred.off_home = patch.off_home.unwrap_or(service.off_home);
    preferred.sort_order = patch.sort_order.unwrap_or(service.sort_order);
    if let Some(section) = patch.section {
        preferred.section = validate::optional("section", section, MAX_SECTION)?;
    }
    if let Some(card) = patch.card {
        preferred.card = card.map(validate::card).transpose()?;
    }
    if preferred != service {
        save_preferences(&mut tx, &preferred).await?;
    }

    let saved = find(&mut tx, &service.host_id, &service.id).await?;
    tx.commit().await?;
    if saved.host_id != key.host {
        state.memory.forget(&key).await;
    }
    Ok(Json(saved))
}

/// Guarda el orden y los grupos de toda la portada. Lo que no viene vuelve a su sitio de siempre.
async fn arrange(
    _: Admin,
    State(state): State<AppState>,
    ApiJson(layout): ApiJson<Layout>,
) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("UPDATE service_preferences SET sort_order = 0, section = NULL").execute(&mut *tx).await?;
    for (place, item) in (1i64..).zip(layout.services) {
        // Si alguno se ha borrado mientras tanto, no pasa nada.
        sqlx::query(
            "INSERT INTO service_preferences (host_id, service_id, sort_order, section)
             SELECT host_id, id, ?, ? FROM services WHERE host_id = ? AND id = ?
             ON CONFLICT (host_id, service_id) DO UPDATE
                SET sort_order = excluded.sort_order, section = excluded.section",
        )
        .bind(place)
        .bind(validate::optional("section", item.section, MAX_SECTION)?)
        .bind(item.host_id)
        .bind(item.id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Aplica los campos que describen el servicio; las preferencias y la máquina, no.
pub fn describe(service: &mut Service, patch: &mut ServicePatch) -> ApiResult<()> {
    if let Some(name) = patch.name.take() {
        service.name = validate::required("name", name, MAX_NAME)?;
    }
    if let Some(url) = patch.url.take() {
        service.url = validate::http_url("URL", url)?;
    }
    if let Some(description) = patch.description.take() {
        service.description = validate::optional("description", description, MAX_TEXT)?;
    }
    if let Some(icon) = patch.icon.take() {
        service.icon = validate::icon(icon)?;
    }
    if let Some(version) = patch.version.take() {
        service.version = validate::optional("version", version, MAX_NAME)?;
    }
    if let Some(repository) = patch.repository.take() {
        service.repository = validate::repository(repository)?;
    }
    if let Some(docs_url) = patch.docs_url.take() {
        service.docs_url = validate::http_url("documentation", docs_url)?;
    }
    if let Some(tags) = patch.tags.take() {
        service.tags = validate::tags(tags)?;
    }
    if let Some(network) = patch.network.take() {
        service.network = validate::optional("network", network, MAX_NETWORK)?;
    }
    Ok(())
}

async fn remove(_: Admin, key: Key, State(state): State<AppState>) -> ApiResult<StatusCode> {
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    let service = find(&mut tx, &key.host, &key.id).await?;
    // Su máquina no sabe que se ha borrado: que no vuelva solo.
    if service.source == Source::Api {
        sqlx::query("INSERT INTO forgotten (host_id, id, name) VALUES (?, ?, ?)")
            .bind(&key.host)
            .bind(&key.id)
            .bind(service.title())
            .execute(&mut *tx)
            .await?;
    }
    let mut links = found::seen_as(&state, &service).await;
    links.extend(
        sqlx::query_scalar::<_, Option<String>>("SELECT found FROM services WHERE host_id = ? AND id = ?")
            .bind(&key.host)
            .bind(&key.id)
            .fetch_one(&mut *tx)
            .await?,
    );
    for link in links {
        sqlx::query("INSERT INTO found_ignored (host_id, key) VALUES (?, ?) ON CONFLICT DO NOTHING")
            .bind(&key.host)
            .bind(link)
            .execute(&mut *tx)
            .await?;
    }
    // Las preferencias se borran en cascada.
    sqlx::query("DELETE FROM services WHERE host_id = ? AND id = ?")
        .bind(&key.host)
        .bind(&key.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    state.memory.forget(&key).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Alguien lo ha abierto desde la web.
async fn opened(_: Admin, key: Key, State(state): State<AppState>) -> ApiResult<StatusCode> {
    let sql = "INSERT INTO service_opens (host_id, service_id, day, count)
        SELECT host_id, id, unixepoch() / 86400, 1 FROM services WHERE host_id = ? AND id = ?
        ON CONFLICT DO UPDATE SET count = count + 1";
    // No pasa nada si un corte de luz se lleva la última cuenta.
    let done = sqlx::query(sql).bind(&key.host).bind(&key.id).execute(&state.signals).await?;
    if done.rows_affected() == 0 { Err(not_found()) } else { Ok(StatusCode::NO_CONTENT) }
}

/// Guarda lo que describe el servicio `key`. Si cambia de máquina, sus preferencias van detrás.
pub async fn save_service(conn: &mut SqliteConnection, key: &Key, service: &Service) -> ApiResult<()> {
    sqlx::query(
        "UPDATE services SET host_id = ?, name = ?, url = ?, description = ?, icon = ?, version = ?,
            repository = ?, docs_url = ?, tags = ?, network = ?,
            updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE host_id = ? AND id = ?",
    )
    .bind(&service.host_id)
    .bind(&service.name)
    .bind(&service.url)
    .bind(&service.description)
    .bind(&service.icon)
    .bind(&service.version)
    .bind(&service.repository)
    .bind(&service.docs_url)
    .bind(json!(service.tags).to_string())
    .bind(&service.network)
    .bind(&key.host)
    .bind(&key.id)
    .execute(conn)
    .await
    .map_err(|err| write_error(err, &service.host_id, &service.id))?;
    Ok(())
}

/// Vacía: la suya de siempre.
pub async fn put_in_section(db: &Db, host: &str, id: &str, section: &str) -> ApiResult<()> {
    if section.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO service_preferences (host_id, service_id, section) VALUES (?, ?, ?)
         ON CONFLICT (host_id, service_id) DO UPDATE SET section = excluded.section",
    )
    .bind(host)
    .bind(id)
    .bind(section)
    .execute(db)
    .await?;
    Ok(())
}

async fn save_preferences(conn: &mut SqliteConnection, service: &Service) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO service_preferences
            (host_id, service_id, alias, favorite, archived, maintenance, off_home, sort_order, section, card)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (host_id, service_id) DO UPDATE SET
            alias = excluded.alias, favorite = excluded.favorite, archived = excluded.archived,
            maintenance = excluded.maintenance, off_home = excluded.off_home, sort_order = excluded.sort_order,
            section = excluded.section, card = excluded.card",
    )
    .bind(&service.host_id)
    .bind(&service.id)
    .bind(&service.alias)
    .bind(service.favorite)
    .bind(service.archived)
    .bind(service.maintenance)
    .bind(service.off_home)
    .bind(service.sort_order)
    .bind(&service.section)
    .bind(service.card.as_ref().map(|card| json!(card).to_string()))
    .execute(conn)
    .await?;
    Ok(())
}

pub async fn find(conn: &mut SqliteConnection, host: &str, id: &str) -> ApiResult<Service> {
    sqlx::query(AssertSqlSafe(format!("{SELECT} WHERE s.host_id = ? AND s.id = ?")))
        .bind(host)
        .bind(id)
        .try_map(from_row)
        .fetch_optional(conn)
        .await?
        .ok_or_else(not_found)
}

fn from_row(row: SqliteRow) -> Result<Service, sqlx::Error> {
    let invalid = |err: serde_json::Error| sqlx::Error::Decode(err.into());
    Ok(Service {
        host_id: row.try_get("host_id")?,
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        url: row.try_get("url")?,
        description: row.try_get("description")?,
        icon: row.try_get("icon")?,
        image: row.try_get("image")?,
        version: row.try_get("version")?,
        repository: row.try_get("repository")?,
        docs_url: row.try_get("docs_url")?,
        tags: serde_json::from_str(row.try_get("tags")?).map_err(invalid)?,
        network: row.try_get("network")?,
        source: serde_json::from_value(row.try_get::<&str, _>("source")?.into()).map_err(invalid)?,
        status: serde_json::from_value(row.try_get::<&str, _>("current_status")?.into()).map_err(invalid)?,
        last_seen: row.try_get("last_seen")?,
        ttl_seconds: row.try_get("ttl_seconds")?,
        info: row
            .try_get::<Option<&str>, _>("info")?
            .map(serde_json::from_str)
            .transpose()
            .map_err(invalid)?,
        info_at: row.try_get("info_at")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
        alias: row.try_get("alias")?,
        favorite: row.try_get("favorite")?,
        archived: row.try_get("archived")?,
        opens: row.try_get("opens")?,
        maintenance: row.try_get("maintenance")?,
        off_home: row.try_get("off_home")?,
        sort_order: row.try_get("sort_order")?,
        section: row.try_get("section")?,
        card: row
            .try_get::<Option<&str>, _>("card")?
            .map(serde_json::from_str)
            .transpose()
            .map_err(invalid)?,
    })
}

fn not_found() -> ApiError {
    ApiError::not_found("That service doesn't exist.")
}

/// Traduce los choques de clave al escribir en `services`.
fn write_error(err: sqlx::Error, host: &str, id: &str) -> ApiError {
    if db::is_unique_violation(&err) {
        ApiError::conflict(format!("There is already a service “{id}” on the machine “{host}”."))
    } else if err.as_database_error().is_some_and(|e| e.is_foreign_key_violation()) {
        ApiError::validation(format!("The machine “{host}” doesn't exist."))
    } else {
        err.into()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::app::testing::TestApp;

    const OLD: &str = "2020-01-01T00:00:00Z";
    const GRAFANA: &str = "/api/v1/services/orion/grafana";

    /// Máquinas `orion` y `vega`, y el servicio `grafana` en `orion`, sin fila de preferencias.
    async fn app() -> TestApp {
        let app = TestApp::admin().await;
        exec(&app, "INSERT INTO hosts (id, name) VALUES ('orion', 'Orion'), ('vega', 'Vega')").await;
        exec(
            &app,
            "INSERT INTO services (host_id, id, name, url, description, tags, created_at, updated_at)
             VALUES ('orion', 'grafana', 'Grafana', 'https://grafana.example.com', 'Paneles', '[\"web\"]',
                '2020-01-01T00:00:00Z', '2020-01-01T00:00:00Z')",
        )
        .await;
        app
    }

    async fn exec(app: &TestApp, sql: &'static str) {
        sqlx::query(sql).execute(&app.db).await.unwrap();
    }

    async fn count(app: &TestApp, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(&app.db).await.unwrap()
    }

    async fn get(app: &TestApp, path: &str) -> Service {
        let (status, body) = app.call("GET", path, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        serde_json::from_value(body).unwrap()
    }

    async fn patch(app: &TestApp, body: Value) -> Service {
        let (status, body) = app.call("PATCH", GRAFANA, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        serde_json::from_value(body).unwrap()
    }

    async fn assert_error(
        app: &TestApp,
        method: &str,
        path: &str,
        body: Option<Value>,
        status: StatusCode,
        code: &str,
    ) {
        let (got, response) = app.call(method, path, body.clone()).await;
        assert_eq!(got, status, "{method} {path} {body:?}: {response}");
        assert_eq!(response["error"]["code"], code, "{method} {path} {body:?}");
    }

    #[tokio::test]
    async fn todo_exige_sesion() {
        let app = TestApp::new().await;
        for (method, path) in [
            ("GET", "/api/v1/services"),
            ("POST", "/api/v1/services"),
            ("GET", GRAFANA),
            ("PATCH", GRAFANA),
            ("DELETE", GRAFANA),
        ] {
            assert_error(&app, method, path, None, StatusCode::UNAUTHORIZED, "unauthorized").await;
        }
    }

    #[tokio::test]
    async fn alta_completa_y_minima() {
        let app = app().await;
        let full = json!({
            "host_id": "vega", "id": "nas", "name": "NAS", "url": "http://nas.example.com:5000/",
            "description": "Copias", "icon": "hard-drive", "version": "7.2", "repository": "acme/nas",
            "docs_url": "https://docs.example.com/nas", "tags": ["copias", "disco"],
            "network": "WireGuard", "favorite": true,
        });
        let (status, body) = app.call("POST", "/api/v1/services", Some(full.clone())).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        for (field, value) in full.as_object().unwrap() {
            assert_eq!(&body[field], value, "{field}");
        }
        assert_eq!(body["source"], "manual");
        assert_eq!(body["status"], "unknown");
        assert_eq!(app.call("GET", "/api/v1/services/vega/nas", None).await, (StatusCode::OK, body));

        let minimal = json!({ "host_id": "vega", "name": "Casa Ñu" });
        let (status, body) = app.call("POST", "/api/v1/services", Some(minimal)).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        assert_eq!(body["id"], "casa-nu");
        assert_eq!(body["url"], Value::Null);
        assert_eq!(body["favorite"], false);
        assert_eq!(count(&app, "SELECT count(*) FROM service_preferences").await, 1);
    }

    #[tokio::test]
    async fn alta_rechazada() {
        let app = app().await;
        for (body, status, code) in [
            (json!({ "host_id": "nada", "name": "X" }), StatusCode::UNPROCESSABLE_ENTITY, "validation"),
            (json!({ "host_id": "orion", "name": "日本" }), StatusCode::UNPROCESSABLE_ENTITY, "validation"),
            (json!({ "host_id": "orion", "name": "Grafana" }), StatusCode::CONFLICT, "conflict"),
            (json!({ "host_id": "orion", "status": "online" }), StatusCode::BAD_REQUEST, "invalid_payload"),
        ] {
            assert_error(&app, "POST", "/api/v1/services", Some(body), status, code).await;
        }
        assert_eq!(count(&app, "SELECT count(*) FROM services").await, 1);

        // El identificador solo es único dentro de su máquina.
        let body = json!({ "host_id": "vega", "name": "Grafana" });
        assert_eq!(app.call("POST", "/api/v1/services", Some(body)).await.0, StatusCode::CREATED);
    }

    #[tokio::test]
    async fn lista_por_orden_y_titulo() {
        let app = app().await;
        exec(
            &app,
            "INSERT INTO services (host_id, id, name) VALUES
                ('vega', 'a', 'ñu'), ('vega', 'b', 'Ñandú'), ('vega', 'c', 'zeta'), ('orion', 'd', 'Primero')",
        )
        .await;
        exec(
            &app,
            "INSERT INTO service_preferences (host_id, service_id, alias, archived, sort_order) VALUES
                ('vega', 'c', 'abeto', 1, 0), ('orion', 'd', NULL, 0, -1)",
        )
        .await;
        let titles: Vec<_> =
            list(&app.db).await.unwrap().iter().map(|service| service.title().to_owned()).collect();
        assert_eq!(titles, ["Primero", "abeto", "Grafana", "Ñandú", "ñu"]);

        let (status, body) = app.call("GET", "/api/v1/services", None).await;
        assert_eq!((status, body.as_array().unwrap().len()), (StatusCode::OK, 5));
    }

    #[tokio::test]
    async fn ordenar_la_portada() {
        let app = app().await;
        exec(&app, "INSERT INTO services (host_id, id, name) VALUES ('vega', 'a', 'A'), ('vega', 'b', 'B')")
            .await;
        patch(&app, json!({ "favorite": true })).await;
        let body = json!({ "services": [
            { "host_id": "vega", "id": "b", "section": "Juegos" }, { "host_id": "nada", "id": "x" },
            { "host_id": "orion", "id": "grafana" },
        ] });
        assert_eq!(app.call("PUT", "/api/v1/layout", Some(body)).await.0, StatusCode::NO_CONTENT);
        let order = async || -> Vec<_> {
            let all = list(&app.db).await.unwrap().into_iter();
            all.map(|s| (s.id, s.section, s.favorite)).collect()
        };
        let juegos = Some("Juegos".to_string());
        let (b, grafana, a) =
            (("b".into(), juegos, false), ("grafana".into(), None, true), ("a".into(), None, false));
        assert_eq!(order().await, [b, grafana.clone(), a.clone()]);
        app.call("PUT", "/api/v1/layout", Some(json!({ "services": [] }))).await;
        assert_eq!(order().await, [a, ("b".into(), None, false), grafana]);
    }

    #[tokio::test]
    async fn patch_distingue_omitido_de_null() {
        let app = app().await;
        let before = get(&app, GRAFANA).await;
        let service = patch(&app, json!({ "url": null, "alias": "Paneles de casa" })).await;
        assert_eq!(service.url, None);
        assert_eq!(service.alias.as_deref(), Some("Paneles de casa"));
        assert_eq!(service.description, before.description);
        assert_eq!(service.tags, before.tags);

        let service = patch(&app, json!({ "favorite": true })).await;
        assert_eq!(service.alias.as_deref(), Some("Paneles de casa"));
        let service = patch(&app, json!({ "alias": null })).await;
        assert_eq!(service.alias, None);
        assert!(service.favorite);
    }

    #[tokio::test]
    async fn patch_de_todos_los_campos() {
        let app = app().await;
        let changes = json!({
            "name": "Grafana 2", "url": "https://g.example.com/", "description": "Otra", "icon": "chart",
            "version": "12", "repository": "grafana/grafana", "docs_url": "https://docs.example.com/",
            "tags": ["panel"], "network": "WireGuard", "alias": "G", "favorite": true, "archived": true,
            "maintenance": true, "off_home": true, "sort_order": 7, "section": "Casa",
            "card": [{ "name": "Cola", "below": false, "warn": 75.0, "bad": null }],
        });
        patch(&app, changes.clone()).await;
        let (_, saved) = app.call("GET", GRAFANA, None).await;
        for (field, value) in changes.as_object().unwrap() {
            assert_eq!(&saved[field], value, "{field}");
        }
    }

    #[tokio::test]
    async fn updated_at_solo_cambia_con_el_servicio() {
        let app = app().await;
        let before = get(&app, GRAFANA).await;
        assert_eq!(patch(&app, json!({})).await, before);
        assert_eq!(count(&app, "SELECT count(*) FROM service_preferences").await, 0);

        let changes =
            json!({ "alias": "G", "favorite": true, "archived": true, "maintenance": true, "sort_order": 3 });
        assert_eq!(patch(&app, changes).await.updated_at, OLD);
        // Repetir el valor que ya tiene no es un cambio.
        assert_eq!(patch(&app, json!({ "name": "Grafana" })).await.updated_at, OLD);

        let service = patch(&app, json!({ "name": "Otro" })).await;
        assert!(service.updated_at.as_str() > OLD);
        assert_eq!(service.created_at, OLD);
    }

    #[tokio::test]
    async fn mover_de_maquina_conserva_las_preferencias() {
        let app = app().await;
        patch(&app, json!({ "alias": "Mi panel", "favorite": true, "sort_order": 4 })).await;
        let moved = patch(&app, json!({ "host_id": "vega", "maintenance": true })).await;
        assert_eq!((moved.host_id.as_str(), moved.id.as_str()), ("vega", "grafana"));
        assert_eq!((moved.title(), moved.favorite, moved.sort_order), ("Mi panel", true, 4));
        assert!(moved.maintenance);
        assert!(moved.updated_at.as_str() > OLD);

        assert_error(&app, "GET", GRAFANA, None, StatusCode::NOT_FOUND, "not_found").await;
        assert_eq!(get(&app, "/api/v1/services/vega/grafana").await, moved);
        assert_eq!(count(&app, "SELECT count(*) FROM service_preferences").await, 1);
    }

    #[tokio::test]
    async fn patch_rechazado_no_cambia_nada() {
        let app = app().await;
        exec(&app, "INSERT INTO services (host_id, id, name) VALUES ('vega', 'grafana', 'Otro')").await;
        let before = get(&app, GRAFANA).await;
        for (body, status, code) in [
            (json!({ "host_id": "vega", "alias": "x" }), StatusCode::CONFLICT, "conflict"),
            (json!({ "host_id": "nada", "alias": "x" }), StatusCode::UNPROCESSABLE_ENTITY, "validation"),
            (json!({ "source": "api" }), StatusCode::BAD_REQUEST, "invalid_payload"),
            (json!({ "status": "online" }), StatusCode::BAD_REQUEST, "invalid_payload"),
            (json!({ "last_seen": null }), StatusCode::BAD_REQUEST, "invalid_payload"),
            (json!({ "id": "otro" }), StatusCode::BAD_REQUEST, "invalid_payload"),
        ] {
            assert_error(&app, "PATCH", GRAFANA, Some(body), status, code).await;
        }
        assert_eq!(get(&app, GRAFANA).await, before);
    }

    #[tokio::test]
    async fn borrar_se_lleva_las_preferencias() {
        let app = app().await;
        patch(&app, json!({ "favorite": true })).await;
        assert_eq!(app.call("DELETE", GRAFANA, None).await, (StatusCode::NO_CONTENT, Value::Null));
        assert_eq!(count(&app, "SELECT count(*) FROM service_preferences").await, 0);
        for (method, body) in [("GET", None), ("PATCH", Some(json!({}))), ("DELETE", None)] {
            assert_error(&app, method, GRAFANA, body, StatusCode::NOT_FOUND, "not_found").await;
        }
    }

    #[tokio::test]
    async fn ruta_mal_formada_da_error_en_json() {
        let app = app().await;
        let path = "/api/v1/services/orion/%FF";
        assert_error(&app, "GET", path, None, StatusCode::BAD_REQUEST, "invalid_payload").await;
    }

    #[tokio::test]
    async fn si_falla_a_medias_no_queda_nada() {
        let app = app().await;
        exec(
            &app,
            "CREATE TRIGGER falla BEFORE INSERT ON service_preferences
             BEGIN SELECT RAISE(ABORT, 'fallo de prueba'); END",
        )
        .await;
        let before = get(&app, GRAFANA).await;

        let body = json!({ "host_id": "vega", "name": "NAS", "favorite": true });
        let failed = StatusCode::INTERNAL_SERVER_ERROR;
        assert_error(&app, "POST", "/api/v1/services", Some(body), failed, "internal").await;
        let body = json!({ "host_id": "vega", "name": "Otro", "alias": "x" });
        assert_error(&app, "PATCH", GRAFANA, Some(body), failed, "internal").await;

        assert_eq!(list(&app.db).await.unwrap(), [before]);
    }
}
