//! Iconos locales de trazo, sin peticiones a terceros.
use std::iter;

use leptos::{html, prelude::*, task::spawn_local};
use siurell_shared::{ICONS, MAX_IMAGE, Service, icon_label, slugify};

use crate::{store::use_store, ui::unique_id};

/// Dirección de la imagen de un servicio, si tiene.
pub fn image_url(service: &Service) -> Option<String> {
    let version = service.image.as_ref()?;
    Some(format!("/api/v1/services/{}/{}/icon?v={version}", service.host_id, service.id))
}

/// Icono de un servicio: su imagen, el dibujo del catálogo o la inicial de su nombre.
#[component]
pub fn ServiceIcon(name: String, icon: Option<String>, image: Option<String>) -> impl IntoView {
    if let Some(url) = image {
        return view! { <span class="service-icon picture" aria-hidden="true"><img src=url alt="" /></span> }
            .into_any();
    }
    let content = match ICONS.iter().find(|known| icon.as_deref() == Some(**known)) {
        Some(icon) => view! { <Icon name=icon /> }.into_any(),
        None => initial(&name).into_any(),
    };
    let class = format!("service-icon tint-{}", tint(&name, icon.as_deref()));
    view! { <span class=class aria-hidden="true">{content}</span> }.into_any()
}

/// Color, siempre el mismo para el mismo icono. Sin icono, según el nombre.
fn tint(name: &str, icon: Option<&str>) -> usize {
    const TINTS: usize = 8;
    match ICONS.iter().position(|known| icon == Some(*known)) {
        Some(place) => place % TINTS,
        None => name.bytes().map(usize::from).sum::<usize>() % TINTS,
    }
}

/// Icono de la interfaz (`star`, `plus`, `search`…), decorativo.
/// Un nombre desconocido deja el hueco vacío.
#[component]
pub fn Icon(name: &'static str) -> impl IntoView {
    view! { <svg class="icon" viewBox="0 0 24 24" aria-hidden="true" inner_html=drawing(name)></svg> }
}

/// Imagen propia de un servicio que ya existe. Se guarda al elegirla, sin esperar al formulario.
#[component]
pub fn ImagePicker(host: String, id: String) -> impl IntoView {
    let store = use_store();
    let path = StoredValue::new(format!("/services/{host}/{id}/icon"));
    let busy = RwSignal::new(false);
    let input = NodeRef::<html::Input>::new();
    let image = Memo::new(move |_| {
        store.overview.with(|o| {
            let mut services = o.iter().flat_map(|o| &o.services);
            services.find(|s| s.host_id == host && s.id == id).and_then(image_url)
        })
    });
    let save = move |file: Option<web_sys::File>| {
        busy.set(true);
        spawn_local(async move {
            let path = path.get_value();
            let done = if file.is_some() { "Image saved" } else { "Image removed" };
            let result = match file {
                Some(file) => store.put_file(&path, file).await,
                None => store.delete(&path).await,
            };
            match result {
                Ok(()) => {
                    store.refresh().await;
                    store.notify(done);
                }
                Err(err) => store.notify_error(&err),
            }
            busy.try_set(false);
        });
    };
    let pick = move |_| {
        let Some(input) = input.get_untracked() else { return };
        let file = input.files().and_then(|files| files.get(0));
        // Vacío, para poder elegir otra vez el mismo archivo.
        input.set_value("");
        match file {
            Some(file) if file.size() > MAX_IMAGE as f64 => {
                store.notify_text_error(format!(
                    "The image is over {} KB. Try a smaller one.",
                    MAX_IMAGE >> 10
                ));
            }
            Some(file) => save(Some(file)),
            None => {}
        }
    };

    view! {
        <fieldset class="field image-picker" disabled=move || busy.get()>
            <legend>"Image"</legend>
            {move || image.get().map(|url| view! {
                <span class="service-icon picture"><img src=url alt="Current image" /></span>
            })}
            <label class="button quiet">
                <input node_ref=input type="file" accept="image/svg+xml,image/png,image/webp,image/jpeg,image/gif,image/x-icon"
                    on:change=pick />
                {move || if image.read().is_some() { "Change image" } else { "Upload image" }}
            </label>
            <Show when=move || image.read().is_some()>
                <button type="button" class="quiet" on:click=move |_| save(None)>"Remove"</button>
            </Show>
            <p class="note">"Shown instead of the icon. Up to 256 KB. It is saved right away."</p>
        </fieldset>
    }
}

/// Selector del icono de un servicio, con su propio título. `None` es «Sin icono».
#[component]
pub fn IconPicker(value: RwSignal<Option<String>>) -> impl IntoView {
    let group = unique_id("icono");
    let search = RwSignal::new(String::new());
    let query = Memo::new(move |_| search.with(|text| slugify(text)));
    // El nombre vacío representa «Sin icono».
    let options = || iter::once("").chain(ICONS.iter().copied());
    let chosen = Memo::new(move |_| {
        value.with(|value| options().find(|name| value.as_deref() == Some(*name)).unwrap_or_default())
    });
    let tiles = options()
        .map(|name| {
            view! {
                <label class="icon-picker-option" hidden=move || !query.with(|query| matches(name, query))>
                    <input type="radio" name=group.clone() value=name
                        prop:checked=move || chosen.get() == name
                        on:change=move |_| value.set((!name.is_empty()).then(|| name.into())) />
                    {if name.is_empty() {
                        view! { <span class="icon-picker-letter" aria-hidden="true">"A"</span> }.into_any()
                    } else {
                        view! { <Icon name /> }.into_any()
                    }}
                    <span>{icon_label(name)}</span>
                </label>
            }
        })
        .collect_view();

    view! {
        <fieldset class="field icon-picker">
            <legend>"Icon"</legend>
            <p class="note">
                "Selected: " <strong>{move || icon_label(chosen.get())}</strong>
                ". If you don't pick one, the first letter of the name is shown."
            </p>
            <input type="search" placeholder="Search icons" aria-label="Search icons" autocomplete="off"
                bind:value=search
                // Intro en la búsqueda no debe enviar el formulario que contiene el selector.
                on:keydown=move |event| if event.key() == "Enter" { event.prevent_default() } />
            <div class="icon-picker-grid">{tiles}</div>
            <p class="note" role="status">
                {move || {
                    let found = query.with(|query| options().any(|name| matches(name, query)));
                    (!found).then_some("No icon matches. Try another word.")
                }}
            </p>
        </fieldset>
    }
}

/// Busca en la etiqueta y en el nombre, sin distinguir tildes ni mayúsculas.
fn matches(name: &str, query: &str) -> bool {
    slugify(icon_label(name)).contains(query) || name.contains(query)
}

/// Primera letra, cifra o emoji del nombre, saltando signos y espacios.
fn initial(name: &str) -> Option<String> {
    let mut chars = name.chars().skip_while(|c| !c.is_alphanumeric() && !is_emoji(*c));
    let Some(first) = chars.next() else {
        return name.trim().chars().next().map(String::from);
    };
    if !is_emoji(first) {
        return Some(first.to_uppercase().collect());
    }
    // Un emoji puede ocupar varios caracteres: tono de piel, familia, bandera…
    let is_flag_half = |c| matches!(c, '\u{1f1e6}'..='\u{1f1ff}');
    let mut emoji = String::from(first);
    let mut previous = first;
    for (i, c) in chars.enumerate() {
        let joins = matches!(c, '\u{200d}' | '\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}');
        if !joins && previous != '\u{200d}' && !(i == 0 && is_flag_half(first) && is_flag_half(c)) {
            break;
        }
        emoji.push(c);
        previous = c;
    }
    Some(emoji)
}

fn is_emoji(c: char) -> bool {
    matches!(c, '\u{2600}'..='\u{27bf}' | '\u{2b00}'..='\u{2bff}' | '\u{1f000}'..='\u{1faff}')
}

/// Contenido del SVG. Solo salen constantes de este archivo, por eso se puede usar con `inner_html`.
fn drawing(name: &str) -> &'static str {
    DRAWINGS.iter().find(|(known, _)| *known == name).map_or("", |(_, svg)| svg)
}

/// Trazados de Lucide 1.96.0 (licencia en LICENSES/lucide.txt), en una cuadrícula de 24x24.
#[rustfmt::skip]
const DRAWINGS: &[(&str, &str)] = &[
    // Servicios
    ("server", r#"<rect width="20" height="8" x="2" y="2" rx="2" ry="2"/><rect width="20" height="8" x="2" y="14" rx="2" ry="2"/><line x1="6" x2="6.01" y1="6" y2="6"/><line x1="6" x2="6.01" y1="18" y2="18"/>"#),
    ("database", r#"<ellipse cx="12" cy="5" rx="9" ry="3"/><path d="M3 5v14a9 3 0 0 0 18 0V5"/><path d="M3 12a9 3 0 0 0 18 0"/>"#),
    ("hard-drive", r#"<path d="M10 16h.01"/><path d="M2.212 11.577a2 2 0 0 0-.212.896V18a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-5.527a2 2 0 0 0-.212-.896L18.55 5.11A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/><path d="M21.946 12.013H2.054"/><path d="M6 16h.01"/>"#),
    ("container", r#"<path d="M22 7.7c0-.6-.4-1.2-.8-1.5l-6.3-3.9a1.72 1.72 0 0 0-1.7 0l-10.3 6c-.5.2-.9.8-.9 1.4v6.6c0 .5.4 1.2.8 1.5l6.3 3.9a1.72 1.72 0 0 0 1.7 0l10.3-6c.5-.3.9-1 .9-1.5Z"/><path d="M10 21.9V14L2.1 9.1"/><path d="m10 14 11.9-6.9"/><path d="M14 19.8v-8.1"/><path d="M18 17.5V9.4"/>"#),
    ("box", r#"<path d="M21 8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16Z"/><path d="m3.3 7 8.7 5 8.7-5"/><path d="M12 22V12"/>"#),
    ("cloud", r#"<path d="M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9"/>"#),
    ("globe", r#"<circle cx="12" cy="12" r="10"/><path d="M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20"/><path d="M2 12h20"/>"#),
    ("network", r#"<rect x="16" y="16" width="6" height="6" rx="1"/><rect x="2" y="16" width="6" height="6" rx="1"/><rect x="9" y="2" width="6" height="6" rx="1"/><path d="M5 16v-3a1 1 0 0 1 1-1h12a1 1 0 0 1 1 1v3"/><path d="M12 12V8"/>"#),
    ("router", r#"<rect width="20" height="8" x="2" y="14" rx="2"/><path d="M6.01 18H6"/><path d="M10.01 18H10"/><path d="M15 10v4"/><path d="M17.84 7.17a4 4 0 0 0-5.66 0"/><path d="M20.66 4.34a8 8 0 0 0-11.31 0"/>"#),
    ("wifi", r#"<path d="M12 20h.01"/><path d="M2 8.82a15 15 0 0 1 20 0"/><path d="M5 12.859a10 10 0 0 1 14 0"/><path d="M8.5 16.429a5 5 0 0 1 7 0"/>"#),
    ("cpu", r#"<path d="M12 20v2"/><path d="M12 2v2"/><path d="M17 20v2"/><path d="M17 2v2"/><path d="M2 12h2"/><path d="M2 17h2"/><path d="M2 7h2"/><path d="M20 12h2"/><path d="M20 17h2"/><path d="M20 7h2"/><path d="M7 20v2"/><path d="M7 2v2"/><rect x="4" y="4" width="16" height="16" rx="2"/><rect x="8" y="8" width="8" height="8" rx="1"/>"#),
    ("monitor", r#"<rect width="20" height="14" x="2" y="3" rx="2"/><line x1="8" x2="16" y1="21" y2="21"/><line x1="12" x2="12" y1="17" y2="21"/>"#),
    ("activity", r#"<path d="M22 12h-2.48a2 2 0 0 0-1.93 1.46l-2.35 8.36a.25.25 0 0 1-.48 0L9.24 2.18a.25.25 0 0 0-.48 0l-2.35 8.36A2 2 0 0 1 4.49 12H2"/>"#),
    ("chart", r#"<path d="M3 3v16a2 2 0 0 0 2 2h16"/><path d="m19 9-5 5-4-4-3 3"/>"#),
    ("thermometer", r#"<path d="M14 4v10.54a4 4 0 1 1-4 0V4a2 2 0 0 1 4 0"/>"#),
    ("bell", r#"<path d="M10.268 21a2 2 0 0 0 3.464 0"/><path d="M3.262 15.326A1 1 0 0 0 4 17h16a1 1 0 0 0 .74-1.673C19.41 13.956 18 12.499 18 8A6 6 0 0 0 6 8c0 4.499-1.411 5.956-2.738 7.326"/>"#),
    ("shield", r#"<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/>"#),
    ("lock", r#"<rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>"#),
    ("key", r#"<path d="m2 21 9.6-9.6"/><path d="m7.5 15.5 2.3 2.3a1 1 0 0 1 0 1.4l-2.1 2.1a1 1 0 0 1-1.4 0L4 19"/><circle cx="15.5" cy="7.5" r="5.5"/>"#),
    ("zap", r#"<path d="M15.914 4a1.5 1.5 0 0 0-2.474-1.561l-9 9A1.5 1.5 0 0 0 5.5 14h4.002a.5.5 0 0 1 .471.666L8.086 20a1.5 1.5 0 0 0 2.475 1.56l9-9A1.5 1.5 0 0 0 18.5 10h-3.997a.5.5 0 0 1-.472-.667z"/>"#),
    ("git-branch", r#"<path d="M15 6a9 9 0 0 0-9 9V3"/><circle cx="18" cy="6" r="3"/><circle cx="6" cy="18" r="3"/>"#),
    ("code", r#"<path d="m16 18 6-6-6-6"/><path d="m8 6-6 6 6 6"/>"#),
    ("terminal", r#"<path d="M12 19h8"/><path d="m4 17 6-6-6-6"/>"#),
    ("bug", r#"<path d="M12 20v-9"/><path d="M14 7a4 4 0 0 1 4 4v3a6 6 0 0 1-12 0v-3a4 4 0 0 1 4-4z"/><path d="M14.12 3.88 16 2"/><path d="M21 21a4 4 0 0 0-3.81-4"/><path d="M21 5a4 4 0 0 1-3.55 3.97"/><path d="M22 13h-4"/><path d="M3 21a4 4 0 0 1 3.81-4"/><path d="M3 5a4 4 0 0 0 3.55 3.97"/><path d="M6 13H2"/><path d="m8 2 1.88 1.88"/><path d="M9 7.13V6a3 3 0 1 1 6 0v1.13"/>"#),
    ("wrench", r#"<path d="M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.106-3.105c.32-.322.863-.22.983.218a6 6 0 0 1-8.259 7.057l-7.91 7.91a1 1 0 0 1-2.999-3l7.91-7.91a6 6 0 0 1 7.057-8.259c.438.12.54.662.219.984z"/>"#),
    ("bot", r#"<path d="M12 8V4H8"/><rect width="16" height="12" x="4" y="8" rx="2"/><path d="M2 14h2"/><path d="M20 14h2"/><path d="M15 13v2"/><path d="M9 13v2"/>"#),
    ("folder", r#"<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>"#),
    ("file-text", r#"<path d="M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z"/><path d="M14 2v5a1 1 0 0 0 1 1h5"/><path d="M10 9H8"/><path d="M16 13H8"/><path d="M16 17H8"/>"#),
    ("archive", r#"<rect width="20" height="5" x="2" y="3" rx="1"/><path d="M4 8v11a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8"/><path d="M10 12h4"/>"#),
    ("download", r#"<path d="M12 15V3"/><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><path d="m7 10 5 5 5-5"/>"#),
    ("upload", r#"<path d="M12 3v12"/><path d="m17 8-5-5-5 5"/><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/>"#),
    ("link", r#"<path d="m11 6 1.5-1.5a5 5 0 0 1 8.415 3.51A5 5 0 0 1 19.5 11.5L18 13"/><path d="m13 18-1.5 1.5a5 5 0 0 1-8.415-3.51A5 5 0 0 1 4.5 12.5L6 11"/><path d="m9 15 6-6"/>"#),
    ("bookmark", r#"<path d="M17 3a2 2 0 0 1 2 2v15a1 1 0 0 1-1.496.868l-4.512-2.578a2 2 0 0 0-1.984 0l-4.512 2.578A1 1 0 0 1 5 20V5a2 2 0 0 1 2-2z"/>"#),
    ("book", r#"<path d="M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H19a1 1 0 0 1 1 1v18a1 1 0 0 1-1 1H6.5a1 1 0 0 1 0-5H20"/>"#),
    ("rss", r#"<path d="M4 11a9 9 0 0 1 9 9"/><path d="M4 4a16 16 0 0 1 16 16"/><circle cx="5" cy="19" r="1"/>"#),
    ("film", r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M7 3v18"/><path d="M3 7.5h4"/><path d="M3 12h18"/><path d="M3 16.5h4"/><path d="M17 3v18"/><path d="M17 7.5h4"/><path d="M17 16.5h4"/>"#),
    ("tv", r#"<path d="m17 2-5 5-5-5"/><rect width="20" height="15" x="2" y="7" rx="2"/>"#),
    ("music", r#"<path d="M21 16V3a1 1 0 0 0-1.28-.96l-10 2.917a1 1 0 0 0-.72.96V19"/><circle cx="18" cy="16" r="3"/><circle cx="6" cy="19" r="3"/>"#),
    ("headphones", r#"<path d="M3 14h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a9 9 0 0 1 18 0v7a2 2 0 0 1-2 2h-1a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2h3"/>"#),
    ("image", r#"<rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/>"#),
    ("camera", r#"<path d="M13.997 4a2 2 0 0 1 1.76 1.05l.486.9A2 2 0 0 0 18.003 7H20a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V9a2 2 0 0 1 2-2h1.997a2 2 0 0 0 1.759-1.048l.489-.904A2 2 0 0 1 10.004 4z"/><circle cx="12" cy="13" r="3"/>"#),
    ("gamepad", r#"<line x1="6" x2="10" y1="11" y2="11"/><line x1="8" x2="8" y1="9" y2="13"/><line x1="15" x2="15.01" y1="12" y2="12"/><line x1="18" x2="18.01" y1="10" y2="10"/><path d="M17.32 5H6.68a4 4 0 0 0-3.978 3.59l-.017.152C2.604 9.416 2 14.456 2 16a3 3 0 0 0 3 3c1 0 1.5-.5 2-1l1.414-1.414A2 2 0 0 1 9.828 16h4.344a2 2 0 0 1 1.414.586L17 18c.5.5 1 1 2 1a3 3 0 0 0 3-3c0-1.545-.604-6.584-.685-7.258q-.01-.075-.017-.151A4 4 0 0 0 17.32 5"/>"#),
    ("mail", r#"<path d="m22 7-8.991 5.727a2 2 0 0 1-2.009 0L2 7"/><rect x="2" y="4" width="20" height="16" rx="2"/>"#),
    ("message-circle", r#"<path d="M2.992 16.342a2 2 0 0 1 .094 1.167l-1.065 3.29a1 1 0 0 0 1.236 1.168l3.413-.998a2 2 0 0 1 1.099.092 10 10 0 1 0-4.777-4.719"/>"#),
    ("users", r#"<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><path d="M16 3.128a4 4 0 0 1 0 7.744"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><circle cx="9" cy="7" r="4"/>"#),
    ("calendar", r#"<path d="M8 2v3"/><path d="M16 2v3"/><rect x="3" y="3" width="18" height="18" rx="2"/><path d="M3 9h18"/>"#),
    ("clock", r#"<circle cx="12" cy="12" r="10"/><path d="M12 6v6l4 2"/>"#),
    ("map", r#"<path d="M14.106 5.553a2 2 0 0 0 1.788 0l3.659-1.83A1 1 0 0 1 21 4.619v12.764a1 1 0 0 1-.553.894l-4.553 2.277a2 2 0 0 1-1.788 0l-4.212-2.106a2 2 0 0 0-1.788 0l-3.659 1.83A1 1 0 0 1 3 19.381V6.618a1 1 0 0 1 .553-.894l4.553-2.277a2 2 0 0 1 1.788 0z"/><path d="M15 5.764v15"/><path d="M9 3.236v15"/>"#),
    ("shopping-bag", r#"<path d="M16 10a4 4 0 0 1-8 0"/><path d="M3.103 6.034h17.794"/><path d="M3.4 5.467a2 2 0 0 0-.4 1.2V20a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2V6.667a2 2 0 0 0-.4-1.2l-2-2.667A2 2 0 0 0 17 2H7a2 2 0 0 0-1.6.8z"/>"#),
    ("credit-card", r#"<rect width="20" height="14" x="2" y="5" rx="2"/><line x1="2" x2="22" y1="10" y2="10"/><path d="M6 14h2"/>"#),
    ("home", r#"<path d="M15 21v-8a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v8"/><path d="M3 10a2 2 0 0 1 .709-1.528l7-6a2 2 0 0 1 2.582 0l7 6A2 2 0 0 1 21 10v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#),
    ("lightbulb", r#"<path d="M15 14c.2-1 .7-1.7 1.5-2.5 1-.9 1.5-2.2 1.5-3.5A6 6 0 0 0 6 8c0 1 .2 2.2 1.5 3.5.7.7 1.3 1.5 1.5 2.5"/><path d="M9 18h6"/><path d="M10 22h4"/>"#),
    ("printer", r#"<path d="M6 18H4a2 2 0 0 1-2-2v-5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2v5a2 2 0 0 1-2 2h-2"/><path d="M6 9V3a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v6"/><rect x="6" y="14" width="12" height="8" rx="1"/>"#),
    ("utensils", r#"<path d="M3 2v7c0 1.1.9 2 2 2h4a2 2 0 0 0 2-2V2"/><path d="M7 2v20"/><path d="M21 15V2a5 5 0 0 0-5 5v6c0 1.1.9 2 2 2zm0 0v7"/>"#),
    ("heart", r#"<path d="M2 9.5a5.5 5.5 0 0 1 9.591-3.676.56.56 0 0 0 .818 0A5.49 5.49 0 0 1 22 9.5c0 2.29-1.5 4-3 5.5l-5.492 5.313a2 2 0 0 1-3 .019L5 15c-1.5-1.5-3-3.2-3-5.5"/>"#),
    // Interfaz
    ("search", r#"<path d="m21 21-4.34-4.34"/><circle cx="11" cy="11" r="8"/>"#),
    ("plus", r#"<path d="M5 12h14"/><path d="M12 5v14"/>"#),
    ("star", r#"<path d="M11.525 2.295a.53.53 0 0 1 .95 0l2.31 4.679a2.12 2.12 0 0 0 1.595 1.16l5.166.756a.53.53 0 0 1 .294.904l-3.736 3.638a2.12 2.12 0 0 0-.611 1.878l.882 5.14a.53.53 0 0 1-.771.56l-4.618-2.428a2.12 2.12 0 0 0-1.973 0L6.396 21.01a.53.53 0 0 1-.77-.56l.881-5.139a2.12 2.12 0 0 0-.611-1.879L2.16 9.795a.53.53 0 0 1 .294-.906l5.165-.755a2.12 2.12 0 0 0 1.597-1.16z"/>"#),
    ("info", r#"<circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/>"#),
    ("close", r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#),
    ("next", r#"<path d="m9 18 6-6-6-6"/>"#),
    ("back", r#"<path d="m15 18-6-6 6-6"/>"#),
    ("undo", r#"<path d="M9 14 4 9l5-5"/><path d="M4 9h10.5a5.5 5.5 0 0 1 0 11H11"/>"#),
    ("redo", r#"<path d="m15 14 5-5-5-5"/><path d="M20 9H9.5a5.5 5.5 0 0 0 0 11H13"/>"#),
    ("pointer", r#"<path d="M4.04 4.69a.5.5 0 0 1 .65-.65l16 6.5a.5.5 0 0 1-.06.95l-6.13 1.58a2 2 0 0 0-1.43 1.43l-1.58 6.13a.5.5 0 0 1-.95.06z"/>"#),
    ("up", r#"<path d="m18 15-6-6-6 6"/>"#),
    ("grip", r#"<path d="M4 7h16"/><path d="M4 12h16"/><path d="M4 17h16"/>"#),
    ("arrange", r#"<path d="m21 16-4 4-4-4"/><path d="M17 20V4"/><path d="m3 8 4-4 4 4"/><path d="M7 4v16"/>"#),
    ("sun", r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2"/><path d="M12 20v2"/><path d="m4.93 4.93 1.41 1.41"/><path d="m17.66 17.66 1.41 1.41"/><path d="M2 12h2"/><path d="M20 12h2"/><path d="m6.34 17.66-1.41 1.41"/><path d="m19.07 4.93-1.41 1.41"/>"#),
    ("moon", r#"<path d="M20.985 12.486a9 9 0 1 1-9.473-9.472c.405-.022.617.46.402.803a6 6 0 0 0 8.268 8.268c.344-.215.825-.004.803.401"/>"#),
    ("cloud-sun", r#"<path d="M12 2v2"/><path d="m4.93 4.93 1.41 1.41"/><path d="M20 12h2"/><path d="m19.07 4.93-1.41 1.41"/><path d="M15.947 12.65a4 4 0 0 0-5.925-4.128"/><path d="M13 22H7a5 5 0 1 1 4.9-6H13a3 3 0 0 1 0 6"/>"#),
    ("cloud-moon", r#"<path d="M13 16a3 3 0 0 1 0 6H7a5 5 0 1 1 4.9-6z"/><path d="M18.376 14.512a6 6 0 0 0 3.461-4.127c.148-.625-.659-.97-1.248-.714a4 4 0 0 1-5.259-5.26c.255-.589-.09-1.395-.716-1.248a6 6 0 0 0-4.594 5.36"/>"#),
    ("drizzle", r#"<path d="M4 14.899A7 7 0 1 1 15.71 8h1.79a4.5 4.5 0 0 1 2.5 8.242"/><path d="M8 19v1"/><path d="M8 14v1"/><path d="M16 19v1"/><path d="M16 14v1"/><path d="M12 21v1"/><path d="M12 16v1"/>"#),
    ("rain", r#"<path d="M4 14.899A7 7 0 1 1 15.71 8h1.79a4.5 4.5 0 0 1 2.5 8.242"/><path d="M16 14v6"/><path d="M8 14v6"/><path d="M12 16v6"/>"#),
    ("snow", r#"<path d="M4 14.899A7 7 0 1 1 15.71 8h1.79a4.5 4.5 0 0 1 2.5 8.242"/><path d="M8 15h.01"/><path d="M8 19h.01"/><path d="M12 17h.01"/><path d="M12 21h.01"/><path d="M16 15h.01"/><path d="M16 19h.01"/>"#),
    ("storm", r#"<path d="M6 16.326A7 7 0 1 1 15.71 8h1.79a4.5 4.5 0 0 1 .5 8.973"/><path d="m13 12-3 5h4l-3 5"/>"#),
    ("fog", r#"<path d="M4 14.899A7 7 0 1 1 15.71 8h1.79a4.5 4.5 0 0 1 2.5 8.242"/><path d="M16 17H7"/><path d="M17 21H9"/>"#),
    ("grid", r#"<rect width="7" height="7" x="3" y="3" rx="1"/><rect width="7" height="7" x="14" y="3" rx="1"/><rect width="7" height="7" x="14" y="14" rx="1"/><rect width="7" height="7" x="3" y="14" rx="1"/>"#),
    ("check", r#"<path d="M20 6 9 17l-5-5"/>"#),
    ("tag", r#"<path d="M12.586 2.586A2 2 0 0 0 11.172 2H4a2 2 0 0 0-2 2v7.172a2 2 0 0 0 .586 1.414l8.704 8.704a2.426 2.426 0 0 0 3.42 0l6.58-6.58a2.426 2.426 0 0 0 0-3.42z"/><circle cx="7.5" cy="7.5" r=".5" fill="currentColor"/>"#),
    ("pencil", r#"<path d="M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"/><path d="m15 5 4 4"/>"#),
    ("away", r#"<path d="M7 7h10v10"/><path d="M7 17 17 7"/>"#),
    ("sliders", r#"<path d="M10 5H3"/><path d="M12 19H3"/><path d="M14 3v4"/><path d="M16 17v4"/><path d="M21 12h-9"/><path d="M21 19h-5"/><path d="M21 5h-7"/><path d="M8 10v4"/><path d="M8 12H3"/>"#),
];

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn todos_los_iconos_tienen_dibujo() {
        for name in ICONS.iter().chain(&[
            "search", "plus", "star", "info", "close", "next", "back", "sliders", "up", "grip", "arrange",
            "check", "tag", "pencil", "away",
        ]) {
            assert!(!drawing(name).is_empty(), "{name}");
        }
        assert_eq!(drawing("no-existe"), "");
        assert_eq!(DRAWINGS.iter().map(|(name, _)| name).collect::<HashSet<_>>().len(), DRAWINGS.len());
    }

    #[test]
    fn iniciales() {
        for (name, expected) in [
            ("jellyfin", "J"),
            ("  ¡ábaco!", "Á"),
            ("(2) copias", "2"),
            ("日本", "日"),
            ("яндекс", "Я"),
            ("🎬 Películas", "🎬"),
            ("- ❤️ salud", "❤️"),
            ("👨‍👩‍👧 Familia", "👨‍👩‍👧"),
            ("👍🏽👍", "👍🏽"),
            ("🇪🇸🇫🇷", "🇪🇸"),
            (" ··", "·"),
        ] {
            assert_eq!(initial(name).as_deref(), Some(expected), "{name}");
        }
        assert_eq!(initial("  "), None);
    }

    #[test]
    fn busqueda() {
        assert!(matches("camera", &slugify("CÁMERA")));
        assert!(matches("mail", "mail") && matches("shopping-bag", "shop") && matches("mail", ""));
        assert!(matches("", "no-i"));
        assert!(!matches("mail", "disk"));
    }
}
