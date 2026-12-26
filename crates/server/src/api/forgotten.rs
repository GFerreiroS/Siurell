//! Servicios que la persona ha borrado y que su máquina puede seguir enviando.
use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    routing::{delete, get},
};
use siurell_shared::Forgotten;
use sqlx::{Row, SqliteConnection, sqlite::SqliteRow};

use super::services::Key;
use crate::{
    app::AppState,
    auth::Admin,
    error::{ApiError, ApiResult},
};

pub fn routes() -> Router<AppState> {
    Router::new().route("/forgotten", get(index)).route("/forgotten/{host}/{id}", delete(allow))
}

async fn index(_: Admin, State(state): State<AppState>) -> ApiResult<Json<Vec<Forgotten>>> {
    let sql =
        "SELECT host_id, id, name, strftime('%Y-%m-%dT%H:%M:%SZ', deleted_at, 'unixepoch') AS deleted_at,
            strftime('%Y-%m-%dT%H:%M:%SZ', last_seen, 'unixepoch') AS last_seen
         FROM forgotten ORDER BY name COLLATE NOCASE, host_id";
    let from_row = |row: SqliteRow| {
        Ok(Forgotten {
            host_id: row.try_get("host_id")?,
            id: row.try_get("id")?,
            name: row.try_get("name")?,
            deleted_at: row.try_get("deleted_at")?,
            last_seen: row.try_get("last_seen")?,
        })
    };
    Ok(Json(sqlx::query(sql).try_map(from_row).fetch_all(&state.db).await?))
}

/// La próxima vez que su máquina lo envíe, vuelve.
async fn allow(_: Admin, key: Key, State(state): State<AppState>) -> ApiResult<StatusCode> {
    let done = sqlx::query("DELETE FROM forgotten WHERE host_id = ? AND id = ?")
        .bind(&key.host)
        .bind(&key.id)
        .execute(&state.db)
        .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::not_found("That service isn't among the deleted ones."));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// ¿Es un servicio borrado? Apunta que se sigue enviando.
pub async fn still_sent(conn: &mut SqliteConnection, key: &Key) -> ApiResult<bool> {
    let done = sqlx::query("UPDATE forgotten SET last_seen = unixepoch() WHERE host_id = ? AND id = ?")
        .bind(&key.host)
        .bind(&key.id)
        .execute(conn)
        .await?;
    Ok(done.rows_affected() == 1)
}
