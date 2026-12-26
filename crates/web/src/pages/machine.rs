//! Estado de una máquina que envía sus datos.
use std::time::Duration;

use gloo_timers::future::sleep;
use leptos::{prelude::*, task::spawn_local_scoped_with_cancellation};
use leptos_router::{components::A, hooks::use_params_map};
use siurell_shared::{Machine, MachineReport};

use super::{
    charts::{Charts, Kind, Metric},
    connect::InstalledHere,
    info::{InfoPanel, Now},
    system::duration,
};
use crate::{icons::Icon, store::use_store};

const REFRESH: Duration = Duration::from_secs(5);
/// Lo que se guarda del directo, en segundos.
const WINDOW: i64 = 3600;
const WINDOWS: &[(f64, &str)] = &[(600.0, "10 min"), (3600.0, "1 hour")];

#[component]
pub fn MachinePage() -> impl IntoView {
    let params = use_params_map();
    // Al pasar de una máquina a otra empieza de cero.
    move || params.with(|p| p.get("id")).map(|id| view! { <Status id /> })
}

#[component]
fn Status(id: String) -> impl IntoView {
    let store = use_store();
    provide_context(Now::start());
    let error = RwSignal::new(None::<String>);
    let path = format!("/hosts/{id}");
    let url = format!("{path}/machine");
    let mut old = store.last::<Machine>(&format!("{url}?since=0"));
    let samples = RwSignal::new(old.as_mut().map(|old| std::mem::take(&mut old.recent)).unwrap_or_default());
    let machine = RwSignal::new(old);
    spawn_local_scoped_with_cancellation(async move {
        loop {
            // Con la pestaña oculta no se consulta el servidor.
            if !document().hidden() {
                let since = samples.with_untracked(|s| s.last().map_or(0, |last| last.at));
                match store.get::<Machine>(&format!("{url}?since={since}")).await {
                    Ok(mut new) => {
                        let recent = std::mem::take(&mut new.recent);
                        if !recent.is_empty() {
                            samples.update(|samples| {
                                samples.extend(recent);
                                let start = samples.last().map_or(0, |last| last.at) - WINDOW;
                                samples.retain(|moment| moment.at >= start);
                            });
                        }
                        machine.set(Some(new));
                        error.set(None);
                    }
                    Err(err) => error.set(Some(err.message)),
                }
            }
            sleep(REFRESH).await;
        }
    });

    let removing = RwSignal::new(false);
    let given = id.clone();
    let host = Memo::new(move |_| {
        store.overview.with(|o| o.iter().flat_map(|o| &o.hosts).find(|h| h.id == id).cloned())
    });
    let name =
        Memo::new(move |_| host.with(|h| h.as_ref().map_or_else(|| given.clone(), |h| h.name.clone())));
    let own = Memo::new(move |_| {
        store.overview.with(|o| {
            o.as_ref().is_some_and(|o| o.own_host == host.with(|h| h.as_ref().map(|h| h.id.clone())))
        })
    });
    let report = Memo::new(move |_| machine.with(|m| m.as_ref().and_then(|m| m.report.clone())));
    let has_report = Memo::new(move |_| report.with(Option::is_some));
    let online = Memo::new(move |_| machine.with(|m| m.as_ref().is_some_and(|m| m.online)));
    let metrics = Memo::new(move |_| report.with(|r| r.as_ref().map(metrics_of).unwrap_or_default()));
    let cores = Memo::new(move |_| report.with(|r| r.as_ref().map_or(0, |r| r.cores.len())));
    let now = expect_context::<Now>();
    let path = StoredValue::new(path);
    let history = move || format!("{}/history", path.get_value());

    view! {
        <section class="system machine">
            <A href="/hosts" attr:class="back"><Icon name="back" />"Machines"</A>
            <header>
                <h1>{name}</h1>
                <Show when=move || has_report.get()>
                    <p class="state" class:lost=move || !online.get() role="status">
                        <span class="led"></span>
                        {move || {
                            let uptime = report.with(|r| r.as_ref().and_then(|r| r.uptime_secs));
                            match (online.get(), uptime) {
                                (true, Some(uptime)) => format!("Up for {}", duration(uptime)),
                                (true, None) => "On".into(),
                                _ => {
                                    let at = machine.with(|m| m.as_ref().and_then(|m| m.at)).unwrap_or_default();
                                    format!("No signal. Last report, {}", now.since_ms(at as f64 * 1000.0))
                                }
                            }
                        }}
                    </p>
                </Show>
            </header>
            {move || error.get().map(|error| view! { <p class="form-error" role="alert">{error}</p> })}
            <Show when=move || machine.with(|m| m.as_ref().is_some_and(|m| m.report.is_none()))>
                <p>"This machine doesn't send its status yet. A small script installed on it does that."</p>
                <p><A href="/hosts" attr:class="button">"Connect it from Machines"</A></p>
            </Show>
            <Show when=move || machine.with(Option::is_none) && error.with(Option::is_none)>
                <p role="status">"Loading…"</p>
            </Show>
            <Show when=move || has_report.get()>
                <Charts samples cores metrics windows=WINDOWS history=history() />
                <Details report history=history() />
            </Show>
            // Al quitarlo deja de llegar su estado: que no se lleve la ventana que lo cuenta.
            <Show when=move || !own.get() && (has_report.get() || removing.get())>
                <InstalledHere host removing />
            </Show>
        </section>
    }
}

/// Solo lo que esta máquina mide.
fn metrics_of(report: &MachineReport) -> Vec<Metric> {
    let mut metrics = vec![Metric::new(Kind::Memory, "Memory", Some(report.mem_total_kib as f64))];
    if report.temp_c.is_some() {
        metrics.push(Metric::new(Kind::Temp, "Temperature", Some(100.0)));
    }
    if report.net_rx.is_some() {
        metrics.push(Metric::new(Kind::Download, "Network download", None));
    }
    if report.net_tx.is_some() {
        metrics.push(Metric::new(Kind::Upload, "Network upload", None));
    }
    for (i, disk) in report.disks.iter().enumerate() {
        metrics.push(Metric::new(Kind::Disk(i), format!("Disk {}", disk.mount), Some(disk.total_kib as f64)));
    }
    if report.swap_total_kib > 0 {
        metrics.push(Metric::new(Kind::Swap, "Swap", Some(report.swap_total_kib as f64)));
    }
    if report.load.is_some() {
        metrics.push(Metric::new(Kind::Load, "Load", None));
    }
    metrics
}

#[component]
fn Details(report: Memo<Option<MachineReport>>, history: String) -> impl IntoView {
    let info = Memo::new(move |_| report.with(|r| r.as_ref().and_then(|r| r.info.clone())));
    let facts = move || {
        let r = report.get().unwrap_or_default();
        let kernel = [r.kernel, r.arch.map(|a| format!("({a})"))].into_iter().flatten().collect::<Vec<_>>();
        [
            ("System", r.os),
            ("Processor", r.cpu_model),
            ("Cores", (!r.cores.is_empty()).then(|| r.cores.len().to_string())),
            ("Kernel", Some(kernel.join(" ")).filter(|k| !k.is_empty())),
            ("Name", r.hostname),
        ]
        .into_iter()
        .filter_map(|(name, text)| Some(view! { <dt>{name}</dt><dd>{text?}</dd> }))
        .collect_view()
    };
    view! {
        <dl>{facts}</dl>
        <Show when=move || info.with(|i| i.as_ref().is_some_and(|i| !i.is_empty()))>
            <h2>"Other data"</h2>
            <InfoPanel history=history.clone() prefix="/info" info />
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_lo_que_mide() {
        let mut report = MachineReport { mem_total_kib: 100, ..Default::default() };
        assert!(metrics_of(&report) == [Metric::new(Kind::Memory, "Memory", Some(100.0))]);
        report.net_rx = Some(1.0);
        report.swap_total_kib = 1;
        let kinds: Vec<_> = metrics_of(&report).into_iter().map(|m| m.kind).collect();
        assert!(kinds == [Kind::Memory, Kind::Download, Kind::Swap]);
    }
}
