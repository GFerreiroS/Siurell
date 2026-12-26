//! Estado de las máquinas: la última hora está en la RAM y cada minuto se guarda uno en la base.
use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::Duration,
};

use axum::{
    Json, Router,
    extract::{
        Path, Query, State,
        rejection::{PathRejection, QueryRejection},
    },
    http::{StatusCode, header},
    response::IntoResponse,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::json;
use siurell_shared::{
    HISTORY_DAYS, History, Host, MACHINE_TTL, MAX_CORES, MAX_DISKS, MAX_INFO, Machine as View, MachineReport,
    MachineSummary, Moment, slugify,
};
use sqlx::Row;
use tokio::sync::Mutex;

use super::{found, hosts, info::HistoryQuery, services::Key};
use crate::{
    agent,
    app::AppState,
    auth::{Admin, Machine},
    db::Db,
    docker::Docker,
    error::{ApiError, ApiJson, ApiResult},
    memory::now,
    system::Sampler,
};

/// Lo que se ve en directo.
const RECENT_SECS: i64 = 3600;
/// Por si una máquina avisa sin parar.
const MAX_RECENT: usize = 3600;
const MAX_TEXT: usize = 150;

/// Avisos recientes de cada máquina, del más antiguo al más reciente.
#[derive(Default)]
pub struct Live(Mutex<HashMap<String, VecDeque<(i64, MachineReport)>>>);

impl Live {
    /// Para quien entra en la demo: que no espere al siguiente aviso.
    pub async fn copy(&self) -> Self {
        Self(Mutex::new(self.0.lock().await.clone()))
    }

    pub async fn forget(&self, host: &str) {
        self.0.lock().await.remove(host);
    }
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/machine", post(report))
        .route("/hosts/{id}/machine", get(show))
        .route("/hosts/{id}/history", get(history))
}

/// El script que envía el estado. Público: no lleva ningún dato.
pub async fn script() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/x-shellscript; charset=utf-8")],
        include_str!("../../../../agent/agent.sh"),
    )
}

/// Lo instala. Público también.
pub async fn installer() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/x-shellscript; charset=utf-8")],
        include_str!("../../../../agent/install.sh"),
    )
}

/// Lo que se pregunta por SSH antes de instalar. Público, para que se pueda leer.
pub async fn looker() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/x-shellscript; charset=utf-8")], include_str!("../../../../agent/look.sh"))
}

/// La clave con la que `Memory` y la base conocen a una máquina.
pub fn memory_key(host: &str) -> Key {
    Key { host: host.into(), id: String::new() }
}

async fn report(
    machine: Machine,
    State(state): State<AppState>,
    ApiJson(mut new): ApiJson<MachineReport>,
) -> ApiResult<StatusCode> {
    clean(&mut new)?;
    record(&state, &machine.host_id, new).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Anota el estado de una máquina.
pub async fn record(state: &AppState, host: &str, new: MachineReport) -> ApiResult<()> {
    let at = now();
    let finished = {
        let mut live = state.live.0.lock().await;
        let recent = live.entry(host.to_string()).or_default();
        let last = recent.back().map(|(at, _)| at / 60);
        // Al empezar un minuto se guarda el anterior, que ya está completo.
        let finished = last.filter(|last| *last != at / 60).and_then(|minute| {
            let reports = recent.iter().filter(|(at, _)| at / 60 == minute).map(|(_, report)| report);
            Some((minute * 60, average(reports.collect())?))
        });
        recent.push_back((at, new));
        while recent.len() > MAX_RECENT || recent.front().is_some_and(|(old, _)| *old < at - RECENT_SECS) {
            recent.pop_front();
        }
        finished
    };
    if let Some((minute, report)) = finished {
        let info = json!(report);
        sqlx::query(
            "INSERT INTO machine_info (host_id, at, info) VALUES (?, strftime('%Y-%m-%dT%H:%M:%SZ', ?, 'unixepoch'), ?)
             ON CONFLICT (host_id, at) DO UPDATE SET info = excluded.info",
        )
        .bind(host)
        .bind(minute)
        .bind(info.to_string())
        .execute(&state.signals)
        .await?;
        if let Some(info) = info.as_object() {
            state.memory.add(&memory_key(host), minute, info).await;
        }
    }
    Ok(())
}

/// Identificador de la máquina que representa al propio servidor, si existe.
pub async fn own(db: &Db) -> ApiResult<Option<String>> {
    let own = "SELECT hosts.id FROM hosts JOIN settings ON key = 'self_host' AND value = hosts.id";
    Ok(sqlx::query_scalar(own).fetch_optional(db).await?)
}

/// Máquina que representa al propio servidor. Se crea una sola vez: si la persona la borra, no vuelve.
pub async fn own_host(db: &Db, name: &str) -> ApiResult<Option<String>> {
    let saved = sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = 'self_host'");
    if let Some(id) = saved.fetch_optional(db).await? {
        let found = sqlx::query_scalar("SELECT id FROM hosts WHERE id = ?").bind(id);
        return Ok(found.fetch_optional(db).await?);
    }
    let id = slugify(name);
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("INSERT INTO hosts (id, name) VALUES (?, ?) ON CONFLICT DO NOTHING")
        .bind(&id)
        .bind(name)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO settings (key, value) VALUES ('self_host', ?)")
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some(id))
}

/// Mide la máquina del dashboard cada 10 segundos, como hace el script en las demás.
pub async fn watch_own(state: AppState, name: String, known: Option<(String, String)>) {
    let sampler = Sampler::new(state.sampler.data_dir().to_owned());
    sampler.belongs_to(known);
    sampler.sample_cpu();
    let mut tick = tokio::time::interval(Duration::from_secs(10));
    tick.tick().await;
    loop {
        tick.tick().await;
        sampler.sample_cpu();
        // Se mira en cada vuelta: la persona puede borrarla.
        let result = match own_host(&state.db, &name).await {
            Ok(Some(host)) => record(&state, &host, sampler.report()).await,
            Ok(None) => return,
            Err(err) => Err(err),
        };
        if let Err(err) = result {
            eprintln!("can't record this machine's status: {err}");
        }
    }
}

/// Mira cada minuto qué contenedores hay en la máquina del dashboard.
pub async fn watch_docker(state: AppState, docker: Docker) {
    let mut tick = tokio::time::interval(Duration::from_secs(60));
    let mut failing = false;
    loop {
        tick.tick().await;
        let result = async {
            let Some(host) = own(&state.db).await.map_err(|err| err.to_string())? else { return Ok(()) };
            let report = docker.look().await.map_err(|err| err.to_string())?;
            let pages =
                found::take(&state, host.clone(), None, report).await.map_err(|err| err.to_string())?;
            let times = agent::time(pages).await;
            found::save_times(&state, &host, times).await.map_err(|err| err.to_string())
        };
        let result: Result<(), String> = result.await;
        if let (Err(err), false) = (&result, failing) {
            eprintln!("can't ask Docker: {err}");
        }
        failing = result.is_err();
    }
}

/// Deja el aviso en valores con sentido.
fn clean(report: &mut MachineReport) -> ApiResult<()> {
    if report.cores.len() > MAX_CORES || report.disks.len() > MAX_DISKS {
        return Err(ApiError::validation(format!(
            "Up to {MAX_CORES} cores and {MAX_DISKS} disks are accepted."
        )));
    }
    if report.info.as_ref().is_some_and(|info| json!(info).to_string().len() > MAX_INFO) {
        return Err(ApiError::validation(format!("“info” accepts up to {} KB.", MAX_INFO >> 10)));
    }
    report.cpu = report.cpu.clamp(0.0, 100.0);
    for core in &mut report.cores {
        *core = core.clamp(0.0, 100.0);
    }
    report.mem_used_kib = report.mem_used_kib.min(report.mem_total_kib);
    report.swap_used_kib = report.swap_used_kib.min(report.swap_total_kib);
    let texts =
        [&mut report.hostname, &mut report.os, &mut report.cpu_model, &mut report.kernel, &mut report.arch];
    let mounts = report.disks.iter_mut().map(|disk| {
        disk.used_kib = disk.used_kib.min(disk.total_kib);
        &mut disk.mount
    });
    for text in texts.into_iter().flatten().chain(mounts) {
        if let Some((end, _)) = text.char_indices().nth(MAX_TEXT) {
            text.truncate(end);
        }
    }
    Ok(())
}

/// El último aviso, con la media de lo que cambia a cada momento.
fn average(reports: Vec<&MachineReport>) -> Option<MachineReport> {
    let mut last = (*reports.last()?).clone();
    let mean = |values: Vec<f64>| {
        let count = values.len().max(1) as f64;
        (values.iter().sum::<f64>() / count * 10.0).round() / 10.0
    };
    last.cpu = mean(reports.iter().map(|r| r.cpu).collect());
    for (i, core) in last.cores.iter_mut().enumerate() {
        *core = mean(reports.iter().filter_map(|r| r.cores.get(i).copied()).collect());
    }
    last.net_rx = last.net_rx.map(|_| mean(reports.iter().filter_map(|r| r.net_rx).collect()).round());
    last.net_tx = last.net_tx.map(|_| mean(reports.iter().filter_map(|r| r.net_tx).collect()).round());
    Some(last)
}

#[derive(Deserialize)]
struct Since {
    #[serde(default)]
    since: i64,
}

async fn show(
    _: Admin,
    State(state): State<AppState>,
    id: Result<Path<String>, PathRejection>,
    query: Result<Query<Since>, QueryRejection>,
) -> ApiResult<Json<View>> {
    let id = hosts::exists(&state.db, id).await?;
    let since = query.map_or(0, |Query(q)| q.since);
    if let Some(recent) = state.live.0.lock().await.get(&id)
        && let Some((at, report)) = recent.back()
    {
        let recent = recent
            .iter()
            .filter(|(at, _)| *at > since)
            .map(|(at, report)| Moment::new(*at, report))
            .collect();
        let online = now() - at <= MACHINE_TTL;
        return Ok(Json(View { online, at: Some(*at), report: Some(report.clone()), recent }));
    }
    // No ha avisado desde que arrancó el dashboard: vale lo último guardado.
    let saved = sqlx::query(
        "SELECT unixepoch(at) AS at, info FROM machine_info WHERE host_id = ? ORDER BY machine_info.at DESC LIMIT 1",
    )
    .bind(&id)
    .fetch_optional(&state.db)
    .await?;
    let Some(row) = saved else { return Ok(Json(View::default())) };
    let report = serde_json::from_str(row.try_get("info")?).map_err(ApiError::internal)?;
    Ok(Json(View { online: false, at: Some(row.try_get("at")?), report: Some(report), recent: Vec::new() }))
}

async fn history(
    _: Admin,
    State(state): State<AppState>,
    id: Result<Path<String>, PathRejection>,
    query: HistoryQuery,
) -> ApiResult<Json<History>> {
    let id = hosts::exists(&state.db, id).await?;
    let (field, key) = (query.field, memory_key(&id));
    let Some(days) = query.days else {
        let points = state.memory.history(&state.db, &key, &field).await?;
        return Ok(Json(History { field, step: None, points }));
    };
    let days = days.parse().ok().filter(|days| (1..=HISTORY_DAYS).contains(days)).ok_or_else(|| {
        ApiError::validation(format!("“days” has to be a whole number from 1 to {HISTORY_DAYS}."))
    })?;
    let (step, points) = state.memory.summary(&state.db, &key, &field, days).await?;
    Ok(Json(History { field, step: Some(step), points }))
}

/// El último aviso de cada máquina que envía su estado. `None` si no ha avisado desde que arrancó el servidor.
pub async fn latest(state: &AppState) -> ApiResult<HashMap<String, Option<(i64, MachineReport)>>> {
    let mut all: HashMap<_, _> = known(&state.db).await?.into_iter().map(|id| (id, None)).collect();
    let live = state.live.0.lock().await;
    all.extend(live.iter().map(|(id, recent)| (id.clone(), recent.back().cloned())));
    Ok(all)
}

/// Por ciento.
fn share(used: u64, total: u64) -> Option<u8> {
    (total > 0).then(|| (used as f64 * 100.0 / total as f64).round() as u8)
}

/// Pone el resumen a las máquinas que han enviado algo.
pub async fn summarize(state: &AppState, hosts: &mut [Host]) -> ApiResult<()> {
    let known = known(&state.db).await?;
    let live = state.live.0.lock().await;
    for host in hosts {
        let last = live.get(&host.id).and_then(VecDeque::back);
        host.machine = match last {
            Some((at, report)) if now() - at <= MACHINE_TTL => Some(MachineSummary {
                online: true,
                cpu: Some(report.cpu.round() as u8),
                memory: share(report.mem_used_kib, report.mem_total_kib),
                disk: report.disks.iter().filter_map(|d| share(d.used_kib, d.total_kib)).max(),
            }),
            None if !known.contains(&host.id) => None,
            _ => Some(MachineSummary::default()),
        };
    }
    Ok(())
}

/// Ya no lleva el script: que no se espere nada de ella ni se avise de que falta.
pub async fn disconnect(state: &AppState, host: &str) -> ApiResult<()> {
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("DELETE FROM machine_info WHERE host_id = ?").bind(host).execute(&mut *tx).await?;
    sqlx::query(
        "UPDATE services SET found = NULL, ttl_seconds = NULL, status = 'unknown'
         WHERE host_id = ? AND found IS NOT NULL",
    )
    .bind(host)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    state.live.forget(host).await;
    state.seen.forget(host).await;
    state.memory.forget(&memory_key(host)).await;
    Ok(())
}

async fn known(db: &Db) -> ApiResult<HashSet<String>> {
    let sql = "SELECT id FROM hosts WHERE EXISTS (SELECT 1 FROM machine_info WHERE host_id = hosts.id)";
    Ok(sqlx::query_scalar(sql).fetch_all(db).await?.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use siurell_shared::Disk;

    use serde_json::Value;

    use super::*;
    use crate::app::testing::TestApp;

    const MACHINE: &str = "/api/v1/hosts/orion/machine";

    async fn app() -> TestApp {
        let app = TestApp::admin().await;
        sqlx::query("INSERT INTO hosts (id, name) VALUES ('orion', 'Orion')").execute(&app.db).await.unwrap();
        app
    }

    #[tokio::test]
    async fn el_servidor_se_crea_una_sola_vez() {
        let app = TestApp::admin().await;
        for _ in 0..2 {
            assert_eq!(own_host(&app.db, "Casa").await.unwrap().as_deref(), Some("casa"));
        }
        assert_eq!(app.call("DELETE", "/api/v1/hosts/casa", None).await.0, StatusCode::NO_CONTENT);
        assert_eq!(own_host(&app.db, "Casa").await.unwrap(), None);
    }

    fn sample(cpu: f64) -> MachineReport {
        MachineReport {
            cpu,
            cores: vec![cpu, 0.0],
            mem_total_kib: 1000,
            mem_used_kib: 250,
            ..Default::default()
        }
    }

    async fn send(app: &TestApp, report: Value) -> StatusCode {
        let (_, token) = app.call("POST", "/api/v1/tokens", Some(json!({"host_id": "orion"}))).await;
        app.with_token(token["secret"].as_str().unwrap(), "/api/v1/machine", report).await
    }

    #[tokio::test]
    async fn avisa_y_se_ve() {
        let app = app().await;
        let (_, empty) = app.call("GET", MACHINE, None).await;
        assert_eq!(empty, json!({"online": false, "at": null, "report": null, "recent": []}));

        let disk = |mount: &str, used_kib| Disk { mount: mount.into(), total_kib: 200, used_kib };
        let full = MachineReport { disks: vec![disk("/", 60), disk("/data", 150)], ..sample(140.0) };
        assert_eq!(send(&app, json!(full)).await, StatusCode::NO_CONTENT);
        let (_, body) = app.call("GET", MACHINE, None).await;
        assert_eq!((&body["online"], &body["report"]["cpu"]), (&json!(true), &json!(100.0)));
        assert_eq!(body["recent"][0]["cores"], json!([100.0, 0.0]));
        assert_eq!(body["recent"][0]["mem_used_kib"], 250);
        let since = format!("{MACHINE}?since={}", body["at"]);
        assert_eq!(app.call("GET", &since, None).await.1["recent"], json!([]));
        let (_, body) = app.call("GET", "/api/v1/overview", None).await;
        assert_eq!(
            body["hosts"][0]["machine"],
            json!({"online": true, "cpu": 100, "memory": 25, "disk": 75})
        );

        for bad in [json!({"cpu": 1}), json!({"cpu": 1, "mem_total_kib": 1, "mem_used_kib": 1, "x": 1})] {
            assert_eq!(send(&app, bad).await, StatusCode::BAD_REQUEST);
        }
        let many = MachineReport { cores: vec![1.0; MAX_CORES + 1], ..sample(1.0) };
        assert_eq!(send(&app, json!(many)).await, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(app.call("GET", "/api/v1/hosts/nada/machine", None).await.0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn guarda_la_media_de_cada_minuto() {
        let app = app().await;
        let minute = now() / 60 * 60 - 120;
        let past = VecDeque::from([(minute + 5, sample(10.0)), (minute + 15, sample(21.0))]);
        app.live.0.lock().await.insert("orion".into(), past);
        assert_eq!(send(&app, json!(sample(90.0))).await, StatusCode::NO_CONTENT);
        for (field, value) in
            [("/cpu", json!(15.5)), ("/cores/0", json!(15.5)), ("/mem_used_kib", json!(250))]
        {
            let (_, body) =
                app.call("GET", &format!("/api/v1/hosts/orion/history?field={field}"), None).await;
            assert_eq!(body["points"][0]["value"], value, "{field}");
        }

        // Sin avisos desde que arrancó, queda lo último guardado.
        app.live.forget("orion").await;
        let (_, body) = app.call("GET", MACHINE, None).await;
        assert_eq!((&body["online"], &body["at"]), (&json!(false), &json!(minute)));
        let (_, body) = app.call("GET", "/api/v1/hosts", None).await;
        assert_eq!(body[0]["machine"], json!({"online": false, "cpu": null, "memory": null, "disk": null}));

        assert_eq!(app.call("DELETE", "/api/v1/hosts/orion", None).await.0, StatusCode::NO_CONTENT);
        let left = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM machine_info");
        assert_eq!(left.fetch_one(&app.db).await.unwrap(), 0);
        assert_eq!(app.memory.bytes().await, 0);
    }
}
