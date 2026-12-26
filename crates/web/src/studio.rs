//! El editor de temas: un panel encima de la web de verdad, que cambia mientras se toca. Va en su propia sombra
//! (shadow DOM), así que el tema que se está haciendo no lo cambia a él.
use leptos::{ev, html, portal::Portal, prelude::*};
use siurell_shared::{MachineSummary, Mode, OwnTheme, Theme, theme::*};
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement};

use crate::{
    icons::Icon,
    look::{Look, ink_on, use_look},
    motion,
    pages::usage::draw,
    store::use_store,
    ui::now_ms,
};

const STYLES: &str = concat!(include_str!("../styles/gauges.css"), include_str!("../styles/studio.css"));
/// Los cambios más seguidos que esto se deshacen juntos, como arrastrar un color.
const TOGETHER_MS: f64 = 700.0;
const MAX_UNDO: usize = 80;

/// Lo que se puede tocar. Cada cosa tiene todo lo suyo: color, forma, sitio y movimiento.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Piece {
    Palette,
    Background,
    Cards,
    Menu,
    Buttons,
    Fields,
    Windows,
    Icons,
    Text,
    Machines,
    Search,
    Alerts,
    Motion,
    Home,
    Css,
}

impl Piece {
    const ALL: [Self; 15] = [
        Self::Palette,
        Self::Background,
        Self::Cards,
        Self::Menu,
        Self::Buttons,
        Self::Fields,
        Self::Windows,
        Self::Icons,
        Self::Text,
        Self::Machines,
        Self::Search,
        Self::Alerts,
        Self::Motion,
        Self::Home,
        Self::Css,
    ];

    fn name(self) -> (&'static str, &'static str) {
        match self {
            Self::Palette => ("Palettes", "sun"),
            Self::Background => ("Background", "image"),
            Self::Cards => ("Cards", "credit-card"),
            Self::Menu => ("Menu", "map"),
            Self::Buttons => ("Buttons", "plus"),
            Self::Fields => ("Fields", "terminal"),
            Self::Windows => ("Windows", "monitor"),
            Self::Icons => ("Icons", "grid"),
            Self::Text => ("Text", "file-text"),
            Self::Machines => ("Machine usage", "cpu"),
            Self::Search => ("Search", "search"),
            Self::Alerts => ("Messages", "message-circle"),
            Self::Motion => ("Animations", "zap"),
            Self::Home => ("Home", "home"),
            Self::Css => ("CSS", "code"),
        }
    }

    /// De qué es algo de la página. Lo más concreto, primero.
    fn of(element: &Element) -> (Self, Element) {
        const PLACES: [(&str, Piece); 10] = [
            (".gauge, .machine-list .usage", Piece::Machines),
            (".toast", Piece::Alerts),
            (".palette-button", Piece::Search),
            (".topbar", Piece::Menu),
            (".service-icon", Piece::Icons),
            ("button, .button, .choice", Piece::Buttons),
            ("input, select, textarea", Piece::Fields),
            ("h1, h2, h3, .greeting, .clock, .side-title, .panel-title", Piece::Text),
            (".card, .hosts-item, .settings-section, .github-card, .trace, .group, .api-list", Piece::Cards),
            ("p, code, .start-status", Piece::Text),
        ];
        for (place, piece) in PLACES {
            if let Ok(Some(found)) = element.closest(place) {
                return (piece, found);
            }
        }
        (Self::Background, document().body().map_or_else(|| element.clone(), JsCast::unchecked_into))
    }
}

/// Los colores de un tema de una vez: fondo, tarjetas, texto, texto suave, líneas y principal.
const PALETTES: [(&str, [&str; 6]); 10] = [
    ("Lime wash", ["#f4f6f2", "#ffffff", "#1d2a24", "#5b6a62", "#cfd8d1", "#1f7a4d"]),
    ("Sea", ["#dcebf0", "#f7fcfd", "#0c2b3a", "#46636f", "#b2cdd6", "#00738f"]),
    ("Almond", ["#f3dfe4", "#fff6f8", "#3b1524", "#7b5262", "#e2bcc7", "#b02a5b"]),
    ("Clay", ["#d9b99b", "#f1dfcd", "#35190c", "#6d4a36", "#bd9674", "#9a3412"]),
    ("Sheet", ["#ffffff", "#f1f1f1", "#000000", "#555555", "#c9c9c9", "#e10600"]),
    ("Night", ["#0c1222", "#172036", "#eef2ff", "#9aa7c7", "#2b3857", "#7ea6ff"]),
    ("Pine", ["#0e1a16", "#17271f", "#e4f1e8", "#93ae9f", "#294336", "#57d38c"]),
    ("Ember", ["#1c0f0d", "#2c1a16", "#ffece4", "#c49d8f", "#4d2f27", "#ff7a45"]),
    ("Arcade", ["#1a0933", "#2a1250", "#fdf3ff", "#bd9fe0", "#4b2a80", "#ff4fd8"]),
    ("Terminal", ["#000000", "#0a0f0a", "#b8ffb8", "#5fae5f", "#1c4a1c", "#33ff66"]),
];

#[derive(Clone, Copy)]
struct Desk {
    look: Look,
    piece: RwSignal<Option<Piece>>,
    past: RwSignal<Vec<OwnTheme>>,
    future: RwSignal<Vec<OwnTheme>>,
    last: StoredValue<f64>,
    /// Cambia cuando la página ya se ha pintado con lo último: entonces se pueden leer sus colores.
    painted: RwSignal<u32>,
    picking: RwSignal<bool>,
}

impl Desk {
    fn read(self) -> OwnTheme {
        self.look.with(|look| look.own_theme().cloned()).unwrap_or_default()
    }

    fn put(self, own: OwnTheme) {
        self.look.edit(|look| {
            if let Some(old) = look.themes.iter_mut().find(|old| old.id == own.id) {
                *old = own;
            }
        });
    }

    fn edit(self, change: impl FnOnce(&mut OwnTheme)) {
        let Some(before) = self.look.untracked(|look| look.own_theme().cloned()) else { return };
        let mut own = before.clone();
        change(&mut own);
        own.style.shapes.retain(|_, shape| *shape != Shape::default());
        if own == before {
            return;
        }
        let now = now_ms();
        if now - self.last.get_value() > TOGETHER_MS {
            self.past.update(|past| {
                past.push(before);
                if past.len() > MAX_UNDO {
                    past.remove(0);
                }
            });
        }
        self.last.set_value(now);
        self.future.update(Vec::clear);
        self.put(own);
    }

    fn back(self, from: RwSignal<Vec<OwnTheme>>, to: RwSignal<Vec<OwnTheme>>) {
        let Some(mut own) = from.try_update(Vec::pop).flatten() else { return };
        let now = self.look.untracked(|look| look.own_theme().cloned()).unwrap_or_default();
        // Los paneles se mueven en Home, que tiene su propio «Cancel».
        own.panels.clone_from(&now.panels);
        to.update(|to| to.push(now));
        self.last.set_value(0.0);
        self.put(own);
    }

    /// Los colores del modo que se ve.
    fn colors(self, own: &mut OwnTheme) -> &mut std::collections::BTreeMap<Color, String> {
        if untrack(|| self.look.dark()) { &mut own.style.dark } else { &mut own.style.light }
    }

    fn set_color(self, color: Color, value: Option<String>) {
        self.edit(|own| {
            let base = own.base;
            let colors = self.colors(own);
            match value {
                Some(value) => drop(colors.insert(color, value)),
                None => drop(colors.remove(&color)),
            }
            // El de Juego es una imagen: el color no se vería.
            if color == Color::Bg && base == Theme::Game && own.style.back.kind.is_none() {
                own.style.back.kind = Some(Back::Plain);
            }
        });
    }

    fn replay(self) {
        // Después de aplicar lo que se acaba de elegir.
        set_timeout(move || motion::replay(self.look.arrival()), std::time::Duration::from_millis(30));
    }
}

/// Una lista de opciones que se lee y se cambia en el mismo sitio del tema.
macro_rules! choose {
    ($desk:expr, $label:expr, $kind:ident, |$own:ident| $place:expr) => {
        choose!($desk, $label, $kind, |$own| $place, || {})
    };
    ($desk:expr, $label:expr, $kind:ident, |$own:ident| $place:expr, $after:expr) => {{
        let desk = $desk;
        let value = Signal::derive(move || {
            let mut own = desk.read();
            let $own = &mut own;
            $place.and_then(|value| $kind::ALL.iter().position(|option| *option == value))
        });
        let set = Callback::new(move |at: Option<usize>| {
            desk.edit(move |$own| $place = at.map(|at| $kind::ALL[at]));
            $after();
        });
        chips($label, $kind::ALL.iter().map(|option| option.name()).collect(), value, set)
    }};
}

/// Una medida. `$rest` es lo que se enseña mientras no se ha tocado.
macro_rules! slide {
    ($desk:expr, $label:expr, $unit:expr, $range:expr, $rest:expr, |$own:ident| $place:expr) => {
        slide!($desk, $label, $unit, $range, $rest, |$own| $place, || {})
    };
    ($desk:expr, $label:expr, $unit:expr, $range:expr, $rest:expr, |$own:ident| $place:expr, $after:expr) => {{
        let desk = $desk;
        let value = Signal::derive(move || {
            let mut own = desk.read();
            let $own = &mut own;
            $place.map(u16::from)
        });
        let set = Callback::new(move |value: Option<u16>| {
            // Los límites de cada medida caben en su tipo.
            desk.edit(move |$own| $place = value.and_then(|value| value.try_into().ok()));
        });
        slider($label, $unit, $range, $rest, value, set, Callback::new(move |()| $after()))
    }};
}

#[component]
pub fn Studio(palette: RwSignal<bool>) -> impl IntoView {
    let look = use_look();
    let open = Memo::new(move |_| look.studio.get() && look.with(|look| look.own_theme().is_some()));
    // Otro tema, otro historial.
    let id = Memo::new(move |_| look.with(|look| look.own).filter(|_| open.get()));
    Effect::new(move || {
        if !open.get() {
            look.shown_mode.set(None);
        }
    });
    move || id.get().map(|_| view! { <Portal use_shadow=true><Panel palette /></Portal> })
}

#[component]
fn Panel(palette: RwSignal<bool>) -> impl IntoView {
    let look = use_look();
    let desk = Desk {
        look,
        piece: RwSignal::new(None),
        past: RwSignal::new(Vec::new()),
        future: RwSignal::new(Vec::new()),
        last: StoredValue::new(0.0),
        painted: RwSignal::new(0),
        picking: RwSignal::new(false),
    };
    let panel = NodeRef::<html::Section>::new();
    Effect::new(move || {
        let root = panel.get().and_then(|panel| panel.get_root_node().dyn_into::<web_sys::ShadowRoot>().ok());
        let (Some(root), Ok(sheet)) = (root, web_sys::CssStyleSheet::new()) else { return };
        drop(sheet.replace_sync(STYLES));
        let sheets = js_sys::Array::of1(&sheet);
        drop(js_sys::Reflect::set(&root, &"adoptedStyleSheets".into(), &sheets));
    });
    Effect::new(move || {
        look.with(|_| ());
        look.shown_mode.track();
        request_animation_frame(move || {
            let _ = desk.painted.try_update(|n| *n += 1);
        });
    });

    // Se aparta arrastrándolo por arriba.
    let at = RwSignal::new(None::<(f64, f64)>);
    let held = StoredValue::new(None::<(f64, f64)>);
    let grab = move |ev: ev::PointerEvent| {
        let target = ev.target().and_then(|t| t.dyn_into::<Element>().ok());
        if target.is_some_and(|t| t.closest("button, input").ok().flatten().is_some()) {
            return;
        }
        let Some(panel) = panel.get_untracked() else { return };
        let rect = panel.get_bounding_client_rect();
        held.set_value(Some((f64::from(ev.client_x()) - rect.left(), f64::from(ev.client_y()) - rect.top())));
        if let Some(bar) = ev.current_target().and_then(|t| t.dyn_into::<Element>().ok()) {
            drop(bar.set_pointer_capture(ev.pointer_id()));
        }
    };
    let drag = move |ev: ev::PointerEvent| {
        let Some((x, y)) = held.get_value() else { return };
        // Que siempre quede algo a lo que agarrarse.
        let limit = |at: f64, size: Result<wasm_bindgen::JsValue, _>| {
            at.clamp(0.0, size.ok().and_then(|size| size.as_f64()).unwrap_or(0.0) - 60.0)
        };
        let left = limit(f64::from(ev.client_x()) - x, window().inner_width());
        let top = limit(f64::from(ev.client_y()) - y, window().inner_height());
        at.set(Some((left, top)));
    };
    let keys = window_event_listener(ev::keydown, move |ev| {
        if ev.key() == "Escape" && desk.picking.get_untracked() {
            desk.picking.set(false);
        }
    });
    on_cleanup(move || keys.remove());

    let fixed = Memo::new(move |_| look.with(|look| look.theme.always_dark().is_some()));
    let mode = move |(dark, name, icon): (bool, &'static str, &'static str)| {
        view! {
            <button class="tool" aria-label=name title=name aria-pressed=move || (look.dark() == dark).to_string()
                on:click=move |_| look.shown_mode.set(Some(if dark { Mode::Dark } else { Mode::Light }))>
                <Icon name=icon />
            </button>
        }
    };
    let title = move || desk.piece.get().map(|piece| piece.name().0);
    let body = move || match desk.piece.get() {
        None => pieces(desk).into_any(),
        Some(piece) => controls(desk, piece, palette).into_any(),
    };
    view! {
        // Con algo que lo envuelva: lo que entra y sale no se puede colgar directamente de la sombra.
        <div>
        <section class="studio" aria-label="Theme editor" node_ref=panel class:moved=move || at.get().is_some()
            style:left=move || at.get().map(|(x, _)| format!("{x}px"))
            style:top=move || at.get().map(|(_, y)| format!("{y}px"))>
            <header on:pointerdown=grab on:pointermove=drag
                on:pointerup=move |_| held.set_value(None) on:pointercancel=move |_| held.set_value(None)>
                <input class="name" aria-label="Name of the theme" maxlength="40" autocomplete="off" spellcheck="false"
                    prop:value=move || desk.read().name
                    on:change:target=move |ev| {
                        let name = ev.target().value().trim().to_string();
                        if name.is_empty() { ev.target().set_value(&desk.read().name) } else { desk.edit(|own| own.name = name) }
                    } />
                <button class="done" on:click=move |_| look.studio.set(false)>"Done"</button>
            </header>
            <div class="tools">
                <button class="tool pick" aria-pressed=move || desk.picking.get().to_string()
                    on:click=move |_| desk.picking.update(|on| *on = !*on)>
                    <Icon name="pointer" />{move || if desk.picking.get() { "Click something…" } else { "Pick on the page" }}
                </button>
                <Show when=move || !fixed.get()>
                    {[(false, "Light colors", "sun"), (true, "Dark colors", "moon")].map(mode).collect_view()}
                </Show>
                <button class="tool" aria-label="Undo" title="Undo" disabled=move || desk.past.with(Vec::is_empty)
                    on:click=move |_| desk.back(desk.past, desk.future)><Icon name="undo" /></button>
                <button class="tool" aria-label="Redo" title="Redo" disabled=move || desk.future.with(Vec::is_empty)
                    on:click=move |_| desk.back(desk.future, desk.past)><Icon name="redo" /></button>
            </div>
            <Show when=move || desk.piece.get().is_some()>
                <button class="to-all" on:click=move |_| desk.piece.set(None)><Icon name="back" />{title}</button>
            </Show>
            <div class="body">{body}</div>
        </section>
        <Show when=move || desk.picking.get()><Picker desk /></Show>
        </div>
    }
}

/// Una capa encima de la página: lo que hay debajo se marca y, al pulsarlo, se abren sus opciones.
#[component]
fn Picker(desk: Desk) -> impl IntoView {
    let found = RwSignal::new(None::<(Piece, [f64; 4])>);
    let look = move |ev: &web_sys::MouseEvent| {
        let all = document().elements_from_point(ev.client_x() as f32, ev.client_y() as f32);
        // Lo primero es el propio editor.
        let under =
            all.iter().filter_map(|el| el.dyn_into::<Element>().ok()).find(|el| el.shadow_root().is_none());
        let (piece, element) = Piece::of(&under?);
        let rect = element.get_bounding_client_rect();
        Some((piece, [rect.left(), rect.top(), rect.width(), rect.height()]))
    };
    let frame = move || {
        found.get().map(|(piece, [x, y, w, h])| {
            let px = |value: f64| format!("{value}px");
            view! {
                <div class="found" style:left=px(x) style:top=px(y) style:width=px(w) style:height=px(h)
                    class:inside=y < 30.0><span>{piece.name().0}</span></div>
            }
        })
    };
    view! {
        <div class="picker" on:pointermove=move |ev| {
                let now = look(&ev);
                if found.get_untracked() != now { found.set(now); }
            }
            on:click=move |ev| {
                desk.piece.set(look(&ev).map(|(piece, _)| piece));
                desk.picking.set(false);
            }></div>
        {frame}
    }
}

fn pieces(desk: Desk) -> impl IntoView {
    let piece = move |piece: Piece| {
        let (name, icon) = piece.name();
        view! { <li><button on:click=move |_| desk.piece.set(Some(piece))><Icon name=icon />{name}</button></li> }
    };
    view! {
        <ul class="pieces" role="list">{Piece::ALL.map(piece).collect_view()}</ul>
        <p class="hint">{move || format!(
            "It starts from {}. Whatever you don't touch stays like there.", desk.read().base.name()
        )}</p>
    }
}

fn controls(desk: Desk, piece: Piece, palette: RwSignal<bool>) -> AnyView {
    let store = use_store();
    let replay = move || desk.replay();
    match piece {
        Piece::Palette => palettes(desk).into_any(),
        Piece::Background => view! {
            {backs(desk)}
            {color(desk, Color::Bg)}{color(desk, Color::Bg2)}
            {slide!(desk, "Angle", "°", range::ANGLE, 160, |own| own.style.back.angle)}
            {slide!(desk, "Color over the picture", "%", range::PERCENT, 40, |own| own.style.back.veil)}
            <p class="hint">"Your picture is chosen in Settings, in Look. Every theme can use it."</p>
        }
        .into_any(),
        Piece::Cards => view! {
            {color(desk, Color::Raised)}{color(desk, Color::Line)}
            {shape(desk, Part::Card)}
            {choose!(desk, "Titles in Home", PanelTitles, |own| own.style.titles)}
            {slide!(desk, "Space between them", "px", range::GAP, 13, |own| own.style.gap)}
        }
        .into_any(),
        Piece::Menu => menu(desk).into_any(),
        Piece::Buttons => view! {
            {color(desk, Color::Accent)}{color(desk, Color::Button)}{color(desk, Color::ButtonInk)}
            {slide!(desk, "Corners", "px", range::RADIUS, 12, |own| shape_of(own, Part::Button).radius)}
            {slide!(desk, "Border", "px", range::BORDER, 0, |own| shape_of(own, Part::Button).border)}
            {choose!(desk, "Shadow", Shadow, |own| shape_of(own, Part::Button).shadow)}
        }
        .into_any(),
        Piece::Fields => view! {
            {color(desk, Color::Field)}
            {slide!(desk, "Corners", "px", range::RADIUS, 12, |own| shape_of(own, Part::Field).radius)}
            {slide!(desk, "Border", "px", range::BORDER, 0, |own| shape_of(own, Part::Field).border)}
            {choose!(desk, "Shadow", Shadow, |own| shape_of(own, Part::Field).shadow)}
        }
        .into_any(),
        Piece::Windows => {
            let show = move || set_timeout(move || palette.set(true), std::time::Duration::from_millis(60));
            view! {
                <button class="try" on:click=move |_| palette.set(true)>"Open one"</button>
                {color(desk, Color::Window)}
                {shape(desk, Part::Window)}
                {choose!(desk, "How they open", Enter, |own| own.style.motion.windows, show)}
            }
            .into_any()
        }
        Piece::Icons => view! {
            {choose!(desk, "Shape", IconShape, |own| own.style.icon_shape)}
            {slide!(desk, "Size in Home", "%", range::ICON, 100, |own| own.style.icon_size)}
            {color(desk, Color::Icon)}
            {choose!(desk, "Shadow", Shadow, |own| shape_of(own, Part::Icon).shadow)}
            {choose!(desk, "How they appear", Enter, |own| own.style.motion.icons, replay)}
        }
        .into_any(),
        Piece::Text => view! {
            {fonts(desk, "Letter", false)}{fonts(desk, "Letter of the titles", true)}
            {slide!(desk, "Size of everything", "%", range::SIZE, 100, |own| own.style.letters.size)}
            {slide!(desk, "Thickness of the titles", "", range::WEIGHT, 600, |own| own.style.letters.weight)}
            {choose!(desk, "Titles in", Case, |own| own.style.letters.case)}
            {color(desk, Color::Ink)}{color(desk, Color::Soft)}
        }
        .into_any(),
        Piece::Machines => view! {
            {gauges(desk)}
            {color(desk, Color::Cpu)}{color(desk, Color::Ram)}{color(desk, Color::Disk)}
        }
        .into_any(),
        Piece::Search => view! {
            {launchers(desk)}
            <button class="try" on:click=move |_| palette.set(true)>"Try it"</button>
            <p class="hint">"It opens with Ctrl+K, or with its button in the menu."</p>
        }
        .into_any(),
        Piece::Alerts => {
            let show = move || store.notify("This is a message");
            let value = Signal::derive(move || desk.read().style.toasts);
            let set = Callback::new(move |to| {
                desk.edit(|own| own.style.toasts = to);
                show();
            });
            view! {
                {pad("Where they appear", value, set)}
                <button class="try" on:click=move |_| show()>"Show one"</button>
                {color(desk, Color::Good)}{color(desk, Color::Warn)}
            }
            .into_any()
        }
        Piece::Motion => view! {
            <button class="try" on:click=move |_| replay()>"Play again"</button>
            {choose!(desk, "How a page appears", Enter, |own| own.style.motion.enter, replay)}
            {choose!(desk, "How the icons appear", Enter, |own| own.style.motion.icons, replay)}
            {slide!(desk, "Each one lasts", "ms", range::TIME, 360, |own| own.style.motion.time, replay)}
            {slide!(desk, "Wait between pieces", "ms", range::STEP, 30, |own| own.style.motion.step, replay)}
            {choose!(desk, "Feel", Feel, |own| own.style.motion.feel, replay)}
            {choose!(desk, "Under the mouse", Hover, |own| own.style.motion.hover)}
        }
        .into_any(),
        Piece::Home => {
            let navigate = leptos_router::hooks::use_navigate();
            view! {
                <button class="try" on:click=move |_| {
                    desk.look.arrange.set(true);
                    navigate("/", leptos_router::NavigateOptions::default());
                }>"Move, stretch and add panels"</button>
                {slide!(desk, "Space between panels", "px", range::GAP, 13, |own| own.style.gap)}
                {slide!(desk, "Widest a page can be", "rem", range::WIDTH, 90, |own| own.style.width)}
                {choose!(desk, "Titles", PanelTitles, |own| own.style.titles)}
            }
            .into_any()
        }
        Piece::Css => view! {
            <p class="hint">
                "Normal CSS, for whatever isn't in the other sections. It wins over the theme, and it's applied as you \
                write it. The browser's inspector (F12) shows the name of each thing."
            </p>
            <textarea class="css" aria-label="CSS" spellcheck="false" autocomplete="off" maxlength=MAX_CSS
                placeholder=".clock { color: tomato }\n.panel-weather { rotate: -2deg }\n.launcher a:hover { scale: 1.2 }"
                prop:value=move || desk.read().css
                on:input:target=move |ev| { let css = ev.target().value(); desk.edit(|own| own.css = css); }></textarea>
        }
        .into_any(),
    }
}

fn shape_of(own: &mut OwnTheme, part: Part) -> &mut Shape {
    own.style.shapes.entry(part).or_default()
}

fn shape(desk: Desk, part: Part) -> impl IntoView {
    view! {
        {slide!(desk, "Corners", "px", range::RADIUS, 16, |own| shape_of(own, part).radius)}
        {slide!(desk, "Border", "px", range::BORDER, 0, |own| shape_of(own, part).border)}
        {choose!(desk, "Shadow", Shadow, |own| shape_of(own, part).shadow)}
        {slide!(desk, "Opacity", "%", range::PERCENT, 100, |own| shape_of(own, part).solid)}
        {slide!(desk, "Blur what's behind", "px", range::BLUR, 0, |own| shape_of(own, part).blur)}
    }
}

/// Cada opción, con su nombre y una forma de dejarla como estaba en el tema de base.
fn row(label: &'static str, on: Signal<bool>, reset: Callback<()>, control: AnyView) -> AnyView {
    view! {
        <div class="row" role="group" aria-label=label>
            <div class="row-top">
                <span>{label}</span>
                <Show when=move || on.get()>
                    <button class="reset" on:click=move |_| reset.run(())>"Reset"</button>
                </Show>
            </div>
            {control}
        </div>
    }
    .into_any()
}

fn chips(
    label: &'static str,
    names: Vec<&'static str>,
    value: Signal<Option<usize>>,
    set: Callback<Option<usize>>,
) -> AnyView {
    let chip = move |(i, name): (usize, &'static str)| {
        view! {
            <button aria-pressed=move || (value.get() == Some(i)).to_string() on:click=move |_| set.run(Some(i))>{name}</button>
        }
    };
    let list = view! { <div class="chips">{names.into_iter().enumerate().map(chip).collect_view()}</div> };
    let on = Signal::derive(move || value.get().is_some());
    row(label, on, Callback::new(move |()| set.run(None)), list.into_any())
}

fn slider(
    label: &'static str,
    unit: &'static str,
    (min, max): (u16, u16),
    rest: u16,
    value: Signal<Option<u16>>,
    set: Callback<Option<u16>>,
    after: Callback<()>,
) -> AnyView {
    let shown = move || value.get().unwrap_or(rest);
    let control = view! {
        <div class="slider">
            <input type="range" aria-label=label min=min max=max prop:value=move || shown().to_string()
                on:input:target=move |ev| set.run(ev.target().value().parse().ok())
                on:change=move |_| after.run(()) />
            <output>{move || value.get().map_or_else(|| "–".into(), |value| format!("{value}{unit}"))}</output>
        </div>
    };
    let on = Signal::derive(move || value.get().is_some());
    row(label, on, Callback::new(move |()| set.run(None)), control.into_any())
}

fn color(desk: Desk, color: Color) -> AnyView {
    let own = Memo::new(move |_| {
        let dark = desk.look.dark();
        let own = desk.read();
        if dark { own.style.dark.get(&color).cloned() } else { own.style.light.get(&color).cloned() }
    });
    let shown = move || {
        desk.painted.track();
        own.get().or_else(|| seen(color)).unwrap_or_else(|| "#808080".into())
    };
    let label = color.name();
    view! {
        <div class="row color" class:on=move || own.get().is_some()>
            <label><span>{label}</span>
                <input type="color" prop:value=shown
                    on:input:target=move |ev| desk.set_color(color, Some(ev.target().value())) /></label>
            <Show when=move || own.get().is_some()>
                <button class="reset" aria-label=format!("Reset {label}") on:click=move |_| desk.set_color(color, None)>"Reset"</button>
            </Show>
        </div>
    }
    .into_any()
}

/// El color que tiene ahora la página, para empezar por él.
fn seen(color: Color) -> Option<String> {
    let (place, property) = match color {
        Color::Bg => ("--bg", ""),
        Color::Bg2 => ("--bg2, color-mix(in srgb, var(--bg) 82%, var(--ink))", ""),
        Color::Raised | Color::Window => ("--raised", ""),
        Color::Ink => ("--ink", ""),
        Color::Soft => ("--soft", ""),
        Color::Line => ("--line", ""),
        Color::Accent => ("--accent", ""),
        Color::Good => ("--live", ""),
        Color::Warn => ("--warn", ""),
        Color::Button | Color::Field => ("--fill", ""),
        Color::Icon => ("--raised", ""),
        Color::Cpu => ("--cpu", ""),
        Color::Ram => ("--ram", ""),
        Color::Disk => ("--disk", ""),
        Color::Menu => (".topbar", "background-color"),
        Color::MenuInk => (".topbar a:not([aria-current])", "color"),
        Color::ButtonInk => ("--ink", ""),
    };
    let document = document();
    let read = |element: &Element, property: &str| {
        let style = window().get_computed_style(element).ok().flatten()?;
        hex(&style.get_property_value(property).ok()?)
    };
    if !property.is_empty() {
        return read(&document.query_selector(place).ok().flatten()?, property);
    }
    let probe = document.create_element("i").ok()?.dyn_into::<HtmlElement>().ok()?;
    HtmlElement::style(&probe).set_property("color", &format!("var({place})")).ok()?;
    document.body()?.append_child(&probe).ok()?;
    let color = read(&probe, "color");
    probe.remove();
    color
}

/// De `rgb(26 95 176 / 0.5)`, `rgba(…)` o `color(srgb 0.1 0.3 0.7)` a `#1a5fb0`.
fn hex(text: &str) -> Option<String> {
    let (kind, rest) = text.split_once('(')?;
    let (scale, rest) = match kind {
        "rgb" | "rgba" => (1.0, rest),
        "color" => (255.0, rest.strip_prefix("srgb")?),
        _ => return None,
    };
    let mut parts = rest.split([' ', ',', '/', ')']).filter_map(|part| part.parse::<f64>().ok());
    let mut part = || Some((parts.next()? * scale).round().clamp(0.0, 255.0) as u8);
    Some(format!("#{:02x}{:02x}{:02x}", part()?, part()?, part()?))
}

fn palettes(desk: Desk) -> impl IntoView {
    const COLORS: [Color; 6] =
        [Color::Bg, Color::Raised, Color::Ink, Color::Soft, Color::Line, Color::Accent];
    let option = move |(name, values): (&'static str, [&'static str; 6])| {
        let put = move |_| {
            // Con un fondo oscuro, un verde y un rojo claros.
            let dark = ink_on(values[0]) == "#fff";
            let [good, warn] = if dark { ["#4cc38a", "#ff8d7d"] } else { ["#1a7f37", "#c3222b"] };
            desk.edit(|own| {
                let (game, paper) = (own.base == Theme::Game, own.base == Theme::Paper);
                let colors = desk.colors(own);
                // Los de las piezas sueltas eran para otros colores.
                colors.retain(|color, _| matches!(color, Color::Cpu | Color::Ram | Color::Disk));
                colors.extend(COLORS.into_iter().zip(values.map(String::from)));
                colors.extend([(Color::Good, good.into()), (Color::Warn, warn.into())]);
                // En Papel no hay tarjetas.
                if paper {
                    colors.remove(&Color::Raised);
                }
                if game && own.style.back.kind.is_none() {
                    own.style.back.kind = Some(Back::Plain);
                }
            });
        };
        let bands = values.map(|value| view! { <i style:background=value></i> });
        view! { <li><button on:click=put><span class="bands">{bands.collect_view()}</span>{name}</button></li> }
    };
    view! {
        <p class="hint">"A place to start. Then change any color in its section."</p>
        <ul class="palettes" role="list">{PALETTES.map(option).collect_view()}</ul>
    }
}

/// Una rejilla de dibujos: se reconocen antes que un nombre.
fn tiles(
    label: &'static str,
    tiles: Vec<(&'static str, AnyView)>,
    value: Signal<Option<usize>>,
    base: Signal<usize>,
    set: Callback<Option<usize>>,
) -> AnyView {
    let look = use_look();
    let tile = move |(i, (name, drawing)): (usize, (&'static str, AnyView))| {
        let on = move || (value.get().unwrap_or_else(|| base.get()) == i).to_string();
        view! { <button aria-pressed=on on:click=move |_| set.run(Some(i))>{drawing}<span>{name}</span></button> }
    };
    let list = view! { <div class="tiles" style:color-scheme=move || if look.dark() { "dark" } else { "light" }>{tiles.into_iter().enumerate().map(tile).collect_view()}</div> };
    let on = Signal::derive(move || value.get().is_some());
    row(label, on, Callback::new(move |()| set.run(None)), list.into_any())
}

fn place<T: PartialEq>(all: &[T], value: Option<T>) -> Option<usize> {
    value.and_then(|value| all.iter().position(|option| *option == value))
}

fn backs(desk: Desk) -> AnyView {
    let options = Back::ALL.iter().map(|back| {
        let class = format!("mini back-{}", back.name().to_lowercase().replace(' ', "-"));
        (back.name(), view! { <i class=class></i> }.into_any())
    });
    tiles(
        "Kind",
        options.collect(),
        Signal::derive(move || place(Back::ALL, desk.read().style.back.kind)),
        // Sin elegir ninguno no se marca ninguno.
        Signal::derive(|| usize::MAX),
        Callback::new(move |at: Option<usize>| {
            desk.edit(|own| own.style.back.kind = at.map(|at| Back::ALL[at]))
        }),
    )
}

fn gauges(desk: Desk) -> AnyView {
    let sample = MachineSummary { online: true, cpu: Some(35), memory: Some(68), disk: Some(52) };
    let look = use_look();
    // El de los siurells va el último, y no sale hasta que se encuentra.
    let found = look.untracked(|look| look.siurell || look.theme == Theme::Siurell);
    let options = Gauge::ALL
        .iter()
        .filter(move |gauge| found || **gauge != Gauge::Whistles)
        .map(|gauge| (gauge.name(), draw(*gauge, sample)));
    tiles(
        "Drawing",
        options.collect(),
        Signal::derive(move || place(Gauge::ALL, desk.read().style.gauge)),
        Signal::derive(move || place(Gauge::ALL, Some(desk.read().base.gauge())).unwrap_or(0)),
        Callback::new(move |at: Option<usize>| {
            desk.edit(|own| own.style.gauge = at.map(|at| Gauge::ALL[at]))
        }),
    )
}

fn launchers(desk: Desk) -> AnyView {
    let options = Launcher::ALL.iter().enumerate().map(|(i, launcher)| {
        (launcher.name(), view! { <i class=format!("mini launcher-{i}")><i></i></i> }.into_any())
    });
    tiles(
        "Shape",
        options.collect(),
        Signal::derive(move || place(Launcher::ALL, desk.read().style.launcher)),
        Signal::derive(move || place(Launcher::ALL, Some(desk.read().base.launcher())).unwrap_or(0)),
        Callback::new(move |at: Option<usize>| {
            desk.edit(|own| own.style.launcher = at.map(|at| Launcher::ALL[at]));
        }),
    )
}

/// Cada nombre, con su letra.
fn fonts(desk: Desk, label: &'static str, titles: bool) -> AnyView {
    let read = move |own: &OwnTheme| if titles { own.style.letters.titles } else { own.style.letters.font };
    let set = move |font: Option<Font>| {
        desk.edit(|own| {
            let letters = &mut own.style.letters;
            *(if titles { &mut letters.titles } else { &mut letters.font }) = font;
        });
    };
    let option = move |font: Font| {
        view! {
            <button style=("font-family", crate::dress::family(font)) on:click=move |_| set(Some(font))
                aria-pressed=move || (read(&desk.read()) == Some(font)).to_string()>{font.name()}</button>
        }
    };
    let list = view! { <div class="chips">{Font::ALL.iter().map(|font| option(*font)).collect_view()}</div> };
    let on = Signal::derive(move || read(&desk.read()).is_some());
    row(label, on, Callback::new(move |()| set(None)), list.into_any())
}

/// Una pantalla en pequeño: se pulsa el sitio donde se quiere.
fn pad(
    label: &'static str,
    value: Signal<Option<(Edge, Align)>>,
    set: Callback<Option<(Edge, Align)>>,
) -> AnyView {
    let spots = Edge::ALL.iter().flat_map(|edge| Align::ALL.iter().map(move |align| (*edge, *align)));
    let spot = move |(edge, align): (Edge, Align)| {
        let across = match align {
            Align::Start => 2,
            Align::Center => 3,
            Align::End => 4,
        };
        let (row, column) = match edge {
            Edge::Top => (1, across),
            Edge::Bottom => (5, across),
            Edge::Left => (across, 1),
            Edge::Right => (across, 5),
        };
        let name = format!("{}, {}", edge.name(), align.name().to_lowercase());
        view! {
            <button title=name.clone() aria-label=name style:grid-area=format!("{row} / {column}")
                class:tall=matches!(edge, Edge::Left | Edge::Right)
                aria-pressed=move || (value.get() == Some((edge, align))).to_string()
                on:click=move |_| set.run(Some((edge, align)))><i></i></button>
        }
    };
    let screen = view! { <div class="pad">{spots.map(spot).collect_view()}</div> };
    let on = Signal::derive(move || value.get().is_some());
    row(label, on, Callback::new(move |()| set.run(None)), screen.into_any())
}

fn menu(desk: Desk) -> impl IntoView {
    let now = move || {
        let own = desk.read();
        own.style.menu.unwrap_or_else(|| Menu::of(own.base))
    };
    let change = move |change: &dyn Fn(&mut Menu)| {
        desk.edit(|own| {
            let mut menu = own.style.menu.unwrap_or_else(|| Menu::of(own.base));
            change(&mut menu);
            own.style.menu = Some(menu);
        });
    };
    let value = Signal::derive(move || desk.read().style.menu.map(|menu| (menu.edge, menu.align)));
    let set = Callback::new(move |to: Option<(Edge, Align)>| match to {
        Some((edge, align)) => change(&|menu| (menu.edge, menu.align) = (edge, align)),
        None => desk.edit(|own| own.style.menu = None),
    });
    let labels = Signal::derive(move || place(Labels::ALL, Some(now().labels)));
    let set_labels = Callback::new(move |at: Option<usize>| {
        if let Some(at) = at {
            change(&|menu| menu.labels = Labels::ALL[at]);
        }
    });
    let chip = move |(i, label): (usize, &Labels)| {
        view! { <button aria-pressed=move || (labels.get() == Some(i)).to_string() on:click=move |_| set_labels.run(Some(i))>{label.name()}</button> }
    };
    let float = move |(floating, name): (bool, &'static str)| {
        view! {
            <button aria-pressed=move || (now().floating == floating).to_string()
                on:click=move |_| change(&|menu| menu.floating = floating)>{name}</button>
        }
    };
    view! {
        {pad("Where it goes", value, set)}
        <div class="row"><div class="chips">
            {[(true, "Floating"), (false, "The whole side")].map(float).collect_view()}
        </div></div>
        <div class="row"><div class="chips">{Labels::ALL.iter().enumerate().map(chip).collect_view()}</div></div>
        {color(desk, Color::Menu)}{color(desk, Color::MenuInk)}
        {shape(desk, Part::Menu)}
        <p class="hint">"On a phone it's always at the bottom, near your thumb."</p>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colores_que_da_el_navegador() {
        assert_eq!(hex("rgb(26, 95, 176)").as_deref(), Some("#1a5fb0"));
        assert_eq!(hex("rgba(0, 0, 0, 0.16)").as_deref(), Some("#000000"));
        assert_eq!(hex("color(srgb 1 0.5 0 / 0.4)").as_deref(), Some("#ff8000"));
        assert_eq!(hex("oklab(0.5 0 0)"), None);
    }

    #[test]
    fn las_paletas_se_pueden_guardar() {
        for (name, colors) in PALETTES {
            assert!(colors.into_iter().all(is_color), "{name}");
        }
    }
}
