//! Buscador que sale con Ctrl+K en cualquier página: escribir, Intro y listo.
use leptos::{ev, html, prelude::*};
use leptos_router::{NavigateOptions, hooks::use_navigate};
use siurell_shared::{Host, SearchEngine, Service, fold, theme::Launcher};
use wasm_bindgen::JsCast;
use web_sys::{HtmlElement, ScrollIntoViewOptions, ScrollLogicalPosition};

use crate::{
    icons::{Icon, ServiceIcon, image_url},
    look::{Look, open_site, use_look},
    pages::services::logic::{matches, rank, words},
    store::{Store, use_store},
    ui::unique_id,
};

/// Lo último que se ha abierto, uno por línea.
const RECENT_KEY: &str = "palette-recent";
const MAX_RECENT: usize = 6;
const MAX_SHOWN: usize = 9;
/// En el menú Inicio, sin nada escrito.
const START_SERVICES: usize = 8;
const START_PAGES: usize = 7;
/// A pantalla completa.
const GRID_SHOWN: usize = 60;
const PAGES: &[(&str, &str, &str)] = &[
    ("Home", "/", "home"),
    ("Services", "/services", "grid"),
    ("Machines", "/hosts", "server"),
    ("Activity", "/activity", "activity"),
    ("Settings", "/settings", "sliders"),
    ("GitHub", "/github", "git-branch"),
    ("This server", "/system", "cpu"),
    ("Software", "/system/software", "cpu"),
    ("API", "/api", "code"),
    ("Add service", "/services/new", "plus"),
    ("Add many services", "/services/import", "plus"),
    ("Look and themes", "/settings/look", "image"),
    ("Tags and sections", "/settings/services", "tag"),
    ("Discord alerts", "/settings/alerts", "bell"),
    ("Machine keys and password", "/settings/access", "key"),
];

#[derive(Clone, Debug, PartialEq)]
enum Target {
    /// Se abre en otra pestaña.
    Site(String),
    /// En el buscador que se haya elegido.
    Web(String),
    Page(String),
    /// Sin web: se enseña su ficha.
    Sheet(String, String),
}

#[derive(Clone, PartialEq)]
struct Entry {
    /// Para recordar lo último.
    id: String,
    title: String,
    about: String,
    target: Target,
    picture: Picture,
}

#[derive(Clone, PartialEq)]
enum Picture {
    Icon(&'static str),
    Service { icon: Option<String>, image: Option<String> },
}

fn service_entry(service: &Service, host: Option<&Host>) -> Entry {
    let (host_id, id) = (service.host_id.clone(), service.id.clone());
    Entry {
        id: format!("s {host_id}/{id}"),
        title: service.title().into(),
        about: host.map_or_else(String::new, |h| h.name.clone()),
        target: service.url.clone().map_or(Target::Sheet(host_id, id), Target::Site),
        picture: Picture::Service { icon: service.icon.clone(), image: image_url(service) },
    }
}

fn page_entry((name, path, icon): (&str, &str, &'static str)) -> Entry {
    Entry {
        id: format!("p {path}"),
        title: name.into(),
        about: "Page".into(),
        target: Target::Page(path.into()),
        picture: Picture::Icon(icon),
    }
}

/// Lo que hay que enseñar, lo más probable primero.
fn find(query: &str, services: &[Service], hosts: &[Host], recent: &[String], most: usize) -> Vec<Entry> {
    let terms = words(query);
    let mut found: Vec<(u8, Entry)> = Vec::new();
    for service in services.iter().filter(|s| !s.archived) {
        let host = hosts.iter().find(|h| h.id == service.host_id);
        if matches(service, host, &terms) {
            found.push((rank(service, &terms), service_entry(service, host)));
        }
    }
    let named = |name: &str| {
        let name = fold(name);
        let place = |term: &String| name.split_whitespace().any(|word| word.starts_with(term.as_str()));
        terms.iter().all(place).then(|| if name == terms.join(" ") { 0 } else { 1 })
    };
    for host in hosts {
        let entry = || Entry {
            id: format!("h {}", host.id),
            title: host.name.clone(),
            about: "Machine".into(),
            target: Target::Page(format!("/hosts/{}", host.id)),
            picture: Picture::Icon("server"),
        };
        found.extend(named(&host.name).map(|rank| (rank, entry())));
    }
    for (name, path, icon) in PAGES {
        found.extend(named(name).map(|rank| (rank, page_entry((name, path, icon)))));
    }
    // A igualdad: lo último abierto, y lo que se puede abrir antes que lo de fondo.
    found.sort_by_key(|(rank, entry)| {
        let last = recent.iter().position(|id| *id == entry.id).unwrap_or(usize::MAX);
        let behind = matches!(entry.target, Target::Sheet(..));
        (if terms.is_empty() { 0 } else { *rank }, last, behind)
    });
    found.into_iter().map(|(_, entry)| entry).take(most).collect()
}

/// Lo que más se abre, y las páginas: un menú, que cada vez está igual.
fn browse(services: &[Service], hosts: &[Host], most: usize) -> Vec<Entry> {
    let mut open: Vec<_> = services.iter().filter(|s| !s.archived && s.url.is_some()).collect();
    open.sort_by_cached_key(|s| (std::cmp::Reverse(s.opens), !s.favorite, s.title().to_lowercase()));
    let entry = |s: &Service| service_entry(s, hosts.iter().find(|h| h.id == s.host_id));
    let services = open.into_iter().take(most).map(entry);
    services.chain(PAGES.iter().take(START_PAGES).map(|page| page_entry(*page))).collect()
}

/// Cuando no hay nada aquí con ese nombre.
fn web_entry(query: &str, engine: SearchEngine) -> Entry {
    Entry {
        id: "web".into(),
        title: query.into(),
        about: format!("Search {}", engine.name()),
        target: Target::Web(query.into()),
        picture: Picture::Icon("search"),
    }
}

/// En la misma pestaña, como la página de inicio de cualquier navegador.
pub fn search_web(query: &str, engine: SearchEngine) {
    let query = String::from(js_sys::encode_uri_component(query));
    let _ = window().location().assign(&format!("{}{query}", engine.url()));
}

fn read_recent() -> Vec<String> {
    let saved = window().local_storage().ok().flatten().and_then(|s| s.get_item(RECENT_KEY).ok().flatten());
    saved.map(|text| text.lines().map(Into::into).collect()).unwrap_or_default()
}

fn save_recent(id: &str) {
    let mut recent = read_recent();
    recent.retain(|old| old != id);
    recent.insert(0, id.into());
    recent.truncate(MAX_RECENT);
    if let Ok(Some(storage)) = window().local_storage() {
        let _ = storage.set_item(RECENT_KEY, &recent.join("\n"));
    }
}

/// Está en la barra: con teclado basta el atajo, pero así se descubre.
#[component]
pub fn PaletteButton(open: RwSignal<bool>) -> impl IntoView {
    let mac = window().navigator().platform().is_ok_and(|p| p.starts_with("Mac") || p.starts_with("iP"));
    view! {
        <button class="wide palette-button" aria-label="Go to" aria-haspopup="dialog" aria-keyshortcuts="Control+K"
            on:click=move |_| open.set(true)>
            <Icon name="search" /><kbd>{if mac { "⌘K" } else { "Ctrl K" }}</kbd>
        </button>
    }
}

#[component]
pub fn Palette(open: RwSignal<bool>) -> impl IntoView {
    let store = use_store();
    let shortcut = window_event_listener(ev::keydown, move |ev| {
        let key = ev.key();
        if key.eq_ignore_ascii_case("k")
            && (ev.ctrl_key() || ev.meta_key())
            && !ev.alt_key()
            && !ev.shift_key()
        {
            // El navegador se llevaría el foco a su barra de búsqueda.
            ev.prevent_default();
            open.update(|open| *open = !*open);
        }
    });
    on_cleanup(move || shortcut.remove());
    view! { <Show when=move || open.get()><Panel open store /></Show> }
}

#[component]
fn Panel(open: RwSignal<bool>, store: Store) -> impl IntoView {
    let (engine, kind) = use_look().untracked(|look| (look.search, look.launcher()));
    let dialog = NodeRef::<html::Dialog>::new();
    let query = RwSignal::new(String::new());
    let chosen = RwSignal::new(0_usize);
    let recent = StoredValue::new(read_recent());
    let navigate = StoredValue::new_local(use_navigate());
    let list = unique_id("palette");
    let option = {
        let list = list.clone();
        move |i: usize| format!("{list}-{i}")
    };
    let entries = Memo::new(move |_| {
        store.overview.with(|o| {
            let (services, hosts) = o.as_ref().map_or((&[][..], &[][..]), |o| (&o.services, &o.hosts));
            let query = query.read();
            let most = if kind == Launcher::Grid { GRID_SHOWN } else { MAX_SHOWN };
            let mut found = match kind {
                Launcher::Start | Launcher::Side if query.trim().is_empty() => {
                    browse(services, hosts, START_SERVICES)
                }
                Launcher::Grid if query.trim().is_empty() => browse(services, hosts, most),
                _ => recent.with_value(|recent| find(&query, services, hosts, recent, most)),
            };
            // El servidor ya sale como página.
            if let Some(own) = o.as_ref().and_then(|o| o.own_host.as_ref()) {
                found.retain(|entry| entry.id != format!("h {own}"));
            }
            if !o.as_ref().is_some_and(|o| o.appliance) {
                found.retain(|entry| entry.target != Target::Page("/system/software".into()));
            }
            if store.demo() {
                found.retain(|entry| entry.target != Target::Page("/system".into()));
            }
            if found.is_empty() && !query.trim().is_empty() {
                found.push(web_entry(query.trim(), engine));
            }
            found
        })
    });
    Effect::new(move || {
        if let Some(dialog) = dialog.get()
            && !dialog.open()
        {
            if kind == Launcher::Start {
                anchor(&dialog);
            }
            drop(dialog.show_modal());
        }
    });
    let run = move |entry: Entry| {
        if entry.id != "web" {
            save_recent(&entry.id);
        }
        // Antes de cambiar de página: al cerrarse, el navegador devuelve el foco.
        open.set(false);
        let go = |path: &str| navigate.with_value(|navigate| navigate(path, NavigateOptions::default()));
        match entry.target {
            Target::Site(url) => {
                if let Some((host, id)) = entry.id.strip_prefix("s ").and_then(|key| key.split_once('/')) {
                    store.opened(host, id);
                }
                open_site(&url);
            }
            Target::Web(query) => search_web(&query, engine),
            Target::Page(path) => go(&path),
            Target::Sheet(host, id) => {
                store.sheet.set(Some((host, id)));
                go("/services");
            }
        }
    };
    let on_key = move |ev: ev::KeyboardEvent| {
        let total = entries.with_untracked(Vec::len).max(1);
        let down = if kind == Launcher::Grid { dialog.get_untracked().map_or(1, |d| columns(&d)) } else { 1 };
        // Escribiendo, de lado se mueve el cursor. Al final de lo escrito ya no hay a dónde.
        let sideways = matches!(kind, Launcher::Grid | Launcher::Strip);
        let step = match ev.key().as_str() {
            "ArrowDown" if chosen.get_untracked() + down < total || down == 1 => down,
            "ArrowUp" if chosen.get_untracked() >= down || down == 1 => total - down,
            "ArrowRight" if sideways => 1,
            "ArrowLeft" if sideways => total - 1,
            // Con un teclado de letras compuestas, Intro solo acaba la palabra.
            "Enter" if !ev.is_composing() => {
                ev.prevent_default();
                if let Some(entry) = entries.with_untracked(|all| all.get(chosen.get_untracked()).cloned()) {
                    run(entry);
                }
                return;
            }
            _ => return,
        };
        ev.prevent_default();
        chosen.update(|at| *at = (*at + step) % total);
        request_animation_frame(move || {
            let chosen =
                dialog.get_untracked().and_then(|d| d.query_selector("[aria-selected=true]").ok()?);
            if let Some(chosen) = chosen {
                let options = ScrollIntoViewOptions::new();
                options.set_block(ScrollLogicalPosition::Nearest);
                chosen.scroll_into_view_with_scroll_into_view_options(&options);
            }
        });
    };
    let outside = move |ev: ev::MouseEvent| {
        let itself = dialog.get_untracked().is_some_and(|dialog| {
            ev.target().is_some_and(|target| target == *dialog.unchecked_ref::<web_sys::EventTarget>())
        });
        if itself {
            open.set(false);
        }
    };
    let (option_id, option_active) = (option.clone(), option);
    let rows = move || {
        let all = entries.get();
        // Donde acaban los servicios y empiezan las páginas.
        let apart = all
            .iter()
            .position(|entry| entry.id.starts_with("p "))
            .filter(|_| query.with_untracked(|query| query.trim().is_empty()));
        let rows = all.into_iter().enumerate().map(|(i, entry)| {
            let picture = match entry.picture.clone() {
                Picture::Icon(name) => {
                    view! { <span class="service-icon plain"><Icon name /></span> }.into_any()
                }
                Picture::Service { icon, image } => {
                    view! { <ServiceIcon name=entry.title.clone() icon image /> }.into_any()
                }
            };
            let away = matches!(entry.target, Target::Site(_));
            let (title, about) = (entry.title.clone(), entry.about.clone());
            view! {
                <li id=option_id(i) role="option" class:apart=apart == Some(i) aria-selected=move || (chosen.get() == i).to_string()
                    on:pointermove=move |_| if chosen.get_untracked() != i { chosen.set(i) }
                    on:click=move |_| run(entry.clone())>
                    {picture}<strong>{title}</strong><span>{about}</span>
                    {away.then(|| view! { <Icon name="away" /> })}
                </li>
            }
        });
        rows.collect_view()
    };
    let class = match kind {
        Launcher::Center => "palette as-center",
        Launcher::Start => "palette as-start",
        Launcher::Strip => "palette as-strip",
        Launcher::Grid => "palette as-grid",
        Launcher::Side => "palette as-side",
    };
    let band = (kind == Launcher::Start).then(|| {
        view! { <p class="palette-band" aria-hidden="true">{use_look().untracked(Look::name_of)}</p> }
    });
    view! {
        <dialog class=class node_ref=dialog aria-label="Go to" on:close=move |_| open.set(false) on:click=outside>
            <div>
                <Icon name="search" />
                <input type="text" role="combobox" aria-label="Go to a service, a machine or a page"
                    aria-expanded="true" aria-controls=list.clone() aria-autocomplete="list"
                    aria-activedescendant=move || option_active(chosen.get())
                    placeholder=format!("Go to, or search {}…", engine.name()) autocomplete="off" autocapitalize="none" spellcheck="false" autofocus
                    prop:value=query
                    on:input:target=move |ev| { chosen.set(0); query.set(ev.target().value()); }
                    on:keydown=on_key />
            </div>
            {band}
            <ul id=list role="listbox" aria-label="Results">{rows}</ul>
        </dialog>
    }
}

/// El menú Inicio sale pegado al botón que lo abre, hacia donde haya sitio.
fn anchor(dialog: &web_sys::HtmlDialogElement) {
    let Ok(Some(button)) = document().query_selector(".palette-button") else { return };
    let button = button.get_bounding_client_rect();
    let size = |size: Result<wasm_bindgen::JsValue, _>| size.ok().and_then(|v| v.as_f64()).unwrap_or(0.0);
    let (width, height) = (size(window().inner_width()), size(window().inner_height()));
    // En el móvil no está: sale arriba, como el normal.
    if button.width() == 0.0 {
        return drop(dialog.class_list().replace("as-start", "as-center"));
    }
    let style = HtmlElement::style(dialog);
    let place = |side: &str, at: f64| drop(style.set_property(side, &format!("{at}px")));
    let up = button.top() + button.height() / 2.0 > height / 2.0;
    let left = button.left() + button.width() / 2.0 > width / 2.0;
    // En una columna estrecha sale al lado; si no, encima o debajo.
    if up {
        place("bottom", height - button.top() + 4.0)
    } else {
        place("top", button.bottom() + 4.0)
    }
    if left {
        place("right", (width - button.right()).max(4.0))
    } else {
        place("left", button.left().max(4.0))
    }
    let origin = format!("{} {}", if left { "100%" } else { "0" }, if up { "100%" } else { "0" });
    drop(style.set_property("transform-origin", &origin));
    drop(dialog.class_list().toggle_with_force("upwards", up));
}

/// Cuántos caben en una fila.
fn columns(dialog: &web_sys::HtmlDialogElement) -> usize {
    let Ok(rows) = dialog.query_selector_all("li") else { return 1 };
    let top = |i| rows.get(i).and_then(|row| row.dyn_into::<HtmlElement>().ok()).map(|row| row.offset_top());
    let first = top(0);
    (0..rows.length()).take_while(|i| top(*i) == first).count().max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encuentra_lo_mas_probable() {
        let service = |id: &str, url: bool| Service {
            host_id: "orion".into(),
            id: id.into(),
            name: id.into(),
            url: url.then(|| format!("http://orion/{id}")),
            ..Default::default()
        };
        let services = [
            service("Bot", false),
            service("Cloudreve", true),
            Service { description: Some("sets up things".into()), ..service("Seafile", true) },
            Service { archived: true, ..service("Cloud vieja", true) },
        ];
        let hosts = [Host { id: "orion".into(), name: "Orion".into(), ..Default::default() }];
        let titles = |query: &str, recent: &[String]| -> Vec<String> {
            find(query, &services, &hosts, recent, MAX_SHOWN).into_iter().map(|e| e.title).collect()
        };
        assert_eq!(titles("clou", &[]), ["Cloudreve"]);
        // La máquina, antes que los servicios que solo están en ella.
        assert_eq!(titles("orion", &[])[0], "Orion");
        assert_eq!(titles("set", &[]), ["Settings", "Seafile"]);
        assert_eq!(titles("nada de esto", &[]), [""; 0]);
        // Sin escribir nada: lo último y luego lo que se abre.
        let recent = ["p /settings".to_string(), "s orion/Seafile".into()];
        assert_eq!(titles("", &recent)[..3], ["Settings", "Seafile", "Cloudreve"]);
        assert_eq!(
            find("bot", &services, &hosts, &[], MAX_SHOWN)[0].target,
            Target::Sheet("orion".into(), "Bot".into())
        );
        // El menú Inicio: los que tienen página, el más abierto primero, y luego las páginas.
        let services =
            [service("Bot", false), service("a", true), Service { opens: 3, ..service("z", true) }];
        let menu: Vec<_> = browse(&services, &hosts, 8).into_iter().map(|e| e.title).collect();
        assert_eq!(menu[..3], ["z", "a", "Home"]);
    }
}
