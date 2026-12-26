//! Autorregistro: cada máquina da de alta sus servicios y dice si funcionan, con una clave propia.
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{StatusCode, header},
    response::IntoResponse,
    routing::{delete, get, post},
};
use siurell_shared::{
    Heartbeat, Info, MAX_NAME, MAX_TTL, MIN_TTL, Register, Registered, Service, ServicePatch, Status,
    TAILSCALE, Token, TokenCreate, is_valid_slug,
};
use sqlx::{AssertSqlSafe, Row, SqliteConnection, sqlite::SqliteRow};

use super::{
    forgotten, info,
    services::{self, Key},
};
use crate::{
    app::AppState,
    auth::{Admin, Machine, random_token, sha256_hex},
    db::Db,
    error::{ApiError, ApiJson, ApiResult},
    validate,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/register", post(register))
        .route("/heartbeat", post(heartbeat))
        .route("/tokens", get(tokens).post(create_token))
        .route("/tokens/{id}", delete(revoke_token))
}

/// Instrucciones para quien programe el registro. Públicas: no llevan ningún dato.
pub async fn guide() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/markdown; charset=utf-8")],
        include_str!("../../../../docs/registration.md"),
    )
}

/// Descripción de la API para herramientas. Pública: no lleva ningún dato.
pub async fn openapi() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/yaml; charset=utf-8")],
        include_str!("../../../../docs/openapi.yaml"),
    )
}

async fn register(
    machine: Machine,
    State(state): State<AppState>,
    ApiJson(new): ApiJson<Register>,
) -> ApiResult<(StatusCode, Json<Registered>)> {
    if !is_valid_slug(&new.id) {
        return Err(ApiError::validation("“id” only accepts a-z, 0-9, hyphen and underscore (1 to 64)."));
    }
    if new.ttl_seconds.flatten().is_some_and(|ttl| !(MIN_TTL..=MAX_TTL).contains(&ttl)) {
        return Err(ApiError::validation(format!("“ttl_seconds” goes from {MIN_TTL} to {MAX_TTL}.")));
    }
    let key = Key { host: machine.host_id, id: new.id };
    let mut patch = ServicePatch {
        name: new.name,
        url: new.url,
        description: new.description,
        icon: new.icon,
        version: new.version,
        repository: new.repository,
        docs_url: new.docs_url,
        tags: new.tags,
        network: new.network,
        ..ServicePatch::default()
    };

    let mut tx = state.signals.begin_with("BEGIN IMMEDIATE").await?;
    if forgotten::still_sent(&mut tx, &key).await? {
        tx.commit().await?;
        return Ok((StatusCode::OK, Json(ignored(key))));
    }
    let created =
        sqlx::query("INSERT INTO services (host_id, id, name) VALUES (?, ?, '') ON CONFLICT DO NOTHING")
            .bind(&key.host)
            .bind(&key.id)
            .execute(&mut *tx)
            .await?
            .rows_affected()
            == 1;
    // Si algo no es válido, la transacción se deshace y no queda el servicio a medias.
    if created && patch.name.is_none() {
        return Err(ApiError::validation("“name” is missing: it is required the first time."));
    }
    let current = services::find(&mut tx, &key.host, &key.id).await?;
    let mut service = current.clone();
    let own_tags: bool = sqlx::query_scalar("SELECT own_tags FROM services WHERE host_id = ? AND id = ?")
        .bind(&key.host)
        .bind(&key.id)
        .fetch_one(&mut *tx)
        .await?;
    if own_tags {
        patch.tags = None;
    }
    if patch.network.is_none() {
        patch.network = match (new.via_tailscale, service.network.as_deref()) {
            // Si la persona ha elegido otra red en la web, se queda la suya.
            (Some(true), None) => Some(Some(TAILSCALE.into())),
            (Some(false), Some(TAILSCALE)) => Some(None),
            _ => None,
        };
    }
    services::describe(&mut service, &mut patch)?;
    if service != current {
        services::save_service(&mut tx, &key, &service).await?;
    }
    let ttl = new.ttl_seconds.unwrap_or(service.ttl_seconds);
    sqlx::query("UPDATE services SET source = 'api', ttl_seconds = ? WHERE host_id = ? AND id = ?")
        .bind(ttl)
        .bind(&key.host)
        .bind(&key.id)
        .execute(&mut *tx)
        .await?;
    let sample = match &new.info {
        Some(info) => info::save(&mut tx, &key, info.as_ref()).await?,
        None => None,
    };
    let saved = signal(&mut tx, &key, Status::Online).await?;
    tx.commit().await?;
    remember(&state, &key, sample, new.info.flatten()).await;
    let code = if created { StatusCode::CREATED } else { StatusCode::OK };
    Ok((code, Json(registered(saved, created))))
}

async fn heartbeat(
    machine: Machine,
    State(state): State<AppState>,
    ApiJson(beat): ApiJson<Heartbeat>,
) -> ApiResult<Json<Registered>> {
    let status = beat.status.unwrap_or(Status::Online);
    if matches!(status, Status::Unknown | Status::Stale) {
        return Err(ApiError::validation("“status” accepts online, degraded or offline."));
    }
    let version = validate::optional("version", beat.version, MAX_NAME)?;
    let key = Key { host: machine.host_id, id: beat.id };

    let mut tx = state.signals.begin_with("BEGIN IMMEDIATE").await?;
    if forgotten::still_sent(&mut tx, &key).await? {
        tx.commit().await?;
        return Ok(Json(ignored(key)));
    }
    let mut service = services::find(&mut tx, &key.host, &key.id).await?;
    if version.is_some() && version != service.version {
        service.version = version;
        services::save_service(&mut tx, &key, &service).await?;
    }
    let sample = match &beat.info {
        Some(info) => info::save(&mut tx, &key, info.as_ref()).await?,
        None => None,
    };
    let saved = signal(&mut tx, &key, status).await?;
    tx.commit().await?;
    remember(&state, &key, sample, beat.info.flatten()).await;
    Ok(Json(registered(saved, false)))
}

async fn remember(state: &AppState, key: &Key, sample: Option<i64>, info: Option<Info>) {
    if let (Some(at), Some(info)) = (sample, info) {
        state.memory.add(key, at, &info).await;
    }
}

/// Anota que el servicio acaba de dar señales.
async fn signal(conn: &mut SqliteConnection, key: &Key, status: Status) -> ApiResult<Service> {
    let status = match status {
        Status::Offline => "offline",
        Status::Degraded => "degraded",
        _ => "online",
    };
    sqlx::query(
        "UPDATE services SET status = ?, last_seen = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE host_id = ? AND id = ?",
    )
    .bind(status)
    .bind(&key.host)
    .bind(&key.id)
    .execute(&mut *conn)
    .await?;
    services::find(conn, &key.host, &key.id).await
}

fn registered(service: Service, created: bool) -> Registered {
    Registered {
        id: service.id,
        host_id: service.host_id,
        status: service.status,
        created,
        last_seen: service.last_seen,
        ignored: false,
    }
}

/// Lo que se contesta por un servicio borrado. No es un error: quien lo envía no ha hecho nada mal.
fn ignored(key: Key) -> Registered {
    Registered {
        id: key.id,
        host_id: key.host,
        status: Status::Unknown,
        created: false,
        last_seen: None,
        ignored: true,
    }
}

async fn tokens(_: Admin, State(state): State<AppState>) -> ApiResult<Json<Vec<Token>>> {
    let sql = "SELECT * FROM tokens ORDER BY host_id, id";
    Ok(Json(sqlx::query(sql).try_map(token_from_row).fetch_all(&state.db).await?))
}

async fn create_token(
    _: Admin,
    State(state): State<AppState>,
    ApiJson(new): ApiJson<TokenCreate>,
) -> ApiResult<(StatusCode, Json<Token>)> {
    Ok((StatusCode::CREATED, Json(new_token(&state.db, &new.host_id).await?)))
}

/// Con el secreto, que no se vuelve a ver.
pub async fn new_token(db: &Db, host: &str) -> ApiResult<Token> {
    let secret = format!("dash_{}", random_token()?);
    let sql = AssertSqlSafe("INSERT INTO tokens (host_id, token_hash) VALUES (?, ?) RETURNING *");
    let token = sqlx::query(sql)
        .bind(host)
        .bind(sha256_hex(&secret))
        .try_map(token_from_row)
        .fetch_one(db)
        .await
        .map_err(|err| match err.as_database_error() {
            Some(e) if e.is_foreign_key_violation() => ApiError::validation("That machine doesn't exist."),
            _ => err.into(),
        })?;
    Ok(Token { secret: Some(secret), ..token })
}

async fn revoke_token(
    _: Admin,
    State(state): State<AppState>,
    id: Result<Path<i64>, axum::extract::rejection::PathRejection>,
) -> ApiResult<StatusCode> {
    let not_found = || ApiError::not_found("That key doesn't exist.");
    let Path(id) = id.map_err(|_| not_found())?;
    let deleted = sqlx::query("DELETE FROM tokens WHERE id = ?").bind(id).execute(&state.db).await?;
    if deleted.rows_affected() == 0 { Err(not_found()) } else { Ok(StatusCode::NO_CONTENT) }
}

fn token_from_row(row: SqliteRow) -> Result<Token, sqlx::Error> {
    Ok(Token {
        id: row.try_get("id")?,
        host_id: row.try_get("host_id")?,
        created_at: row.try_get("created_at")?,
        last_used_at: row.try_get("last_used_at")?,
        secret: None,
    })
}
