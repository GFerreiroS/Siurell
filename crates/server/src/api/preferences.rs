//! Tema, formatos, paneles de Home e imagen de fondo.
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, RawQuery, State},
    http::{HeaderValue, StatusCode, header},
    response::IntoResponse,
    routing::get,
};
use serde_json::json;
use siurell_shared::{MAX_PREFERENCES, MAX_WALLPAPER, Preferences};

use super::{events::setting, icons::Image};
use crate::{
    app::AppState,
    auth::{Admin, sha256_hex},
    db::Db,
    error::{ApiError, ApiJson, ApiResult},
};

const KEY: &str = "preferences";

pub fn routes() -> Router<AppState> {
    let wallpaper = get(show_wallpaper).put(set_wallpaper).delete(remove_wallpaper);
    Router::new()
        .route("/preferences", get(show).put(save).layer(DefaultBodyLimit::max(MAX_PREFERENCES)))
        .route("/wallpaper", wallpaper.layer(DefaultBodyLimit::max(MAX_WALLPAPER)))
}

pub async fn load(db: &Db) -> ApiResult<Preferences> {
    // Unas de otra versión que ya no se entiendan no pueden dejar la web sin abrir.
    Ok(setting(db, KEY).await?.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default())
}

async fn show(_: Admin, State(state): State<AppState>) -> ApiResult<Json<Preferences>> {
    let mut preferences = load(&state.db).await?;
    preferences.wallpaper =
        sqlx::query_scalar("SELECT version FROM wallpaper").fetch_optional(&state.db).await?;
    Ok(Json(preferences))
}

async fn save(
    _: Admin,
    State(state): State<AppState>,
    ApiJson(mut preferences): ApiJson<Preferences>,
) -> ApiResult<StatusCode> {
    preferences.title = preferences.title.trim().into();
    preferences.wallpaper = None;
    preferences.check().map_err(ApiError::validation)?;
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
    )
    .bind(KEY)
    .bind(json!(preferences).to_string())
    .execute(&state.db)
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn set_wallpaper(_: Admin, State(state): State<AppState>, image: Image) -> ApiResult<StatusCode> {
    if !["image/png", "image/jpeg", "image/webp"].contains(&image.kind) {
        return Err(ApiError::validation("The background has to be a PNG, JPEG or WebP picture."));
    }
    sqlx::query(
        "INSERT INTO wallpaper (id, version, type, data) VALUES (1, ?, ?, ?)
         ON CONFLICT (id) DO UPDATE SET version = excluded.version, type = excluded.type, data = excluded.data",
    )
    .bind(&sha256_hex(&image.data)[..16])
    .bind(image.kind)
    .bind(&image.data[..])
    .execute(&state.db)
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_wallpaper(_: Admin, State(state): State<AppState>) -> ApiResult<StatusCode> {
    sqlx::query("DELETE FROM wallpaper").execute(&state.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `?v=` es la versión que se espera: si es la actual, el navegador puede quedársela.
async fn show_wallpaper(
    _: Admin,
    RawQuery(query): RawQuery,
    State(state): State<AppState>,
) -> ApiResult<impl IntoResponse> {
    let image: Option<(String, String, Vec<u8>)> =
        sqlx::query_as("SELECT version, type, data FROM wallpaper").fetch_optional(&state.db).await?;
    let (version, kind, data) =
        image.ok_or_else(|| ApiError::not_found("There is no background picture."))?;
    let current = query.as_deref().and_then(|q| q.strip_prefix("v=")) == Some(&version);
    let cache = if current { "private, max-age=31536000, immutable" } else { "no-store" };
    let kind = HeaderValue::try_from(kind).map_err(ApiError::internal)?;
    Ok(([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, HeaderValue::from_static(cache))], data))
}
