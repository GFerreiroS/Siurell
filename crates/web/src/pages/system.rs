//! Estado del servidor y benchmark.
use std::time::Duration;

use gloo_timers::future::sleep;
use leptos::{prelude::*, task::spawn_local_scoped_with_cancellation};
use siurell_shared::{Moment, SystemStatus};

use leptos_router::components::A;

use super::{
    bench::Benchmark,
    charts::{Charts, Kind, Metric},
    hosts::HostForm,
};
use crate::{
    store::use_store,
    ui::{Modal, now_ms},
};

/// Lo que se ve en directo, en segundos.
const WINDOW: f64 = 120.0;
/// Lugar de `/data` entre los discos que el servidor apunta de sí misma: el primero es `/`.
const DATA: usize = 1;
const REFRESH: Duration = Duration::from_secs(2);

#[component]
pub fn System() -> impl IntoView {
    let store = use_store();
    let status = RwSignal::new(store.last::<SystemStatus>("/system"));
    let online = RwSignal::new(true);
    let latency = RwSignal::new(0.0);
    let history = RwSignal::new(Vec::<Moment>::new());

    spawn_local_scoped_with_cancellation(async move {
        loop {
            // Con la pestaña oculta no se consulta el servidor.
            if !document().hidden() {
                let start = now_ms();
                match store.get::<SystemStatus>("/system").await {
                    Ok(new) => {
                        latency.set(now_ms() - start);
                        let at = (js_sys::Date::now() / 1000.0) as i64;
                        history.update(|h| {
                            h.push(moment_of(at, &new));
                            h.retain(|moment| moment.at >= at - WINDOW as i64);
                        });
                        status.set(Some(new));
                        online.set(true);
                    }
                    Err(_) => online.set(false),
                }
            }
            sleep(REFRESH).await;
        }
    });

    let get = move || status.get().unwrap_or_default();
    let cores = Memo::new(move |_| status.with(|s| s.as_ref().map_or(0, |s| s.cores as usize)));
    let metrics = Memo::new(move |_| {
        let s = get();
        let mut metrics = vec![Metric::new(Kind::Memory, "Memory", Some(s.mem_total_kib as f64))];
        if s.temp_c.is_some() {
            metrics.push(Metric::new(Kind::Temp, "Temperature", Some(100.0)));
        }
        metrics.push(Metric::new(Kind::Disk(DATA), "Data", Some((s.data_total_bytes / 1024) as f64)));
        metrics.push(Metric::new(Kind::Load, "Load", None));
        metrics
    });

    let own = Memo::new(move |_| {
        store.overview.with(|o| {
            let o = o.as_ref()?;
            o.hosts.iter().find(|host| Some(&host.id) == o.own_host.as_ref()).cloned()
        })
    });
    let editing = RwSignal::new(false);

    view! {
        <section class="system">
            <header>
                <h1 class="home-sr">{move || store.own_name()}</h1>
                <p class="state" class:lost=move || !online.get() role="status">
                    <span class="led"></span>
                    {move || match (online.get(), status.get()) {
                        (false, _) => "No response from the server".to_string(),
                        (true, None) => "Waiting for data".to_string(),
                        (true, Some(s)) => format!("Up for {}", duration(s.uptime_secs)),
                    }}
                </p>
                <Show when=move || own.get().is_some()>
                    <button class="quiet" on:click=move |_| editing.set(true)>"Name and address"</button>
                </Show>
            </header>
            <Modal open=editing title="Name and address"><HostForm host=own.get_untracked() open=editing /></Modal>

            <Show when=move || status.with(Option::is_some)>
            {
                let own = status.with_untracked(|s| s.as_ref().and_then(|s| s.host_id.clone()));
                let past = own.as_ref().map(|id| format!("/hosts/{id}/history")).unwrap_or_default();
                view! {
                    <Charts samples=history cores metrics windows=&[(WINDOW, "2 min")] history=past />
                    {own.map(|id| view! {
                        <p><A href=format!("/hosts/{id}")>"See network and all disks too"</A></p>
                    })}
                }
            }

            <dl>
                <dt>"Name"</dt>
                <dd>{move || get().hostname}</dd>
                <dt>"Kernel"</dt>
                <dd>{move || format!("{} ({})", get().kernel, get().arch)}</dd>
                <dt>"Cores"</dt>
                <dd>{move || get().cores}</dd>
                <dt>"Network"</dt>
                <dd>{move || network(&get())}</dd>
                <dt>"Response"</dt>
                <dd>{move || format!("{:.0} ms", latency.get())}</dd>
                <dt>"Data in RAM"</dt>
                <dd>{move || {
                    let s = get();
                    format!("{:.1} of {} MiB", s.cache_kib as f32 / 1024.0, s.cache_limit_kib / 1024)
                }}</dd>
                <dt>"Dashboard"</dt>
                <dd>{move || {
                    let s = get();
                    format!("v{}, {:.1} MiB of RAM", s.version, s.app_rss_kib as f32 / 1024.0)
                }}</dd>
            </dl>
            <Benchmark />
            </Show>
        </section>
    }
}

fn network(status: &SystemStatus) -> String {
    let up: Vec<_> = status
        .interfaces
        .iter()
        .filter(|i| i.up)
        .map(|i| match i.name.as_str() {
            name if name.starts_with("wl") => "Wi-Fi",
            name if name.starts_with("eth") || name.starts_with("en") => "Ethernet",
            name if name.starts_with("usb") => "USB",
            "tailscale0" => "Tailscale",
            name if name.starts_with("wg") => "WireGuard",
            name if name.starts_with("zt") => "ZeroTier",
            other => other,
        })
        .collect();
    if up.is_empty() { "none active".into() } else { up.join(", ") }
}

fn moment_of(at: i64, status: &SystemStatus) -> Moment {
    let mut disks_used_kib = vec![0; DATA + 1];
    disks_used_kib[DATA] = status.data_total_bytes.saturating_sub(status.data_free_bytes) / 1024;
    Moment {
        at,
        cpu: status.cpu_percent.into(),
        cores: status.cpu_cores.clone(),
        mem_used_kib: status.mem_total_kib.saturating_sub(status.mem_available_kib),
        temp_c: status.temp_c.map(Into::into),
        load: Some(status.load_1m.into()),
        disks_used_kib,
        ..Default::default()
    }
}

pub fn duration(secs: u64) -> String {
    match (secs / 86_400, secs / 3600 % 24, secs / 60 % 60) {
        (0, 0, 0) => format!("{secs} s"),
        (0, 0, m) => format!("{m} min"),
        (0, h, m) => format!("{h} h {m} min"),
        (d, h, _) => format!("{d} d {h} h"),
    }
}
