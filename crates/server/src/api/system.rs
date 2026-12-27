//! Estado del servidor, versiones de lo que lleva y benchmark.
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
};
use siurell_shared::{BenchResult, BenchTest, Components, PAYLOAD_BYTES, SystemStatus, Update};

use crate::{
    api::machine,
    app::AppState,
    auth::Admin,
    bench, components,
    error::{ApiError, ApiResult},
    update,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/system", get(system_status))
        .route("/components", get(index))
        .route("/components/check", post(check))
        .route("/update", get(show_update).post(check_update))
        .route("/benchmark/payload", get(payload))
        .route("/benchmark/{test}", post(benchmark))
}

async fn system_status(_: Admin, State(state): State<AppState>) -> ApiResult<Json<SystemStatus>> {
    Ok(Json(SystemStatus {
        host_id: machine::own(&state.db).await?,
        cache_kib: state.memory.bytes().await as u64 / 1024,
        cache_limit_kib: state.memory.limit() as u64 / 1024,
        ..state.sampler.status()
    }))
}

async fn index(_: Admin, State(state): State<AppState>) -> ApiResult<Json<Components>> {
    components::list(&state).await.map(Json)
}

/// Contesta enseguida: preguntar por todo lleva un rato.
async fn check(_: Admin, State(state): State<AppState>) -> StatusCode {
    if let Ok(permit) = state.versions.clone().try_acquire_owned() {
        tokio::spawn(async move {
            let _permit = permit;
            if let Err(err) = components::check(&state).await {
                eprintln!("can't save the latest versions: {err}");
            }
        });
    }
    StatusCode::ACCEPTED
}

async fn show_update(_: Admin, State(state): State<AppState>) -> ApiResult<Json<Update>> {
    update::show(&state.db).await.map(Json)
}

async fn check_update(_: Admin, State(state): State<AppState>) -> ApiResult<Json<Update>> {
    update::ask(&state).await.map(Json)
}

async fn payload(_: Admin) -> Vec<u8> {
    vec![0; PAYLOAD_BYTES]
}

async fn benchmark(
    _: Admin,
    State(state): State<AppState>,
    test: Result<Path<BenchTest>, axum::extract::rejection::PathRejection>,
) -> ApiResult<Json<BenchResult>> {
    let Path(test) = test.map_err(|_| ApiError::not_found("That test doesn't exist."))?;
    let permit = state
        .bench
        .try_acquire_owned()
        .map_err(|_| ApiError::new(StatusCode::CONFLICT, "busy", "Another benchmark is already running."))?;
    let data_dir = state.sampler.data_dir().to_owned();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        bench::run(test, &data_dir)
    })
    .await
    .map_err(ApiError::internal)?
    .map(Json)
    .map_err(ApiError::internal)
}
