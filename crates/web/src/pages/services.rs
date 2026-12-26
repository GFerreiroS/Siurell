//! Buscador y todos los servicios juntos, cada uno con su máquina.
mod arrange;
mod card;
pub mod groups;
pub mod logic;

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use gloo_timers::future::sleep;
use leptos::{
    ev, html,
    prelude::*,
    task::{spawn_local, spawn_local_scoped_with_cancellation},
};
use serde_json::Value;
use siurell_shared::{Service, ServicePatch, Status, Uptime};
use wasm_bindgen::JsCast;

use self::{
    arrange::Arrange,
    card::CardEditor,
    groups::{GroupEditor, Kind, TagChooser},
    logic::{
        Key, arrange, count, default_section, key, matches, sections, short_address, tag_word, toggle_tag,
        words,
    },
};
use super::{
    found::FoundNotice,
    info::{Fact, InfoPanel, Now, PastValues},
    uptime::{UptimeBar, UptimePanel, percent},
};
use crate::{
    app::InSide,
    icons::{Icon, ServiceIcon, image_url},
    look::{open_site, tab},
    motion::rearrange,
    reach::{NetworkNotice, Reach, Reachability, use_reach},
    store::{Store, use_store},
    ui::{Confirm, Fold, Sheet, unique_id},
};

const VIEW_KEY: &str = "home-view";
/// Secciones plegadas, una por línea.
const FOLDED_KEY: &str = "home-folded";
const UPTIME_REFRESH: Duration = Duration::from_secs(300);

/// Lo que comparten la lista y sus filas.
#[derive(Clone, Copy)]
struct Page {
    query: RwSignal<String>,
    /// Servicio de la ficha, si está abierta y de dónde sale.
    shown: RwSignal<Option<Key>>,
    detail: RwSignal<bool>,
    from: RwSignal<Option<(f64, f64)>>,
    list: NodeRef<html::Div>,
    /// En tarjetas en vez de en lista.
    cards: RwSignal<bool>,
    folded: RwSignal<HashSet<String>>,
    uptime: RwSignal<HashMap<Key, Uptime>>,
}

impl Page {
    /// Abre la ficha desde la fila pulsada.
    fn show(self, ev: &ev::MouseEvent, key: Key) {
        let target = ev.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok());
        let row = target.and_then(|t| t.closest("li").ok().flatten()).map(|li| li.get_bounding_client_rect());
        self.from.set(row.map(|r| (r.left() + r.width() / 2.0, r.top() + r.height() / 2.0)));
        self.shown.set(Some(key));
        self.detail.set(true);
    }
}

#[component]
pub fn Services() -> impl IntoView {
    let store = use_store();
    let loaded = Memo::new(move |_| store.overview.with(Option::is_some));
    view! {
        <h1 class="home-sr">"Services"</h1>
        <Show when=move || loaded.get() fallback=move || view! {
            <Show when=move || store.load_error.with(Option::is_none) fallback=LoadError>
                <p role="status">"Loading services…"</p>
            </Show>
        }>
            <Catalog />
        </Show>
    }
}

/// Falla la carga. Si ya había datos se quedan a la vista.
#[component]
pub fn LoadError() -> impl IntoView {
    let store = use_store();
    view! {
        <div class="home-error" role="alert">
            <p>
                {move || if store.overview.with(Option::is_some) {
                    "The list may be out of date: it couldn't be refreshed. "
                } else {
                    "Services couldn't be loaded. "
                }}
                {move || store.load_error.get()}
            </p>
            <button class="quiet" on:click=move |_| spawn_local(store.refresh())>"Try again"</button>
        </div>
    }
}

fn by_key(all: Vec<Uptime>) -> HashMap<Key, Uptime> {
    all.into_iter().map(|u| ((u.host_id.clone(), u.id.clone()), u)).collect()
}

#[component]
fn Catalog() -> impl IntoView {
    let store = use_store();
    let reach = use_reach();
    let storage = window().local_storage().ok().flatten();
    let cards = RwSignal::new(
        storage.as_ref().and_then(|s| s.get_item(VIEW_KEY).ok().flatten()).as_deref() == Some("cards"),
    );
    let page = Page {
        query: RwSignal::new(String::new()),
        shown: RwSignal::new(None),
        detail: RwSignal::new(false),
        from: RwSignal::new(None),
        list: NodeRef::new(),
        cards,
        folded: RwSignal::new(
            storage
                .and_then(|s| s.get_item(FOLDED_KEY).ok().flatten())
                .map(|text| text.lines().map(Into::into).collect())
                .unwrap_or_default(),
        ),
        uptime: RwSignal::new(by_key(store.last("/uptime").unwrap_or_default())),
    };
    let arranging = RwSignal::new(false);
    spawn_local_scoped_with_cancellation(async move {
        loop {
            // Si falla, se queda lo que había: es un dato secundario.
            if !document().hidden()
                && let Ok(all) = store.get::<Vec<Uptime>>("/uptime").await
            {
                page.uptime.set(by_key(all));
            }
            sleep(UPTIME_REFRESH).await;
        }
    });
    provide_context(page);
    // La elige el buscador de Ctrl+K desde cualquier página.
    Effect::new(move || {
        if let Some(key) = store.sheet.get() {
            store.sheet.set(None);
            page.from.set(None);
            page.shown.set(Some(key));
            page.detail.set(true);
        }
    });
    provide_context(Now::start());
    let query = page.query;
    let terms = Memo::new(move |_| words(&query.read()));
    let searching = Memo::new(move |_| !terms.read().is_empty());

    // Mientras se repite una comprobación vale el resultado anterior.
    let unreachable = Memo::new(move |old: Option<&HashSet<Key>>| {
        with_services(store, |services| {
            services
                .filter(|s| !s.archived && !s.maintenance)
                .filter(|s| match reach.of(s) {
                    Reach::Unreachable => true,
                    Reach::Checking => old.is_some_and(|old| old.contains(&key(s))),
                    _ => false,
                })
                .map(key)
                .collect()
        })
    });

    // Solo se ordena al entrar y al cambiar la búsqueda. Si se moviera sola se pulsaría otro servicio.
    type Asked = (Vec<String>, bool);
    let sorted = Memo::new(move |old: Option<&(Asked, Vec<Key>)>| {
        // También al terminar de ordenarla a mano.
        let asked = (terms.get(), arranging.get());
        let keep = old.filter(|(old, _)| *old == asked).map(|(_, keys)| keys.as_slice());
        let keys = with_services(store, |services| {
            arrange(services.filter(|s| !s.archived), &asked.0, &unreachable.read_untracked(), keep)
        });
        (asked, keys)
    });

    let found = move |archived: bool| -> HashSet<Key> {
        store.overview.with(|o| {
            let Some(o) = o else { return HashSet::new() };
            let host = |s: &Service| o.hosts.iter().find(|h| h.id == s.host_id);
            terms.with(|t| {
                o.services
                    .iter()
                    .filter(|s| s.archived == archived && matches(s, host(s), t))
                    .map(key)
                    .collect()
            })
        })
    };
    let visible = Memo::new(move |_| {
        let found = found(false);
        sorted.with(|(_, order)| order.iter().filter(|k| found.contains(k)).cloned().collect::<Vec<_>>())
    });
    let parts = Memo::new(move |_| {
        with_services(store, |services| {
            let all: HashMap<_, _> = services.map(|s| (key(s), s)).collect();
            let shown = visible.with(|keys| keys.iter().filter_map(|key| all.get(key).copied()).collect());
            let parts = sections(shown).into_iter();
            parts.map(|(title, s)| (title, s.into_iter().map(key).collect())).collect::<Vec<(_, Vec<_>)>>()
        })
    });
    let first = Memo::new(move |_| {
        parts.with(|parts| {
            parts.iter().flat_map(|(_, keys)| keys).find_map(|key| {
                let service = find(store, key)?;
                Some((service.title().to_string(), service.url?, key.clone()))
            })
        })
    });
    let archived = Memo::new(move |_| {
        let found = found(true);
        with_services(store, |services| services.map(key).filter(|k| found.contains(k)).collect::<Vec<_>>())
    });
    let tags = Memo::new(move |_| {
        with_services(store, |services| {
            services.filter(|s| !s.archived).flat_map(|s| s.tags.iter().cloned()).collect::<BTreeSet<_>>()
        })
    });
    // Las redes también filtran, si no van todos por la misma.
    let networks = Memo::new(move |_| {
        let used = with_services(store, |services| {
            services.filter(|s| !s.archived).map(|s| s.network.clone()).collect::<BTreeSet<_>>()
        });
        let used = if used.len() > 1 { used } else { BTreeSet::new() };
        used.into_iter().flatten().filter(|name| !tags.read().contains(name)).collect::<Vec<_>>()
    });
    // La etiqueta que se está cambiando. `None`: una nueva.
    let (editing, edited) = (RwSignal::new(false), RwSignal::new(None::<String>));
    let edit_tag = move |tag: Option<String>| {
        edited.set(tag);
        editing.set(true);
    };
    let empty_hosts = Memo::new(move |_| {
        store.overview.with(|o| {
            o.iter()
                .flat_map(|o| {
                    o.hosts.iter().filter(|h| !o.services.iter().any(|s| !s.archived && s.host_id == h.id))
                })
                .map(|h| (h.id.clone(), h.name.clone()))
                .collect::<Vec<_>>()
        })
    });
    let has_services = Memo::new(move |_| !sorted.read().1.is_empty());

    let results = move || {
        let n = visible.read().len();
        (searching.get() && n > 0).then(|| count(n, "result.", "results."))
    };
    let summary = move || {
        let hosts = store.overview.with(|o| o.as_ref().map_or(0, |o| o.hosts.len()));
        let mut text = format!(
            "{} on {}.",
            count(sorted.read().1.len(), "service", "services"),
            count(hosts - empty_hosts.read().len(), "machine", "machines")
        );
        let lost = unreachable.read().len();
        if lost > 0 {
            text += &format!(" You can't reach {lost}.");
        }
        text
    };

    let set_cards = move |on: bool| {
        if cards.get_untracked() == on {
            return;
        }
        rearrange(move || cards.set(on));
        if let Ok(Some(storage)) = window().local_storage() {
            let _ = storage.set_item(VIEW_KEY, if on { "cards" } else { "list" });
        }
    };

    view! {
        <header class="tools">
            <Show when=move || has_services.get() && !arranging.get()>
                <SearchBox first />
                <button class="bare home-arrange" title="Arrange" aria-label="Arrange services"
                    on:click=move |_| { query.set(String::new()); arranging.set(true); }><Icon name="arrange" /></button>
                <div class="choice" role="group" aria-label="How to show services">
                    <button class="bare" aria-pressed=move || (!cards.get()).to_string()
                        on:click=move |_| set_cards(false)>"List"</button>
                    <button class="bare" aria-pressed=move || cards.get().to_string()
                        on:click=move |_| set_cards(true)>"Cards"</button>
                </div>
            </Show>
            <a class="button round" href="/services/new" title="Add service" aria-label="Add service"><Icon name="plus" /></a>
        </header>
        <InSide>
            <Show when=move || has_services.get() && !arranging.get()>
                <div class="home-tags" role="group" aria-label="Filter by tag">
                    <For each=move || tags.get() key=String::clone let:tag>
                        <Tag tag=tag.clone() attr:title="Right-click to edit" on:contextmenu=move |ev| {
                            ev.prevent_default();
                            edit_tag(Some(tag.clone()));
                        } />
                    </For>
                    <For each=move || networks.get() key=String::clone let:tag><Tag tag /></For>
                    <button class="bare home-tag add" on:click=move |_| edit_tag(None)><Icon name="plus" />"New tag"</button>
                </div>
            </Show>
            <Show when=move || has_services.get()><p class="side-note">{summary}</p></Show>
        </InSide>
        <Show when=move || store.load_error.with(Option::is_some)><LoadError /></Show>
        <Show when=move || !searching.get() && !arranging.get()><FoundNotice /></Show>

        <Show when=move || arranging.get()><Arrange open=arranging /></Show>
        <Show when=move || has_services.get() fallback=move || view! { <Nothing /> }>
            <p class="home-bar" aria-live="polite">
                {results}
                {move || searching.get().then(|| first.get()).flatten().map(|(title, ..)| view! {
                    <span class="home-hint">" Enter opens “"{title}"”."</span>
                })}
            </p>
        </Show>

        <div class="home-list" class:cards=move || cards.get() hidden=arranging node_ref=page.list tabindex="-1">
            <For each=move || parts.get() key=|(title, _)| title.clone() let:((title, _))>
                <Part title parts searching />
            </For>
        </div>

        <Show when=move || searching.get() && has_services.get() && visible.read().is_empty()>
            <div class="home-nothing" role="status">
                <p>{move || if archived.read().is_empty() {
                    format!("No service matches “{}”.", query.read().trim())
                } else {
                    "Only archived services match.".into()
                }}</p>
                <button class="quiet" on:click=move |_| query.set(String::new())>"Clear search"</button>
            </div>
        </Show>
        <Show when=move || !searching.get() && !empty_hosts.read().is_empty()>
            <p class="home-empty-hosts">
                "No services:"
                <For each=move || empty_hosts.get() key=Clone::clone let:((id, name))>
                    <a href=format!("/services/new?host={id}") aria-label=format!("Add a service on {name}")>
                        {name.clone()}<Icon name="plus" />
                    </a>
                </For>
            </p>
        </Show>
        <Show when=move || !archived.read().is_empty()>
            <Archived keys=archived only_result=Signal::derive(move || {
                searching.get() && has_services.get() && visible.read().is_empty()
            }) />
        </Show>
        // Al final: aparece a los pocos segundos y empujaría lo que tenga debajo.
        <NetworkNotice />
        <GroupEditor kind=Kind::Tag open=editing name=edited />
        <Detail />
    }
}

#[component]
fn SearchBox(first: Memo<Option<(String, String, Key)>>) -> impl IntoView {
    let store = use_store();
    let query = expect_context::<Page>().query;
    let input = NodeRef::<html::Input>::new();
    let shortcut = window_event_listener(ev::keydown, move |ev| {
        let writing = ev
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            .is_some_and(|t| t.matches("input, textarea, select, [contenteditable]").unwrap_or(false));
        if ev.key() == "/"
            && !(writing || ev.ctrl_key() || ev.alt_key() || ev.meta_key())
            && let Some(input) = input.get_untracked()
        {
            ev.prevent_default();
            let _ = input.focus();
            input.select();
        }
    });
    on_cleanup(move || shortcut.remove());
    let on_key = move |ev: ev::KeyboardEvent| match ev.key().as_str() {
        "Escape" => query.set(String::new()),
        "Enter" if !query.read_untracked().trim().is_empty() => {
            if let Some((_, url, (host, id))) = first.get_untracked() {
                store.opened(&host, &id);
                open_site(&url);
            }
        }
        _ => {}
    };
    view! {
        <search class="home-search">
            <Icon name="search" />
            <input node_ref=input type="search" aria-label="Search services" aria-keyshortcuts="/"
                placeholder="Search services" autocomplete="off" autocapitalize="none" spellcheck="false"
                enterkeyhint="go" bind:value=query on:keydown=on_key />
            <kbd aria-hidden="true">"/"</kbd>
        </search>
    }
}

/// Aún no hay servicios, o están todos archivados.
#[component]
fn Nothing() -> impl IntoView {
    let store = use_store();
    let all_archived = move || with_services(store, |mut services| services.next().is_some());
    view! {
        <div class="home-nothing">
            <Show when=all_archived fallback=|| view! {
                <h2>"No services yet"</h2>
                <p>"Paste the address of something you run, bring the list from another dashboard, or connect a machine so that it tells what it runs."</p>
            }>
                <h2>"All services are archived"</h2>
                <p>"Restore one or add a new one."</p>
            </Show>
            <div class="actions">
                <a class="button" href="/services/new">"Add service"</a>
                <Show when=move || !all_archived()>
                    <a class="button quiet" href="/services/import">"Add many at once"</a>
                    <a class="button quiet" href="/hosts">"Connect a machine"</a>
                </Show>
            </div>
        </div>
    }
}

/// Botón que pone o quita una etiqueta en la búsqueda.
#[component]
fn Tag(tag: String) -> impl IntoView {
    let query = expect_context::<Page>().query;
    let word = tag_word(&tag);
    let label = format!("#{tag}");
    view! {
        <button class="bare home-tag" aria-pressed=move || words(&query.read()).contains(&word).to_string()
            on:click=move |_| query.update(|q| *q = toggle_tag(q, &tag))>{label}</button>
    }
}

#[component]
fn Part(title: String, parts: Memo<Vec<(String, Vec<Key>)>>, searching: Memo<bool>) -> impl IntoView {
    let page = expect_context::<Page>();
    let name = StoredValue::new(title.clone());
    let keys = Memo::new(move |_| {
        parts.with(|parts| {
            let part = name.with_value(|name| parts.iter().find(|(title, _)| title == name));
            part.map(|(_, keys)| keys.clone()).unwrap_or_default()
        })
    });
    // Al buscar se enseña todo lo que se encuentra.
    let open = Memo::new(move |_| {
        searching.get() || !page.folded.with(|folded| name.with_value(|name| folded.contains(name)))
    });
    let fold = move |_| {
        page.folded.update(|folded| {
            if !folded.remove(&name.get_value()) {
                folded.insert(name.get_value());
            }
        });
        if let Ok(Some(storage)) = window().local_storage() {
            let folded = page.folded.with_untracked(|f| f.iter().cloned().collect::<Vec<_>>().join("\n"));
            let _ = storage.set_item(FOLDED_KEY, &folded);
        }
    };
    view! {
        <section class="home-part">
            <h2>
                <button class="bare" aria-expanded=move || open.get().to_string() on:click=fold>
                    {title}<Icon name="next" />
                    <Show when=move || !open.get()><small>{move || keys.read().len()}</small></Show>
                </button>
            </h2>
            <Fold open>
                // Safari deja de anunciarla como lista al quitarle las viñetas.
                <ul class="group" role="list">
                    <For each=move || keys.get() key=Clone::clone let:key><Row key /></For>
                </ul>
            </Fold>
        </section>
    }
}

/// Las últimas 24 horas de un servicio, al pie de su tarjeta.
#[component]
fn UptimeLine(key: Key) -> impl IntoView {
    let page = expect_context::<Page>();
    let uptime = Memo::new(move |_| page.uptime.with(|all| all.get(&key).cloned()));
    move || {
        let uptime = uptime.get()?;
        let day = uptime.day.map(percent).map(|day| view! {
            <UptimeBar parts=uptime.hours unit="hour" />
            <span title="Up in the last 24 hours">{day}<span class="home-sr">" up in the last 24 hours"</span></span>
        });
        let latency = uptime.latency.map(|ms| view! {
            <span title="Response time">{format!("{ms} ms")}<span class="home-sr">" to answer"</span></span>
        });
        (day.is_some() || latency.is_some()).then(|| view! { <div class="home-uptime">{day}{latency}</div> })
    }
}

#[component]
fn Row(key: Key) -> impl IntoView {
    let store = use_store();
    let reach = use_reach();
    let page = expect_context::<Page>();
    let now = expect_context::<Now>();
    let key = StoredValue::new(key);
    let service = Memo::new(move |_| key.with_value(|key| find(store, key)).unwrap_or_default());
    let host = move || key.with_value(|key| host_name(store, key));
    let title = move || service.with(|s| s.title().to_string());
    let has_url = Memo::new(move |_| service.with(|s| s.url.is_some()));
    let show = move |ev: ev::MouseEvent| page.show(&ev, key.get_value());
    let facts = Memo::new(move |_| {
        service
            .with(|s| s.info.as_ref().map(|info| now.highlights(info, s.card.as_deref())).unwrap_or_default())
    });
    // Sin datos, la tarjeta dice al menos qué es o a dónde lleva.
    let about = Memo::new(move |_| {
        service.with(|s| s.description.clone().or_else(|| s.url.as_deref().map(short_address)))
    });
    let name = move || {
        let star = service.with(|s| s.favorite).then(|| view! { <Icon name="star" /> });
        (title(), star)
    };

    view! {
        <li class:behind=move || !has_url.get() data-menu=key.with_value(open_key)>
            <div class="home-row">
                {service_icon(service)}
                <div class="home-name">
                    {move || match service.with(|s| s.url.clone()) {
                        Some(url) => view! {
                            <a class="home-open" href=url target=tab() rel="noopener noreferrer"
                                data-open=key.with_value(open_key)><span>{name}</span></a>
                        }.into_any(),
                        // No hay nada que abrir: enseña su ficha.
                        None => view! {
                            <button class="home-open" aria-haspopup="dialog" on:click=show><span>{name}</span></button>
                        }.into_any(),
                    }}
                    <div class="home-where">
                        {move || service.with(|s| state(reach, s)).map(|state| view! { <StateLabel state /> })}
                        <span title=host>{host}</span>
                    </div>
                </div>
                <div class="home-fact">
                    {move || facts.with(|f| f.first().cloned()).map(|fact| view! { <b class=fact.level>{fact.text}</b>{fact.name} })}
                </div>
                {move || if has_url.get() {
                    view! {
                        <button class="bare home-info" title="Details" aria-haspopup="dialog"
                            aria-label=move || format!("Details of {}", title()) on:click=show><Icon name="info" /></button>
                    }.into_any()
                } else {
                    view! { <span class="home-go"><Icon name="next" /></span> }.into_any()
                }}
                <Show when=move || page.cards.get()><Facts facts about /><UptimeLine key=key.get_value() /></Show>
            </div>
        </li>
    }
}

/// La ficha del servicio elegido, encima de la lista.
#[component]
fn Detail() -> impl IntoView {
    let page = expect_context::<Page>();
    let title = StoredValue::new(unique_id("ficha"));
    view! {
        <Sheet open=page.detail labelled_by=title.get_value() from=page.from light=true>
            {move || page.shown.get().map(|key| view! { <DetailBody key title=title.get_value() /> })}
        </Sheet>
    }
}

#[component]
fn DetailBody(
    key: Key,
    /// Identificador que lleva el título.
    title: String,
) -> impl IntoView {
    let store = use_store();
    let reach = use_reach();
    let page = expect_context::<Page>();
    let key = StoredValue::new(key);
    // Al archivarlo o borrarlo, la hoja se va con lo último que enseñaba.
    let service = Memo::new(move |old: Option<&Service>| {
        key.with_value(|key| find(store, key)).or_else(|| old.cloned()).unwrap_or_default()
    });
    let host = move || key.with_value(|key| host_name(store, key));
    let info = Memo::new(move |_| service.with(|s| s.info.clone()));
    let info_at = move || service.with(|s| s.info_at.clone());
    let favorite = Memo::new(move |_| service.with(|s| s.favorite));
    let latency = Memo::new(move |_| {
        let ms = page.uptime.with(|all| key.with_value(|key| all.get(key).and_then(|u| u.latency)));
        ms.map_or(Value::Null, |ms| format!("{ms} ms").into())
    });

    let toggle_favorite = move |_| {
        let patch = ServicePatch { favorite: Some(!favorite.get_untracked()), ..Default::default() };
        set(store, key.get_value(), patch);
    };
    let archive = move |_| {
        page.detail.set(false);
        // La fila va a desaparecer: el foco pasa a la lista, sin mover la página.
        if let Some(list) = page.list.get_untracked() {
            let scroll = window().scroll_y().unwrap_or_default();
            let _ = list.focus();
            window().scroll_to_with_x_and_y(0.0, scroll);
        }
        archive(store, key.get_value());
    };
    let tagging = RwSignal::new(false);
    let external = |name: &'static str, url: String| {
        view! { <a class="button quiet" href=url target="_blank" rel="noopener noreferrer">{name}</a> }
    };
    let facts = move || {
        service.with(|s| {
            let lines = [
                ("Address", s.url.as_deref().map(short_address)),
                ("Network", s.network.clone()),
                ("Version", s.version.clone()),
            ];
            let lines =
                lines.into_iter().filter_map(|(name, text)| Some(view! { <dt>{name}</dt><dd>{text?}</dd> }));
            lines.collect_view()
        })
    };

    view! {
        <div class="detail" class:behind=move || service.with(|s| s.url.is_none())>
            <header>
                {service_icon(service)}
                <div>
                    <h2 id=title>{move || service.with(|s| s.title().to_string())}</h2>
                    {move || service.with(|s| state(reach, s)).map(|state| view! { <StateLabel state /> })}
                </div>
                <button class="quiet round" aria-label="Close" on:click=move |_| page.detail.set(false)>
                    <Icon name="close" />
                </button>
            </header>
            {move || service.with(|s| s.description.clone()).map(|text| view! { <p>{text}</p> })}
            {move || service.with(|s| state(reach, s)).filter(|s| s.class != "ok").map(|s| view! { <p class="why">{s.why}</p> })}
            {move || service.with(|s| s.url.clone()).map(|url| view! {
                <a class="button" href=url target=tab() rel="noopener noreferrer"
                    data-open=key.with_value(open_key)>"Open"</a>
            })}
            <InfoPanel history=format!("{}/history", key.with_value(edit_url)) info at=Signal::derive(info_at) />
            {move || page.uptime.with(|all| key.with_value(|key| all.get(key).cloned())).filter(|u| u.day.is_some())
                .map(|uptime| view! { <UptimePanel uptime /> })}
            <Show when=move || latency.with(|ms| !ms.is_null())>
                <section class="response" aria-label="Response time">
                    <p><span>"Response time"</span><b>{move || latency.with(|ms| ms.as_str().map(String::from))}</b></p>
                    <PastValues url=format!("{}/latency", key.with_value(edit_url)) field="/latency".into()
                        title="Response time".into() value=latency />
                </section>
            </Show>
            <Show when=move || service.with(|s| s.info.is_some())>
                <CardEditor key=key.get_value() service />
            </Show>
            <Show when=move || service.with(|s| s.url.is_none() && s.info.is_none())>
                <p>"It has no web page to open and hasn't sent any data yet."</p>
            </Show>
            <dl><dt>"Machine"</dt><dd>{host}</dd>{facts}</dl>
            <div class="home-tags">
                <For each=move || service.with(|s| s.tags.clone()) key=String::clone let:tag>
                    <Tag tag on:click=move |_| page.detail.set(false) />
                </For>
                <button class="bare home-tag add" aria-expanded=move || tagging.get().to_string()
                    on:click=move |_| tagging.update(|on| *on = !*on)><Icon name="tag" />"Tags"</button>
            </div>
            <Fold open=tagging><TagChooser key=key.get_value() /></Fold>
            <div class="actions">
                <button class="quiet" aria-pressed=move || favorite.get().to_string() on:click=toggle_favorite>
                    <Icon name="star" />"Favorite"
                </button>
                <a class="button quiet" href=key.with_value(edit_url)>"Edit"</a>
                {move || service.with(|s| s.docs_url.clone()).map(|url| external("Documentation", url))}
                {move || service.with(|s| s.repository.clone())
                    .map(|repo| external("Repository", format!("https://github.com/{repo}")))}
                <button class="quiet" on:click=archive>"Archive"</button>
            </div>
        </div>
    }
}

/// Solo se repinta si cambia: si no, la imagen parpadearía con cada aviso del servicio.
pub fn service_icon(service: Memo<Service>) -> impl IntoView {
    let icon = Memo::new(move |_| service.with(|s| (s.title().to_string(), s.icon.clone(), image_url(s))));
    move || {
        let (name, icon, image) = icon.get();
        view! { <ServiceIcon name icon image /> }
    }
}

/// Los datos que una tarjeta enseña sin abrirla.
#[component]
fn Facts(facts: Memo<Vec<Fact>>, about: Memo<Option<String>>) -> impl IntoView {
    let lines = move || {
        let facts = facts.get();
        if facts.is_empty() {
            return about.get().map(|text| view! { <p class="home-about">{text}</p> }.into_any());
        }
        let lines = facts.into_iter().map(|Fact { name, text, level }| {
            // Un texto largo no cabe en media tarjeta.
            let long = text.chars().count() > 18;
            view! { <div class:long=long><dt>{name}</dt><dd class=level>{text}</dd></div> }
        });
        Some(view! { <dl class="home-facts">{lines.collect_view()}</dl> }.into_any())
    };
    lines.into_any()
}

#[component]
fn Archived(
    keys: Memo<Vec<Key>>,
    /// La búsqueda no encuentra nada más: se enseñan sin tener que pulsar.
    only_result: Signal<bool>,
) -> impl IntoView {
    let store = use_store();
    let open = RwSignal::new(false);
    let toggle = NodeRef::<html::Button>::new();
    let restore = move |key: Key| {
        spawn_local(async move {
            let patch = ServicePatch { archived: Some(false), ..Default::default() };
            if let Some(toggle) = toggle.get_untracked() {
                let _ = toggle.focus();
            }
            if save(store, &key, &patch).await {
                store.notify("Service restored.");
            }
        });
    };
    // Lo que se va a borrar: uno, o todos.
    let doomed = RwSignal::new(Vec::<Key>::new());
    let confirm = RwSignal::new(false);
    let ask = move |keys: Vec<Key>| {
        doomed.set(keys);
        confirm.set(true);
    };
    let delete = move |()| {
        spawn_local(async move {
            let all = doomed.get_untracked();
            let mut deleted = 0;
            for key in &all {
                match store.delete(&edit_url(key)).await {
                    Ok(()) => deleted += 1,
                    Err(err) => {
                        store.notify_error(&err);
                        break;
                    }
                }
            }
            if deleted == all.len() {
                store.notify(format!("{} deleted", count(deleted, "service", "services")));
            }
            store.refresh().await;
        });
    };
    let row = move |key: Key| {
        move || {
            let key = key.clone();
            let service = find(store, &key)?;
            let title = service.title().to_string();
            let host = host_name(store, &key);
            Some(view! {
                <li>
                    <a href=edit_url(&key)>{title.clone()}</a>
                    <span>{host}</span>
                    <button class="bare" aria-label=format!("Restore {title}")
                        on:click={ let key = key.clone(); move |_| restore(key.clone()) }>"Restore"</button>
                    <button class="bare danger" aria-label=format!("Delete {title}")
                        on:click=move |_| ask(vec![key.clone()])>"Delete"</button>
                </li>
            })
        }
    };
    view! {
        <section class="home-archived" aria-label="Archived services">
            <Show when=move || !only_result.get()>
                <button class="bare" node_ref=toggle aria-expanded=move || open.get().to_string()
                    on:click=move |_| open.update(|open| *open = !*open)>
                    {move || {
                        let n = count(keys.read().len(), "archived", "archived");
                        if open.get() { format!("Hide {n}") } else { format!("Show {n}") }
                    }}
                </button>
            </Show>
            <button class="bare danger" on:click=move |_| ask(keys.get_untracked())>"Delete all archived"</button>
            <Fold open=Signal::derive(move || open.get() || only_result.get())>
                <ul class="group" role="list"><For each=move || keys.get() key=Clone::clone children=row /></ul>
            </Fold>
            <Confirm open=confirm action="Delete" on_confirm=delete
                title=Signal::derive(move || format!("Delete {}", count(doomed.read().len(), "service", "services")))
                message=Signal::derive(move || {
                    let names = doomed.with(|keys| {
                        let names = keys.iter().filter_map(|key| Some(find(store, key)?.title().to_string()));
                        names.collect::<Vec<_>>().join(", ")
                    });
                    format!("{names}. Their history goes too, and it can't be undone. One that registers itself \
                        comes back if its machine is still sending it.")
                }) />
        </section>
    }
}

/// Cómo está un servicio, en dos palabras.
#[derive(Clone)]
struct State {
    /// `ok`, `bad`, `lost` o nada.
    class: &'static str,
    label: &'static str,
    why: String,
}

#[component]
fn StateLabel(state: State) -> impl IntoView {
    let why = state.why.clone();
    view! {
        <span class=format!("home-state {}", state.class) title=state.why>
            {state.label}<span class="home-sr">". "{why}</span>
        </span>
    }
}

/// Junta lo que ve este navegador y lo que dice el propio servicio: gana lo peor. Reactivo.
fn state(reach: Reachability, service: &Service) -> Option<State> {
    let seen = describe(reach.of(service), service.maintenance).map(|(class, label)| State {
        class,
        label,
        why: reach.explain(service),
    });
    let own = signal(service).filter(|_| !service.maintenance).map(|(class, label)| State {
        class,
        label,
        why: "Reported by the service itself.".into(),
    });
    let all: Vec<_> = seen.into_iter().chain(own).collect();
    let worst = ["lost", "bad", "ok", ""].iter().find_map(|class| all.iter().find(|s| s.class == *class));
    worst.cloned()
}

/// Clase y texto corto. `None` si no hay nada que decir. La explicación la da `Reachability::explain`.
fn describe(reach: Reach, maintenance: bool) -> Option<(&'static str, &'static str)> {
    Some(match reach {
        Reach::Reachable if maintenance => ("ok", "Maintenance, reachable"),
        _ if maintenance => ("", "Maintenance"),
        Reach::NoUrl => return None,
        // Tan corto como «No llegas»: si una línea más o menos cambia la altura de la fila, la lista se mueve.
        Reach::Checking => ("", "Checking"),
        Reach::Reachable => ("ok", "Reachable"),
        Reach::Unreachable => ("lost", "Unreachable"),
        Reach::Unverifiable => ("", "Can't check"),
    })
}

/// Lo que el propio servicio dice de sí mismo con el autorregistro.
fn signal(service: &Service) -> Option<(&'static str, &'static str)> {
    match service.status {
        Status::Unknown => None,
        Status::Online => Some(("ok", "Running")),
        Status::Degraded => Some(("bad", "Degraded")),
        Status::Offline => Some(("lost", "Down")),
        // Sin web no hay otra forma de saber si sigue vivo.
        Status::Stale if service.url.is_none() => Some(("lost", "No signal")),
        Status::Stale => Some(("", "No signal")),
    }
}

/// Con esto en un enlace se cuenta cada vez que se abre (`count_opens` en `app.rs`).
pub fn open_key((host, id): &Key) -> String {
    format!("{host}/{id}")
}

pub fn edit_url((host, id): &Key) -> String {
    format!("/services/{host}/{id}")
}

/// Reactivo.
pub fn with_services<T>(store: Store, f: impl FnOnce(std::slice::Iter<Service>) -> T) -> T {
    store.overview.with(|o| f(o.as_ref().map_or(&[][..], |o| &o.services).iter()))
}

/// Reactivo.
pub fn find(store: Store, (host, id): &Key) -> Option<Service> {
    with_services(store, |mut services| services.find(|s| s.host_id == *host && s.id == *id).cloned())
}

/// Nombre de la máquina de un servicio. Reactivo.
pub fn host_name(store: Store, (host, _): &Key) -> Option<String> {
    store.overview.with(|o| o.iter().flat_map(|o| &o.hosts).find(|h| h.id == *host).map(|h| h.name.clone()))
}

/// Lo que se cambia sin pasar por el formulario.
fn apply(service: &mut Service, patch: &ServicePatch) {
    let ServicePatch { alias, section, tags, favorite, archived, maintenance, off_home, .. } = patch.clone();
    service.alias = alias.unwrap_or(service.alias.take());
    service.section = section.unwrap_or(service.section.take());
    service.tags = tags.unwrap_or(std::mem::take(&mut service.tags));
    service.favorite = favorite.unwrap_or(service.favorite);
    service.archived = archived.unwrap_or(service.archived);
    service.maintenance = maintenance.unwrap_or(service.maintenance);
    service.off_home = off_home.unwrap_or(service.off_home);
}

/// Se ve al momento; si no se puede guardar, avisa y vuelve a como estaba.
pub async fn change(store: Store, key: Key, patch: ServicePatch) -> bool {
    let Some(before) = untrack(|| find(store, &key)) else { return false };
    edit(store, &key, |s| apply(s, &patch));
    let saved = save(store, &key, &patch).await;
    if !saved {
        edit(store, &key, |s| *s = before);
    }
    saved
}

/// Sin esperar a que acabe.
pub fn set(store: Store, key: Key, patch: ServicePatch) {
    spawn_local(async move {
        change(store, key, patch).await;
    });
}

/// Lo hace, y deja un botón para volver atrás.
fn with_undo(store: Store, key: Key, text: String, patch: ServicePatch, back: ServicePatch) {
    let change = move |key: Key, patch: ServicePatch| {
        rearrange(move || set(store, key, patch));
    };
    change(key.clone(), patch);
    store.notify_undo(text, Arc::new(move || change(key.clone(), back.clone())));
}

pub fn archive(store: Store, key: Key) {
    let Some(service) = untrack(|| find(store, &key)) else { return };
    let patch = |archived| ServicePatch { archived: Some(archived), ..Default::default() };
    with_undo(store, key, format!("“{}” archived", service.title()), patch(true), patch(false));
}

/// Lo quita de los más usados del inicio, por mucho que se abra.
pub fn hide_from_home(store: Store, key: Key) {
    let Some(service) = untrack(|| find(store, &key)) else { return };
    let patch = |off_home| ServicePatch { off_home: Some(off_home), ..Default::default() };
    with_undo(store, key, format!("“{}” won't show on Home", service.title()), patch(true), patch(false));
}

/// Cambia un servicio solo en la página.
fn edit(store: Store, (host, id): &Key, change: impl FnOnce(&mut Service)) {
    store.overview.update(|o| {
        let mut services = o.iter_mut().flat_map(|o| &mut o.services);
        if let Some(service) = services.find(|s| s.host_id == *host && s.id == *id) {
            change(service);
        }
    });
}

/// Guarda en el servidor y deja en la página lo que ha respondido. Si falla, avisa.
async fn save(store: Store, key: &Key, patch: &ServicePatch) -> bool {
    match store.patch::<Service>(&edit_url(key), patch).await {
        Ok(saved) => {
            edit(store, key, |s| *s = saved);
            true
        }
        Err(err) => {
            store.notify_error(&err);
            false
        }
    }
}
