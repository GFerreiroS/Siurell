//! El calendario propio: se guarda en el servidor, en el formato de los archivos `.ics`.
use std::collections::BTreeMap;

use axum::{
    Json, Router,
    body::Bytes,
    extract::{
        DefaultBodyLimit, Path, Query, State,
        rejection::{PathRejection, QueryRejection},
    },
    http::{HeaderName, StatusCode, header},
    routing::{get, post},
};
use chrono::Utc;
use chrono_tz::Tz;
use serde::Deserialize;
use serde_json::json;
use siurell_shared::{
    CalendarEvent, EventDraft, HolidaySource, HolidaysFound, Imported, MAX_CALENDAR_FILE, MAX_TEXT,
};

use crate::{
    app::AppState,
    auth::{Admin, random_token, sha256_hex},
    db::Db,
    error::{ApiError, ApiJson, ApiResult},
    holidays, ics, validate,
};

const MAX_EVENTS: usize = 5000;
/// Lo que se enseña de una vez: un año largo.
const MAX_RANGE: i64 = 400 * 86_400;
const MAX_SHOWN: usize = 2000;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/calendar", get(between))
        .route("/calendar/events", post(add))
        .route("/calendar/events/{id}", get(show).put(update).delete(remove))
        .route("/holidays", get(holiday_source).put(set_holiday_source))
        .route("/holidays/towns", get(holiday_towns))
        .route("/calendar.ics", get(export).put(import).layer(DefaultBodyLimit::max(MAX_CALENDAR_FILE)))
}

async fn holiday_source(_: Admin, State(state): State<AppState>) -> ApiResult<Json<HolidaySource>> {
    Ok(Json(holidays::source(&state.db).await?))
}

/// Busca los nuevos antes de contestar, para decir cuántos hay.
async fn set_holiday_source(
    _: Admin,
    State(state): State<AppState>,
    ApiJson(source): ApiJson<HolidaySource>,
) -> ApiResult<Json<HolidaysFound>> {
    let mut source = source.tidy();
    // Así dan la dirección algunas páginas.
    let calendar = source.calendar.take().map(|url| match url.trim().strip_prefix("webcal://") {
        Some(rest) => format!("https://{rest}"),
        None => url.trim().into(),
    });
    source.calendar = validate::http_url("calendar", calendar)?;
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
    )
    .bind(holidays::SOURCE)
    .bind(json!(source).to_string())
    .execute(&state.db)
    .await?;
    holidays::forget(&state.db).await?;
    Ok(Json(holidays::refresh(&state.db).await?))
}

#[derive(Deserialize)]
struct Region {
    region: String,
}

/// Los municipios de los que se saben los festivos.
async fn holiday_towns(_: Admin, Query(Region { region }): Query<Region>) -> ApiResult<Json<Vec<String>>> {
    let failed =
        |_| ApiError::new(StatusCode::BAD_GATEWAY, "holidays", "The list of towns can't be read right now.");
    Ok(Json(holidays::town_names(&region).await.map_err(failed)?))
}

#[derive(Deserialize)]
struct Range {
    from: i64,
    to: i64,
}

async fn between(
    _: Admin,
    State(state): State<AppState>,
    range: Result<Query<Range>, QueryRejection>,
) -> ApiResult<Json<Vec<CalendarEvent>>> {
    let range =
        range.ok().filter(|r| r.from < r.to && r.to.checked_sub(r.from).is_some_and(|d| d <= MAX_RANGE));
    let Some(Query(Range { from, to })) = range else {
        return Err(ApiError::validation("from and to are seconds since 1970, up to 400 days apart."));
    };
    let rows: Vec<(i64, String, String)> =
        sqlx::query_as("SELECT id, ics, zone FROM calendar_events").fetch_all(&state.db).await?;
    let mut events = holidays::between(&state.db, from, to).await?;
    // Con muchos que se repiten, ocupa el procesador un rato.
    let read = move || {
        for (id, text, zone) in rows {
            let found = ics::between(&text, from, to, named(&zone));
            events.extend(found.into_iter().map(|event| CalendarEvent { id, ..event }));
        }
        events.sort_by_key(|e| (e.start, !e.holiday, !e.all_day, e.end, e.id));
        events.truncate(MAX_SHOWN);
        events
    };
    Ok(Json(tokio::task::spawn_blocking(read).await.map_err(ApiError::internal)?))
}

fn named(zone: &str) -> Tz {
    zone.parse().unwrap_or(Tz::UTC)
}

#[derive(Deserialize)]
struct Zone {
    #[serde(default)]
    zone: String,
}

type Id = Result<Path<i64>, PathRejection>;

fn missing() -> ApiError {
    ApiError::not_found("That event isn't here.")
}

async fn find(db: &Db, id: Id) -> ApiResult<(i64, String, String, Tz)> {
    let Path(id) = id.map_err(|_| missing())?;
    let row: Option<(String, String, String)> =
        sqlx::query_as("SELECT uid, ics, zone FROM calendar_events WHERE id = ?")
            .bind(id)
            .fetch_optional(db)
            .await?;
    let (uid, text, zone) = row.ok_or_else(missing)?;
    Ok((id, uid, text, named(&zone)))
}

async fn show(
    _: Admin,
    State(state): State<AppState>,
    id: Id,
    Query(Zone { zone }): Query<Zone>,
) -> ApiResult<Json<EventDraft>> {
    let (_, _, text, own) = find(&state.db, id).await?;
    let zone = zone.parse().unwrap_or(own);
    ics::draft(&text, own, zone).map(Json).ok_or_else(missing)
}

fn checked(mut draft: EventDraft) -> ApiResult<EventDraft> {
    draft.title = validate::required("title", draft.title, ics::MAX_TITLE)?;
    draft.location = validate::optional("location", draft.location, MAX_TEXT.min(ics::MAX_TITLE))?;
    Ok(draft)
}

async fn add(
    _: Admin,
    State(state): State<AppState>,
    ApiJson(draft): ApiJson<EventDraft>,
) -> ApiResult<StatusCode> {
    let draft = checked(draft)?;
    let uid = format!("{}@dashboard", &random_token()?[..24]);
    let text = ics::write(&draft, &uid, None, Utc::now()).map_err(ApiError::validation)?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM calendar_events").fetch_one(&state.db).await?;
    if count >= MAX_EVENTS as i64 {
        return Err(full());
    }
    sqlx::query("INSERT INTO calendar_events (uid, ics, zone) VALUES (?, ?, ?)")
        .bind(uid)
        .bind(text)
        .bind(draft.zone)
        .execute(&state.db)
        .await?;
    Ok(StatusCode::CREATED)
}

fn full() -> ApiError {
    ApiError::validation(format!("The calendar holds up to {MAX_EVENTS} events."))
}

async fn update(
    _: Admin,
    State(state): State<AppState>,
    id: Id,
    ApiJson(draft): ApiJson<EventDraft>,
) -> ApiResult<StatusCode> {
    let (id, uid, old, zone) = find(&state.db, id).await?;
    let draft = checked(draft)?;
    let text = ics::write(&draft, &uid, Some((&old, zone)), Utc::now()).map_err(ApiError::validation)?;
    // La zona no cambia: lo que no se ha tocado sigue siendo de donde era.
    sqlx::query("UPDATE calendar_events SET ics = ? WHERE id = ?")
        .bind(text)
        .bind(id)
        .execute(&state.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove(_: Admin, State(state): State<AppState>, id: Id) -> ApiResult<StatusCode> {
    let Path(id) = id.map_err(|_| missing())?;
    let done = sqlx::query("DELETE FROM calendar_events WHERE id = ?").bind(id).execute(&state.db).await?;
    if done.rows_affected() == 0 { Err(missing()) } else { Ok(StatusCode::NO_CONTENT) }
}

async fn export(
    _: Admin,
    State(state): State<AppState>,
) -> ApiResult<([(HeaderName, &'static str); 2], String)> {
    let events: Vec<String> =
        sqlx::query_scalar("SELECT ics FROM calendar_events ORDER BY id").fetch_all(&state.db).await?;
    let headers = [
        (header::CONTENT_TYPE, "text/calendar; charset=utf-8"),
        (header::CONTENT_DISPOSITION, "attachment; filename=\"calendar.ics\""),
    ];
    Ok((headers, ics::export(&events)))
}

/// Añade lo del archivo a lo que hay. Lo que ya estaba se pone al día: importar dos veces no repite nada.
async fn import(
    _: Admin,
    State(state): State<AppState>,
    Query(Zone { zone }): Query<Zone>,
    body: Bytes,
) -> ApiResult<Json<Imported>> {
    let wrong = "That file isn't a calendar. It has to be an .ics one.";
    let read = move || {
        let text = String::from_utf8_lossy(&body);
        let file = ics::split(&text, named(&zone))?;
        let mut events: BTreeMap<String, String> = BTreeMap::new();
        for (uid, block) in file.blocks {
            let uid = if uid.is_empty() { sha256_hex(&block) } else { uid };
            events.entry(uid).or_default().push_str(&block);
        }
        Some((file.zone, events))
    };
    let read = tokio::task::spawn_blocking(read).await.map_err(ApiError::internal)?;
    let (zone, events) = read.ok_or_else(|| ApiError::validation(wrong))?;
    let mut result = Imported::default();
    let mut tx = state.db.begin().await?;
    for (uid, text) in &events {
        let sql = "UPDATE calendar_events SET ics = ?, zone = ? WHERE uid = ?";
        let old = sqlx::query(sql).bind(text).bind(zone.name()).bind(uid).execute(&mut *tx).await?;
        if old.rows_affected() > 0 {
            result.updated += 1;
            continue;
        }
        sqlx::query("INSERT INTO calendar_events (uid, ics, zone) VALUES (?, ?, ?)")
            .bind(uid)
            .bind(text)
            .bind(zone.name())
            .execute(&mut *tx)
            .await?;
        result.added += 1;
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM calendar_events").fetch_one(&mut *tx).await?;
    if count > MAX_EVENTS as i64 {
        return Err(full());
    }
    tx.commit().await?;
    Ok(Json(result))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::app::testing::TestApp;

    #[tokio::test]
    async fn un_evento_de_principio_a_fin() {
        let app = TestApp::admin().await;
        let draft = json!({"title": " Dentista ", "location": null, "all_day": false, "start": "2026-12-28T10:00",
            "end": "2026-12-28T11:00", "repeat": "never", "zone": "Europe/Madrid"});
        assert_eq!(
            app.call("POST", "/api/v1/calendar/events", Some(draft.clone())).await.0,
            StatusCode::CREATED
        );
        let list = "/api/v1/calendar?from=1798000000&to=1799000000";
        let (_, events) = app.call("GET", list, None).await;
        assert_eq!(
            events,
            json!([{"id": 1, "title": "Dentista", "location": null, "start": 1798448400, "end": 1798452000,
                "all_day": false, "repeats": false, "holiday": false}])
        );
        let one = "/api/v1/calendar/events/1";
        let (_, mut read) = app.call("GET", &format!("{one}?zone=Europe/London"), None).await;
        assert_eq!((&read["title"], &read["start"]), (&json!("Dentista"), &json!("2026-12-28T09:00")));
        read["title"] = json!("Otro");
        assert_eq!(app.call("PUT", one, Some(read)).await.0, StatusCode::NO_CONTENT);
        let (_, events) = app.call("GET", list, None).await;
        assert_eq!((&events[0]["title"], &events[0]["start"]), (&json!("Otro"), &json!(1798448400)));
        assert_eq!(app.call("DELETE", one, None).await.0, StatusCode::NO_CONTENT);
        for method in ["GET", "DELETE"] {
            assert_eq!(app.call(method, one, None).await.0, StatusCode::NOT_FOUND);
        }
        for (field, value) in [("title", " "), ("end", "2026-12-28T09:00"), ("zone", "Nada")] {
            let mut wrong = draft.clone();
            wrong[field] = json!(value);
            let (status, _) = app.call("POST", "/api/v1/calendar/events", Some(wrong)).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{field}");
        }
        for range in ["", "?from=5&to=1", "?from=0&to=99999999999", "?from=-9223372036854775808&to=1"] {
            let (status, _) = app.call("GET", &format!("/api/v1/calendar{range}"), None).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{range}");
        }
    }
}
