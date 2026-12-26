//! Información libre de cada servicio y su historial de dos semanas.
use axum::{
    Json, Router,
    extract::{FromRequestParts, Query, State},
    http::request::Parts,
    routing::get,
};
use serde::Deserialize;
use serde_json::json;
use siurell_shared::{HISTORY_DAYS, History, Info, MAX_INFO};
use sqlx::SqliteConnection;

use super::services::{self, Key};
use crate::{
    app::AppState,
    auth::Admin,
    db::Db,
    error::{ApiError, ApiResult},
};

pub fn routes() -> Router<AppState> {
    Router::new().route("/services/{host}/{id}/history", get(history))
}

/// Guarda lo que acaba de enviar el servicio. `None` lo borra, pero no toca el historial.
/// Devuelve la hora de la muestra, para anotarla en la memoria al confirmar la transacción.
pub async fn save(conn: &mut SqliteConnection, key: &Key, info: Option<&Info>) -> ApiResult<Option<i64>> {
    let info = info.filter(|info| !info.is_empty()).map(|info| json!(info).to_string());
    if info.as_ref().is_some_and(|info| info.len() > MAX_INFO) {
        return Err(ApiError::validation(format!("“info” accepts up to {} KB.", MAX_INFO >> 10)));
    }
    let updated = sqlx::query(
        "UPDATE services
         SET info = ?1, info_at = iif(?1 IS NULL, NULL, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
         WHERE host_id = ?2 AND id = ?3",
    )
    .bind(&info)
    .bind(&key.host)
    .bind(&key.id)
    .execute(&mut *conn)
    .await?;
    // Si el servicio no existe, el error lo da quien llama.
    if info.is_some() && updated.rows_affected() == 1 {
        let at = sqlx::query_scalar(
            "INSERT INTO service_info (host_id, service_id, at, info)
             VALUES (?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', unixepoch() / 60 * 60, 'unixepoch'), ?)
             ON CONFLICT (host_id, service_id, at) DO UPDATE SET info = excluded.info
             RETURNING unixepoch(at)",
        )
        .bind(&key.host)
        .bind(&key.id)
        .bind(&info)
        .fetch_one(conn)
        .await?;
        return Ok(Some(at));
    }
    Ok(None)
}

/// Borra lo que tiene más de dos semanas.
pub async fn prune(db: &Db) -> Result<(), sqlx::Error> {
    for sql in [
        "DELETE FROM service_info WHERE at < strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?)",
        "DELETE FROM machine_info WHERE at < strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?)",
    ] {
        sqlx::query(sql).bind(format!("-{HISTORY_DAYS} days")).execute(db).await?;
    }
    Ok(())
}

/// `?field=`, un puntero JSON.
#[derive(Deserialize)]
pub struct HistoryQuery {
    pub field: String,
    /// Solo de las máquinas: cuántos días. Es texto para poder explicar qué tiene de malo.
    pub days: Option<String>,
}

impl<S: Send + Sync> FromRequestParts<S> for HistoryQuery {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        match Query::<Self>::from_request_parts(parts, state).await {
            Ok(Query(query)) if query.field.starts_with('/') => Ok(query),
            _ => Err(ApiError::validation(
                "“field” is missing: the value you want, for example ?field=/queue.",
            )),
        }
    }
}

async fn history(
    _: Admin,
    key: Key,
    State(state): State<AppState>,
    HistoryQuery { field, .. }: HistoryQuery,
) -> ApiResult<Json<History>> {
    {
        // La conexión se suelta antes de seguir: la memoria puede necesitar una.
        let mut conn = state.db.acquire().await?;
        services::find(&mut conn, &key.host, &key.id).await?;
    }
    let points = state.memory.history(&state.db, &key, &field).await?;
    Ok(Json(History { field, step: None, points }))
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use serde_json::{Value, json};

    use super::*;
    use crate::app::testing::TestApp;

    const HISTORY: &str = "/api/v1/services/orion/crawler/history";

    async fn app() -> TestApp {
        let app = TestApp::admin().await;
        for sql in [
            "INSERT INTO hosts (id, name) VALUES ('orion', 'Orion')",
            "INSERT INTO services (host_id, id, name) VALUES ('orion', 'crawler', 'Crawler')",
        ] {
            sqlx::query(sql).execute(&app.db).await.unwrap();
        }
        app
    }

    async fn send(app: &TestApp, info: Value) -> ApiResult<()> {
        let info = info.as_object().cloned().unwrap();
        let mut conn = app.db.acquire().await.unwrap();
        let key = Key { host: "orion".into(), id: "crawler".into() };
        if let Some(at) = save(&mut conn, &key, Some(&info)).await? {
            app.memory.add(&key, at, &info).await;
        }
        Ok(())
    }

    /// Muestra de hace `minutes` minutos.
    async fn sample(app: &TestApp, minutes: u32, info: Value) {
        sqlx::query(
            "INSERT INTO service_info VALUES
                ('orion', 'crawler', strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?), ?)",
        )
        .bind(format!("-{minutes} minutes"))
        .bind(info.to_string())
        .execute(&app.db)
        .await
        .unwrap();
    }

    async fn values(app: &TestApp, field: &str) -> Vec<Value> {
        let (status, body) = app.call("GET", &format!("{HISTORY}?field={field}"), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let history: History = serde_json::from_value(body).unwrap();
        history.points.into_iter().map(|p| p.value).collect()
    }

    #[tokio::test]
    async fn guarda_cualquier_forma_y_en_su_orden() {
        let app = app().await;
        let info = json!({"z": 1, "a": {"libre": "61%"}, "m": [{"x": 1}], "ñ/~": null});
        send(&app, info.clone()).await.unwrap();
        let (_, body) = app.call("GET", "/api/v1/services/orion/crawler", None).await;
        assert_eq!(body["info"].to_string(), info.to_string());
        assert!(body["info_at"].is_string());

        send(&app, json!({})).await.unwrap();
        let (_, body) = app.call("GET", "/api/v1/services/orion/crawler", None).await;
        assert!(body["info"].is_null() && body["info_at"].is_null());
        assert_eq!(values(&app, "/a/libre").await, ["61%"], "el historial se queda");

        let big = json!({"x": "a".repeat(MAX_INFO)});
        assert_eq!(send(&app, big).await.unwrap_err().to_string(), "“info” accepts up to 8 KB.");
    }

    #[tokio::test]
    async fn el_historial_dura_dos_semanas() {
        let app = app().await;
        let day = 24 * 60;
        sample(&app, 15 * day, json!({"n": 0})).await;
        sample(&app, 13 * day, json!({"n": 1})).await;
        sample(&app, 60, json!({"n": 2, "lista": [1]})).await;
        send(&app, json!({"n": 3})).await.unwrap();
        send(&app, json!({"n": 4})).await.unwrap();
        let recent = values(&app, "/n").await;
        // Los dos últimos caen en el mismo tramo, salvo que cambie justo entre medias.
        assert!(recent == [1, 2, 4] || recent == [1, 2, 3, 4], "{recent:?}");
        assert!(values(&app, "/lista").await.is_empty());

        prune(&app.db).await.unwrap();
        let old = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM service_info WHERE info = '{\"n\":0}'");
        assert_eq!(old.fetch_one(&app.db).await.unwrap(), 0);
        assert_eq!(values(&app, "/n").await, recent);
    }

    #[tokio::test]
    async fn el_historial_sigue_al_servicio() {
        let app = app().await;
        sqlx::query("INSERT INTO hosts (id, name) VALUES ('vega', 'Vega')").execute(&app.db).await.unwrap();
        send(&app, json!({"n": 1})).await.unwrap();
        let service = "/api/v1/services/orion/crawler";
        assert_eq!(app.call("PATCH", service, Some(json!({"host_id": "vega"}))).await.0, StatusCode::OK);
        assert_eq!(app.call("GET", &format!("{HISTORY}?field=/n"), None).await.0, StatusCode::NOT_FOUND);
        let moved = "/api/v1/services/vega/crawler";
        let (_, body) = app.call("GET", &format!("{moved}/history?field=/n"), None).await;
        assert_eq!(body["points"][0]["value"], 1);
        assert_eq!(
            app.call("GET", &format!("{moved}/history"), None).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(app.call("DELETE", moved, None).await.0, StatusCode::NO_CONTENT);
        let left = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM service_info");
        assert_eq!(left.fetch_one(&app.db).await.unwrap(), 0);
    }
}
