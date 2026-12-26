//! Home: paneles en una cuadrícula, que se mueven, se estiran, se quitan y se añaden.
mod panels;

use leptos::{ev, html, prelude::*};
use leptos_router::{
    NavigateOptions,
    hooks::{use_location, use_navigate},
};
use siurell_shared::{
    COLUMNS, MAX_PANELS, MAX_ROWS, Panel, PanelKind, ROWS, default_panels, free_spot, settle,
};
use wasm_bindgen::JsCast;

use self::panels::{
    ActivityPanel, Clock, Greeting, Machines, MostUsed, Note, OneService, StatusLine, WeatherPanel, WebSearch,
};
use super::{
    calendar::{AgendaCard, Calendar, EventForm, MonthCard},
    info::Now,
    services::LoadError,
};
use crate::{icons::Icon, look::use_look, store::use_store, ui::Modal};

/// En el móvil van una tras otra, de lado. Lo demás, encima.
fn is_card(kind: PanelKind) -> bool {
    use PanelKind::*;
    !matches!(kind, Greeting | Clock | Search | Status | Services)
}

/// Un panel que se está moviendo o estirando.
#[derive(Clone)]
struct Drag {
    id: u32,
    stretch: bool,
    /// Dónde se pulsó, y lo que mide una casilla.
    from: (f64, f64),
    cell: (f64, f64),
    before: Vec<Panel>,
}

#[derive(Clone, Copy)]
struct Board {
    /// Los que se están colocando. `None` si no se está editando.
    draft: RwSignal<Option<Vec<Panel>>>,
    shown: Memo<Vec<Panel>>,
    drag: StoredValue<Option<Drag>>,
    /// El que se lleva con el ratón, y lo que le falta para llegar hasta él.
    held: RwSignal<Option<(u32, f64, f64)>>,
    grid: NodeRef<html::Div>,
}

impl Board {
    fn update(self, change: impl FnOnce(&mut Vec<Panel>)) {
        self.draft.update(|draft| {
            if let Some(panels) = draft {
                change(panels);
            }
        });
    }

    /// Cambia el sitio o el tamaño de uno y aparta a los demás. Dice cuántas casillas se ha movido de verdad.
    fn place(self, before: &[Panel], id: u32, stretch: bool, (dx, dy): (i32, i32)) -> (i32, i32) {
        let mut panels = before.to_vec();
        let Some(panel) = panels.iter_mut().find(|panel| panel.id == id) else { return (0, 0) };
        let (x, y) = (i32::from(panel.x), i32::from(panel.y));
        let limit = |value: i32, min: u8, max: u8| value.clamp(min.into(), max.max(min).into()) as u8;
        if stretch {
            let (min_w, min_h) = panel.kind.min();
            panel.w = limit(i32::from(panel.w) + dx, min_w, COLUMNS - panel.x);
            panel.h = limit(i32::from(panel.h) + dy, min_h, MAX_ROWS - panel.y);
        } else {
            panel.x = limit(x + dx, 0, COLUMNS - panel.w);
            panel.y = limit(y + dy, 0, MAX_ROWS - panel.h);
        }
        let moved = (i32::from(panel.x) - x, i32::from(panel.y) - y);
        let panels = settle(&panels, id);
        if panels.iter().all(|panel| panel.bottom() <= MAX_ROWS) {
            self.draft.set(Some(panels));
        }
        moved
    }

    fn add(self, kind: PanelKind) {
        self.update(|panels| {
            let id = panels.iter().map(|panel| panel.id).max().unwrap_or(0) + 1;
            let (w, h) = kind.size();
            let (x, y) = free_spot(panels, (w, h));
            panels.push(Panel::new(id, kind, (x, y, w, h)));
        });
    }
}

#[component]
pub fn Home() -> impl IntoView {
    let store = use_store();
    let look = use_look();
    provide_context(Now::start());
    provide_context(Calendar::start());
    let draft = RwSignal::new(None::<Vec<Panel>>);
    let shown = Memo::new(move |_| draft.get().unwrap_or_else(|| look.panels()));
    let board =
        Board { draft, shown, drag: StoredValue::new(None), held: RwSignal::new(None), grid: NodeRef::new() };
    let editing = Memo::new(move |_| draft.with(Option::is_some));
    let full = Memo::new(move |_| shown.with(Vec::len) >= MAX_PANELS);
    let adding = RwSignal::new(false);
    let edit = move || draft.set(Some(shown.get_untracked()));
    // Así llega desde Ajustes.
    if use_location().search.with_untracked(|search| search.contains("edit")) {
        edit();
        let navigate = use_navigate();
        request_animation_frame(move || {
            navigate("/", NavigateOptions { replace: true, ..Default::default() });
        });
    }
    Effect::new(move || {
        if look.arrange.get() {
            look.arrange.set(false);
            edit();
        }
    });
    let finish = move || {
        let Some(mut panels) = draft.get_untracked() else { return };
        // Así se leen, y así salen en el móvil: de arriba abajo.
        panels.sort_by_key(|panel| (panel.y, panel.x));
        look.change(|look| look.set_home(Some(panels)));
        draft.set(None);
    };

    // Clic derecho en un sitio que no tiene menú propio.
    let menu = move |ev: ev::MouseEvent| {
        let target = ev.target().and_then(|target| target.dyn_into::<web_sys::Element>().ok());
        let own = "[data-menu], a, button, input, textarea, select, dialog";
        let own = target.and_then(|target| target.closest(own).ok().flatten()).is_some();
        let small = window().match_media("(max-width: 63.99rem)").ok().flatten().is_some_and(|m| m.matches());
        if ev.shift_key() || own || small || editing.get_untracked() {
            return;
        }
        ev.prevent_default();
        edit();
    };
    let escape = window_event_listener(ev::keydown, move |ev| {
        if ev.key() == "Escape" && !adding.get_untracked() && editing.get_untracked() {
            draft.set(None);
        }
    });
    on_cleanup(move || escape.remove());

    let slots = move |cards: bool| {
        let ids = Memo::new(move |_| {
            let mut ids: Vec<_> = shown.with(|panels| {
                panels.iter().filter(|p| is_card(p.kind) == cards).map(|p| (p.y, p.x, p.id, p.kind)).collect()
            });
            // Mientras se mueven no cambian de orden: se soltaría el que se lleva.
            ids.sort_by_key(|(y, x, id, _)| if editing.get() { (0, 0, *id) } else { (*y, *x, *id) });
            ids.into_iter().map(|(.., id, kind)| (id, kind)).collect::<Vec<_>>()
        });
        view! {
            <For each=move || ids.get() key=|slot| *slot let((id, kind))><Slot board id kind editing /></For>
        }
    };
    let rows = move || shown.with(|p| p.iter().map(Panel::bottom).max().unwrap_or(0).max(ROWS)).to_string();
    view! {
        <div class="start" class:editing=editing on:contextmenu=menu>
            <Show when=move || store.load_error.with(Option::is_some)><LoadError /></Show>
            <div class="board" node_ref=board.grid style=("--all-rows", rows)>
                {slots(false)}
                <div class="board-cards">{slots(true)}</div>
            </div>
            <Show when=move || !editing.get()>
                <button class="round quiet board-edit" aria-label="Edit Home" title="Edit Home" on:click=move |_| edit()>
                    <Icon name="pencil" />
                </button>
            </Show>
            <Show when=move || editing.get()>
                <div class="board-bar" role="toolbar" aria-label="Edit Home">
                    <button class="quiet" on:click=move |_| adding.set(true)
                        disabled=full><Icon name="plus" />"Add panel"</button>
                    <button class="quiet" on:click=move |_| {
                        draft.set(Some(default_panels(look.untracked(|look| look.theme))));
                    }>"Start over"</button>
                    <button class="quiet" on:click=move |_| draft.set(None)>"Cancel"</button>
                    <button on:click=move |_| finish()>"Done"</button>
                </div>
            </Show>
            <Modal open=adding title="Add panel"><AddPanel board open=adding /></Modal>
            <EventForm />
        </div>
    }
}

#[component]
fn AddPanel(board: Board, open: RwSignal<bool>) -> impl IntoView {
    let look = use_look();
    let missing = move || {
        board.shown.with(|panels| {
            let there = |kind: &PanelKind| panels.iter().any(|panel| panel.kind == *kind);
            let found = look.with(|look| look.siurell);
            let offered =
                |kind: &PanelKind| (found || *kind != PanelKind::Meme) && (kind.many() || !there(kind));
            PanelKind::ALL.into_iter().filter(offered).collect::<Vec<_>>()
        })
    };
    let option = move |kind: PanelKind| {
        let add = move |_| {
            board.add(kind);
            open.set(false);
        };
        view! { <li><button class="quiet" on:click=add><strong>{kind.name()}</strong><span>{about(kind)}</span></button></li> }
    };
    view! { <ul class="add-panel" role="list">{move || missing().into_iter().map(option).collect_view()}</ul> }
}

fn about(kind: PanelKind) -> &'static str {
    match kind {
        PanelKind::Greeting => "Good morning and the date",
        PanelKind::Clock => "The time",
        PanelKind::Search => "Search the web",
        PanelKind::Status => "What's wrong, if anything",
        PanelKind::Services => "The ones you open the most",
        PanelKind::Calendar => "The month, with holidays",
        PanelKind::Agenda => "The events of a day",
        PanelKind::Weather => "Now and the next days",
        PanelKind::Machines => "CPU, memory and disk",
        PanelKind::Activity => "What has happened lately",
        PanelKind::Notes => "A place to write",
        PanelKind::Service => "The data it sends",
        PanelKind::Meme => "Humour from the village",
    }
}

/// Un panel en su sitio. Al editar lleva encima una capa con la que se mueve.
#[component]
fn Slot(board: Board, id: u32, kind: PanelKind, editing: Memo<bool>) -> impl IntoView {
    let look = use_look();
    let panel = Memo::new(move |old: Option<&Panel>| {
        let found = board.shown.with(|panels| panels.iter().find(|panel| panel.id == id).cloned());
        // Justo antes de irse ya no está en la lista.
        found.or_else(|| old.cloned()).unwrap_or_else(|| Panel::new(id, kind, (0, 0, 1, 1)))
    });
    let part = |value: u8| format!("{}%", f64::from(value) * 100.0 / f64::from(COLUMNS));
    let row = |value: u8| format!("calc(var(--row) * {value})");
    let held = move || board.held.get().filter(|(held, ..)| *held == id);
    let setting = Signal::derive(move || panel.with(|panel| panel.setting.clone()));
    let write = Callback::new(move |text: String| {
        look.change(|look| {
            let mut panels = look.home();
            if let Some(panel) = panels.iter_mut().find(|panel| panel.id == id) {
                panel.setting = text;
            }
            look.set_home(Some(panels));
        });
    });
    let content = match kind {
        PanelKind::Greeting => view! { <Greeting /> }.into_any(),
        PanelKind::Clock => view! { <Clock /> }.into_any(),
        PanelKind::Search => view! { <WebSearch /> }.into_any(),
        PanelKind::Status => view! { <StatusLine /> }.into_any(),
        PanelKind::Services => {
            view! { <MostUsed size=Signal::derive(move || panel.with(|p| (p.w, p.h))) /> }.into_any()
        }
        PanelKind::Calendar => view! { <MonthCard /> }.into_any(),
        PanelKind::Agenda => view! { <AgendaCard /> }.into_any(),
        PanelKind::Weather => view! { <WeatherPanel /> }.into_any(),
        PanelKind::Machines => view! { <Machines /> }.into_any(),
        PanelKind::Activity => view! { <ActivityPanel /> }.into_any(),
        PanelKind::Notes => view! { <Note text=setting save=write /> }.into_any(),
        PanelKind::Service => view! { <OneService key=setting /> }.into_any(),
        PanelKind::Meme => view! { <crate::siurell::Meme /> }.into_any(),
    };
    // Con el mismo nombre en dos temas, va de un sitio al otro al cambiar.
    let name = if kind.many() { format!("panel-{id}") } else { format!("panel-{}", slug(kind)) };
    view! {
        <div class=format!("panel panel-{}", slug(kind)) style=("--name", name) class:held=move || held().is_some()
            style:left=move || panel.with(|p| part(p.x)) style:width=move || panel.with(|p| part(p.w))
            style:top=move || panel.with(|p| row(p.y)) style:height=move || panel.with(|p| row(p.h))
            style:translate=move || held().map(|(_, x, y)| format!("{x}px {y}px"))>
            // Lo que escriben los temas en la barra de una ventana.
            <div class="panel-title" aria-hidden="true">{kind.name()}</div>
            <div class="panel-body" inert=editing>{content}</div>
            <Show when=move || editing.get()><Grip board id kind setting /></Show>
        </div>
    }
}

fn slug(kind: PanelKind) -> String {
    kind.name().to_lowercase().replace(' ', "-")
}

/// La capa de un panel al editar: se arrastra, se estira por la esquina y tiene un aspa. Con el teclado, las
/// flechas lo mueven, y con Mayúsculas lo estiran.
#[component]
fn Grip(board: Board, id: u32, kind: PanelKind, setting: Signal<String>) -> impl IntoView {
    let store = use_store();
    let start = move |ev: ev::PointerEvent, stretch: bool| {
        let (Some(grid), true) = (board.grid.get_untracked(), ev.button() == 0) else { return };
        ev.stop_propagation();
        let rect = grid.get_bounding_client_rect();
        let rows = board.shown.with_untracked(|p| p.iter().map(Panel::bottom).max().unwrap_or(0).max(ROWS));
        let target = ev.current_target().and_then(|target| target.dyn_into::<web_sys::Element>().ok());
        if let Some(target) = target {
            let _ = target.set_pointer_capture(ev.pointer_id());
        }
        board.drag.set_value(Some(Drag {
            id,
            stretch,
            from: (ev.page_x().into(), ev.page_y().into()),
            cell: (rect.width() / f64::from(COLUMNS), rect.height() / f64::from(rows)),
            before: board.shown.get_untracked(),
        }));
        board.held.set(Some((id, 0.0, 0.0)));
    };
    let drag = move |ev: ev::PointerEvent| {
        let Some(Drag { id, stretch, from, cell, before }) = board.drag.get_value() else { return };
        let (dx, dy) = (f64::from(ev.page_x()) - from.0, f64::from(ev.page_y()) - from.1);
        let cells = ((dx / cell.0).round() as i32, (dy / cell.1).round() as i32);
        let moved = board.place(&before, id, stretch, cells);
        // Al moverlo sigue al ratón, aunque su sitio vaya de casilla en casilla.
        let rest = if stretch {
            (0.0, 0.0)
        } else {
            (dx - f64::from(moved.0) * cell.0, dy - f64::from(moved.1) * cell.1)
        };
        board.held.set(Some((id, rest.0, rest.1)));
    };
    let drop_it = move |_| {
        board.drag.set_value(None);
        board.held.set(None);
    };
    let keys = move |ev: ev::KeyboardEvent| {
        let step = match ev.key().as_str() {
            "ArrowLeft" => (-1, 0),
            "ArrowRight" => (1, 0),
            "ArrowUp" => (0, -1),
            "ArrowDown" => (0, 1),
            _ => return,
        };
        ev.prevent_default();
        board.place(&board.shown.get_untracked(), id, ev.shift_key(), step);
    };
    let remove = move |_| board.update(|panels| panels.retain(|panel| panel.id != id));
    // Los que envían datos, primero.
    let services = move || {
        let mut found: Vec<_> = store.overview.with(|o| {
            let services = o.iter().flat_map(|o| &o.services).filter(|s| !s.archived);
            services
                .map(|s| (s.info.is_none(), s.title().to_string(), format!("{}/{}", s.host_id, s.id)))
                .collect()
        });
        found.sort();
        found
    };
    let choose = move |key: String| {
        board.update(|panels| {
            if let Some(panel) = panels.iter_mut().find(|panel| panel.id == id) {
                panel.setting = key;
            }
        });
    };
    let name = kind.name();
    view! {
        <div class="grip" tabindex="0" role="button" aria-label=format!("{name}. Arrows move it, Shift and arrows resize it")
            on:pointerdown=move |ev| start(ev, false) on:pointermove=drag on:pointerup=drop_it on:pointercancel=drop_it
            on:keydown=keys>
            <span>{name}</span>
            {(kind == PanelKind::Service).then(|| view! {
                <select aria-label="Which service" on:pointerdown=|ev| ev.stop_propagation() on:keydown=|ev| ev.stop_propagation()
                    on:change:target=move |ev| choose(ev.target().value())>
                    <option value="" selected=move || setting.get().is_empty()>"Choose a service"</option>
                    {move || services().into_iter().map(|(_, name, key)| {
                        let selected = setting.get() == key;
                        view! { <option value=key selected=selected>{name}</option> }
                    }).collect_view()}
                </select>
            })}
            <i class="grip-size" on:pointerdown=move |ev| start(ev, true) on:pointermove=drag on:pointerup=drop_it on:pointercancel=drop_it></i>
        </div>
        <button class="round grip-remove" aria-label=format!("Remove {name}") title="Remove" on:click=remove><Icon name="close" /></button>
    }
}
