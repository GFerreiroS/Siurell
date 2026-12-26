//! Benchmark: el servidor mide CPU, memoria y disco; el navegador, la conexión.
use futures::future::join_all;
use gloo_net::http::Request;
use leptos::{prelude::*, task::spawn_local};
use siurell_shared::{BenchResult, PAYLOAD_BYTES};

use crate::{
    store::{Store, use_store},
    ui::now_ms,
};

/// Los navegadores abren como mucho 6 conexiones HTTP/1.1 por servidor.
const CONNECTIONS: usize = 6;
const HTTP_MS: f64 = 4000.0;

#[derive(Clone)]
struct Row {
    label: &'static str,
    value: String,
    note: String,
}

fn row(label: &'static str, value: String, note: impl Into<String>) -> Row {
    Row { label, value, note: note.into() }
}

async fn run_test(store: Store, path: &str) -> Result<BenchResult, String> {
    store.post(&format!("/benchmark/{path}"), &()).await.map_err(|err| err.message)
}

/// Devuelve las latencias (ms) y las peticiones por segundo.
async fn http_test() -> Result<(Vec<f64>, f64), String> {
    let start = now_ms();
    let workers = (0..CONNECTIONS).map(|_| async move {
        let mut times = Vec::new();
        while now_ms() - start < HTTP_MS {
            let t = now_ms();
            let res = Request::get("/healthz").send().await.map_err(|e| e.to_string())?;
            res.text().await.map_err(|e| e.to_string())?;
            times.push(now_ms() - t);
        }
        Ok::<_, String>(times)
    });
    let mut all = Vec::new();
    for times in join_all(workers).await {
        all.extend(times?);
    }
    let per_second = all.len() as f64 * 1000.0 / (now_ms() - start);
    all.sort_by(f64::total_cmp);
    Ok((all, per_second))
}

async fn download_test() -> Result<f64, String> {
    let start = now_ms();
    let res = Request::get("/api/v1/benchmark/payload").send().await.map_err(|e| e.to_string())?;
    let bytes = res.binary().await.map_err(|e| e.to_string())?;
    if bytes.len() != PAYLOAD_BYTES {
        return Err("Incomplete download.".into());
    }
    Ok(bytes.len() as f64 / 1_048_576.0 * 1000.0 / (now_ms() - start))
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    let index = (sorted.len().saturating_sub(1)) as f64 * p;
    sorted.get(index.round() as usize).copied().unwrap_or(0.0)
}

async fn run_all(
    store: Store,
    step: RwSignal<Option<&'static str>>,
    rows: RwSignal<Vec<Row>>,
) -> Result<(), String> {
    let speed = |v: Option<f64>| format!("{:.0} MiB/s", v.unwrap_or(0.0));

    step.set(Some("Server responses"));
    let (times, per_second) = http_test().await?;
    rows.update(|r| {
        r.push(row(
            "Requests",
            format!("{per_second:.0} per second"),
            format!("{CONNECTIONS} at a time, from this browser"),
        ));
        r.push(row(
            "Latency",
            format!("{:.1} ms", percentile(&times, 0.5)),
            format!("under that load; 95% take less than {:.1} ms", percentile(&times, 0.95)),
        ));
    });

    step.set(Some("Download"));
    let download = download_test().await?;
    rows.update(|r| {
        r.push(row("Download", format!("{download:.1} MiB/s"), "16 MiB from the server to this browser"));
    });

    step.set(Some("Processor"));
    let cpu = run_test(store, "cpu").await?;
    let one = cpu.sha256_one_core_mib_s.unwrap_or(0.0);
    let all = cpu.sha256_all_cores_mib_s.unwrap_or(0.0);
    let mut note = format!("{:.1} times one core", if one > 0.0 { all / one } else { 0.0 });
    if let Some(mhz) = cpu.cpu_mhz {
        note += &format!(", at {mhz} MHz");
    }
    if let Some(temp) = cpu.temp_c {
        note += &format!(", {temp:.0} °C at the end");
    }
    rows.update(|r| {
        r.push(row("CPU, one core", format!("{one:.1} MiB/s"), "computing SHA-256"));
        r.push(row("CPU, all cores", format!("{all:.1} MiB/s"), note));
    });

    step.set(Some("Memory"));
    let memory = run_test(store, "memory").await?;
    rows.update(|r| r.push(row("Memory", speed(memory.memory_copy_mib_s), "copying 16 MiB blocks")));

    step.set(Some("Disk"));
    let disk = run_test(store, "disk").await?;
    rows.update(|r| {
        r.push(row(
            "Disk, read",
            format!("{:.1} MiB/s", disk.disk_read_mib_s.unwrap_or(0.0)),
            "64 MiB file, no cache",
        ));
        r.push(row(
            "Disk, write",
            format!("{:.1} MiB/s", disk.disk_write_mib_s.unwrap_or(0.0)),
            "64 MiB file, until fully saved",
        ));
    });
    Ok(())
}

#[component]
pub fn Benchmark() -> impl IntoView {
    let store = use_store();
    let step = RwSignal::new(None::<&'static str>);
    let rows = RwSignal::new(Vec::<Row>::new());
    let error = RwSignal::new(None::<String>);

    let start = move |_| {
        if step.get_untracked().is_some() {
            return;
        }
        rows.set(Vec::new());
        error.set(None);
        step.set(Some("Server responses"));
        spawn_local(async move {
            if let Err(message) = run_all(store, step, rows).await {
                error.set(Some(message));
            }
            step.set(None);
        });
    };

    view! {
        <section class="bench">
            <div class="bench-head">
                <div>
                    <h2>"Performance"</h2>
                    <p>"Runs the server at full speed for a few seconds and writes 64 MiB of temporary data to its disk."</p>
                </div>
                <button on:click=start disabled=move || step.get().is_some()>
                    {move || match (step.get().is_some(), rows.get().is_empty()) {
                        (true, _) => "Running…",
                        (false, true) => "Run benchmark",
                        (false, false) => "Run again",
                    }}
                </button>
            </div>
            <p class="step" role="status">{move || step.get().map(|s| format!("Running: {s}"))}</p>
            {move || error.get().map(|e| view! { <p class="error" role="alert">{e}</p> })}
            <dl class="results">
                {move || rows.get().into_iter().map(|r| view! {
                    <dt>{r.label}</dt>
                    <dd><b>{r.value}</b><small>{r.note}</small></dd>
                }).collect_view()}
            </dl>
        </section>
    }
}
