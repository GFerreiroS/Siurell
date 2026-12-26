//! Sesión, navegación y páginas.
use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use gloo_timers::future::sleep;
use leptos::{
    html,
    portal::Portal,
    prelude::*,
    task::{spawn_local, spawn_local_scoped_with_cancellation},
};
use leptos_router::{
    components::{A, Route, Router, Routes},
    hooks::use_location,
    path,
};
use siurell_shared::Session;
use wasm_bindgen::{JsCast, prelude::Closure};
use web_sys::{FocusOptions, HtmlElement, MutationObserver, MutationObserverInit};

use crate::{
    icons::Icon,
    look::{self, Look, mallorqui, use_look},
    menu::ServiceMenu,
    pages::{
        activity::Activity,
        api::Api,
        appearance::Appearance,
        github::GitHub,
        home::Home,
        hosts::Hosts,
        import::Import,
        login::Login,
        machine::MachinePage,
        service::ServicePage,
        services::Services,
        settings::{Access, Alerts, General, ServiceSettings},
        software::Software,
        system::System,
    },
    palette::{Palette, PaletteButton},
    reach::Reachability,
    siurell,
    store::{Store, use_store},
    studio::Studio,
};

const REFRESH: Duration = Duration::from_secs(30);

#[component]
pub fn App() -> impl IntoView {
    let store = Store::new();
    provide_context(store);
    provide_context(Look::start(store));
    let failed = RwSignal::new(false);
    let load = move || {
        failed.set(false);
        spawn_local(async move {
            match store.get::<Session>("/session").await {
                Ok(session) => store.session.set(Some(session)),
                Err(_) => failed.set(true),
            }
        });
    };
    load();
    // En la demo no hay nada que escribir para entrar: al salir, o si su copia ha caducado, se empieza otra.
    Effect::new(move |demo: Option<bool>| {
        let demo = demo.unwrap_or_default();
        let (inside, now) = store.session.with(|s| {
            let s = s.as_ref();
            (s.is_none_or(|s| s.authenticated), s.is_some_and(|s| s.demo))
        });
        if !inside && demo {
            load();
        }
        demo || now
    });
    let logged = Memo::new(move |_| store.session.with(|s| s.as_ref().map(|s| s.authenticated)));

    view! {
        {move || match logged.get() {
            Some(true) => view! { <Shell /> }.into_any(),
            Some(false) => view! { <Login /> }.into_any(),
            None => view! {
                <main class="splash">
                    <Show when=move || failed.get() fallback=|| view! { <p role="status">"Connecting…"</p> }>
                        <p role="alert">"Siurell isn't responding. Check that it's on and that you can reach its network."</p>
                        <button on:click=move |_| load()>"Try again"</button>
                    </Show>
                </main>
            }.into_any(),
        }}
        <div class="toast-area" role="status">
            {move || store.toast.get().map(|t| view! { <p class="toast" class:error=t.error>
                {t.text}
                {t.undo.map(|undo| view! {
                    <button on:click=move |_| { store.toast.set(None); undo(); }>"Undo"</button>
                })}
            </p> })}
        </div>
    }
}

/// Todo lo que se ve con la sesión iniciada.
#[component]
fn Shell() -> impl IntoView {
    let store = use_store();
    provide_context(Reachability::start());
    let look = use_look();
    spawn_local(async move { look.load().await });
    // Una vez por pestaña.
    let storage = window().session_storage().ok().flatten();
    let told = storage.as_ref().is_some_and(|s| s.get_item("demo").ok().flatten().is_some());
    if store.demo() && !told {
        storage.inspect(|s| drop(s.set_item("demo", "told")));
        store.notify_long(
            "This is a demo with made-up machines. Change whatever you want: only you see it, and it's deleted when \
             you leave. Its password is demo-password.",
        );
    }
    spawn_local_scoped_with_cancellation(async move {
        store.refresh().await;
        loop {
            sleep(REFRESH).await;
            // Con la pestaña oculta no se consulta el servidor.
            if !document().hidden() {
                store.refresh().await;
            }
        }
    });

    let problems = Memo::new(move |_| store.overview.with(|o| o.as_ref().map_or(0, |o| o.problems.len())));

    let palette = RwSignal::new(false);
    count_opens(store);
    siurell::listen(store, look);
    let page = NodeRef::<html::Div>::new();
    provide_context(SideExtra(NodeRef::new()));
    view! {
        <Router>
            <PageChange />
            // Con rel=external lo sigue el navegador, que es quien mueve el foco.
            <a class="skip" href="#contenido" rel="external">"Skip to content"</a>
            <TopBar problems palette />
            <Palette open=palette />
            <ServiceMenu />
            <Studio palette />
            <main id="contenido" tabindex="-1">
                <Side page />
                <div class="page" node_ref=page><Routes transition=true fallback=|| view! { <h1>"That page doesn't exist"</h1> <p><A href="/">"Go home"</A></p> }>
                    <Route path=path!("/") view=Home />
                    <Route path=path!("/services") view=Services />
                    // Acepta ?url=… y ?host=… para rellenar el formulario.
                    <Route path=path!("/services/new") view=ServicePage />
                    <Route path=path!("/services/import") view=Import />
                    <Route path=path!("/services/:host/:id") view=ServicePage />
                    <Route path=path!("/hosts") view=Hosts />
                    <Route path=path!("/hosts/:id") view=MachinePage />
                    <Route path=path!("/github") view=GitHub />
                    <Route path=path!("/activity") view=Activity />
                    <Route path=path!("/system") view=System />
                    <Route path=path!("/system/software") view=Software />
                    <Route path=path!("/api") view=Api />
                    <Route path=path!("/settings") view=General />
                    <Route path=path!("/settings/look") view=Appearance />
                    <Route path=path!("/settings/services") view=ServiceSettings />
                    <Route path=path!("/settings/alerts") view=Alerts />
                    <Route path=path!("/settings/access") view=Access />
                </Routes></div>
            </main>
        </Router>
    }
}

/// Una sección y las páginas que tiene dentro. Son las mismas en el ordenador y en el móvil.
struct Section {
    name: &'static str,
    icon: &'static str,
    path: &'static str,
    /// Nombre y ruta de cada pestaña. Vacío si solo hay una página.
    tabs: &'static [(&'static str, &'static str)],
}

const SECTIONS: &[Section] = &[
    Section { name: "Home", icon: "home", path: "/", tabs: &[] },
    Section {
        name: "Services",
        icon: "grid",
        path: "/services",
        tabs: &[("Services", "/services"), ("GitHub", "/github")],
    },
    Section {
        name: "Machines",
        icon: "server",
        path: "/hosts",
        // La segunda lleva el nombre de la máquina. La tercera solo sale si funciona dentro de una imagen propia.
        tabs: &[("All", "/hosts"), ("This server", "/system"), ("Software", "/system/software")],
    },
    Section { name: "Activity", icon: "activity", path: "/activity", tabs: &[] },
    Section {
        name: "Settings",
        icon: "sliders",
        path: "/settings",
        tabs: &[
            ("General", "/settings"),
            ("Look", "/settings/look"),
            ("Services", "/settings/services"),
            ("Alerts", "/settings/alerts"),
            ("Access", "/settings/access"),
            ("API", "/api"),
        ],
    },
];

/// La sección a la que pertenece una página, también las que no son una pestaña: `/hosts/orion`.
fn section_of(path: &str) -> Option<&'static Section> {
    let inside =
        |root: &str| path.strip_prefix(root).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    SECTIONS.iter().find(|section| match section.path {
        "/" => path.is_empty() || path == "/",
        root => inside(root) || section.tabs.iter().any(|(_, tab)| inside(tab)),
    })
}

#[component]
fn TopBar(problems: Memo<usize>, palette: RwSignal<bool>) -> impl IntoView {
    let path = use_location().pathname;
    let current = Memo::new(move |_| section_of(&path.read()).map(|section| section.path));
    let links = SECTIONS.iter().map(|section| {
        let alert = move || {
            let n = if section.path == "/activity" { problems.get() } else { 0 };
            (n > 0).then(|| view! { <span class="activity-count" aria-label=format!("{n} open")>{n}</span> })
        };
        view! {
            <a href=section.path title=move || mallorqui().then_some(section.name) aria-current=move || (current.get() == Some(section.path)).then_some("page")>
                <Icon name=section.icon />{move || siurell::menu(section.path).unwrap_or(section.name)}{alert}
            </a>
        }
    });
    view! {
        <nav class="topbar" aria-label="Main">{links.collect_view()}<PaletteButton open=palette /></nav>
    }
}

/// Donde la página pone lo suyo en la columna: `Portal`.
#[derive(Clone, Copy)]
pub struct SideExtra(NodeRef<html::Div>);

/// Lo que una página añade a la columna, debajo de las pestañas.
#[component]
pub fn InSide(children: ChildrenFn) -> impl IntoView {
    let SideExtra(place) = expect_context();
    let children = StoredValue::new(children);
    move || {
        let mount = place.get()?;
        Some(view! { <Portal mount>{children.with_value(|children| children())}</Portal> })
    }
}

/// La columna de la izquierda: la sección en la que se está y sus páginas. En el inicio no sale.
#[component]
fn Side(page: NodeRef<html::Div>) -> impl IntoView {
    let path = use_location().pathname;
    let look = use_look();
    // Cambia a la vez que la página, no antes: si no, movería la que se está yendo.
    let shown = RwSignal::new(path.get_untracked());
    let watch = Closure::<dyn Fn()>::new(move || {
        let path = path.get_untracked();
        if shown.with_untracked(|shown| *shown == path) {
            return;
        }
        arrive(page, same_section(&shown.get_untracked(), &path), look.arrival());
        shown.set(path);
    });
    let observer = MutationObserver::new(watch.as_ref().unchecked_ref()).ok();
    let kept = StoredValue::new_local((observer, watch));
    Effect::new(move || {
        let options = MutationObserverInit::new();
        options.set_child_list(true);
        if let Some(page) = page.get() {
            kept.with_value(|(observer, _)| {
                observer.iter().for_each(|observer| drop(observer.observe_with_options(&page, &options)));
            });
        }
    });
    on_cleanup(move || {
        kept.with_value(|(observer, _)| observer.iter().for_each(MutationObserver::disconnect));
    });
    let SideExtra(extra) = expect_context();
    // Solo cambia al ir a otra sección: dentro de una, la marca se desliza de una pestaña a otra.
    let section = Memo::new(move |_| section_of(&shown.read()).map(|s| s.path).filter(|path| *path != "/"));
    let tab = Memo::new(move |_| tab_of(&shown.read()));
    let store = use_store();
    let content = move || {
        let section = SECTIONS.iter().find(|s| Some(s.path) == section.get())?;
        let tabs = section.tabs.iter().filter(move |(_, path)| match *path {
            "/system/software" => store.appliance(),
            "/system" => !store.demo(),
            _ => true,
        });
        let tabs: Vec<_> = tabs.collect();
        // Con una sola no hay nada que elegir.
        let several = tabs.len() > 1;
        let links = tabs.into_iter().map(|(name, path)| {
            // Lo que hay dentro de una pestaña también es suyo: `/hosts/orion`.
            let here = move || {
                tab.get().filter(|(tab, _)| tab == path).map(|(_, exact)| if exact { "page" } else { "true" })
            };
            let name = move || if *path == "/system" { store.own_name() } else { (*name).into() };
            view! { <a href=*path aria-current=here>{name}</a> }
        });
        let links = several.then(|| {
            view! { <nav class="choice side-tabs" aria-label="Section">{links.collect_view()}</nav> }
        });
        Some(view! { <p class="side-title">{section.name}</p>{links} })
    };
    let inner = move || tab.get().is_some_and(|(_, exact)| !exact);
    view! {
        <aside class="side" class:inner=inner hidden=move || section.get().is_none()>
            {content}<div class="side-extra" node_ref=extra></div>
        </aside>
    }
}

/// La pestaña de una página, y si es ella misma o algo que tiene dentro.
fn tab_of(path: &str) -> Option<(&'static str, bool)> {
    let path = path.trim_end_matches('/');
    let inside =
        |tab: &str| path.strip_prefix(tab).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    let tabs = section_of(path)?.tabs.iter().map(|(_, tab)| *tab);
    let tab = tabs.filter(|tab| inside(tab)).max_by_key(|tab| tab.len())?;
    Some((tab, tab == path))
}

fn same_section(a: &str, b: &str) -> bool {
    section_of(a).map(|s| s.path) == section_of(b).map(|s| s.path)
}

/// Acaba de llegar una página: lo que tiene aparece pieza a pieza (`motion.css`). Se quita después, para que lo
/// que cambie más tarde no vuelva a aparecer.
fn arrive(page: NodeRef<html::Div>, same_section: bool, lasts: Duration) {
    static LATEST: AtomicU32 = AtomicU32::new(0);
    let Some(root) = document().document_element() else { return };
    let classes = root.class_list();
    drop(classes.add_1("arriving"));
    drop(classes.remove_1("settled"));
    drop(classes.toggle_with_force("same-section", same_section));
    // Con otro nombre, la que se va se desvanece en su sitio aunque la nueva empiece en otro.
    if let Some(page) = page.get_untracked() {
        drop(page.class_list().toggle("other"));
    }
    let turn = LATEST.fetch_add(1, Ordering::Relaxed) + 1;
    let done = move || {
        if LATEST.load(Ordering::Relaxed) == turn {
            drop(classes.remove_1("arriving"));
        }
    };
    set_timeout(done, lasts);
}

/// Cuenta los servicios que se abren, estén en la página que estén: su enlace lleva `data-open`.
fn count_opens(store: Store) {
    let count = move |ev: &web_sys::MouseEvent| {
        let target = ev.target().and_then(|target| target.dyn_into::<web_sys::Element>().ok());
        let link = target.and_then(|target| target.closest("[data-open]").ok().flatten());
        let key = link.and_then(|link| link.get_attribute("data-open"));
        if let Some((host, id)) = key.as_deref().and_then(|key| key.split_once('/')) {
            store.opened(host, id);
        }
    };
    let click = window_event_listener(leptos::ev::click, move |ev| count(&ev));
    // Con el botón de en medio también se abre.
    let middle = window_event_listener(leptos::ev::auxclick, move |ev| {
        if ev.button() == 1 {
            count(&ev);
        }
    });
    on_cleanup(move || {
        click.remove();
        middle.remove();
    });
}

fn page_name(path: &str) -> &'static str {
    match path.trim_end_matches('/') {
        "" => "Home",
        "/services" => "Services",
        "/services/new" => "Add service",
        "/services/import" => "Add many services",
        "/hosts" => "Machines",
        "/github" => "GitHub",
        "/activity" => "Activity",
        "/system" => "This server",
        "/system/software" => "Software",
        "/api" => "API",
        "/settings" => "Settings",
        "/settings/look" => "Look",
        "/settings/services" => "Service settings",
        "/settings/alerts" => "Alerts",
        "/settings/access" => "Access",
        path if path.starts_with("/hosts/") => "Machine status",
        path if path.starts_with("/services/") => "Edit service",
        _ => "Page not found",
    }
}

/// Al cambiar de página pone el título de la pestaña y recupera el foco si se ha perdido.
#[component]
fn PageChange() -> impl IntoView {
    let look = use_look();
    let store = use_store();
    let path = use_location().pathname;
    Effect::new(move |previous: Option<()>| {
        let name = look.with(Look::name_of);
        let page = page_name(&path.read());
        let page = if page == "This server" { store.own_name() } else { page.into() };
        document().set_title(&format!("{page} · {name}"));
        // Espera a que se pinte la página nueva. Se queda en <body> si lo pulsado ha desaparecido.
        request_animation_frame(move || {
            let document = document();
            if previous.is_some()
                && document.active_element().is_some_and(|el| el.tag_name() == "BODY")
                && let Some(main) = document.get_element_by_id("contenido")
            {
                let options = FocusOptions::new();
                options.set_prevent_scroll(true);
                let _ = main.unchecked_into::<HtmlElement>().focus_with_options(&options);
            }
        });
    });
    on_cleanup(|| document().set_title(look::NAME));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cada_pagina_en_su_seccion() {
        let name = |path: &str| section_of(path).map(|section| section.name);
        for (path, section) in [
            ("/", "Home"),
            ("/services", "Services"),
            ("/services/orion/cine", "Services"),
            ("/github", "Services"),
            ("/hosts/orion", "Machines"),
            ("/system/software", "Machines"),
            ("/activity", "Activity"),
            ("/api", "Settings"),
        ] {
            assert_eq!(name(path), Some(section), "{path}");
        }
        assert_eq!(name("/servicesx"), None);
        for (path, tab) in [
            ("/services", Some(("/services", true))),
            ("/services/orion/cine", Some(("/services", false))),
            ("/hosts/orion/", Some(("/hosts", false))),
            ("/system/software", Some(("/system/software", true))),
            ("/settings/alerts", Some(("/settings/alerts", true))),
            ("/activity", None),
            ("/", None),
        ] {
            assert_eq!(tab_of(path), tab, "{path}");
        }
        assert!(same_section("/github", "/services/orion/cine") && !same_section("/", "/services"));
    }
}
