//! Lo que va mal ahora y lo que ha pasado antes.
use std::time::Duration;

use gloo_timers::future::sleep;
use leptos::{prelude::*, task::spawn_local_scoped_with_cancellation};
use leptos_router::components::A;
use siurell_shared::{Event, EventKind};

use super::{
    info::{Now, moment},
    services::logic::count,
    system::duration,
};
use crate::store::{Store, use_store};

const REFRESH: Duration = Duration::from_secs(30);
/// Problemas que enseña la portada antes de mandar a la página de actividad.
const HOME_PROBLEMS: usize = 3;

#[component]
pub fn Activity() -> impl IntoView {
    let store = use_store();
    provide_context(Now::start());
    let events = RwSignal::new(store.last::<Vec<Event>>("/events"));
    let error = RwSignal::new(None::<String>);
    spawn_local_scoped_with_cancellation(async move {
        loop {
            // Con la pestaña oculta no se consulta el servidor.
            if !document().hidden() {
                match store.get::<Vec<Event>>("/events").await {
                    Ok(new) => {
                        error.set(None);
                        if events.with_untracked(|old| old.as_ref() != Some(&new)) {
                            events.set(Some(new));
                        }
                    }
                    Err(err) => error.set(Some(err.message)),
                }
            }
            sleep(REFRESH).await;
        }
    });
    let part = move |open: bool| {
        events.with(|events| {
            let events = events.iter().flatten().filter(|e| e.ended_at.is_none() == open);
            events.map(|e| view! { <Line event=e.clone() /> }).collect::<Vec<_>>()
        })
    };
    let section = move |title: &'static str, open: bool, empty: &'static str| {
        let lines = part(open);
        view! {
            <section class="activity-part">
                <h2>{title}</h2>
                {if lines.is_empty() {
                    view! { <p class="activity-empty">{empty}</p> }.into_any()
                } else {
                    view! { <ul role="list">{lines}</ul> }.into_any()
                }}
            </section>
        }
    };
    view! {
        <h1 class="home-sr">"Activity"</h1>
        {move || error.get().map(|error| view! { <p class="form-error" role="alert">{error}</p> })}
        {move || if events.with(Option::is_none) {
            error.with(Option::is_none).then(|| view! { <p role="status">"Loading…"</p> }).into_any()
        } else {
            view! {
                {section("Right now", true, "Everything is fine.")}
                {section("Before", false, "Nothing has happened yet. Outages, full disks, broken builds and new releases will show up here.")}
            }.into_any()
        }}
        <p class="activity-more">
            "Kept for 90 days. " <A href="/settings/alerts">"Get these alerts on Discord"</A>
        </p>
    }
}

/// Aviso de la portada, en una línea: solo está si algo va mal. Los detalles están en Actividad.
#[component]
pub fn Problems() -> impl IntoView {
    let store = use_store();
    let titles = Memo::new(move |_| {
        store
            .overview
            .with(|o| o.iter().flat_map(|o| &o.problems).map(|event| event.title.clone()).collect::<Vec<_>>())
    });
    let line = move || {
        let titles = titles.get();
        let rest = titles.len().saturating_sub(HOME_PROBLEMS);
        (!titles.is_empty()).then(|| {
            let many = count(titles.len(), "problem", "problems");
            let more = if rest > 0 { format!(" and {rest} more") } else { String::new() };
            let names = titles[..titles.len() - rest].join(", ");
            view! {
                <a class="start-problems" href="/activity">
                    <strong>{many}</strong><span>{names}{more}</span>
                </a>
            }
        })
    };
    line.into_any()
}

#[component]
fn Line(event: Event) -> impl IntoView {
    let store = use_store();
    let now = expect_context::<Now>();
    let open = event.ended_at.is_none();
    // Pasa en un momento: no dura.
    let release = matches!(event.kind, EventKind::Release | EventKind::Login);
    let title = event.title.clone();
    let title = match (&event.url, &event.host_id, &event.service_id) {
        (Some(url), ..) => {
            view! { <a href=url.clone() target="_blank" rel="noopener noreferrer">{title}</a> }.into_any()
        }
        (_, Some(host), Some(service)) => {
            view! { <A href=format!("/services/{host}/{service}")>{title}</A> }.into_any()
        }
        (_, Some(host), None) => view! { <A href=format!("/hosts/{host}")>{title}</A> }.into_any(),
        _ => title.into_any(),
    };
    // El problema de una máquina entera ya lleva su nombre.
    let place = event.host_id.clone().filter(|_| event.kind != EventKind::Machine);
    let place = move || place.as_ref().map(|id| format!(" on {}", host_name(store, id)));
    let start = js_sys::Date::parse(&event.started_at);
    let lasted = event.ended_at.as_deref().map(|end| (js_sys::Date::parse(end) - start) / 1000.0);
    let when = move || match lasted {
        _ if release => moment(start),
        Some(secs) => format!("{}, for {}", moment(start), duration(secs.max(0.0) as u64)),
        None => format!("Since {}, {}", moment(start), now.since_ms(start)),
    };
    view! {
        <li class="activity-line" class:open=open class:news=release>
            <p><strong>{title}</strong>{place}</p>
            <p>{event.detail}</p>
            <p>{when}</p>
        </li>
    }
}

fn host_name(store: Store, id: &str) -> String {
    store.overview.with(|o| {
        let host = o.iter().flat_map(|o| &o.hosts).find(|h| h.id == id);
        host.map_or_else(|| id.into(), |h| h.name.clone())
    })
}
