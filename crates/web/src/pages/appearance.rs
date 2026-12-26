//! Cómo se ve la web: tema, colores, imagen de fondo y formatos.
use std::{sync::Arc, time::Duration};

use leptos::{html, prelude::*, task::spawn_local};
use leptos_router::{NavigateOptions, hooks::use_navigate};
use siurell_shared::{
    AppIcon, Mode, OwnTheme, Panel, Preferences, SearchEngine, Theme, ThemeFile, default_panels, slugify,
    theme::{Color, MAX_THEMES, Menu, Part, THEME_FORMAT},
};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

use crate::{
    dress,
    icons::Icon,
    look::{NAME, tab_icon, use_look},
    store::use_store,
    ui::unique_id,
};

/// Se distinguen sobre blanco y sobre negro.
const ACCENTS: [(&str, &str); 8] = [
    ("Blue", "#0a7cff"),
    ("Purple", "#7a5af8"),
    ("Pink", "#c2378f"),
    ("Red", "#d0342c"),
    ("Orange", "#c25e00"),
    ("Green", "#1f8a4c"),
    ("Teal", "#0c8f87"),
    ("Grey", "#6b7280"),
];

fn describe(theme: Theme) -> (&'static str, &'static str) {
    match theme {
        Theme::Cupertino => ("Cupertino", "Soft cards and a floating menu."),
        Theme::Game => ("Game", "Your picture, with the interface of an online game."),
        Theme::Mosaic => ("Mosaic", "Tiled windows and plain text."),
        Theme::Desktop => ("Desktop", "Icons and grey windows from the year 2000."),
        Theme::Paper => ("Paper", "Black on white, for a screen on the wall."),
        Theme::Brutal => ("Neobrutalism", "Thick outlines, flat colors and hard shadows."),
        Theme::Siurell => ("Siurell", "A whitewashed village, and a clay whistle with opinions."),
    }
}

#[component]
pub fn Appearance() -> impl IntoView {
    view! {
        <h1 class="home-sr">"Look"</h1>
        <Themes />
        <Colors />
        <Wallpaper />
        <Icons />
        <HomePanels />
    }
}

#[component]
fn Themes() -> impl IntoView {
    let look = use_look();
    look.prepare();
    let option = move |theme: Theme| {
        let (name, about) = describe(theme);
        let on = move || look.with(|look| look.theme == theme && look.own.is_none()).to_string();
        view! {
            <li>
                <button class="theme-option" aria-pressed=on
                    on:click=move |_| look.change(|look| (look.theme, look.own) = (theme, None))>
                    <img src=format!("/app/themes/{}.webp", theme.id()) alt="" width="480" height="270" />
                    <strong>{name}</strong><span>{about}</span>
                </button>
            </li>
        }
    };
    let found = Memo::new(move |_| look.with(|look| look.siurell || look.theme == Theme::Siurell));
    let themes = move || {
        let shown = Theme::ALL.into_iter().filter(|theme| found.get() || *theme != Theme::Siurell);
        shown.map(option).collect_view()
    };
    view! {
        <section class="settings-section wide">
            <div><h2>"Theme"</h2><p>"Each one keeps its own Home."</p></div>
            <ul class="theme-list" role="list">{themes}</ul>
        </section>
        <OwnThemes />
    }
}

/// Los que ha hecho la persona: con ellos se hace todo desde aquí.
#[component]
fn OwnThemes() -> impl IntoView {
    let (store, look) = (use_store(), use_look());
    let navigate = StoredValue::new_local(use_navigate());
    // Se edita viendo Home, que es donde hay de todo.
    let open = move || {
        look.studio.set(true);
        navigate.with_value(|navigate| navigate("/", NavigateOptions::default()));
    };
    let full = Memo::new(move |_| look.with(|look| look.themes.len()) >= MAX_THEMES);
    let ids = Memo::new(move |_| look.with(|look| look.themes.iter().map(|own| own.id).collect::<Vec<_>>()));
    let make = move |_| {
        // Empieza igual que el que hay: no hay nada que animar.
        look.edit(|look| {
            let own = look
                .own_theme()
                .cloned()
                .unwrap_or_else(|| OwnTheme { base: look.theme, ..Default::default() });
            add(look, OwnTheme { name: "My theme".into(), ..own });
        });
        open();
    };
    let input = NodeRef::<html::Input>::new();
    let import = move |_| {
        let Some(input) = input.get_untracked() else { return };
        let file = input.files().and_then(|files| files.get(0));
        input.set_value("");
        let Some(file) = file else { return };
        spawn_local(async move {
            let text = JsFuture::from(file.text()).await.ok().and_then(|text| text.as_string());
            match read_theme(&text.unwrap_or_default()) {
                Ok(own) => {
                    let text = if own.css.trim().is_empty() {
                        format!("“{}” added", own.name)
                    } else {
                        format!("“{}” added. It brings its own CSS: you can read it in Edit, CSS", own.name)
                    };
                    look.change(|look| add(look, own));
                    store.notify(text);
                }
                Err(err) => store.notify_text_error(err),
            }
        });
    };
    let card = move |id: u32| view! { <OwnCard id open=Callback::new(move |()| open()) full /> };
    view! {
        <section class="settings-section wide">
            <div>
                <h2>"Your themes"</h2>
                <p>"Start from the one you have on, and change anything: colors, shapes, letters, animations and where things are."</p>
            </div>
            <ul class="theme-list" role="list"><For each=move || ids.get() key=|id| *id let(id)>{card(id)}</For></ul>
            <div class="actions flat">
                <button on:click=make disabled=full><Icon name="plus" />"Make a theme"</button>
                <label class="button quiet file-button">
                    <input node_ref=input type="file" accept=".json,application/json" disabled=full on:change=import />"Import"
                </label>
            </div>
        </section>
    }
}

#[component]
fn OwnCard(id: u32, open: Callback<()>, full: Memo<bool>) -> impl IntoView {
    let (store, look) = (use_store(), use_look());
    let own = Memo::new(move |old: Option<&OwnTheme>| {
        let found = look.with(|look| look.themes.iter().find(|own| own.id == id).cloned());
        // Justo antes de irse ya no está en la lista.
        found.or_else(|| old.cloned()).unwrap_or_default()
    });
    let wear = move || {
        look.change(|look| {
            look.theme = own.get_untracked().base;
            look.own = Some(id);
        });
    };
    let copy = move |_| {
        look.change(|look| {
            let own = own.get_untracked();
            // El nombre tiene un máximo.
            let name = own.name.chars().take(35).collect::<String>() + " copy";
            add(look, OwnTheme { name, ..own });
        });
    };
    let save = move |_| {
        let own = own.get_untracked();
        let panels =
            look.untracked(|look| own.panels.clone().or_else(|| look.panels.get(&own.base).cloned()));
        if save_file(&file_name(&own.name), &theme_file(own, panels)).is_none() {
            store.notify_text_error("The browser couldn't save the file.".into());
        }
    };
    let remove = move |_| {
        let own = own.get_untracked();
        let name = own.name.clone();
        let mut worn = false;
        look.change(|look| {
            look.themes.retain(|own| own.id != id);
            worn = look.own.take_if(|own| *own == id).is_some();
        });
        let undo = move || {
            let own = own.clone();
            look.change(|look| {
                if worn {
                    (look.theme, look.own) = (own.base, Some(id));
                }
                look.themes.push(own);
            });
        };
        store.notify_undo(format!("“{name}” deleted"), Arc::new(undo));
    };
    let edit = move |_| {
        wear();
        open.run(());
    };
    view! {
        <li>
            <button class="theme-option" aria-pressed=move || look.with(|look| look.own == Some(id)).to_string()
                on:click=move |_| wear()>
                {move || own.with(|own| sketch(own, look.dark()))}
                <strong>{move || own.with(|own| own.name.clone())}</strong>
                <span>{move || format!("From {}", own.with(|own| own.base.name()))}</span>
            </button>
            <div class="theme-actions">
                <button class="bare" on:click=edit>"Edit"</button>
                <button class="bare" on:click=copy disabled=full>"Duplicate"</button>
                <button class="bare" on:click=save>"Export"</button>
                <button class="bare danger" on:click=remove>"Delete"</button>
            </div>
        </li>
    }
}

/// Lo añade con un número libre, y lo pone.
fn add(look: &mut Preferences, own: OwnTheme) {
    let id = look.themes.iter().map(|own| own.id).max().unwrap_or(0) + 1;
    (look.theme, look.own) = (own.base, Some(id));
    look.themes.push(OwnTheme { id, ..own });
}

/// Un dibujo con sus colores y su menú en su sitio.
fn sketch(own: &OwnTheme, dark: bool) -> impl IntoView + use<> {
    // Fondo, tarjetas, texto y principal de cada tema de fábrica.
    let base = match (own.base, own.base.always_dark().unwrap_or(dark)) {
        (Theme::Cupertino, false) => ["#f2f2f7", "#ffffff", "#000000", "#0066d6"],
        (Theme::Cupertino, true) => ["#000000", "#1c1c1e", "#ffffff", "#409cff"],
        (Theme::Game, _) => ["#6d4a3f", "#141a22", "#ffffff", "#ffd34d"],
        (Theme::Mosaic, false) => ["#ebdbb2", "#fbf1c7", "#3c3836", "#8f4f00"],
        (Theme::Mosaic, true) => ["#1d2021", "#282828", "#ebdbb2", "#fabd2f"],
        (Theme::Desktop, _) => ["#3a6ea5", "#d4d0c8", "#000000", "#0a246a"],
        (Theme::Paper, false) => ["#dfe1df", "#dfe1df", "#0d0e0d", "#0d0e0d"],
        (Theme::Paper, true) => ["#0d0e0d", "#0d0e0d", "#dfe1df", "#dfe1df"],
        (Theme::Brutal, false) => ["#9fd8ff", "#ffffff", "#000000", "#2b35ff"],
        (Theme::Brutal, true) => ["#2a3147", "#3d4663", "#ffffff", "#ffd600"],
        (Theme::Siurell, false) => ["#f4c45c", "#fffaf0", "#3b2415", "#c4281c"],
        (Theme::Siurell, true) => ["#1b1a36", "#2b2850", "#fff3dc", "#ffb733"],
    };
    let colors = dress::colors(own, dark);
    let pick = |color: Color, i: usize| colors.get(&color).cloned().unwrap_or_else(|| base[i].into());
    let [bg, raised, ink, accent] =
        [(Color::Bg, 0), (Color::Raised, 1), (Color::Ink, 2), (Color::Accent, 3)].map(|(c, i)| pick(c, i));
    let bar = colors.get(&Color::Menu).cloned().unwrap_or_else(|| raised.clone());
    let menu = own.style.menu.unwrap_or_else(|| Menu::of(own.base));
    let corner = own.style.shapes.get(&Part::Card).and_then(|shape| shape.radius);
    let corner = corner.unwrap_or(if own.base == Theme::Cupertino { 16 } else { 0 });
    let class = format!("sketch menu-{}", menu.edge.name().to_lowercase());
    view! {
        <span class=class class:floating=menu.floating aria-hidden="true" style=("--a", bg) style=("--b", raised) style=("--c", ink)
            style=("--d", accent) style=("--e", bar) style=("--r", format!("{}px", corner / 3))>
            <i class="sketch-menu"></i><i class="sketch-title"></i>
            <i class="sketch-icons"></i><i></i><i></i><i></i>
        </span>
    }
}

/// `Mi tema 2` → `mi-tema-2.siurell.json`.
fn file_name(name: &str) -> String {
    let name = slugify(name);
    format!("{}.siurell.json", if name.is_empty() { "theme" } else { &name })
}

/// Lleva los paneles, pero no lo que se ha escrito en ellos: un tema se comparte.
fn theme_file(own: OwnTheme, panels: Option<Vec<Panel>>) -> String {
    let empty = |panel: Panel| Panel { setting: String::new(), ..panel };
    let panels = panels.map(|panels| panels.into_iter().map(empty).collect());
    let file = ThemeFile { format: THEME_FORMAT.into(), theme: OwnTheme { id: 0, panels, ..own } };
    serde_json::to_string_pretty(&file).unwrap_or_default()
}

fn read_theme(text: &str) -> Result<OwnTheme, String> {
    let format = serde_json::from_str::<serde_json::Value>(text).ok();
    let format = format.as_ref().and_then(|file| file.get("format")?.as_str());
    match format {
        Some(THEME_FORMAT) => {}
        Some(format) if format.starts_with("siurell-theme-") => {
            return Err("That theme is for a newer version of Siurell.".into());
        }
        _ => return Err("That file isn't a Siurell theme.".into()),
    }
    let file: ThemeFile =
        serde_json::from_str(text).map_err(|err| format!("That theme can't be read: {err}."))?;
    file.theme.check()?;
    Ok(file.theme)
}

fn save_file(name: &str, text: &str) -> Option<()> {
    let options = web_sys::BlobPropertyBag::new();
    options.set_type("application/json");
    let parts = js_sys::Array::of1(&text.into());
    let blob = web_sys::Blob::new_with_str_sequence_and_options(&parts, &options).ok()?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).ok()?;
    let link = document().create_element("a").ok()?.dyn_into::<web_sys::HtmlAnchorElement>().ok()?;
    link.set_href(&url);
    link.set_download(name);
    link.click();
    // El navegador lo lee después de esto.
    set_timeout(move || drop(web_sys::Url::revoke_object_url(&url)), Duration::from_secs(60));
    Some(())
}

#[component]
fn Colors() -> impl IntoView {
    let look = use_look();
    let fixed = move || match look.with(|look| look.theme) {
        Theme::Game => Some("The Game theme is always dark."),
        Theme::Desktop => Some("The Desktop theme is always light."),
        _ => None,
    };
    let modes = [(Mode::Auto, "Automatic"), (Mode::Light, "Light"), (Mode::Dark, "Dark")];
    let mode = move |(mode, name): (Mode, &'static str)| {
        view! {
            <button type="button" class="bare" aria-pressed=move || look.with(|look| look.mode == mode).to_string()
                on:click=move |_| look.change(|look| look.mode = mode)>{name}</button>
        }
    };
    // El tema propio puede traer el suyo.
    let taken = Memo::new(move |_| {
        let dark = look.dark();
        look.with(|look| {
            look.own_theme().is_some_and(|own| dress::colors(own, dark).contains_key(&Color::Accent))
        })
    });
    let accent = move |color: Option<&str>| {
        let color = color.map(String::from);
        look.change(|look| look.accent = color);
    };
    let swatches = ACCENTS.map(|(name, color)| {
        let on = move || look.with(|look| look.accent.as_deref() == Some(color)).to_string();
        view! {
            <button type="button" class="swatch" title=name aria-label=name aria-pressed=on style=("--swatch", color)
                on:click=move |_| accent(Some(color))></button>
        }
    });
    let own =
        move || look.with(|look| look.accent.clone().filter(|a| ACCENTS.iter().all(|(_, color)| color != a)));
    view! {
        <section class="settings-section">
            <div><h2>"Colors"</h2><p>"Automatic follows the light or dark mode of each device."</p></div>
            <div>
                {move || match fixed() {
                    Some(text) => view! { <p class="fixed-mode">{text}</p> }.into_any(),
                    None => view! { <div class="choice" role="group" aria-label="Mode">{modes.map(mode).collect_view()}</div> }.into_any(),
                }}
                <Show when=move || taken.get()>
                    <p class="note">"The main color comes from your theme: change it there, in Buttons."</p>
                </Show>
                <div class="swatches" role="group" aria-label="Main color" hidden=taken>
                    <button type="button" class="quiet" aria-pressed=move || look.with(|l| l.accent.is_none()).to_string()
                        on:click=move |_| accent(None)>"From the theme"</button>
                    {swatches.collect_view()}
                    <label class="swatch own" class:on=move || own().is_some() title="Another color"
                        style=("--swatch", move || own().unwrap_or_default())>
                        <input type="color" aria-label="Another color" prop:value=move || own().unwrap_or_else(|| "#0a7cff".into())
                            on:change:target=move |ev| accent(Some(&ev.target().value())) />
                    </label>
                </div>
            </div>
        </section>
    }
}

#[component]
fn Wallpaper() -> impl IntoView {
    let (store, look) = (use_store(), use_look());
    let input = NodeRef::<html::Input>::new();
    let busy = RwSignal::new(false);
    let pick = move |_| {
        let Some(input) = input.get_untracked() else { return };
        let picked = input.files().and_then(|files| files.get(0));
        // Vacío, para poder elegir otra vez el mismo archivo.
        input.set_value("");
        let Some(file) = picked else { return };
        busy.set(true);
        spawn_local(async move {
            match store.put_file::<()>("/wallpaper", file).await {
                Ok(()) => look.reload(),
                Err(err) => store.notify_error(&err),
            }
            busy.try_set(false);
        });
    };
    let remove = move |_| {
        spawn_local(async move {
            match store.delete("/wallpaper").await {
                Ok(()) => look.reload(),
                Err(err) => store.notify_error(&err),
            }
        });
    };
    let set = Memo::new(move |_| look.with(|look| look.wallpaper.is_some()));
    view! {
        <section class="settings-section">
            <div><h2>"Background picture"</h2><p>"PNG, JPEG or WebP, up to 6 MB. All the themes can have it."</p></div>
            <div class="actions flat">
                <label class="button quiet file-button">
                    <input node_ref=input type="file" accept="image/png,image/jpeg,image/webp" disabled=busy on:change=pick />
                    {move || if busy.get() { "Uploading…" } else if set.get() { "Change" } else { "Choose a picture" }}
                </label>
                <Show when=move || set.get()><button class="quiet danger" on:click=remove>"Remove"</button></Show>
            </div>
        </section>
    }
}

#[component]
fn Icons() -> impl IntoView {
    let look = use_look();
    let option = move |icon: AppIcon| {
        let on = move || look.with(|look| look.icon == icon).to_string();
        view! {
            <button type="button" title=icon.name() aria-label=icon.name() aria-pressed=on
                on:click=move |_| look.change(|look| look.icon = icon)><img src=move || tab_icon(icon, look.dark()) alt="" /></button>
        }
    };
    view! {
        <section class="settings-section">
            <div>
                <h2>"Icon"</h2>
                <p>"The one of the browser tab, darker in dark mode, and of the app if you install it. An app that is already installed may take a while to change."</p>
            </div>
            <div class="icon-options" role="group" aria-label="Icon">{AppIcon::ALL.map(option).collect_view()}</div>
        </section>
    }
}

#[component]
fn HomePanels() -> impl IntoView {
    let look = use_look();
    let own = Memo::new(move |_| look.with(|look| look.home() != default_panels(look.theme)));
    let reset = move |_| {
        look.change(|look| look.set_home(None));
    };
    view! {
        <section class="settings-section">
            <div>
                <h2>"Home"</h2>
                <p>"Move, stretch, add and remove its panels: press the pencil, or right-click an empty place."</p>
            </div>
            <div class="actions flat">
                <a class="button quiet" href="/?edit">"Edit Home"</a>
                <Show when=move || own.get()>
                    <button class="quiet danger" on:click=reset>"Back to the original"</button>
                </Show>
            </div>
        </section>
    }
}

/// Si se busca el logo de lo que se añade. Va en la pestaña de servicios.
#[component]
pub fn Logos() -> impl IntoView {
    let look = use_look();
    view! {
        <section class="settings-section">
            <div>
                <h2>"Logos"</h2>
                <p>
                    "New services get theirs from "
                    <a href="https://dashboardicons.com" target="_blank" rel="noopener external">"Dashboard Icons"</a>
                    ", which only learns the name of the program, or from their own page."
                </p>
            </div>
            <div class="settings-choices">
                <label class="check"><input type="checkbox" prop:checked=move || look.with(|look| !look.no_logos)
                    on:change:target=move |ev| look.change(|look| look.no_logos = !ev.target().checked()) />
                    <span>"Look for the logo of new services"</span></label>
            </div>
        </section>
    }
}

/// Nombre, buscador y unidades. Van en la pestaña General.
#[component]
pub fn Formats() -> impl IntoView {
    let look = use_look();
    let title = unique_id("campo");
    let engine = unique_id("campo");
    let rename = move |text: String| look.change(|look| look.title = text.trim().into());
    let search = move |name: String| {
        if let Some(engine) = SearchEngine::ALL.into_iter().find(|engine| engine.name() == name) {
            look.change(|look| look.search = engine);
        }
    };
    let engines = SearchEngine::ALL.map(|engine| {
        let selected = move || look.with(|look| look.search == engine);
        view! { <option value=engine.name() selected=selected>{engine.name()}</option> }
    });
    let check = |text: &'static str, read: fn(&Preferences) -> bool, write: fn(&mut Preferences, bool)| {
        view! {
            <label class="check"><input type="checkbox" prop:checked=move || look.with(read)
                    on:change:target=move |ev| look.change(|look| write(look, ev.target().checked())) /><span>{text}</span></label>
        }
    };
    view! {
        <section class="settings-section">
            <div><h2>"Preferences"</h2><p>"They are saved here, so every device you use sees the same."</p></div>
            <div class="settings-choices">
                <div class="field">
                    <label for=title.clone()>"Name in the browser tab"</label>
                    <input id=title maxlength="40" placeholder=NAME autocomplete="off" prop:value=move || look.with(|look| look.title.clone())
                        on:change:target=move |ev| rename(ev.target().value()) />
                </div>
                <div class="field">
                    <label for=engine.clone()>"Search with"</label>
                    <select id=engine on:change:target=move |ev| search(ev.target().value())>{engines.collect_view()}</select>
                </div>
                {check("Open services in the same tab", |l| l.same_tab, |l, on| l.same_tab = on)}
                {check("12-hour clock", |l| l.clock_12h, |l, on| l.clock_12h = on)}
                {check("Degrees in Fahrenheit", |l| l.fahrenheit, |l, on| l.fahrenheit = on)}
                {check("Weeks start on Sunday", |l| l.sunday_first, |l, on| l.sunday_first = on)}
            </div>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_tema_va_y_vuelve_en_un_archivo() {
        let mut look = Preferences::default();
        add(&mut look, OwnTheme { name: "Año 2000".into(), base: Theme::Desktop, ..Default::default() });
        let panels =
            look.home().into_iter().map(|panel| Panel { setting: "secreto".into(), ..panel }).collect();
        let own = look.own_theme().unwrap().clone();
        assert_eq!(
            (own.id, look.theme, file_name(&own.name)),
            (1, Theme::Desktop, "ano-2000.siurell.json".into())
        );
        let text = theme_file(own, Some(panels));
        assert!(!text.contains("secreto"));
        add(&mut look, read_theme(&text).unwrap());
        assert_eq!((look.own, look.themes.len(), look.check()), (Some(2), 2, Ok(())));
        // El de la documentación también se entiende.
        let docs = include_str!("../../../../docs/themes.md");
        let example = docs.split("```json").nth(1).and_then(|rest| rest.split("```").next()).unwrap();
        assert_eq!(read_theme(example).unwrap().name, "Sea");
        for bad in ["", "{}", r#"{"format":"siurell-theme-9"}"#, r#"{"format":"siurell-theme-1","theme":{}}"#]
        {
            assert!(read_theme(bad).is_err(), "{bad}");
        }
    }
}
