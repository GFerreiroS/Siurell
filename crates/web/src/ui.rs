//! Piezas comunes de la interfaz.
use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use leptos::{ev, html, prelude::*};
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlDocument, HtmlElement, HtmlTextAreaElement};

pub fn now_ms() -> f64 {
    window().performance().map_or(0.0, |p| p.now())
}

/// Identificador único para enlazar etiquetas y campos.
pub fn unique_id(prefix: &str) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!("{prefix}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Campo de texto con etiqueta, ayuda y error.
#[component]
pub fn TextField(
    label: &'static str,
    value: RwSignal<String>,
    #[prop(default = "text")] kind: &'static str,
    #[prop(default = "off")] autocomplete: &'static str,
    #[prop(optional)] placeholder: &'static str,
    #[prop(optional)] hint: &'static str,
    #[prop(optional, into)] error: Signal<Option<String>>,
    #[prop(optional)] required: bool,
    #[prop(optional)] autofocus: bool,
) -> impl IntoView {
    let id = unique_id("campo");
    let note = format!("{id}-nota");
    let input = NodeRef::<html::Input>::new();
    Effect::new(move || {
        if autofocus && let Some(input) = input.get() {
            let _ = input.focus();
        }
    });
    view! {
        <div class="field" class:invalid=move || error.with(Option::is_some)>
            <label for=id.clone()>{label}</label>
            <input node_ref=input id=id.clone() type=kind autocomplete=autocomplete placeholder=placeholder
                required=required aria-describedby=note.clone()
                aria-invalid=move || error.with(Option::is_some).then_some("true")
                bind:value=value />
            <p class="note" id=note>{move || error.get().unwrap_or_else(|| hint.into())}</p>
        </div>
    }
}

/// Copia un texto. El portapapeles moderno solo funciona por https; esto también va por http.
pub fn copy(text: &str) -> bool {
    let document = document();
    let input = document.create_element("textarea").ok();
    let input = input.and_then(|el| el.dyn_into::<HtmlTextAreaElement>().ok());
    let (Some(input), Some(body)) = (input, document.body()) else { return false };
    input.set_value(text);
    input.set_class_name("home-sr");
    drop(body.append_child(&input));
    input.select();
    let copied = document.unchecked_into::<HtmlDocument>().exec_command("copy").unwrap_or(false);
    input.remove();
    copied
}

/// Lo que tarda en irse la hoja: hasta entonces conserva lo que enseña.
const LEAVE: Duration = Duration::from_millis(450);
/// A partir de este ancho la hoja sale en el centro (igual que en `base.css`).
const WIDE: &str = "(min-width: 45.01rem)";

/// El dedo que arrastra la hoja: dónde empezó, dónde y cuándo estaba, y a qué velocidad iba (px/s).
#[derive(Clone, Copy)]
struct Drag {
    start: f64,
    at: f64,
    time: f64,
    speed: f64,
}

/// Hoja nativa: Escape y el foco los gestiona el navegador. En el móvil sale de abajo y se cierra arrastrando.
#[component]
pub fn Sheet(
    open: RwSignal<bool>,
    /// Identificador del título.
    labelled_by: String,
    /// Centro de lo que la abre, en la ventana: sale de ahí.
    #[prop(optional, into)]
    from: Signal<Option<(f64, f64)>>,
    /// Pulsar fuera la cierra. En un formulario se perdería lo escrito.
    #[prop(optional)]
    light: bool,
    children: ChildrenFn,
) -> impl IntoView {
    let dialog = NodeRef::<html::Dialog>::new();
    // Cambia cada vez que se abre: el contenido siempre empieza limpio.
    let turn = RwSignal::new(None::<u32>);
    let turns = StoredValue::new(0);
    Effect::new(move || {
        let Some(dialog) = dialog.get() else { return };
        if open.get() {
            if dialog.open() {
                return;
            }
            turns.update_value(|n| *n += 1);
            turn.set(Some(turns.get_value()));
            drop(dialog.show_modal());
            // Con el contenido puesto, y antes de que se vea.
            request_animation_frame(move || {
                let place = from.try_get_untracked().flatten().map_or("50% 50%".into(), |(x, y)| {
                    format!(
                        "{}px {}px",
                        x - f64::from(dialog.offset_left()),
                        y - f64::from(dialog.offset_top())
                    )
                });
                drop(HtmlElement::style(&dialog).set_property("transform-origin", &place));
            });
        } else {
            dialog.close();
            let leaving = turn.get_untracked();
            set_timeout(
                move || {
                    if turn.try_get_untracked() == Some(leaving) && open.try_get_untracked() == Some(false) {
                        turn.set(None);
                    }
                },
                LEAVE,
            );
        }
    });

    let drag = StoredValue::new(None::<Drag>);
    let style = move |name: &str, value: &str| {
        if let Some(dialog) = dialog.get_untracked() {
            drop(HtmlElement::style(&dialog).set_property(name, value));
        }
    };
    let grab = move |ev: ev::PointerEvent| {
        if window().match_media(WIDE).ok().flatten().is_some_and(|wide| wide.matches()) {
            return;
        }
        if let Some(grip) = ev.current_target().and_then(|t| t.dyn_into::<Element>().ok()) {
            drop(grip.set_pointer_capture(ev.pointer_id()));
        }
        let y = f64::from(ev.client_y());
        drag.set_value(Some(Drag { start: y, at: y, time: ev.time_stamp(), speed: 0.0 }));
        style("transition", "none");
    };
    let follow = move |ev: ev::PointerEvent| {
        let Some(old) = drag.get_value() else { return };
        let (y, time) = (f64::from(ev.client_y()), ev.time_stamp());
        if time > old.time {
            let speed = (y - old.at) / (time - old.time) * 1000.0;
            // Media con la anterior: un solo movimiento es muy ruidoso.
            drag.set_value(Some(Drag { at: y, time, speed: (speed + old.speed) / 2.0, ..old }));
        }
        style("transform", &format!("translateY({}px)", pulled(y - old.start)));
    };
    let release = move |ev: ev::PointerEvent| {
        let Some(last) = drag.get_value() else { return };
        drag.set_value(None);
        style("transition", "");
        style("transform", "");
        // Parado un rato antes de soltar ya no lleva impulso.
        let speed = if ev.time_stamp() - last.time > 100.0 { 0.0 } else { last.speed };
        let height = dialog.get_untracked().map_or(0, |dialog| dialog.offset_height());
        if last.at - last.start + coast(speed) > f64::from(height) / 2.0 {
            open.set(false);
        }
    };
    let outside = move |ev: ev::MouseEvent| {
        let itself = dialog.get_untracked().is_some_and(|dialog| {
            ev.target().is_some_and(|target| target == *dialog.unchecked_ref::<web_sys::EventTarget>())
        });
        if light && itself {
            open.set(false);
        }
    };
    view! {
        <dialog node_ref=dialog aria-labelledby=labelled_by on:close=move |_| open.set(false) on:click=outside>
            <div class="sheet-grip" on:pointerdown=grab on:pointermove=follow on:pointerup=release
                on:pointercancel=release></div>
            <div class="sheet-body">{move || turn.get().map(|_| children())}</div>
        </dialog>
    }
}

/// Hacia abajo va con el dedo; hacia arriba se resiste cada vez más.
fn pulled(distance: f64) -> f64 {
    const SPACE: f64 = 400.0;
    if distance >= 0.0 { distance } else { distance * SPACE * 0.55 / (SPACE - 0.55 * distance) }
}

/// Píxeles que aún recorrería al soltarla a esa velocidad, como al desplazar una lista.
fn coast(speed: f64) -> f64 {
    const SLOWDOWN: f64 = 0.998;
    speed / 1000.0 * SLOWDOWN / (1.0 - SLOWDOWN)
}

/// Hoja con título.
#[component]
pub fn Modal(
    open: RwSignal<bool>,
    #[prop(into)] title: Signal<String>,
    children: ChildrenFn,
) -> impl IntoView {
    let heading = StoredValue::new(unique_id("titulo"));
    let children = StoredValue::new(children);
    view! {
        <Sheet open labelled_by=heading.get_value()>
            <h2 id=heading.get_value()>{move || title.get()}</h2>
            {children.with_value(|children| children())}
        </Sheet>
    }
}

/// Confirmación de una acción que no se puede deshacer.
#[component]
pub fn Confirm(
    open: RwSignal<bool>,
    #[prop(into)] title: Signal<String>,
    /// Qué se pierde al confirmar.
    #[prop(into)]
    message: Signal<String>,
    /// Texto del botón: el verbo de la acción, por ejemplo «Eliminar».
    action: &'static str,
    #[prop(into)] on_confirm: Callback<()>,
) -> impl IntoView {
    view! {
        <Modal open title>
            <p>{move || message.get()}</p>
            <div class="actions">
                <button class="danger" on:click=move |_| {
                    open.set(false);
                    on_confirm.run(());
                }>{action}</button>
                <button class="quiet" on:click=move |_| open.set(false)>"Cancel"</button>
            </div>
        </Modal>
    }
}

/// Lo que se pliega: crece y encoge con una animación. Plegado sigue en la página, pero no se puede alcanzar.
#[component]
pub fn Fold(#[prop(into)] open: Signal<bool>, children: Children) -> impl IntoView {
    view! {
        <div class="fold" class:open=open inert=move || !open.get()><div>{children()}</div></div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_hoja_se_resiste_hacia_arriba() {
        assert_eq!(pulled(120.0), 120.0);
        let (little, much) = (pulled(-50.0), pulled(-500.0));
        assert!(little < 0.0 && little > -50.0 && much < little && much > -400.0, "{little} {much}");
    }

    #[test]
    fn un_empujon_rapido_la_lanza() {
        assert!((coast(1000.0) - 499.0).abs() < 1.0);
        assert_eq!(coast(0.0), 0.0);
    }
}
