//! Repositorios de GitHub que se siguen, con su historial de dos semanas.
use axum::{
    Json, Router,
    extract::{Path, State, rejection::PathRejection},
    http::StatusCode,
    routing::{delete, get},
};
use serde_json::{Value, json};
use siurell_shared::{HISTORY_DAYS, History, Point, Repository, RepositoryAdd};
use sqlx::{Row, sqlite::SqliteRow};

use super::info::HistoryQuery;
use crate::{
    app::AppState,
    auth::Admin,
    db::Db,
    error::{ApiError, ApiJson, ApiResult},
    github::{self, Data},
    validate,
};

/// Con más habría que preguntar cada varias horas.
const MAX_REPOSITORIES: i64 = 20;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/repositories", get(index).post(add))
        .route("/repositories/{owner}/{name}", delete(remove))
        .route("/repositories/{owner}/{name}/history", get(history))
}

pub async fn list(db: &Db) -> ApiResult<Vec<Repository>> {
    let sql = "SELECT * FROM repositories ORDER BY full_name";
    Ok(sqlx::query(sql).try_map(from_row).fetch_all(db).await?)
}

fn from_row(row: SqliteRow) -> Result<Repository, sqlx::Error> {
    let data: Data =
        serde_json::from_str(row.try_get("data")?).map_err(|err| sqlx::Error::Decode(err.into()))?;
    Ok(Repository {
        full_name: row.try_get("full_name")?,
        description: data.description,
        info: data.info,
        release: data.release,
        failing: data.failing,
        synced_at: row.try_get("synced_at")?,
        error: row.try_get("error")?,
    })
}

async fn index(_: Admin, State(state): State<AppState>) -> ApiResult<Json<Vec<Repository>>> {
    list(&state.db).await.map(Json)
}

async fn add(
    _: Admin,
    State(state): State<AppState>,
    ApiJson(new): ApiJson<RepositoryAdd>,
) -> ApiResult<(StatusCode, Json<Repository>)> {
    let Some(name) = validate::repository(Some(new.repository))? else {
        return Err(ApiError::validation("The “repository” field is required."));
    };
    let repeated = || ApiError::conflict("You already follow that repository.");
    if find(&state.db, &name).await?.is_some() {
        return Err(repeated());
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM repositories").fetch_one(&state.db).await?;
    if count >= MAX_REPOSITORIES {
        return Err(ApiError::validation(format!("You can follow up to {MAX_REPOSITORIES} repositories.")));
    }
    // Se lee ya: así se sabe si existe y sale con sus datos.
    let (name, data) = github::fetch(&name).await.map_err(|err| match err.status {
        Some(404) => ApiError::validation(github::explain(&err)),
        _ => ApiError::new(StatusCode::BAD_GATEWAY, "github", github::explain(&err)),
    })?;
    store(&state.db, &name, &data).await?;
    let saved = find(&state.db, &name).await?.ok_or_else(not_found)?;
    Ok((StatusCode::CREATED, Json(saved)))
}

/// Da de alta un repositorio ya leído. Lo que ya tenía no es una novedad.
async fn store(db: &Db, name: &str, data: &Data) -> ApiResult<()> {
    let added =
        sqlx::query("INSERT INTO repositories (full_name, data) VALUES (?, ?) ON CONFLICT DO NOTHING")
            .bind(name)
            .bind(json!(data).to_string())
            .execute(db)
            .await?;
    if added.rows_affected() == 0 {
        return Err(ApiError::conflict("You already follow that repository."));
    }
    save(db, name, data).await
}

async fn remove(
    _: Admin,
    State(state): State<AppState>,
    path: Result<Path<(String, String)>, PathRejection>,
) -> ApiResult<StatusCode> {
    let name = full_name(path)?;
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    let deleted =
        sqlx::query("DELETE FROM repositories WHERE full_name = ?").bind(&name).execute(&mut *tx).await?;
    if deleted.rows_affected() == 0 {
        return Err(not_found());
    }
    sqlx::query("DELETE FROM events WHERE kind IN ('release', 'build') AND subject = ? COLLATE NOCASE")
        .bind(&name)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn history(
    _: Admin,
    State(state): State<AppState>,
    path: Result<Path<(String, String)>, PathRejection>,
    HistoryQuery { field, .. }: HistoryQuery,
) -> ApiResult<Json<History>> {
    let name = full_name(path)?;
    find(&state.db, &name).await?.ok_or_else(not_found)?;
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT at, info FROM repository_info
         WHERE full_name = ? AND at >= strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?) ORDER BY at",
    )
    .bind(&name)
    .bind(format!("-{HISTORY_DAYS} days"))
    .fetch_all(&state.db)
    .await?;
    let point = |(at, info): (String, String)| {
        let info: Value = serde_json::from_str(&info).ok()?;
        let value = info.pointer(&field).filter(|v| !v.is_array() && !v.is_object())?.clone();
        Some(Point { at, value, ..Point::default() })
    };
    Ok(Json(History { points: rows.into_iter().filter_map(point).collect(), field, step: None }))
}

fn full_name(path: Result<Path<(String, String)>, PathRejection>) -> ApiResult<String> {
    let Path((owner, name)) = path.map_err(|_| ApiError::bad_request("The repository path isn't valid."))?;
    Ok(format!("{owner}/{name}"))
}

async fn find(db: &Db, name: &str) -> ApiResult<Option<Repository>> {
    let sql = "SELECT * FROM repositories WHERE full_name = ?";
    Ok(sqlx::query(sql).bind(name).try_map(from_row).fetch_optional(db).await?)
}

fn not_found() -> ApiError {
    ApiError::not_found("You don't follow that repository.")
}

/// Guarda lo leído, añade una muestra al historial y apunta las novedades.
pub async fn save(db: &Db, name: &str, new: &Data) -> ApiResult<()> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    // Han podido quitarlo mientras se leía.
    let old = sqlx::query_scalar::<_, String>("SELECT data FROM repositories WHERE full_name = ?").bind(name);
    let Some(old) = old.fetch_optional(&mut *tx).await? else { return Ok(()) };
    let old: Data = serde_json::from_str(&old).map_err(ApiError::internal)?;
    sqlx::query(
        "UPDATE repositories SET data = ?, error = NULL, synced_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE full_name = ?",
    )
    .bind(json!(new).to_string())
    .bind(name)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO repository_info (full_name, at, info)
         VALUES (?, strftime('%Y-%m-%dT%H:00:00Z', 'now'), ?)
         ON CONFLICT (full_name, at) DO UPDATE SET info = excluded.info",
    )
    .bind(name)
    .bind(json!(new.info).to_string())
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM repository_info WHERE at < strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?)")
        .bind(format!("-{HISTORY_DAYS} days"))
        .execute(&mut *tx)
        .await?;
    if let Some(news) = github::news(&old, new) {
        sqlx::query(
            "INSERT INTO events (kind, subject, title, detail, url, started_at, ended_at)
             VALUES (?1, ?2, ?2, ?3, ?4, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))",
        )
        .bind(news.kind)
        .bind(name)
        .bind(news.detail)
        .bind(news.url)
        .execute(&mut *tx)
        .await?;
    }
    if new.failing.is_empty() {
        sqlx::query(
            "UPDATE events SET ended_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             WHERE kind = 'build' AND subject = ? AND ended_at IS NULL",
        )
        .bind(name)
        .execute(&mut *tx)
        .await?;
    } else {
        let names: Vec<_> = new.failing.iter().map(|link| link.name.as_str()).collect();
        sqlx::query(
            "INSERT INTO events (kind, subject, title, detail, url, started_at)
             VALUES ('build', ?1, ?1, ?2, ?3, strftime('%Y-%m-%dT%H:%M:%SZ', 'now')) ON CONFLICT DO NOTHING",
        )
        .bind(name)
        .bind(format!("Build failing: {}", names.join(", ")))
        .bind(&new.failing[0].url)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// No se ha podido leer: se conserva lo que había.
pub async fn fail(db: &Db, name: &str, error: &str) -> ApiResult<()> {
    let sql = "UPDATE repositories SET error = ? WHERE full_name = ?";
    sqlx::query(sql).bind(error).bind(name).execute(db).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use siurell_shared::Link;

    use super::*;
    use crate::app::testing::TestApp;

    const REPO: &str = "/api/v1/repositories/Acme-dev/Radio";

    fn data(tag: &str, at: &str, downloads: u64, failing: bool) -> Data {
        let link = |name: &str| Link { name: name.into(), url: "https://github.com/x".into() };
        Data {
            info: json!({"Downloads": downloads}).as_object().cloned().unwrap(),
            release: Some(link(tag)),
            released_at: Some(at.into()),
            failing: failing.then(|| link("CI")).into_iter().collect(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn sigue_un_repositorio() {
        let app = TestApp::admin().await;
        store(&app.db, "Acme-dev/Radio", &data("v1", "2026-01-01", 5, false)).await.unwrap();
        assert!(store(&app.db, "acme-dev/radio", &Data::default()).await.is_err(), "ya está");
        let body = Some(json!({"repository": "https://github.com/acme-dev/radio"}));
        assert_eq!(app.call("POST", "/api/v1/repositories", body).await.0, StatusCode::CONFLICT);
        assert_eq!(app.call("GET", "/api/v1/events", None).await.1, json!([]), "lo que ya había no es nuevo");

        save(&app.db, "Acme-dev/Radio", &data("v2", "2026-02-01", 8, true)).await.unwrap();
        save(&app.db, "Acme-dev/Radio", &data("v2", "2026-02-01", 9, true)).await.unwrap();
        let (_, events) = app.call("GET", "/api/v1/events", None).await;
        assert_eq!(events.as_array().unwrap().len(), 2, "{events}");
        assert_eq!(
            (&events[0]["detail"], &events[0]["ended_at"]),
            (&json!("Build failing: CI"), &Value::Null)
        );
        assert_eq!(events[1]["detail"], "released v2");

        fail(&app.db, "Acme-dev/Radio", "nada").await.unwrap();
        let (_, list) = app.call("GET", "/api/v1/repositories", None).await;
        assert_eq!((&list[0]["error"], &list[0]["info"]["Downloads"]), (&json!("nada"), &json!(9)));
        save(&app.db, "Acme-dev/Radio", &data("v2", "2026-02-01", 9, false)).await.unwrap();
        assert!(app.call("GET", "/api/v1/events", None).await.1[0]["ended_at"].is_string());

        // Todo ha caído en la misma hora, salvo que cambie justo entre medias.
        let (_, history) = app.call("GET", &format!("{REPO}/history?field=/Downloads"), None).await;
        assert_eq!(history["points"].as_array().unwrap().last().unwrap()["value"], 9);
        assert_eq!(app.call("DELETE", REPO, None).await.0, StatusCode::NO_CONTENT);
        assert_eq!(app.call("DELETE", REPO, None).await.0, StatusCode::NOT_FOUND);
        assert_eq!(app.call("GET", "/api/v1/events", None).await.1, json!([]));
    }

    #[tokio::test]
    async fn el_nombre_se_comprueba() {
        let app = TestApp::admin().await;
        for bad in ["", "radio", "https://gitlab.com/a/b", "a/b/../c d"] {
            let (status, _) =
                app.call("POST", "/api/v1/repositories", Some(json!({"repository": bad}))).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
        }
    }
}
