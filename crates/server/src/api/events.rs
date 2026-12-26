//! Lo que ha pasado y los avisos por Discord.
use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    routing::{get, post, put},
};
use serde_json::json;
use siurell_shared::{Discord, DiscordMuted, DiscordSet, Event};
use sqlx::{Row, SqliteConnection, sqlite::SqliteRow};

use crate::{
    app::AppState,
    auth::Admin,
    db::Db,
    discord,
    error::{ApiError, ApiJson, ApiResult},
};

/// Días que se guarda lo que ya ha acabado.
const KEEP_DAYS: u32 = 90;
const MAX_EVENTS: u32 = 200;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/events", get(index))
        .route("/discord", get(show).put(set).delete(unset))
        .route("/discord/test", post(test))
        .route("/discord/muted", put(mute))
}

/// Primero lo que sigue pasando; después, lo más reciente.
async fn index(_: Admin, State(state): State<AppState>) -> ApiResult<Json<Vec<Event>>> {
    let sql = "SELECT * FROM events ORDER BY ended_at IS NOT NULL, started_at DESC, id DESC LIMIT ?";
    Ok(Json(sqlx::query(sql).bind(MAX_EVENTS).try_map(from_row).fetch_all(&state.db).await?))
}

pub async fn open(db: &Db) -> ApiResult<Vec<Event>> {
    let sql = "SELECT * FROM events WHERE ended_at IS NULL ORDER BY started_at DESC, id DESC";
    Ok(sqlx::query(sql).try_map(from_row).fetch_all(db).await?)
}

pub async fn prune(db: &Db) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM events WHERE ended_at < strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?)")
        .bind(format!("-{KEEP_DAYS} days"))
        .execute(db)
        .await?;
    Ok(())
}

pub fn from_row(row: SqliteRow) -> Result<Event, sqlx::Error> {
    let kind = serde_json::from_value(row.try_get::<&str, _>("kind")?.into());
    Ok(Event {
        id: row.try_get("id")?,
        kind: kind.map_err(|err| sqlx::Error::Decode(err.into()))?,
        host_id: row.try_get("host_id")?,
        service_id: row.try_get("service_id")?,
        title: row.try_get("title")?,
        detail: row.try_get("detail")?,
        url: row.try_get("url")?,
        started_at: row.try_get("started_at")?,
        ended_at: row.try_get("ended_at")?,
    })
}

async fn show(_: Admin, State(state): State<AppState>) -> ApiResult<Json<Discord>> {
    let configured = setting(&state.db, discord::WEBHOOK).await?.is_some();
    let muted = setting(&state.db, discord::MUTED).await?;
    let muted = muted.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
    Ok(Json(Discord { configured, error: setting(&state.db, discord::ERROR).await?, muted }))
}

async fn mute(
    _: Admin,
    State(state): State<AppState>,
    ApiJson(new): ApiJson<DiscordMuted>,
) -> ApiResult<StatusCode> {
    let sql = "INSERT INTO settings (key, value) VALUES (?, ?)
               ON CONFLICT (key) DO UPDATE SET value = excluded.value";
    sqlx::query(sql).bind(discord::MUTED).bind(json!(new.muted).to_string()).execute(&state.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn set(
    _: Admin,
    State(state): State<AppState>,
    ApiJson(new): ApiJson<DiscordSet>,
) -> ApiResult<StatusCode> {
    let webhook = new.webhook.trim();
    if !discord::is_webhook(webhook) {
        return Err(ApiError::validation(
            "That isn't a Discord webhook. It looks like https://discord.com/api/webhooks/…/…",
        ));
    }
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    // Lo de antes no se cuenta ahora.
    discord::skip_all(&mut tx).await?;
    clear(&mut tx).await?;
    sqlx::query("INSERT INTO settings (key, value) VALUES (?, ?)")
        .bind(discord::WEBHOOK)
        .bind(webhook)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unset(_: Admin, State(state): State<AppState>) -> ApiResult<StatusCode> {
    clear(&mut *state.db.acquire().await?).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn clear(conn: &mut SqliteConnection) -> ApiResult<()> {
    sqlx::query("DELETE FROM settings WHERE key IN (?, ?)")
        .bind(discord::WEBHOOK)
        .bind(discord::ERROR)
        .execute(conn)
        .await?;
    Ok(())
}

async fn test(_: Admin, State(state): State<AppState>) -> ApiResult<StatusCode> {
    let Some(webhook) = setting(&state.db, discord::WEBHOOK).await? else {
        return Err(ApiError::validation("Save a Discord webhook first."));
    };
    let result = discord::send(webhook, "👋 Your dashboard can send alerts here.".into()).await;
    discord::note(&state.db, &result).await?;
    match result {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(err) => Err(ApiError::new(StatusCode::BAD_GATEWAY, "discord", discord::explain(&err))),
    }
}

pub async fn setting(db: &Db, key: &str) -> ApiResult<Option<String>> {
    Ok(sqlx::query_scalar("SELECT value FROM settings WHERE key = ?").bind(key).fetch_optional(db).await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::testing::TestApp;

    #[tokio::test]
    async fn el_webhook_no_se_devuelve() {
        let app = TestApp::admin().await;
        let webhook = "https://discord.com/api/webhooks/123/secreto";
        let path = "/api/v1/discord";
        for bad in ["", "https://example.com/api/webhooks/1/a", "http://discord.com/api/webhooks/1/a"] {
            let (status, _) = app.call("PUT", path, Some(json!({"webhook": bad}))).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
        }
        for _ in 0..2 {
            let (status, _) = app.call("PUT", path, Some(json!({"webhook": webhook}))).await;
            assert_eq!(status, StatusCode::NO_CONTENT);
        }
        let (_, body) = app.call("GET", path, None).await;
        assert_eq!(body, json!({"configured": true, "error": null, "muted": []}));
        let muted = format!("{path}/muted");
        let (status, _) = app.call("PUT", &muted, Some(json!({"muted": ["nada"]}))).await;
        assert!(status.is_client_error());
        let (status, _) = app.call("PUT", &muted, Some(json!({"muted": ["build", "disk"]}))).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert_eq!(app.call("GET", path, None).await.1["muted"], json!(["build", "disk"]));
        // Lo que no se avisa se da por contado, sin llegar a llamar a Discord.
        sqlx::query("INSERT INTO events (kind, title, detail, started_at) VALUES ('build', 'a', 'b', '2026-01-01T00:00:00Z')")
            .execute(&app.state.db).await.unwrap();
        assert_eq!(discord::tell(&app.state.db).await.unwrap(), None);
        let told: bool =
            sqlx::query_scalar("SELECT told_start FROM events").fetch_one(&app.state.db).await.unwrap();
        assert!(told);
        assert_eq!(app.call("DELETE", path, None).await.0, StatusCode::NO_CONTENT);
        assert_eq!(app.call("GET", path, None).await.1["configured"], false);
        assert_eq!(app.call("POST", &format!("{path}/test"), None).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    }
}
