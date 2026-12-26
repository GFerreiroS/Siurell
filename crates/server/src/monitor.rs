//! Vigila servicios y máquinas: apunta cuándo empieza y acaba cada problema.
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use siurell_shared::{Event, EventKind, MACHINE_TTL, Service, Status};

use crate::{
    api::{events, hosts, machine, services, uptime},
    app::AppState,
    discord,
    error::ApiResult,
    memory::now,
};

const TICK: Duration = Duration::from_secs(15);
/// Lo que tiene que durar un problema para apuntarlo: un reinicio no lo es.
const HOLD: Duration = Duration::from_secs(60);
/// Calentarse o llenar la memoria un rato es normal.
const HOLD_LOAD: Duration = Duration::from_secs(300);
/// Tiempo para que las máquinas vuelvan a avisar después de arrancar el servidor.
const WARM_UP: Duration = Duration::from_secs(120);
/// Con el reloj sin poner en hora no se puede saber nada.
const CLOCK_SET: i64 = 1_767_000_000 - 30 * 86_400;

/// Límite, y a partir de dónde se da por arreglado. Así no va y viene.
const DISK: (f64, f64) = (90.0, 88.0);
const TEMPERATURE: (f64, f64) = (85.0, 80.0);
const MEMORY: (f64, f64) = (95.0, 90.0);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    kind: EventKind,
    host: String,
    service: Option<String>,
    /// El disco.
    subject: String,
}

impl Key {
    fn machine(kind: EventKind, host: &str, subject: &str) -> Self {
        Self { kind, host: host.into(), service: None, subject: subject.into() }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Finding {
    Problem {
        title: String,
        detail: String,
    },
    /// Todavía no se sabe: se queda como estaba.
    Unsure,
    /// Ya no se vigila: se cierra sin avisar.
    Muted,
}

pub struct Monitor {
    started: Instant,
    /// Desde cuándo se ve cada problema que aún no se ha apuntado.
    pending: HashMap<Key, (Instant, i64)>,
}

/// Un problema abierto, con el disco si es de un disco.
struct Open {
    id: i64,
    detail: String,
}

pub async fn run(state: AppState) {
    let mut monitor = Monitor { started: Instant::now(), pending: HashMap::new() };
    let mut tick = tokio::time::interval(TICK);
    let (mut next_try, mut failures) = (Instant::now(), 0u32);
    loop {
        tick.tick().await;
        if now() < CLOCK_SET {
            continue;
        }
        if let Err(err) = monitor.step(&state).await {
            eprintln!("can't check for problems: {err}");
        }
        if let Err(err) = uptime::record(&state, monitor.started.elapsed()).await {
            eprintln!("can't record the uptime: {err}");
        }
        if Instant::now() < next_try {
            continue;
        }
        match discord::tell(&state.db).await {
            Ok(None) => failures = 0,
            Ok(Some(wait)) => {
                // De un minuto a una hora.
                let pause = (60u64 << failures.min(6)).max(wait).min(3600);
                failures += 1;
                next_try = Instant::now() + Duration::from_secs(pause);
            }
            Err(err) => eprintln!("can't send alerts: {err}"),
        }
    }
}

impl Monitor {
    async fn step(&mut self, state: &AppState) -> ApiResult<()> {
        let open = open(state).await?;
        let found = self.look(state, &open.keys().cloned().collect()).await?;
        self.pending.retain(|key, _| {
            matches!(found.get(key), Some(Finding::Problem { .. } | Finding::Unsure))
                && !open.contains_key(key)
        });
        for (key, finding) in &found {
            let Finding::Problem { title, detail } = finding else { continue };
            if let Some(open) = open.get(key) {
                // De «Degraded» a «Down» sigue siendo el mismo problema.
                if key.kind == EventKind::Service && open.detail != *detail {
                    sqlx::query("UPDATE events SET detail = ? WHERE id = ?")
                        .bind(detail)
                        .bind(open.id)
                        .execute(&state.signals)
                        .await?;
                }
                continue;
            }
            let (since, at) = *self.pending.entry(key.clone()).or_insert((Instant::now(), now()));
            let hold = match key.kind {
                EventKind::Temperature | EventKind::Memory => HOLD_LOAD,
                _ => HOLD,
            };
            if since.elapsed() < hold {
                continue;
            }
            self.pending.remove(key);
            sqlx::query(
                "INSERT INTO events (kind, host_id, service_id, subject, title, detail, started_at)
                 VALUES (?, ?, ?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', ?, 'unixepoch')) ON CONFLICT DO NOTHING",
            )
            .bind(kind_name(key.kind))
            .bind(&key.host)
            .bind(&key.service)
            .bind(&key.subject)
            .bind(title)
            .bind(detail)
            .bind(at)
            .execute(&state.signals)
            .await?;
        }
        for (key, open) in &open {
            let muted = match found.get(key) {
                Some(Finding::Problem { .. } | Finding::Unsure) => continue,
                Some(Finding::Muted) => true,
                None => false,
            };
            sqlx::query(
                "UPDATE events SET ended_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now'),
                    told_start = max(told_start, ?1), told_end = max(told_end, ?1) WHERE id = ?2",
            )
            .bind(muted)
            .bind(open.id)
            .execute(&state.signals)
            .await?;
        }
        Ok(())
    }

    /// Cómo está todo ahora mismo. Lo que no sale está bien.
    async fn look(&self, state: &AppState, open: &HashSet<Key>) -> ApiResult<HashMap<Key, Finding>> {
        let mut found = HashMap::new();
        let hosts = hosts::list(&state.db).await?;
        let reports = machine::latest(state).await?;
        for host in &hosts {
            let gone = Key::machine(EventKind::Machine, &host.id, "");
            let Some(report) = reports.get(&host.id) else {
                // Nunca ha enviado nada, o hace más de dos semanas.
                for key in open.iter().filter(|key| key.host == host.id && key.service.is_none()) {
                    found.insert(key.clone(), Finding::Muted);
                }
                continue;
            };
            let fresh = report.as_ref().filter(|(at, _)| now() - at <= MACHINE_TTL);
            let Some((_, report)) = fresh else {
                let finding = if report.is_none() && self.started.elapsed() < WARM_UP {
                    Finding::Unsure
                } else {
                    Finding::Problem { title: host.name.clone(), detail: "No signal".into() }
                };
                found.insert(gone, finding);
                // De una máquina apagada no se sabe si su disco sigue lleno.
                for key in open {
                    if key.host == host.id && key.service.is_none() && key.kind != EventKind::Machine {
                        found.insert(key.clone(), Finding::Unsure);
                    }
                }
                continue;
            };
            let share = |used: u64, total: u64| used as f64 * 100.0 / total.max(1) as f64;
            let mut check = |kind, subject: &str, value: f64, (limit, fine): (f64, f64), detail: String| {
                let key = Key::machine(kind, &host.id, subject);
                if value >= if open.contains(&key) { fine } else { limit } {
                    let title = match kind {
                        EventKind::Disk => format!("Disk {subject}"),
                        EventKind::Memory => "Memory".into(),
                        _ => "Temperature".into(),
                    };
                    found.insert(key, Finding::Problem { title, detail });
                }
            };
            for disk in &report.disks {
                let used = share(disk.used_kib, disk.total_kib);
                check(EventKind::Disk, &disk.mount, used, DISK, format!("{used:.0}% full"));
            }
            let used = share(report.mem_used_kib, report.mem_total_kib);
            check(EventKind::Memory, "", used, MEMORY, format!("{used:.0}% in use"));
            if let Some(temp) = report.temp_c {
                check(EventKind::Temperature, "", temp, TEMPERATURE, format!("{temp:.0} °C"));
            }
        }
        for service in services::list(&state.db).await? {
            let key = Key {
                kind: EventKind::Service,
                host: service.host_id.clone(),
                service: Some(service.id.clone()),
                subject: String::new(),
            };
            let host = found.get(&Key::machine(EventKind::Machine, &service.host_id, ""));
            if let Some(finding) = self.service(&service, host.is_some()) {
                found.insert(key, finding);
            }
        }
        Ok(found)
    }

    fn service(&self, service: &Service, host_lost: bool) -> Option<Finding> {
        let problem = |detail: &str| {
            Some(Finding::Problem { title: service.title().to_string(), detail: detail.to_string() })
        };
        if service.archived || service.maintenance {
            return Some(Finding::Muted);
        }
        match service.status {
            Status::Unknown => Some(Finding::Muted),
            Status::Online => None,
            Status::Offline => problem("Down"),
            Status::Degraded => problem("Has problems"),
            // El servidor acaba de arrancar y no ha podido oírlo, o la máquina entera no da señal.
            Status::Stale
                if host_lost
                    || self.started.elapsed().as_secs() < u64::from(service.ttl_seconds.unwrap_or(0)) =>
            {
                Some(Finding::Unsure)
            }
            Status::Stale => problem("No signal"),
        }
    }
}

/// Problemas abiertos de los que se ocupa este módulo.
async fn open(state: &AppState) -> ApiResult<HashMap<Key, Open>> {
    let subjects: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, subject FROM events WHERE ended_at IS NULL").fetch_all(&state.db).await?;
    let subjects: HashMap<_, _> = subjects.into_iter().collect();
    let keyed = |event: Event| {
        let subject = subjects.get(&event.id).cloned().unwrap_or_default();
        let key = Key { kind: event.kind, host: event.host_id?, service: event.service_id, subject };
        Some((key, Open { id: event.id, detail: event.detail }))
    };
    Ok(events::open(&state.db).await?.into_iter().filter_map(keyed).collect())
}

pub fn kind_name(kind: EventKind) -> String {
    serde_json::to_value(kind).ok().and_then(|v| v.as_str().map(Into::into)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use siurell_shared::{Disk, MachineReport};

    use super::*;
    use crate::app::testing::TestApp;

    async fn exec(app: &TestApp, sql: &'static str) {
        sqlx::query(sql).execute(&app.db).await.unwrap();
    }

    /// `orion` con un servicio que caducó hace mucho.
    async fn app() -> TestApp {
        let app = TestApp::admin().await;
        exec(&app, "INSERT INTO hosts (id, name) VALUES ('orion', 'Orion')").await;
        exec(
            &app,
            "INSERT INTO services (host_id, id, name, status, ttl_seconds, last_seen)
             VALUES ('orion', 'web', 'Web', 'online', 60, '2026-01-01T00:00:00Z')",
        )
        .await;
        app
    }

    /// Como si llevara una hora en marcha y todo problema hubiera durado lo suficiente.
    fn monitor() -> Monitor {
        Monitor { started: Instant::now() - Duration::from_secs(3600), pending: HashMap::new() }
    }

    async fn settle(monitor: &mut Monitor, app: &TestApp) {
        monitor.step(&app.state).await.unwrap();
        for (since, _) in monitor.pending.values_mut() {
            *since -= HOLD_LOAD;
        }
        monitor.step(&app.state).await.unwrap();
    }

    async fn seen(app: &TestApp) -> Vec<(String, String, bool)> {
        let (_, body) = app.call("GET", "/api/v1/events", None).await;
        let events: Vec<Event> = serde_json::from_value(body).unwrap();
        events.into_iter().map(|e| (e.title, e.detail, e.ended_at.is_some())).collect()
    }

    fn event(title: &str, detail: &str, ended: bool) -> (String, String, bool) {
        (title.into(), detail.into(), ended)
    }

    #[tokio::test]
    async fn un_servicio_cae_y_vuelve() {
        let app = app().await;
        let mut monitor = monitor();
        monitor.step(&app.state).await.unwrap();
        assert!(seen(&app).await.is_empty(), "un momento sin señal no es un problema");
        settle(&mut monitor, &app).await;
        assert_eq!(seen(&app).await, [event("Web", "No signal", false)]);
        assert_eq!(app.call("GET", "/api/v1/overview", None).await.1["problems"][0]["title"], "Web");

        let signal = "UPDATE services SET last_seen = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')";
        exec(&app, signal).await;
        exec(&app, "UPDATE services SET status = 'offline'").await;
        settle(&mut monitor, &app).await;
        assert_eq!(seen(&app).await, [event("Web", "Down", false)], "sigue siendo el mismo");
        exec(&app, "UPDATE services SET status = 'online'").await;
        settle(&mut monitor, &app).await;
        assert_eq!(seen(&app).await, [event("Web", "Down", true)]);
    }

    #[tokio::test]
    async fn al_arrancar_no_da_falsas_alarmas() {
        let app = app().await;
        let mut monitor = Monitor { started: Instant::now(), ..monitor() };
        settle(&mut monitor, &app).await;
        assert!(seen(&app).await.is_empty());
    }

    #[tokio::test]
    async fn en_mantenimiento_se_cierra_sin_avisar() {
        let app = app().await;
        let mut monitor = monitor();
        settle(&mut monitor, &app).await;
        exec(
            &app,
            "INSERT INTO service_preferences (host_id, service_id, maintenance) VALUES ('orion', 'web', 1)",
        )
        .await;
        settle(&mut monitor, &app).await;
        assert_eq!(seen(&app).await, [event("Web", "No signal", true)]);
        let untold = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM events WHERE told_end = 0");
        assert_eq!(untold.fetch_one(&app.db).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn los_limites_de_una_maquina() {
        let app = app().await;
        exec(&app, "DELETE FROM services").await;
        let mut monitor = monitor();
        let report = |used, temp| MachineReport {
            mem_total_kib: 100,
            mem_used_kib: 50,
            disks: vec![Disk { mount: "/".into(), total_kib: 100, used_kib: used }],
            temp_c: Some(temp),
            ..Default::default()
        };
        let send = async |used, temp| {
            machine::record(&app.state, "orion", report(used, temp)).await.unwrap();
        };
        send(91, 84.0).await;
        settle(&mut monitor, &app).await;
        assert_eq!(seen(&app).await, [event("Disk /", "91% full", false)]);
        send(89, 86.0).await;
        settle(&mut monitor, &app).await;
        let now = seen(&app).await;
        assert!(now.contains(&event("Disk /", "91% full", false)), "aún no ha bajado bastante: {now:?}");
        assert!(now.contains(&event("Temperature", "86 °C", false)), "{now:?}");
        send(80, 60.0).await;
        settle(&mut monitor, &app).await;
        assert!(seen(&app).await.iter().all(|(_, _, ended)| *ended));
    }
}
