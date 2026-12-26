//! El aspecto que ha elegido la persona: tema, colores y formatos. Se guarda en el servidor, y en el navegador una
//! copia para que la página salga bien desde el principio.
use std::{cell::Cell, time::Duration};

use gloo_timers::future::sleep;
use js_sys::Reflect;

use leptos::{prelude::*, task::spawn_local};
use siurell_shared::{
    AppIcon, Mode, Panel, Preferences, Theme,
    theme::{Color, Font},
};
use wasm_bindgen::{JsCast, prelude::Closure};
use web_sys::{CssStyleSheet, HtmlElement, MediaQueryList};

use crate::{dress, motion, store::Store};

const KEY: &str = "look";
pub const NAME: &str = "Siurell";

/// Los formatos, donde los puede leer cualquier función.
#[derive(Clone, Copy, Default)]
struct Formats {
    clock_12h: bool,
    fahrenheit: bool,
    sunday_first: bool,
    same_tab: bool,
}

thread_local! {
    static FORMATS: Cell<Formats> = Cell::default();
    /// Con el tema Siurell, la casa habla mallorquín. Es una señal: lo que ya está escrito cambia con él.
    static MALLORQUI: ArcRwSignal<bool> = ArcRwSignal::new(false);
}

/// `09:30` o `9:30 AM`.
pub fn clock(hours: u32, minutes: u32) -> String {
    if !FORMATS.get().clock_12h {
        return format!("{hours:02}:{minutes:02}");
    }
    let half = if hours < 12 { "AM" } else { "PM" };
    format!("{}:{minutes:02} {half}", (hours + 11) % 12 + 1)
}

/// «9°», de grados Celsius.
pub fn degrees(celsius: f64) -> String {
    let temp = if FORMATS.get().fahrenheit { celsius * 1.8 + 32.0 } else { celsius };
    // Un −0 confundiría.
    format!("{}°", temp.round() as i64)
}

pub fn mallorqui() -> bool {
    MALLORQUI.with(ArcRwSignal::get)
}

pub fn sunday_first() -> bool {
    FORMATS.get().sunday_first
}

/// Dónde se abre un servicio: el `target` de su enlace.
pub fn tab() -> &'static str {
    if FORMATS.get().same_tab { "_self" } else { "_blank" }
}

pub fn open_site(url: &str) {
    let _ = if FORMATS.get().same_tab {
        window().location().assign(url)
    } else {
        window().open_with_url_and_target_and_features(url, "_blank", "noopener,noreferrer").map(drop)
    };
}

#[derive(Clone, Copy)]
pub struct Look {
    now: RwSignal<Preferences>,
    /// Lo que se ha pedido. Un tema tarda un momento en verse: hasta entonces va por delante de `now`.
    wanted: StoredValue<Preferences>,
    store: Store,
    /// Cuántas veces se ha cambiado: solo se deshace lo último.
    changes: StoredValue<u32>,
    /// El modo que se está enseñando mientras se edita un tema, sea cual sea el elegido.
    pub shown_mode: RwSignal<Option<Mode>>,
    /// Si está abierto el editor de temas.
    pub studio: RwSignal<bool>,
    /// Se ha pedido, desde otro sitio, mover los paneles de Home.
    pub arrange: RwSignal<bool>,
}

impl Look {
    pub fn start(store: Store) -> Self {
        let storage = window().local_storage().ok().flatten();
        let saved = storage.as_ref().and_then(|storage| storage.get_item(KEY).ok().flatten());
        let saved: Preferences = saved.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        let look = Self {
            wanted: StoredValue::new(saved.clone()),
            now: RwSignal::new(saved),
            store,
            changes: StoredValue::new(0),
            shown_mode: RwSignal::new(None),
            studio: RwSignal::new(false),
            arrange: RwSignal::new(false),
        };
        // Antes de pintar nada.
        look.now.with_untracked(|now| apply(now, None));
        Effect::new(move || {
            look.now.with(|now| {
                apply(now, look.shown_mode.get());
                if let (Some(storage), Ok(text)) = (&storage, serde_json::to_string(now)) {
                    drop(storage.set_item(KEY, &text));
                }
            });
        });
        look.follow_device();
        look
    }

    /// El color de la barra del navegador cambia con el modo del dispositivo.
    fn follow_device(self) {
        let Some(query) = dark_query() else { return };
        let change = Closure::<dyn Fn()>::new(move || {
            self.now.with_untracked(|now| apply(now, self.shown_mode.get_untracked()));
        });
        query.set_onchange(Some(change.as_ref().unchecked_ref()));
        // Vive lo mismo que la página.
        change.forget();
    }

    pub async fn load(self) {
        let changes = self.changes.get_value();
        if let Ok(new) = self.store.get::<Preferences>("/preferences").await
            && self.changes.get_value() == changes
            && self.now.with_untracked(|now| *now != new)
        {
            self.show(new);
        }
    }

    /// Lo que cambia el aspecto se funde con lo de antes; lo demás, sin más.
    fn show(self, new: Preferences) {
        let fade = self.now.with_untracked(|now| {
            let face = |look: &Preferences| (look.theme, look.own, look.mode, look.accent.clone());
            face(now) != face(&new) || now.wallpaper != new.wallpaper
        });
        let (fonts, images) = needs(&new);
        self.wanted.set_value(new);
        let show = move || self.now.set(self.wanted.get_value());
        if fade { motion::dress(fonts, images, show) } else { show() }
    }

    pub fn with<T>(self, read: impl FnOnce(&Preferences) -> T) -> T {
        self.now.with(read)
    }

    pub fn untracked<T>(self, read: impl FnOnce(&Preferences) -> T) -> T {
        self.now.with_untracked(read)
    }

    /// Cómo se llama esta instalación.
    pub fn name_of(look: &Preferences) -> String {
        if look.title.is_empty() { NAME.into() } else { look.title.clone() }
    }

    pub fn panels(self) -> Vec<Panel> {
        self.with(Preferences::home)
    }

    /// Lo que ha cambiado sin pasar por aquí, como la imagen de fondo.
    pub fn reload(self) {
        spawn_local(self.load());
    }

    /// Se ve al momento. Si no se puede guardar, vuelve a como estaba.
    pub fn change(self, change: impl FnOnce(&mut Preferences)) {
        let before = self.wanted.get_value();
        let mut after = before.clone();
        change(&mut after);
        if after == before {
            return;
        }
        self.show(after.clone());
        self.changes.update_value(|n| *n += 1);
        let turn = self.changes.get_value();
        spawn_local(async move {
            if let Err(err) = self.store.put::<()>("/preferences", &after).await {
                self.store.notify_error(&err);
                if self.changes.get_value() == turn {
                    self.show(before);
                }
            }
        });
    }

    /// Un cambio pequeño de muchos seguidos: se ve al momento, y se guarda cuando paran.
    pub fn edit(self, change: impl FnOnce(&mut Preferences)) {
        const PAUSE: Duration = Duration::from_millis(600);
        self.wanted.update_value(change);
        self.now.set(self.wanted.get_value());
        self.changes.update_value(|n| *n += 1);
        let turn = self.changes.get_value();
        spawn_local(async move {
            sleep(PAUSE).await;
            if self.changes.get_value() == turn
                && let Err(err) = self.store.put::<()>("/preferences", &self.wanted.get_value()).await
            {
                self.store.notify_error(&err);
            }
        });
    }

    /// Si ahora se ve oscuro.
    pub fn dark(self) -> bool {
        let shown = self.shown_mode.get();
        self.with(|now| is_dark(now, shown))
    }

    /// Cuánto tarda en aparecer entera una página.
    pub fn arrival(self) -> Duration {
        let (time, step) = self.untracked(|now| {
            now.own_theme().map_or((None, None), |own| (own.style.motion.time, own.style.motion.step))
        });
        // La última pieza espera siete turnos.
        Duration::from_millis(u64::from(time.unwrap_or(420)) + 7 * u64::from(step.unwrap_or(30)) + 400)
    }

    /// Trae lo que hace falta para los temas, y así cambian al momento.
    pub fn prepare(self) {
        let found = self.untracked(|look| look.siurell);
        let (fonts, images): (Vec<_>, Vec<_>) = Theme::ALL
            .into_iter()
            .filter(|theme| found || *theme != Theme::Siurell)
            .map(|theme| needs(&Preferences { theme, wallpaper: None, ..Default::default() }))
            .unzip();
        spawn_local(motion::fetch(fonts.concat(), images.concat()));
    }
}

/// Las letras y las imágenes de un aspecto.
fn needs(look: &Preferences) -> (Vec<&'static str>, Vec<String>) {
    const CONDENSED: [&str; 2] = ["400 1rem \"Fira Sans Condensed\"", "600 1rem \"Fira Sans Condensed\""];
    const MONO: [&str; 1] = ["1rem \"JetBrains Mono\""];
    const BOOK: [&str; 1] = ["1rem Literata"];
    const WIDE: [&str; 1] = ["1rem Archivo"];
    const VILLAGE: [&str; 3] =
        ["1rem \"Caveat Brush\"", "400 1rem \"Bellota Text\"", "700 1rem \"Bellota Text\""];
    let mut fonts = match look.theme {
        Theme::Game => CONDENSED.to_vec(),
        Theme::Mosaic => MONO.to_vec(),
        Theme::Paper => BOOK.to_vec(),
        Theme::Brutal => WIDE.to_vec(),
        Theme::Siurell => VILLAGE.to_vec(),
        Theme::Cupertino | Theme::Desktop => Vec::new(),
    };
    if let Some(own) = look.own_theme() {
        for font in [own.style.letters.font, own.style.letters.titles].into_iter().flatten() {
            fonts.extend_from_slice(match font {
                Font::Condensed => &CONDENSED,
                Font::Mono => &MONO,
                Font::Book => &BOOK,
                Font::Wide => &WIDE,
                _ => &[],
            });
        }
    }
    let image = match &look.wallpaper {
        Some(version) => Some(wallpaper_url(version)),
        None => match look.theme {
            Theme::Game => Some("/app/fuji.jpg".into()),
            Theme::Siurell => Some(
                if is_dark(look, None) {
                    "/app/siurell/poble-nit.webp"
                } else {
                    "/app/siurell/poble-dia.webp"
                }
                .into(),
            ),
            _ => None,
        },
    };
    (fonts, image.into_iter().collect())
}

/// El de la pestaña cambia con el modo claro u oscuro.
pub fn tab_icon(icon: AppIcon, dark: bool) -> String {
    icon_url(icon, if dark { "-dark.svg" } else { ".svg" })
}

/// `end`: `.svg`, `-dark.svg`, `-192.png`, `-512.png`, `-apple.png` o `.webmanifest`.
fn icon_url(icon: AppIcon, end: &str) -> String {
    format!("/app/icons/{}{end}", icon.id())
}

fn wallpaper_url(version: &str) -> String {
    format!("/api/v1/wallpaper?v={version}")
}

pub fn use_look() -> Look {
    expect_context()
}

fn dark_query() -> Option<MediaQueryList> {
    window().match_media("(prefers-color-scheme: dark)").ok().flatten()
}

fn is_dark(look: &Preferences, shown: Option<Mode>) -> bool {
    look.theme.always_dark().unwrap_or_else(|| match shown.unwrap_or(look.mode) {
        Mode::Light => false,
        Mode::Dark => true,
        Mode::Auto => dark_query().is_some_and(|query| query.matches()),
    })
}

thread_local! {
    /// Las hojas del tema propio: la que sale de sus opciones y la escrita a mano.
    static SHEETS: Option<[CssStyleSheet; 2]> = {
        let sheets = [CssStyleSheet::new(), CssStyleSheet::new()].map(Result::ok);
        let [Some(made), Some(written)] = sheets else { return None };
        let all = js_sys::Array::of2(&made, &written);
        Reflect::set(&document(), &"adoptedStyleSheets".into(), &all).ok()?;
        Some([made, written])
    };
}

fn apply(look: &Preferences, shown: Option<Mode>) {
    FORMATS.set(Formats {
        clock_12h: look.clock_12h,
        fahrenheit: look.fahrenheit,
        sunday_first: look.sunday_first,
        same_tab: look.same_tab,
    });
    let mallorqui = look.theme == Theme::Siurell;
    MALLORQUI.with(|now| {
        if now.get_untracked() != mallorqui {
            now.set(mallorqui);
        }
    });
    let Some(root) = document().document_element().and_then(|root| root.dyn_into::<HtmlElement>().ok())
    else {
        return;
    };
    let own = look.own_theme();
    let dark = is_dark(look, shown);
    // Si ya es ese, no se toca: el navegador lo pediría otra vez.
    let icon = tab_icon(look.icon, dark);
    if root.get_attribute("data-icon").as_ref() != Some(&icon) {
        let _ = root.set_attribute("data-icon", &icon);
        let links = [
            ("icon", icon),
            ("apple-touch-icon", icon_url(look.icon, "-apple.png")),
            ("manifest", icon_url(look.icon, ".webmanifest")),
        ];
        for (rel, url) in links {
            if let Ok(Some(link)) = document().query_selector(&format!("link[rel=\"{rel}\"]")) {
                let _ = link.set_attribute("href", &url);
            }
        }
    }
    let mode = match shown.unwrap_or(look.mode) {
        Mode::Auto => "auto",
        Mode::Light => "light",
        Mode::Dark => "dark",
    };
    let _ = root.set_attribute("data-theme", look.theme.id());
    let _ = root.set_attribute("data-mode", mode);
    let _ = root.toggle_attribute_with_force("data-wallpaper", look.wallpaper.is_some());
    let _ = root.toggle_attribute_with_force("data-own", own.is_some());
    SHEETS.with(|sheets| {
        if let Some([made, written]) = sheets {
            let _ = made.replace_sync(&own.map(|own| dress::css(own, dark)).unwrap_or_default());
            let css = own.map(|own| own.css.trim()).filter(|css| !css.is_empty());
            let _ = written.replace_sync(&css.map(dress::nest).unwrap_or_default());
        }
    });
    let style = root.style();
    let set = |name: &str, value: Option<String>| {
        let _ = match value {
            Some(value) => style.set_property(name, &value),
            None => style.remove_property(name).map(drop),
        };
    };
    // El de un tema propio manda.
    let accent = look
        .accent
        .as_ref()
        .filter(|_| own.is_none_or(|own| !dress::colors(own, dark).contains_key(&Color::Accent)));
    set("--accent", accent.cloned());
    set("--on-accent", accent.map(|accent| ink_on(accent).into()));
    set("--wallpaper", look.wallpaper.as_ref().map(|v| format!("url(\"{}\")", wallpaper_url(v))));
    // La barra del navegador, del color del fondo.
    let body = document().body().and_then(|body| window().get_computed_style(&body).ok().flatten());
    let color = body.and_then(|style| style.get_property_value("background-color").ok());
    if let (Some(color), Ok(Some(meta))) = (color, document().query_selector("meta[name=theme-color]")) {
        let _ = meta.set_attribute("content", &color);
    }
}

/// Texto negro o blanco, el que más se distinga encima de `#rrggbb`.
pub fn ink_on(color: &str) -> &'static str {
    let part = |at: usize| {
        let value = color.get(at..at + 2).and_then(|hex| u8::from_str_radix(hex, 16).ok()).unwrap_or(0);
        let value = f64::from(value) / 255.0;
        if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
    };
    let light = 0.2126 * part(1) + 0.7152 * part(3) + 0.0722 * part(5);
    // Con esta luz, los dos contrastan lo mismo.
    if light > 0.179 { "#000" } else { "#fff" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cada_icono_tiene_sus_archivos() {
        for icon in AppIcon::ALL {
            assert_eq!(serde_json::to_value(icon).unwrap(), icon.id());
            for end in [".svg", "-dark.svg", "-192.png", "-512.png", "-apple.png", ".webmanifest"] {
                let file = format!("{}{}", env!("CARGO_MANIFEST_DIR"), icon_url(icon, end));
                assert!(std::path::Path::new(&file).exists(), "{file}");
            }
        }
    }

    #[test]
    fn formatos() {
        assert_eq!((clock(0, 5), clock(14, 30)), ("00:05".into(), "14:30".into()));
        assert_eq!((degrees(-0.4), degrees(8.5)), ("0°".into(), "9°".into()));
        FORMATS.set(Formats { clock_12h: true, fahrenheit: true, sunday_first: true, same_tab: false });
        assert_eq!((clock(0, 5), clock(12, 0)), ("12:05 AM".into(), "12:00 PM".into()));
        assert_eq!((clock(14, 30), degrees(20.0)), ("2:30 PM".into(), "68°".into()));
        FORMATS.set(Formats::default());
    }

    #[test]
    fn texto_que_se_lee_sobre_el_color() {
        assert_eq!(
            ["#ffffff", "#e3a32b", "#0066d6", "#000000"].map(ink_on),
            ["#000", "#000", "#fff", "#fff"]
        );
    }
}
