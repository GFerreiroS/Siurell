//! El menú de un servicio: clic derecho, o pulsación larga, sobre lo que lleve `data-menu`.
use leptos::{ev, html, prelude::*};
use leptos_router::{NavigateOptions, hooks::use_navigate};
use siurell_shared::{MAX_NAME, ServicePatch};
use wasm_bindgen::JsCast;
use web_sys::{Element, FocusOptions, HtmlElement};

use crate::{
    icons::Icon,
    look::tab,
    pages::services::{
        archive, edit_url, find,
        groups::{NewName, SectionChooser, TagChooser},
        hide_from_home, host_name,
        logic::Key,
        open_key, set,
    },
    store::use_store,
    ui::copy,
};

/// Lo que se deja libre entre el menú y el borde de la ventana.
const EDGE: f64 = 8.0;

#[derive(Clone, PartialEq)]
struct Place {
    key: Key,
    x: f64,
    y: f64,
}

#[derive(Clone, Copy, PartialEq)]
enum Panel {
    Main,
    Tags,
    Section,
    Name,
}

fn element(target: Option<web_sys::EventTarget>) -> Option<Element> {
    target.and_then(|target| target.dyn_into().ok())
}

fn focus(element: &HtmlElement) {
    let options = FocusOptions::new();
    options.set_prevent_scroll(true);
    let _ = element.focus_with_options(&options);
}

/// Uno para toda la web. Con Mayúsculas sale el del navegador.
#[component]
pub fn ServiceMenu() -> impl IntoView {
    let menu = NodeRef::<html::Div>::new();
    // Se queda con el último mientras se desvanece.
    let place = RwSignal::new(None::<Place>);
    let open = RwSignal::new(false);
    let panel = RwSignal::new(Panel::Main);
    // Izquierda, arriba y el punto del que sale.
    let spot = RwSignal::new((0.0, 0.0, String::new()));
    let before = StoredValue::new_local(None::<HtmlElement>);
    let close = move || {
        if !open.get_untracked() {
            return;
        }
        open.set(false);
        // Si el foco ya está en otro sitio, se queda allí.
        let inside = document()
            .active_element()
            .is_some_and(|focused| menu.get_untracked().is_some_and(|menu| menu.contains(Some(&focused))));
        if let Some(before) = before.try_update_value(Option::take).flatten().filter(|_| inside) {
            focus(&before);
        }
    };

    let opener = window_event_listener(ev::contextmenu, move |ev| {
        let Some(target) = element(ev.target()) else { return };
        if ev.shift_key() || target.closest(".menu").ok().flatten().is_some() {
            return;
        }
        let Some(owner) = target.closest("[data-menu]").ok().flatten() else { return close() };
        let Some(key) = owner.get_attribute("data-menu") else { return };
        let Some((host, id)) = key.split_once('/') else { return };
        ev.prevent_default();
        let (mut x, mut y) = (f64::from(ev.client_x()), f64::from(ev.client_y()));
        // Con el teclado puede no traer sitio.
        if (x, y) == (0.0, 0.0) {
            let rect = target.get_bounding_client_rect();
            (x, y) = (rect.left(), rect.bottom());
        }
        before.set_value(document().active_element().and_then(|el| el.dyn_into().ok()));
        panel.set(Panel::Main);
        place.set(Some(Place { key: (host.into(), id.into()), x, y }));
        open.set(true);
    });
    let outside = move |target: Option<web_sys::EventTarget>| {
        element(target).is_none_or(|target| target.closest(".menu").ok().flatten().is_none())
    };
    let press = window_event_listener(ev::pointerdown, move |ev| {
        if outside(ev.target()) {
            close();
        }
    });
    let wheel = window_event_listener(ev::wheel, move |ev| {
        if outside(ev.target()) {
            close();
        }
    });
    on_cleanup(move || {
        opener.remove();
        press.remove();
        wheel.remove();
    });

    // Con lo que ocupa ya puesto, y antes de que se vea: dentro de la ventana.
    Effect::new(move || {
        let (Some(Place { x, y, .. }), true) = (place.get(), open.get()) else { return };
        let _ = panel.get();
        request_animation_frame(move || {
            let Some(menu) = menu.try_get_untracked().flatten() else { return };
            let (width, height) = (f64::from(menu.offset_width()), f64::from(menu.offset_height()));
            let size = |size: Result<wasm_bindgen::JsValue, _>| size.ok().and_then(|s| s.as_f64());
            let (Some(w), Some(h)) = (size(window().inner_width()), size(window().inner_height())) else {
                return;
            };
            let left = x.min(w - width - EDGE).max(EDGE);
            let top = y.min(h - height - EDGE).max(EDGE);
            spot.set((left, top, format!("{}px {}px", x - left, y - top)));
            let first = (panel.get_untracked() != Panel::Main)
                .then(|| menu.query_selector("input").ok().flatten())
                .flatten()
                .filter(|_| fine_pointer())
                .and_then(|input| input.dyn_into::<HtmlElement>().ok());
            match first {
                Some(input) => focus(&input),
                None => focus(&menu),
            }
        });
    });

    let on_key = move |ev: ev::KeyboardEvent| {
        let step: i32 = match ev.key().as_str() {
            "Escape" if panel.get_untracked() != Panel::Main => {
                ev.prevent_default();
                return panel.set(Panel::Main);
            }
            "Escape" => {
                ev.prevent_default();
                return close();
            }
            "ArrowDown" => 1,
            "ArrowUp" => -1,
            _ => return,
        };
        let Some(menu) = menu.get_untracked() else { return };
        let Ok(items) = menu.query_selector_all("button:not(:disabled), a, input") else { return };
        ev.prevent_default();
        let (total, focused) = (items.length() as i32, document().active_element());
        let at = (0..total).find(|i| items.item(*i as u32).as_ref() == focused.as_deref());
        let next = match at {
            Some(at) => at + step,
            None => step.min(0),
        };
        let item = items.item(next.rem_euclid(total.max(1)) as u32);
        if let Some(item) = item.and_then(|item| item.dyn_into::<HtmlElement>().ok()) {
            focus(&item);
        }
    };
    view! {
        <div class="menu" class:open=open node_ref=menu tabindex="-1" role="dialog" aria-label="Service actions"
            inert=move || !open.get() on:keydown=on_key
            style:left=move || format!("{}px", spot.read().0) style:top=move || format!("{}px", spot.read().1)
            style:transform-origin=move || spot.read().2.clone()>
            {move || place.get().map(|place| view! { <Body key=place.key panel close=Callback::new(move |()| close()) /> })}
        </div>
    }
}

/// Con un dedo, poner el cursor sacaría el teclado encima de la lista.
fn fine_pointer() -> bool {
    window().match_media("(pointer: coarse)").ok().flatten().is_none_or(|coarse| !coarse.matches())
}

#[component]
fn Body(key: Key, panel: RwSignal<Panel>, close: Callback<()>) -> impl IntoView {
    let store = use_store();
    let navigate = StoredValue::new_local(use_navigate());
    let go = move |path: &str| navigate.with_value(|go| go(path, NavigateOptions::default()));
    let key = StoredValue::new(key);
    let service = Memo::new(move |old: Option<&_>| {
        key.with_value(|key| find(store, key)).or_else(|| old.cloned()).unwrap_or_default()
    });
    let patch = move |patch: ServicePatch| {
        close.run(());
        set(store, key.get_value(), patch);
    };
    let details = move |_| {
        close.run(());
        store.sheet.set(Some(key.get_value()));
        go("/services");
    };
    let copy_address = move |_| {
        let Some(url) = service.with_untracked(|s| s.url.clone()) else { return };
        // Antes de cerrar: después, el foco vuelve a su sitio.
        let copied = copy(&url);
        close.run(());
        if copied {
            store.notify("Address copied");
        } else {
            store.notify_text_error(format!("Couldn't copy it. The address is {url}"));
        }
    };
    let edit = move |_| {
        close.run(());
        go(&key.with_value(edit_url));
    };
    let main = move || {
        let s = service.get();
        let name = s.title().to_string();
        let host = key.with_value(|key| host_name(store, key));
        let (favorite, maintenance, off_home) = (s.favorite, s.maintenance, s.off_home);
        let tags = match s.tags.len() {
            0 => String::new(),
            1..=2 => s.tags.join(", "),
            n => n.to_string(),
        };
        view! {
            <p class="menu-title"><b>{name}</b>" "{host}</p>
            {s.url.clone().map(|url| view! {
                <a href=url target=tab() rel="noopener noreferrer" data-open=key.with_value(open_key)
                    on:click=move |_| close.run(())><Icon name="away" /><span>"Open"</span></a>
            })}
            <button on:click=details><Icon name="info" /><span>"Details"</span></button>
            {s.url.is_some().then(|| view! {
                <button on:click=copy_address><Icon name="link" /><span>"Copy address"</span></button>
            })}
            <hr />
            <button on:click=move |_| panel.set(Panel::Tags)>
                <Icon name="tag" /><span>"Tags"</span><small>{tags}</small><Icon name="next" />
            </button>
            <button on:click=move |_| panel.set(Panel::Section)>
                <Icon name="folder" /><span>"Section"</span><small>{s.section.clone()}</small><Icon name="next" />
            </button>
            <button on:click=move |_| panel.set(Panel::Name)>
                <Icon name="pencil" /><span>"Rename"</span><Icon name="next" />
            </button>
            <hr />
            <button aria-pressed=favorite.to_string()
                on:click=move |_| patch(ServicePatch { favorite: Some(!favorite), ..Default::default() })>
                <Icon name="star" /><span>"Favorite"</span><Icon name="check" />
            </button>
            <button aria-pressed=maintenance.to_string() title="Its problems aren't reported"
                on:click=move |_| patch(ServicePatch { maintenance: Some(!maintenance), ..Default::default() })>
                <Icon name="wrench" /><span>"Maintenance"</span><Icon name="check" />
            </button>
            {s.url.is_some().then(|| view! {
                <button on:click=move |_| if off_home {
                    patch(ServicePatch { off_home: Some(false), ..Default::default() });
                } else {
                    close.run(());
                    hide_from_home(store, key.get_value());
                }><Icon name="home" /><span>{if off_home { "Allow on Home" } else { "Remove from Home" }}</span></button>
            })}
            <hr />
            <button on:click=edit><Icon name="sliders" /><span>"Edit everything…"</span></button>
            <button class="danger" on:click=move |_| { close.run(()); archive(store, key.get_value()); }>
                <Icon name="archive" /><span>"Archive"</span>
            </button>
        }
    };
    let rename = move |name: String| {
        let alias = Some(name).filter(|name| service.with_untracked(|s| s.name != *name));
        patch(ServicePatch { alias: Some(alias), ..Default::default() });
    };
    move || {
        let (title, content) = match panel.get() {
            Panel::Main => return view! { <div class="menu-panel">{main}</div> }.into_any(),
            Panel::Tags => ("Tags", view! { <TagChooser key=key.get_value() /> }.into_any()),
            Panel::Section => {
                let chooser = untrack(|| view! { <SectionChooser key=key.get_value() done=close /> });
                ("Section", chooser.into_any())
            }
            Panel::Name => {
                let title = service.with_untracked(|s| s.title().to_string());
                let form = view! { <NewName label="Name" max=MAX_NAME value=title done=rename /> };
                ("Rename", view! { <div class="chooser">{form}</div> }.into_any())
            }
        };
        view! {
            <div class="menu-panel inner">
                <button class="menu-back" on:click=move |_| panel.set(Panel::Main)>
                    <Icon name="back" /><span>{title}</span>
                </button>
                {content}
            </div>
        }
        .into_any()
    }
}
