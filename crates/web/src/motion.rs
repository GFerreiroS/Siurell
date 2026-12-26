//! Animar un cambio: lo que sigue estando va de donde estaba a donde queda.
use std::{cell::Cell, time::Duration};

use futures::future::{join_all, select};
use gloo_timers::future::sleep;
use js_sys::{Function, Promise, Reflect};
use leptos::{prelude::*, task::spawn_local};
use wasm_bindgen::{JsCast, JsValue, prelude::Closure};
use wasm_bindgen_futures::{JsFuture, future_to_promise};
use web_sys::HtmlImageElement;

/// Mientras está puesta, cada pieza se mueve por su cuenta (`motion.css`).
const MOVE: &str = "rearranging";
/// Lo mismo al cambiar de aspecto: el menú, la página y los paneles van a su sitio nuevo mientras se funden.
const DRESS: &str = "retheme";
/// Lo que se espera a que lleguen las letras y la imagen del tema nuevo.
const PATIENCE: Duration = Duration::from_millis(700);

thread_local! {
    /// Si empieza otra antes de acabar, es la última la que quita su clase.
    static LATEST: Cell<u32> = const { Cell::new(0) };
    static REPLAYS: Cell<u32> = const { Cell::new(0) };
}

pub fn less_motion() -> bool {
    window().match_media("(prefers-reduced-motion: reduce)").ok().flatten().is_some_and(|q| q.matches())
}

/// Hace el cambio y lo anima. Si el navegador no sabe, o se ha pedido menos movimiento, solo lo hace.
pub fn rearrange(change: impl FnOnce() + 'static) {
    transition(MOVE, change);
}

/// Cambia el aspecto cuando ya está lo que necesita: las letras, como en CSS, y las imágenes.
pub fn dress(fonts: Vec<&'static str>, images: Vec<String>, change: impl FnOnce() + 'static) {
    spawn_local(async move {
        let _ = select(Box::pin(fetch(fonts, images)), Box::pin(sleep(PATIENCE))).await;
        // Lo que se cree ahora ya se ve entero: no tiene que aparecer otra vez.
        if let Some(root) = document().document_element() {
            drop(root.class_list().add_1("settled"));
        }
        transition(DRESS, change);
    });
}

/// Trae lo que hará falta. Si algo falla, el tema se ve igual con otra letra.
pub async fn fetch(fonts: Vec<&'static str>, images: Vec<String>) {
    let faces = document().fonts();
    let mut all: Vec<_> = fonts.into_iter().map(|font| JsFuture::from(faces.load(font))).collect();
    all.extend(images.into_iter().filter_map(|url| {
        let image = HtmlImageElement::new().ok()?;
        image.set_src(&url);
        Some(JsFuture::from(image.decode()))
    }));
    join_all(all).await;
}

/// Enseña otra vez cómo aparece la página.
pub fn replay(lasts: Duration) {
    let Some(root) = document().document_element() else { return };
    let classes = root.class_list();
    drop(classes.remove_1("arriving"));
    drop(classes.add_1("settled"));
    // Hasta que no se vuelve a medir, para el navegador no ha cambiado nada.
    let _ = root.client_width();
    drop(classes.remove_1("settled"));
    drop(classes.add_1("arriving"));
    let turn = REPLAYS.get() + 1;
    REPLAYS.set(turn);
    set_timeout(
        move || {
            if REPLAYS.get() == turn {
                drop(classes.remove_1("arriving"));
            }
        },
        lasts,
    );
}

fn transition(class: &'static str, change: impl FnOnce() + 'static) {
    let document = document();
    let start = Reflect::get(&document, &"startViewTransition".into()).ok();
    let start = start.and_then(|start| start.dyn_into::<Function>().ok());
    let (Some(start), Some(root)) = (start, document.document_element()) else { return change() };
    if less_motion() || document.hidden() {
        return change();
    }
    let classes = root.class_list();
    drop(classes.remove_2(MOVE, DRESS));
    drop(classes.add_1(class));
    let turn = LATEST.get() + 1;
    LATEST.set(turn);
    let update = Closure::once_into_js(move || -> Promise {
        change();
        // Las señales repintan un poco después.
        future_to_promise(async {
            sleep(Duration::from_millis(1)).await;
            Ok(JsValue::UNDEFINED)
        })
    });
    let done = Closure::once_into_js(move || {
        if LATEST.get() == turn {
            drop(classes.remove_1(class));
        }
    });
    let transition = start.call1(&document, &update);
    // Si empieza otra, esta falla: no es un error.
    if let Ok(ready) =
        transition.as_ref().map_err(|_| ()).and_then(|t| Reflect::get(t, &"ready".into()).map_err(|_| ()))
    {
        spawn_local(async move { drop(JsFuture::from(ready.unchecked_into::<Promise>()).await) });
    }
    let finished = transition.and_then(|transition| Reflect::get(&transition, &"finished".into()));
    if let Ok(finished) = finished.and_then(|finished| finished.dyn_into::<Promise>()) {
        let then = Reflect::get(&finished, &"finally".into()).and_then(|then| then.dyn_into::<Function>());
        drop(then.and_then(|then| then.call1(&finished, &done)));
    }
}
