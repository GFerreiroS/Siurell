//! Qué versión hay en el servidor de cada cosa y cuál es la última.
use std::time::Duration;

use gloo_timers::future::sleep;
use leptos::{
    prelude::*,
    task::{spawn_local, spawn_local_scoped_with_cancellation},
};
use siurell_shared::{Component, ComponentGroup, Components, Freshness};

use super::info::Now;
use crate::store::use_store;

const REFRESH: Duration = Duration::from_secs(60);
/// Mientras el servidor pregunta por las versiones.
const REFRESH_CHECKING: Duration = Duration::from_secs(2);

#[component]
pub fn Software() -> impl IntoView {
    let store = use_store();
    let now = Now::start();
    let data = RwSignal::new(store.last::<Components>("/components"));
    let error = RwSignal::new(None::<String>);
    let load = move || async move {
        match store.get::<Components>("/components").await {
            Ok(new) => {
                error.try_set(None);
                data.try_set(Some(new));
            }
            Err(err) => drop(error.try_set(Some(err.message))),
        }
    };
    let checking = Memo::new(move |_| data.with(|data| data.as_ref().is_some_and(|data| data.checking)));
    spawn_local_scoped_with_cancellation(async move {
        loop {
            // Con la pestaña oculta no se consulta el servidor.
            if !document().hidden() {
                load().await;
            }
            // De segundo en segundo, por si se acaba de pulsar el botón.
            let mut waited = Duration::ZERO;
            while waited < if checking.get_untracked() { REFRESH_CHECKING } else { REFRESH } {
                sleep(Duration::from_secs(1)).await;
                waited += Duration::from_secs(1);
            }
        }
    });
    let check = move |_| {
        spawn_local(async move {
            match store.post::<()>("/components/check", &()).await {
                Ok(()) => load().await,
                Err(err) => store.notify_error(&err),
            }
        });
    };

    let of = move |group: ComponentGroup| {
        data.with(|data| {
            let all = data.iter().flat_map(|data| &data.components);
            all.filter(|c| c.group == group).cloned().collect::<Vec<_>>()
        })
    };
    let system = Memo::new(move |_| of(ComponentGroup::System));
    let dashboard = Memo::new(move |_| of(ComponentGroup::Dashboard));
    let libraries = Memo::new(move |_| of(ComponentGroup::Library));
    let summary = move || {
        let parts = [system.get(), dashboard.get()].concat();
        if parts.iter().all(|c| c.latest.is_none()) {
            return "The latest versions aren't known yet.".to_string();
        }
        match outdated(&parts) {
            0 => "Everything is up to date.".into(),
            n => format!("{n} of {} have a newer version.", parts.len()),
        }
    };
    let checked = move || {
        data.with(|data| data.as_ref().and_then(|data| data.checked_at))
            .map(|at| format!("Checked {}", now.since_ms(at as f64 * 1000.0)))
    };

    view! {
        <h1 class="home-sr">"Software"</h1>
        {move || error.get().map(|error| view! { <p class="form-error" role="alert">{error}</p> })}
        <Show when=move || data.with(Option::is_none) && error.with(Option::is_none)>
            <p role="status">"Loading…"</p>
        </Show>
        <Show when=move || data.with(Option::is_some)>
            <div class="versions-bar">
                <p role="status"><strong>{summary}</strong> {checked}</p>
                <button on:click=check disabled=checking>
                    {move || if checking.get() { "Checking…" } else { "Check now" }}
                </button>
            </div>
            <Table title="System" components=system />
            <Table title="Dashboard" components=dashboard />
            <details class="versions-more">
                <summary>
                    {move || {
                        let list = libraries.get();
                        format!("{} Rust libraries, {} with a newer version", list.len(), outdated(&list))
                    }}
                </summary>
                <Table title="Libraries" components=libraries />
            </details>
        </Show>
    }
}

fn outdated(list: &[Component]) -> usize {
    list.iter().filter(|c| matches!(c.freshness(), Freshness::Outdated | Freshness::NewSeries)).count()
}

#[component]
fn Table(title: &'static str, components: Memo<Vec<Component>>) -> impl IntoView {
    view! {
        <Show when=move || !components.read().is_empty()>
            <div class="versions">
                <table>
                    <caption>{title}</caption>
                    <thead><tr><th scope="col">"Name"</th><th scope="col">"Installed"</th><th scope="col">"Latest"</th></tr></thead>
                    <tbody>{move || components.get().into_iter().map(row).collect_view()}</tbody>
                </table>
            </div>
        </Show>
    }
}

fn row(component: Component) -> impl IntoView {
    let (class, note) = match component.freshness() {
        Freshness::Unknown => ("", None),
        Freshness::Current => ("current", Some("Up to date".to_string())),
        Freshness::NewSeries => ("series", Some("New series; yours is up to date".to_string())),
        Freshness::Outdated => {
            let series = component.series.clone().filter(|s| component.latest.as_ref() != Some(s));
            ("outdated", series.map(|series| format!("{series} in your series")))
        }
    };
    let note = if component.failed { Some("Couldn't check".to_string()) } else { note };
    let latest = component.latest.unwrap_or_else(|| "—".into());
    let name = match component.url {
        Some(url) => {
            view! { <a href=url target="_blank" rel="noopener noreferrer">{component.name}</a> }.into_any()
        }
        None => component.name.into_any(),
    };
    view! {
        <tr class=class>
            <th scope="row">{name}<small>{component.about}</small></th>
            <td>{component.version}</td>
            <td>
                {latest}
                {note.map(|note| view! { <small>{note}</small> })}
            </td>
        </tr>
    }
}
