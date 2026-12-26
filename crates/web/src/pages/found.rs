//! Lo que las máquinas tienen en marcha y aún no está en el dashboard.
use std::time::Duration;

use gloo_timers::future::sleep;
use leptos::{
    prelude::*,
    task::{spawn_local, spawn_local_scoped_with_cancellation},
};
use siurell_shared::{Forgotten, FoundAdd, FoundIgnore, FoundKind, Proposal, Service};

use super::{
    info::Now,
    services::logic::{count, short_address},
};
use crate::{
    icons::Icon,
    store::{Store, use_store},
    ui::Modal,
};

const REFRESH: Duration = Duration::from_secs(20);

/// Los que se dijo que no, para Ajustes: en su sitio solo salen si hay alguno nuevo. Si no hay, no está.
#[component]
pub fn IgnoredSection() -> impl IntoView {
    let store = use_store();
    let found = RwSignal::new(store.last::<Vec<Proposal>>("/found").unwrap_or_default());
    let load = move || async move {
        if let Ok(new) = store.get::<Vec<Proposal>>("/found").await {
            found.try_set(new);
        }
    };
    spawn_local(load());
    let row = move |proposal: Proposal| {
        let about = proposal.url.as_deref().map(short_address).unwrap_or_else(|| proposal.about.clone());
        let (name, label) = (proposal.title.clone(), format!("Stop ignoring {}", proposal.title));
        let back = move |_| {
            let body =
                FoundIgnore { host_id: proposal.host_id.clone(), key: proposal.key.clone(), ignored: false };
            spawn_local(async move {
                match store.put::<()>("/found/ignored", &body).await {
                    Ok(()) => store.notify("You can add it from the Services page"),
                    Err(err) => store.notify_error(&err),
                }
                load().await;
            });
        };
        view! {
            <li>
                <div><strong>{name}</strong><p>{about}</p></div>
                <button class="quiet" aria-label=label on:click=back>"Stop ignoring"</button>
            </li>
        }
    };
    let ignored = Memo::new(move |_| {
        found.with(|found| found.iter().filter(|p| p.ignored).cloned().collect::<Vec<_>>())
    });
    view! {
        <Show when=move || !ignored.read().is_empty()>
            <section class="settings-section">
                <div>
                    <h2>"Ignored"</h2>
                    <p>"Services found running on your machines that you chose not to add."</p>
                </div>
                <ul class="settings-tokens" role="list">{move || ignored.get().into_iter().map(row).collect_view()}</ul>
            </section>
        </Show>
    }
}

/// Los borrados que se registraban solos. Aquí se ve si su máquina los sigue enviando.
#[component]
pub fn DeletedSection() -> impl IntoView {
    let store = use_store();
    let now = Now::start();
    let list = RwSignal::new(store.last::<Vec<Forgotten>>("/forgotten").unwrap_or_default());
    let load = move || async move {
        if let Ok(new) = store.get::<Vec<Forgotten>>("/forgotten").await {
            list.try_set(new);
        }
    };
    spawn_local(load());
    let row = move |gone: Forgotten| {
        let host = host_name(store, &gone.host_id);
        let about = match gone.last_seen.clone() {
            Some(at) => {
                view! { {host.clone()} " still sends it: last time, " {move || now.since(&at)} }.into_any()
            }
            None => view! { {format!("{host} hasn't sent it since you deleted it")} }.into_any(),
        };
        let label = format!("Let {} back", gone.name);
        let path = format!("/forgotten/{}/{}", gone.host_id, gone.id);
        let back = move |_| {
            let path = path.clone();
            spawn_local(async move {
                match store.delete(&path).await {
                    Ok(()) => store.notify("It will appear the next time its machine sends it"),
                    Err(err) => store.notify_error(&err),
                }
                load().await;
            });
        };
        view! {
            <li>
                <div><strong>{gone.name}</strong><p>{about}</p></div>
                <button class="quiet" aria-label=label on:click=back>"Let it back"</button>
            </li>
        }
    };
    view! {
        <Show when=move || !list.read().is_empty()>
            <section class="settings-section">
                <div>
                    <h2>"Deleted services"</h2>
                    <p>
                        "You deleted them, so what their machine sends about them is ignored. To stop it at the source, "
                        "take them out of the script that sends them."
                    </p>
                </div>
                <ul class="settings-tokens" role="list">{move || list.get().into_iter().map(row).collect_view()}</ul>
            </section>
        </Show>
    }
}

fn host_name(store: Store, id: &str) -> String {
    store.overview.with(|o| {
        let host = o.iter().flat_map(|o| &o.hosts).find(|h| h.id == id);
        host.map_or_else(|| id.to_string(), |h| h.name.clone())
    })
}

/// Una línea en la página de servicios que abre la lista. Si no hay nada nuevo, no está.
#[component]
pub fn FoundNotice() -> impl IntoView {
    let store = use_store();
    let found = RwSignal::new(store.last::<Vec<Proposal>>("/found").unwrap_or_default());
    let open = RwSignal::new(false);
    let ignored = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let load = move || async move {
        // Es un extra: si falla, no molesta.
        if let Ok(new) = store.get::<Vec<Proposal>>("/found").await {
            found.try_set(new);
        }
    };
    spawn_local_scoped_with_cancellation(async move {
        loop {
            // Lo que se está añadiendo no se toca hasta que acabe.
            if !document().hidden() && !busy.get_untracked() {
                load().await;
            }
            sleep(REFRESH).await;
        }
    });
    let add = move |proposal: Proposal| {
        busy.set(true);
        spawn_local(async move {
            let body = FoundAdd { host_id: proposal.host_id, key: proposal.key };
            match store.post::<Service>("/found/add", &body).await {
                Ok(service) => store.notify(format!("“{}” added", service.title())),
                Err(err) => store.notify_error(&err),
            }
            store.refresh_later();
            store.refresh().await;
            load().await;
            busy.try_set(false);
        });
    };
    // Lo que tiene página es lo que se suele querer; una base de datos, no.
    let pages = Memo::new(move |_| {
        found
            .with(|found| found.iter().filter(|p| !p.ignored && p.url.is_some()).cloned().collect::<Vec<_>>())
    });
    let add_all = move |_| {
        busy.set(true);
        spawn_local(async move {
            let (mut added, mut failed) = (0, None);
            for proposal in pages.get_untracked() {
                let body = FoundAdd { host_id: proposal.host_id, key: proposal.key };
                match store.post::<Service>("/found/add", &body).await {
                    Ok(_) => added += 1,
                    Err(err) => failed = Some(err),
                }
            }
            match failed {
                Some(err) => store.notify_error(&err),
                None => store.notify(format!("{} added", count(added, "service", "services"))),
            }
            store.refresh().await;
            store.refresh_later();
            load().await;
            busy.try_set(false);
        });
    };
    let ignore = move |proposal: Proposal| {
        busy.set(true);
        spawn_local(async move {
            let body =
                FoundIgnore { host_id: proposal.host_id, key: proposal.key, ignored: !proposal.ignored };
            if let Err(err) = store.put::<()>("/found/ignored", &body).await {
                store.notify_error(&err);
            }
            load().await;
            busy.try_set(false);
        });
    };
    let fresh = Memo::new(move |_| found.with(|found| found.iter().filter(|p| !p.ignored).count()));
    let hidden = Memo::new(move |_| found.with(|found| found.iter().filter(|p| p.ignored).count()));
    let lines = move |show_ignored: bool| {
        let list: Vec<_> =
            found.with(|found| found.iter().filter(|p| p.ignored == show_ignored).cloned().collect());
        let lines = list.into_iter().map(|proposal| {
            let kind = match proposal.kind {
                FoundKind::Docker => ("container", "Docker"),
                FoundKind::System => ("server", "System"),
            };
            let place = format!("{} · {}", host_name(store, &proposal.host_id), kind.1);
            let about = proposal.url.as_deref().map(short_address).unwrap_or_else(|| proposal.about.clone());
            let (name, title) = (proposal.title.clone(), format!("{}: {}", proposal.name, proposal.about));
            let (one, other) = (proposal.clone(), proposal);
            view! {
                <li>
                    <Icon name=kind.0 />
                    <div title=title><strong>{name.clone()}</strong><span>{about}</span><span>{place}</span></div>
                    <button class="bare" disabled=busy aria-label=format!("{} {name}", if show_ignored { "Stop ignoring" } else { "Ignore" })
                        on:click=move |_| ignore(other.clone())>{if show_ignored { "Undo" } else { "Ignore" }}</button>
                    {(!show_ignored).then(|| view! {
                        <button class="quiet" disabled=busy aria-label=format!("Add {name}")
                            on:click=move |_| add(one.clone())>"Add"</button>
                    })}
                </li>
            }
        });
        lines.collect_view()
    };
    view! {
        <Show when=move || { fresh.get() > 0 }>
            <button class="found-notice" on:click=move |_| open.set(true)>
                <Icon name="search" />
                <span>{move || format!("{} found running, not on this page yet", count(fresh.get(), "service", "services"))}</span>
                <Icon name="next" />
            </button>
        </Show>
        <Modal open title="Found on your machines">
            <p>"Adding one is a single click: the machine itself will tell whether it's running."</p>
            <Show when=move || { pages.with(Vec::len) > 1 }>
                <button disabled=busy on:click=add_all>
                    {move || if busy.get() { "Adding…".into() } else { format!("Add the {} with a web page", pages.with(Vec::len)) }}
                </button>
            </Show>
            <ul class="found-list" role="list">{move || lines(false)}</ul>
            <Show when=move || fresh.get() == 0><p>"Nothing left to add."</p></Show>
            <Show when=move || { hidden.get() > 0 }>
                <button class="bare" aria-expanded=move || ignored.get().to_string()
                    on:click=move |_| ignored.update(|on| *on = !*on)>
                    {move || format!("{} {} ignored", if ignored.get() { "Hide" } else { "Show" }, hidden.get())}
                </button>
                <Show when=move || ignored.get()><ul class="found-list" role="list">{move || lines(true)}</ul></Show>
            </Show>
            <div class="actions"><button class="quiet" on:click=move |_| open.set(false)>"Done"</button></div>
        </Modal>
    }
}
