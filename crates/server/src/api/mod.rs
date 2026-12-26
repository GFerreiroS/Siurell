//! API v1. Cada módulo publica sus rutas relativas a `/api/v1`.
pub mod backup;
pub mod calendar;
pub mod events;
pub mod forgotten;
pub mod found;
pub mod hosts;
pub mod icons;
pub mod import;
pub mod info;
pub mod machine;
pub mod preferences;
pub mod register;
pub mod repositories;
pub mod services;
pub mod ssh;
pub mod system;
pub mod today;
pub mod uptime;

use axum::{Json, Router, extract::State, routing::get};
use siurell_shared::Overview;

use crate::{
    app::AppState,
    auth::{self, Admin},
    components,
    error::{ApiError, ApiResult},
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/overview", get(overview))
        .merge(auth::routes())
        .merge(backup::routes())
        .merge(calendar::routes())
        .merge(events::routes())
        .merge(forgotten::routes())
        .merge(found::routes())
        .merge(hosts::routes())
        .merge(icons::routes())
        .merge(import::routes())
        .merge(info::routes())
        .merge(machine::routes())
        .merge(preferences::routes())
        .merge(register::routes())
        .merge(repositories::routes())
        .merge(services::routes())
        .merge(ssh::routes())
        .merge(system::routes())
        .merge(today::routes())
        .merge(uptime::routes())
        .fallback(|| async { ApiError::not_found("That API route doesn't exist.") })
        .method_not_allowed_fallback(|| async {
            ApiError::new(
                axum::http::StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "Method not allowed.",
            )
        })
}

async fn overview(_: Admin, State(state): State<AppState>) -> ApiResult<Json<Overview>> {
    let mut hosts = hosts::list(&state.db).await?;
    machine::summarize(&state, &mut hosts).await?;
    let services = services::list(&state.db).await?;
    let problems = events::open(&state.db).await?;
    let own_host = machine::own(&state.db).await?;
    Ok(Json(Overview { hosts, own_host, appliance: components::appliance(), services, problems }))
}
