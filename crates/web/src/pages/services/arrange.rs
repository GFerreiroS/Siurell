//! Ordenar la portada: arrastrar servicios, también de una sección a otra.
use std::time::Duration;

use leptos::{ev, html, leptos_dom::helpers::WindowListenerHandle, prelude::*, task::spawn_local};
use siurell_shared::{Layout, LayoutItem, MAX_SECTION, Service};
use wasm_bindgen::JsCast;

use super::{
    default_section, find, host_name,
    logic::{Key, key},
    sections, service_icon,
};
use crate::{
    icons::Icon,
    store::{Store, use_store},
};

/// Todo va en una sola lista: un servicio es de la última sección que tiene por encima.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Entry {
    Section(RwSignal<String>),
    Service(Key),
}

/// Lo que se está arrastrando. Las medidas son de la página, no de la ventana.
#[derive(Clone)]
struct Drag {
    from: usize,
    to: usize,
    start: f64,
    /// Altura del dedo en la ventana.
    pointer: f64,
    offset: f64,
    /// Principio y alto de cada fila al empezar.
    rows: Vec<(f64, f64)>,
}

impl Drag {
    fn follow(&mut self) {
        self.offset = self.pointer + window().scroll_y().unwrap_or_default() - self.start;
        let (top, height) = self.rows[self.from];
        let middle = top + height / 2.0 + self.offset;
        let above = |(i, (top, height)): (usize, &(f64, f64))| i != self.from && top + height / 2.0 < middle;
        // Por encima de la primera sección no hay nada.
        self.to = self.rows.iter().enumerate().filter(|row| above(*row)).count().max(1);
    }

    /// Cuánto se aparta la fila `i`.
    fn shift(&self, i: usize) -> f64 {
        let height = self.rows[self.from].1;
        match i {
            _ if i == self.from => self.offset,
            _ if self.from < i && i <= self.to => -height,
            _ if self.to <= i && i < self.from => height,
            _ => 0.0,
        }
    }
}

#[component]
pub fn Arrange(open: RwSignal<bool>) -> impl IntoView {
    let store = use_store();
    let entries = RwSignal::new(store.overview.with_untracked(|o| {
        let services = o.iter().flat_map(|o| &o.services).filter(|s| !s.archived).collect::<Vec<_>>();
        let mut entries = Vec::new();
        for (title, services) in sections(services) {
            entries.push(Entry::Section(RwSignal::new(title)));
            entries.extend(services.into_iter().map(|s| Entry::Service(key(s))));
        }
        entries
    }));
    let list = NodeRef::<html::Ul>::new();
    let drag = RwSignal::new(None::<Drag>);
    let busy = RwSignal::new(false);
    let listeners = StoredValue::new_local(Vec::<WindowListenerHandle>::new());
    let scroller = StoredValue::new_local(None::<IntervalHandle>);

    let release = move || {
        listeners.update_value(|l| l.drain(..).for_each(WindowListenerHandle::remove));
        scroller.update_value(|s| {
            if let Some(s) = s.take() {
                s.clear();
            }
        });
    };
    on_cleanup(release);
    let shift = move |from: usize, to: usize| {
        entries.update(|e| {
            let entry = e.remove(from);
            e.insert(to, entry);
        });
    };
    let start = move |ev: ev::PointerEvent, from: usize| {
        let Some(list) = list.get_untracked() else { return };
        if ev.button() != 0 || drag.with_untracked(Option::is_some) {
            return;
        }
        ev.prevent_default();
        let scroll = window().scroll_y().unwrap_or_default();
        let rows = list.children();
        let rows = (0..rows.length()).filter_map(|i| rows.item(i)).map(|row| {
            let rect = row.get_bounding_client_rect();
            (rect.top() + scroll, rect.height())
        });
        let pointer = f64::from(ev.client_y());
        let (start, rows) = (pointer + scroll, rows.collect());
        drag.set(Some(Drag { from, to: from, start, pointer, offset: 0.0, rows }));
        let moved = window_event_listener(ev::pointermove, move |ev| {
            drag.update(|d| {
                if let Some(d) = d {
                    d.pointer = f64::from(ev.client_y());
                    d.follow();
                }
            });
        });
        let dropped = window_event_listener(ev::pointerup, move |_| {
            release();
            if let Some(d) = drag.get_untracked() {
                drag.set(None);
                shift(d.from, d.to);
            }
        });
        let cancelled = window_event_listener(ev::pointercancel, move |_| {
            release();
            drag.set(None);
        });
        listeners.set_value(vec![moved, dropped, cancelled]);
        // Junto al borde de la ventana, la página avanza sola.
        let step = move || {
            let height = window().inner_height().ok().and_then(|h| h.as_f64()).unwrap_or_default();
            let Some(pointer) = drag.with_untracked(|d| d.as_ref().map(|d| d.pointer)) else { return };
            let speed = if pointer < 90.0 {
                -9.0
            } else if pointer > height - 120.0 {
                9.0
            } else {
                return;
            };
            window().scroll_by_with_x_and_y(0.0, speed);
            drag.update(|d| {
                if let Some(d) = d {
                    d.follow();
                }
            });
        };
        scroller.set_value(set_interval_with_handle(step, Duration::from_millis(16)).ok());
    };
    let on_key = move |ev: ev::KeyboardEvent, from: usize| {
        let to = match ev.key().as_str() {
            "ArrowUp" if from > 1 => from - 1,
            "ArrowDown" if from + 1 < entries.with_untracked(Vec::len) => from + 1,
            _ => return,
        };
        ev.prevent_default();
        shift(from, to);
        // Al mover la fila pierde el foco.
        request_animation_frame(move || {
            let row = list.get_untracked().and_then(|list| list.children().item(to as u32));
            let handle = row.and_then(|row| row.query_selector(".arrange-handle").ok().flatten());
            if let Some(handle) = handle.and_then(|h| h.dyn_into::<web_sys::HtmlElement>().ok()) {
                let _ = handle.focus();
            }
        });
    };
    let add = move |_| {
        entries.update(|e| e.insert(0, Entry::Section(RwSignal::new(String::new()))));
        request_animation_frame(move || {
            let input = list.get_untracked().and_then(|list| list.query_selector("input").ok().flatten());
            if let Some(input) = input.and_then(|i| i.dyn_into::<web_sys::HtmlElement>().ok()) {
                let _ = input.focus();
            }
        });
    };
    let save = move |services: Vec<LayoutItem>| {
        busy.set(true);
        spawn_local(async move {
            let result = store.put::<()>("/layout", &Layout { services }).await;
            busy.try_set(false);
            match result {
                Ok(()) => {
                    store.refresh().await;
                    open.set(false);
                }
                Err(err) => store.notify_error(&err),
            }
        });
    };

    let row = move |entry: Entry| {
        let this = entry.clone();
        let index = Memo::new(move |_| entries.with(|e| e.iter().position(|e| *e == this)).unwrap_or(0));
        let transform = move || {
            let shift = drag.with(|d| d.as_ref().map_or(0.0, |d| d.shift(index.get())));
            if shift == 0.0 { String::new() } else { format!("translateY({shift}px)") }
        };
        let held = move || drag.with(|d| d.as_ref().is_some_and(|d| d.from == index.get()));
        match entry {
            Entry::Section(name) => view! {
                <li class="arrange-section" style:transform=transform>
                    <input type="text" aria-label="Section name" placeholder="Section name" maxlength=MAX_SECTION
                        autocomplete="off" bind:value=name />
                    <button class="bare" title="Move this section up" aria-label=move || format!("Move {} up", name.get())
                        disabled=move || index.get() == 0
                        on:click=move |_| entries.update(|e| section_up(e, index.get_untracked()))>
                        <Icon name="up" />
                    </button>
                    <button class="bare" title="Remove this section" aria-label=move || format!("Remove {}", name.get())
                        on:click=move |_| entries.update(|e| remove_section(store, e, index.get_untracked()))>
                        <Icon name="close" />
                    </button>
                </li>
            }
            .into_any(),
            Entry::Service(key) => {
                let place = key.clone();
                let service = Memo::new(move |_| find(store, &key).unwrap_or_default());
                view! {
                    <li class="arrange-service" class:held=held style:transform=transform>
                        {service_icon(service)}
                        <span>{move || service.with(|s| s.title().to_string())}<small>{move || host_name(store, &place)}</small></span>
                        <button class="bare arrange-handle" title="Drag to move. With the keyboard, up and down arrows"
                            aria-label=move || format!("Move {}", service.with(|s| s.title().to_string()))
                            on:pointerdown=move |ev| start(ev, index.get_untracked())
                            on:keydown=move |ev| on_key(ev, index.get_untracked())>
                            <Icon name="grip" />
                        </button>
                    </li>
                }
                .into_any()
            }
        }
    };

    view! {
        <section class="arrange" aria-label="Arrange services">
            <div class="arrange-bar">
                <button class="quiet" on:click=add><Icon name="plus" />"New section"</button>
                <span></span>
                <button class="quiet" on:click=move |_| open.set(false)>"Cancel"</button>
                <button disabled=busy on:click=move |_| save(items(store, &entries.get_untracked()))>"Done"</button>
            </div>
            <ul class="group" role="list" node_ref=list class:dragging=move || drag.with(Option::is_some)>
                <For each=move || entries.get() key=Clone::clone children=row />
            </ul>
            <button class="bare" disabled=busy on:click=move |_| save(Vec::new())>"Back to automatic order"</button>
        </section>
    }
}

/// Lo que hay que guardar. Una sección que es la de siempre, o que no tiene nombre, no se apunta.
fn items(store: Store, entries: &[Entry]) -> Vec<LayoutItem> {
    let mut section = String::new();
    let mut items = Vec::new();
    for entry in entries {
        match entry {
            Entry::Section(name) => section = name.get_untracked().trim().to_string(),
            Entry::Service(key) => {
                let usual = find(store, key).is_some_and(|s| default_section(&s) == section);
                items.push(LayoutItem {
                    host_id: key.0.clone(),
                    id: key.1.clone(),
                    section: Some(section.clone()).filter(|s| !usual && !s.is_empty()),
                });
            }
        }
    }
    items
}

/// Dónde acaba la sección que empieza en `at`.
fn section_end<T>(entries: &[T], at: usize, is_section: impl Fn(&T) -> bool) -> usize {
    entries[at + 1..].iter().position(is_section).map_or(entries.len(), |next| at + 1 + next)
}

fn is_section(entry: &Entry) -> bool {
    matches!(entry, Entry::Section(_))
}

/// La cambia por la de encima, con todo lo que lleva.
fn section_up(entries: &mut [Entry], at: usize) {
    let Some(previous) = entries[..at].iter().rposition(is_section) else { return };
    let end = section_end(entries, at, is_section);
    entries[previous..end].rotate_left(at - previous);
}

/// Sus servicios vuelven a la sección que les toca.
fn remove_section(store: Store, entries: &mut Vec<Entry>, at: usize) {
    let end = section_end(entries, at, is_section);
    let removed: Vec<_> = entries.drain(at..end).skip(1).collect();
    for entry in removed {
        let Entry::Service(key) = &entry else { continue };
        let home = find(store, key).as_ref().map_or("Apps", |s: &Service| default_section(s));
        let named = |e: &Entry| matches!(e, Entry::Section(name) if name.get_untracked() == home);
        let at = entries.iter().position(named).unwrap_or_else(|| {
            entries.push(Entry::Section(RwSignal::new(home.to_string())));
            entries.len() - 1
        });
        let end = section_end(entries, at, is_section);
        entries.insert(end, entry);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drag(from: usize, offset: f64) -> Drag {
        let rows = (0..5).map(|i| (100.0 + f64::from(i) * 50.0, 50.0)).collect::<Vec<_>>();
        let (top, height) = rows[from];
        let middle = top + height / 2.0 + offset;
        let above = rows.iter().enumerate().filter(|(i, (t, h))| *i != from && t + h / 2.0 < middle).count();
        Drag { from, to: above.max(1), start: 0.0, pointer: 0.0, offset, rows }
    }

    #[test]
    fn las_demas_filas_dejan_hueco() {
        let down = drag(1, 110.0);
        assert_eq!(down.to, 3);
        assert_eq!([0, 1, 2, 3, 4].map(|i| down.shift(i)), [0.0, 110.0, -50.0, -50.0, 0.0]);
        let up = drag(4, -120.0);
        assert_eq!([0, 1, 2, 3, 4].map(|i| up.shift(i)), [0.0, 0.0, 50.0, 50.0, -120.0]);
        // Nunca por encima de la primera sección.
        assert_eq!(drag(3, -900.0).to, 1);
    }

    #[test]
    fn hasta_donde_llega_una_seccion() {
        let entries = ["#", "a", "b", "#", "c"];
        assert_eq!(section_end(&entries, 0, |e| *e == "#"), 3);
        assert_eq!(section_end(&entries, 3, |e| *e == "#"), 5);
    }
}
