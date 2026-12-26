//! Pestaña de inicio: el tiempo.
use axum::{
    Json, Router,
    extract::{Query, State},
    http::StatusCode,
    routing::{get, put},
};
use serde::Deserialize;
use serde_json::json;
use siurell_shared::{Place, Today};

use crate::{
    app::AppState,
    auth::Admin,
    error::{ApiError, ApiJson, ApiResult},
    today,
};

const MAX_NAME: usize = 60;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/today", get(show))
        .route("/places", get(places))
        .route("/weather", put(set_place).delete(unset_place))
}

async fn show(_: Admin, State(state): State<AppState>) -> ApiResult<Json<Today>> {
    let place = today::place(&state.db).await?;
    Ok(Json(state.today.show(place).await))
}

#[derive(Deserialize)]
struct Search {
    #[serde(default)]
    q: String,
}

async fn places(_: Admin, Query(search): Query<Search>) -> ApiResult<Json<Vec<Place>>> {
    let query = search.q.trim();
    if query.chars().count() < 2 || query.len() > 100 {
        return Err(ApiError::validation("Type at least two letters of the city."));
    }
    let found = today::search(query).await;
    let failed = |err| ApiError::new(StatusCode::BAD_GATEWAY, "weather", today::explain(&err));
    Ok(Json(found.map_err(failed)?))
}

async fn set_place(
    _: Admin,
    State(state): State<AppState>,
    ApiJson(mut place): ApiJson<Place>,
) -> ApiResult<StatusCode> {
    if !(-90.0..=90.0).contains(&place.latitude) || !(-180.0..=180.0).contains(&place.longitude) {
        return Err(ApiError::validation("Those coordinates aren't on Earth."));
    }
    place.name = short(&place.name);
    place.region = short(&place.region);
    if place.name.is_empty() {
        return Err(ApiError::validation("The city needs a name."));
    }
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
    )
    .bind(today::PLACE)
    .bind(json!(place).to_string())
    .execute(&state.db)
    .await?;
    // Si falla, ya está guardado: se vuelve a intentar solo.
    today::refresh_weather(&state, place).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn unset_place(_: Admin, State(state): State<AppState>) -> ApiResult<StatusCode> {
    sqlx::query("DELETE FROM settings WHERE key = ?").bind(today::PLACE).execute(&state.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn short(text: &str) -> String {
    text.trim().chars().take(MAX_NAME).collect()
}
