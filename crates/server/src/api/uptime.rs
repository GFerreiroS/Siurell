//! Cuánto tiempo ha funcionado cada servicio, a partir de sus caídas.
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use axum::{Json, Router, extract::State, routing::get};
use siurell_shared::{Status, UPTIME_DAYS, UPTIME_HOURS, Uptime};

use super::{found, services};
use crate::{app::AppState, auth::Admin, db::Db, error::ApiResult};

const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;
/// La que creó `downtime`: antes no se apuntaban las caídas.
const DOWNTIME_MIGRATION: i64 = 8;

type Span = (i64, i64);

pub fn routes() -> Router<AppState> {
    Router::new().route("/uptime", get(index))
}

async fn index(_: Admin, State(state): State<AppState>) -> ApiResult<Json<Vec<Uptime>>> {
    Ok(Json(all(&state.db).await?))
}

/// Los que envían señales y los que su máquina mide. De los que solo se miden no se sabe si han fallado.
async fn all(db: &Db) -> Result<Vec<Uptime>, sqlx::Error> {
    let (now, start): (i64, i64) = sqlx::query_as(
        "SELECT unixepoch(), coalesce((SELECT unixepoch(installed_on) FROM _sqlx_migrations WHERE version = ?), 0)",
    )
    .bind(DOWNTIME_MIGRATION)
    .fetch_one(db)
    .await?;
    let spans: Vec<(String, String, i64, i64)> = sqlx::query_as(
        "SELECT host_id, service_id, started_at, coalesce(ended_at, unixepoch()) FROM downtime",
    )
    .fetch_all(db)
    .await?;
    let mut down: HashMap<(String, String), Vec<Span>> = HashMap::new();
    for (host, service, from, to) in spans {
        down.entry((host, service)).or_default().push((from, to));
    }
    let latency = found::latest(db).await?;
    let services: Vec<(String, String, i64, bool)> = sqlx::query_as(
        "SELECT host_id, id, unixepoch(created_at), ttl_seconds IS NOT NULL FROM services ORDER BY host_id, id",
    )
    .fetch_all(db)
    .await?;
    let measure = |(host_id, id, created, watched): (String, String, i64, bool)| {
        let key = (host_id, id);
        let latency = latency.get(&key).copied();
        if !watched {
            let (host_id, id) = key;
            return latency.map(|_| Uptime { host_id, id, latency, ..Default::default() });
        }
        let spans = down.get(&key).map_or(&[][..], Vec::as_slice);
        let (host_id, id) = key.clone();
        let since = created.max(start);
        let total = |length| parts(spans, since, now, length, 1)[0];
        Some(Uptime {
            latency,
            day: total(DAY),
            month: total(DAY * UPTIME_DAYS as i64),
            hours: parts(spans, since, now, HOUR, UPTIME_HOURS),
            days: parts(spans, since, now, DAY, UPTIME_DAYS),
            host_id,
            id,
        })
    };
    Ok(services.into_iter().filter_map(measure).collect())
}

/// Apunta los servicios que dejan de funcionar y los que vuelven. `running` es lo que lleva el servidor en marcha.
pub async fn record(state: &AppState, running: Duration) -> ApiResult<()> {
    let open: Vec<(String, String)> =
        sqlx::query_as("SELECT host_id, service_id FROM downtime WHERE ended_at IS NULL")
            .fetch_all(&state.db)
            .await?;
    let open: HashSet<_> = open.into_iter().collect();
    for service in services::list(&state.db).await? {
        let Some(ttl) = service.ttl_seconds else { continue };
        let down = match service.status {
            _ if service.archived || service.maintenance => false,
            // El servidor acaba de arrancar y no ha podido oírlo.
            Status::Stale if running.as_secs() < u64::from(ttl) => continue,
            Status::Stale | Status::Offline => true,
            _ => false,
        };
        let key = (service.host_id, service.id);
        let sql = match (down, open.contains(&key)) {
            (true, false) => {
                "INSERT INTO downtime (host_id, service_id, started_at) VALUES (?, ?, unixepoch()) ON CONFLICT DO NOTHING"
            }
            (false, true) => {
                "UPDATE downtime SET ended_at = unixepoch() WHERE host_id = ? AND service_id = ? AND ended_at IS NULL"
            }
            _ => continue,
        };
        sqlx::query(sql).bind(key.0).bind(key.1).execute(&state.signals).await?;
    }
    Ok(())
}

pub async fn prune(db: &Db) -> Result<(), sqlx::Error> {
    let sql = "DELETE FROM downtime WHERE ended_at < unixepoch() - ?";
    sqlx::query(sql).bind((UPTIME_DAYS as i64 + 1) * DAY).execute(db).await?;
    sqlx::query("DELETE FROM service_opens WHERE day <= unixepoch() / 86400 - 30").execute(db).await?;
    Ok(())
}

/// Los últimos `count` tramos de `length` segundos: qué parte de lo vigilado ha funcionado.
fn parts(down: &[Span], since: i64, now: i64, length: i64, count: usize) -> Vec<Option<f64>> {
    let part = |ago: usize| {
        let to = now - ago as i64 * length;
        let from = (to - length).max(since);
        let lost: i64 = down.iter().map(|span| (span.1.min(to) - span.0.max(from)).max(0)).sum();
        (from < to).then(|| 1.0 - lost as f64 / (to - from) as f64)
    };
    (0..count).rev().map(part).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::testing::TestApp;

    #[test]
    fn cuenta_solo_lo_vigilado() {
        let down = [(100, 160), (390, 400)];
        assert_eq!(parts(&down, 100, 400, 100, 4), [None, Some(0.4), Some(1.0), Some(0.9)]);
        assert_eq!(parts(&down, 380, 400, 100, 1), [Some(0.5)]);
        assert_eq!(parts(&down, 400, 400, 100, 1), [None]);
    }

    #[tokio::test]
    async fn apunta_la_caida_y_la_vuelta() {
        let app = TestApp::admin().await;
        let exec = async |sql: &'static str| assert!(sqlx::query(sql).execute(&app.db).await.is_ok());
        exec("UPDATE _sqlx_migrations SET installed_on = '2020-01-01 00:00:00'").await;
        exec("INSERT INTO hosts (id, name) VALUES ('orion', 'Orion')").await;
        exec(
            "INSERT INTO services (host_id, id, name, ttl_seconds, status, last_seen, created_at) VALUES
                ('orion', 'web', 'Web', 60, 'online', '2026-01-01T00:00:00Z', '2020-01-01T00:00:00Z'),
                ('orion', 'mudo', 'Mudo', NULL, 'unknown', NULL, '2020-01-01T00:00:00Z')",
        )
        .await;
        let open = async || -> Vec<Option<i64>> {
            sqlx::query_scalar("SELECT ended_at FROM downtime").fetch_all(&app.db).await.unwrap()
        };
        record(&app.state, Duration::from_secs(5)).await.unwrap();
        assert!(open().await.is_empty(), "recién encendido, el servidor aún no sabe nada");
        for _ in 0..2 {
            record(&app.state, Duration::from_secs(500)).await.unwrap();
        }
        assert_eq!(open().await, [None]);
        exec("UPDATE downtime SET started_at = unixepoch() - 6 * 3600").await;
        exec("UPDATE services SET last_seen = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')").await;
        record(&app.state, Duration::from_secs(500)).await.unwrap();
        assert!(open().await[0].is_some());

        let (_, body) = app.call("GET", "/api/v1/uptime", None).await;
        let uptime: Vec<Uptime> = serde_json::from_value(body).unwrap();
        assert_eq!(uptime.len(), 1);
        assert!((uptime[0].day.unwrap() - 0.75).abs() < 0.001, "{uptime:?}");
        assert_eq!((uptime[0].hours.len(), uptime[0].days.len()), (UPTIME_HOURS, UPTIME_DAYS));
        assert_eq!(uptime[0].hours[10], Some(1.0));
        assert!(uptime[0].hours[21].unwrap() < 0.01);
    }
}
