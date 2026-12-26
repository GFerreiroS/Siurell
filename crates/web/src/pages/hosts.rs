//! Máquinas: alta, edición y borrado.
use leptos::{ev::SubmitEvent, html, prelude::*, task::spawn_local};
use siurell_shared::{
    Host, HostCreate, HostPatch, MAX_NAME, MAX_TAG, MAX_TAGS, MAX_TEXT, Service, slugify, split_tags,
};
use web_sys::wasm_bindgen::JsCast;

use super::{
    connect::ConnectHost,
    ssh::{OverSsh, Task},
    usage::{Gauge, Usage},
};
use crate::{
    api::ApiResult,
    icons::Icon,
    store::{Store, use_store},
    ui::{Modal, TextField},
};

#[component]
pub fn Hosts() -> impl IntoView {
    let store = use_store();
    let form_open = RwSignal::new(false);
    let delete_open = RwSignal::new(false);
    // Máquina de la ventana abierta. Al añadir una nueva es `None`.
    let target = RwSignal::new(None::<Host>);
    let edit = move |host: Option<Host>| {
        target.set(host);
        form_open.set(true);
    };
    let delete = move |host: Host| {
        target.set(Some(host));
        delete_open.set(true);
    };

    let connecting = RwSignal::new(false);
    let connected = RwSignal::new(None::<Host>);
    let pasting = RwSignal::new(false);
    let start = move |host: Host, by_hand: bool| {
        pasting.set(by_hand);
        connected.set(Some(host));
        connecting.set(true);
    };
    let connect = Callback::new(move |host| start(host, false));
    // Quien la acaba de añadir a mano ya ha dicho que no quiere SSH.
    let added = Callback::new(move |host| start(host, true));

    // `None` hasta la primera carga. El propio servidor no sale: tiene su apartado.
    let ids = Memo::new(move |_| {
        store.overview.with(|o| {
            let o = o.as_ref()?;
            let others = o.hosts.iter().map(|h| &h.id).filter(|id| o.own_host.as_ref() != Some(id));
            Some(others.cloned().collect::<Vec<_>>())
        })
    });
    let count = Memo::new(move |_| ids.with(|ids| ids.as_ref().map(Vec::len)));
    let load_error = Memo::new(move |_| store.load_error.get());
    let retry = move |_| {
        store.load_error.set(None);
        spawn_local(store.refresh());
    };

    view! {
        <h1 class="home-sr">"Machines"</h1>
        <Show when=move || count.get().is_some_and(|n| n > 0)>
            <header class="tools">
                <p>{move || match count.get() {
                    Some(1) => "1 machine".to_string(),
                    n => format!("{} machines", n.unwrap_or_default()),
                }}</p>
                <button class="round" title="Add machine" aria-label="Add machine" on:click=move |_| edit(None)>
                    <Icon name="plus" />
                </button>
            </header>
        </Show>
        {move || match (load_error.get(), count.get()) {
            (Some(err), count) => view! {
                <div class="hosts-notice" role="alert">
                    <p class="form-error">
                        "The list couldn't be loaded. " {err}
                        {count.map(|_| " You're seeing the last data received.")}
                    </p>
                    <button class="quiet" on:click=retry>"Try again"</button>
                </div>
            }.into_any(),
            (None, None) => view! { <p class="hosts-notice" role="status">"Loading machines…"</p> }.into_any(),
            (None, Some(0)) => view! {
                <div class="hosts-notice">
                    <h2>"No machines yet"</h2>
                    <p>
                        "A machine is a computer where your services run: a home server, a VPS, "
                        "a laptop. Every service belongs to one, so start here."
                    </p>
                    <button on:click=move |_| edit(None)><Icon name="plus" />"Add machine"</button>
                </div>
            }.into_any(),
            (None, Some(_)) => ().into_any(),
        }}
        <ul class="hosts-list">
            <For each=move || ids.get().unwrap_or_default() key=String::clone let:id>
                <HostRow id on_edit=move |host| edit(Some(host)) on_delete=delete on_connect=connect />
            </For>
        </ul>
        <Modal open=form_open title=Signal::derive(move || {
            target.with(|t| if t.is_some() { "Edit machine" } else { "Add machine" })
        })>
            {
                // Una nueva se puede conectar entera de una vez.
                let by_hand = RwSignal::new(target.with_untracked(Option::is_some));
                view! {
                    <Show when=move || by_hand.get() fallback=move || view! {
                        <OverSsh task=Task::Connect open=form_open by_hand other="Add it by hand instead" />
                    }>
                        <HostForm host=target.get_untracked() open=form_open on_added=added />
                    </Show>
                }
            }
        </Modal>
        <ConnectHost open=connecting host=Signal::derive(move || connected.get()) by_hand=pasting />
        <Modal open=delete_open title="Delete machine">
            {target.get_untracked().map(|host| view! { <DeleteHost host open=delete_open /> })}
        </Modal>
    }
}

/// La fila se conserva entre recargas: así no se pliega la lista de servicios.
#[component]
fn HostRow(
    id: String,
    #[prop(into)] on_edit: Callback<Host>,
    #[prop(into)] on_delete: Callback<Host>,
    on_connect: Callback<Host>,
) -> impl IntoView {
    let store = use_store();
    let services = services_of(store, id.clone());
    let new_service = format!("/services/new?host={id}");
    let machine = format!("/hosts/{id}");
    let host = Memo::new(move |_| {
        store
            .overview
            .with(|o| o.as_ref().and_then(|o| o.hosts.iter().find(|h| h.id == id)).cloned())
            .unwrap_or_default()
    });
    let label = move |action: &str| format!("{action} {}", host.with(|h| h.name.clone()));

    view! {
        <li class="hosts-item">
            <div class="hosts-info">
                <h2><a href=machine>{move || host.with(|h| h.name.clone())}</a></h2>
                {move || host.with(|h| h.address.clone()).map(|address| view! { <code>{address}</code> })}
                {move || host.with(|h| h.machine).map(|machine| view! { <Usage machine /> })}
                {move || host.with(|h| (!h.tags.is_empty()).then(|| view! {
                    <ul class="hosts-tags" aria-label="Tags">
                        {h.tags.iter().map(|tag| view! { <li>{tag.clone()}</li> }).collect_view()}
                    </ul>
                }))}
            </div>
            {move || host.with(|h| h.machine).map(|machine| view! { <Gauge machine /> })}
            <Show when=move || services.with(|s| !s.is_empty())
                fallback=|| view! { <p class="hosts-empty">"No services"</p> }>
                <details>
                    <summary>{move || services.with(|s| count_text(s))}</summary>
                    <ServiceLinks services />
                </details>
            </Show>
            <div class="hosts-actions">
                <a href=new_service aria-label=move || label("Add service to")>
                    "Add service"
                </a>
                <Show when=move || host.with(|h| !h.machine.is_some_and(|machine| machine.online))>
                    <button class="bare" aria-label=move || label("Connect")
                        on:click=move |_| on_connect.run(host.get_untracked())>"Connect"</button>
                </Show>
                <button class="bare" aria-label=move || label("Edit")
                    on:click=move |_| on_edit.run(host.get_untracked())>"Edit"</button>
                <button class="bare" aria-label=move || label("Delete")
                    on:click=move |_| on_delete.run(host.get_untracked())>"Delete"</button>
            </div>
        </li>
    }
}

#[component]
fn ServiceLinks(services: Memo<Vec<Service>>) -> impl IntoView {
    view! {
        <ul class="hosts-services">
            {move || services.get().into_iter().map(|s| view! {
                <li>
                    <a href=format!("/services/{}/{}", s.host_id, s.id)>{s.title().to_string()}</a>
                    {s.archived.then(|| view! { <small>"archived"</small> })}
                </li>
            }).collect_view()}
        </ul>
    }
}

#[component]
pub fn HostForm(
    host: Option<Host>,
    open: RwSignal<bool>,
    /// Con la que se acaba de añadir.
    #[prop(optional, into)]
    on_added: Option<Callback<Host>>,
) -> impl IntoView {
    let store = use_store();
    let editing = host.is_some();
    let initial = host.clone().unwrap_or_default();
    let name = RwSignal::new(initial.name);
    let address = RwSignal::new(initial.address.unwrap_or_default());
    let tags = RwSignal::new(initial.tags.join(", "));
    let busy = RwSignal::new(false);
    let server_error = RwSignal::new(None::<String>);
    // Los errores de los campos aparecen al intentar guardar y se van al corregirlos.
    let submitted = RwSignal::new(false);
    let name_error = Memo::new(move |_| name_error(name.read().trim(), editing));
    let address_error = Memo::new(move |_| {
        (address.read().trim().chars().count() > MAX_TEXT)
            .then(|| format!("The address accepts up to {MAX_TEXT} characters."))
    });
    let tags_error = Memo::new(move |_| tags_error(&split_tags(&tags.read())));
    let visible =
        move |error: Memo<Option<String>>| Signal::derive(move || error.get().filter(|_| submitted.get()));
    let form = NodeRef::<html::Form>::new();

    let submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        submitted.set(true);
        if [name_error, address_error, tags_error].iter().any(|e| e.with_untracked(Option::is_some)) {
            // El campo se marca como inválido en el siguiente repintado.
            request_animation_frame(move || focus(form.get_untracked(), "[aria-invalid]"));
            return;
        }
        let name = name.get_untracked().trim().to_string();
        let address = Some(address.get_untracked().trim().to_string()).filter(|a| !a.is_empty());
        let tags = split_tags(&tags.get_untracked());
        let host = host.clone();
        let patch = host.as_ref().map(|old| HostPatch {
            name: (name != old.name).then(|| name.clone()),
            address: (address != old.address).then(|| address.clone()),
            tags: (tags != old.tags).then(|| tags.clone()),
        });
        if patch == Some(HostPatch::default()) {
            open.set(false);
            return;
        }
        busy.set(true);
        server_error.set(None);
        spawn_local(async move {
            let result: ApiResult<Host> = match (host, patch) {
                (Some(host), Some(patch)) => store.patch(&format!("/hosts/{}", host.id), &patch).await,
                _ => store.post("/hosts", &HostCreate { id: None, name, address, tags }).await,
            };
            let done = if editing { "Machine saved" } else { "Machine added" };
            let added = result.as_ref().ok().filter(|_| !editing).cloned();
            finish(store, open, busy, server_error, result.map(|_| done)).await;
            if let Some((added, on_added)) = added.zip(on_added) {
                on_added.try_run(added);
            }
        });
    };

    view! {
        // `novalidate`: los avisos son los nuestros, junto a cada campo.
        <form class="hosts-form" node_ref=form novalidate on:submit=submit>
            <TextField label="Name" value=name required=true autofocus=true placeholder="Home server"
                error=visible(name_error) />
            <TextField label="Address (optional)" value=address placeholder="192.168.1.10"
                hint="Its name or IP on your network: it goes in the links to the services found on it."
                error=visible(address_error) />
            <TextField label="Tags (optional)" value=tags placeholder="home, production"
                hint="Separated by commas." error=visible(tags_error) />
            <ServerError error=server_error />
            <div class="actions">
                <button type="submit" disabled=busy>
                    {move || match (busy.get(), editing) {
                        (true, _) => "Saving…",
                        (false, true) => "Save",
                        (false, false) => "Add machine",
                    }}
                </button>
                <button type="button" class="quiet" on:click=move |_| open.set(false)>"Cancel"</button>
            </div>
        </form>
    }
}

#[component]
fn DeleteHost(host: Host, open: RwSignal<bool>) -> impl IntoView {
    let store = use_store();
    let services = services_of(store, host.id.clone());
    let busy = RwSignal::new(false);
    let server_error = RwSignal::new(None::<String>);
    let path = format!("/hosts/{}", host.id);
    let confirm = move |_| {
        let path = path.clone();
        busy.set(true);
        server_error.set(None);
        spawn_local(async move {
            let result = store.delete(&path).await;
            let failed = result.is_err();
            finish(store, open, busy, server_error, result.map(|()| "Machine deleted")).await;
            if failed {
                // Puede que ahora tenga servicios: la ventana los enseñará.
                store.refresh().await;
            }
        });
    };
    let page = StoredValue::new(format!("/hosts/{}", host.id));
    let connected = host.machine.is_some();
    let name = StoredValue::new(host.name);
    let confirm = StoredValue::new(confirm);

    view! {
        <Show when=move || services.with(Vec::is_empty) fallback=move || view! {
            <p>{move || services.with(|s| format!(
                "“{}” has {}. Before deleting it, open each service and move it to another machine or delete it.",
                name.get_value(), count_text(s),
            ))}</p>
            <ServiceLinks services />
        }>
            <p>{format!("“{}” will be deleted. This can't be undone.", name.get_value())}</p>
            {connected.then(|| view! {
                <p class="note">
                    "Its script stays on it, sending to nobody. To take it off first, open "
                    <a href=page.get_value()>"its page"</a> "."
                </p>
            })}
        </Show>
        <ServerError error=server_error />
        <div class="actions">
            <Show when=move || services.with(Vec::is_empty)>
                <button class="danger" disabled=busy on:click=move |ev| confirm.with_value(|c| c(ev))>
                    {move || if busy.get() { "Deleting…" } else { "Delete" }}
                </button>
            </Show>
            <button class="quiet" on:click=move |_| open.set(false)>
                {move || if services.with(Vec::is_empty) { "Cancel" } else { "Close" }}
            </button>
        </div>
    }
}

#[component]
fn ServerError(error: RwSignal<Option<String>>) -> impl IntoView {
    view! { <div role="alert">{move || error.get().map(|e| view! { <p class="form-error">{e}</p> })}</div> }
}

/// Final común de guardar y eliminar. La ventana puede haberse cerrado (Escape) durante la
/// petición: sus señales ya no existen y el resultado se cuenta en el aviso general.
async fn finish(
    store: Store,
    open: RwSignal<bool>,
    busy: RwSignal<bool>,
    server_error: RwSignal<Option<String>>,
    result: ApiResult<&'static str>,
) {
    let closed = busy.is_disposed();
    match result {
        Ok(done) => {
            store.notify(done);
            if !closed {
                open.set(false);
            }
            store.refresh().await;
            // El botón que abrió la ventana puede haber desaparecido con la recarga.
            request_animation_frame(|| {
                if document().active_element().is_none_or(|e| e.tag_name() == "BODY") {
                    focus(document().body(), "#contenido");
                }
            });
        }
        Err(err) if closed => store.notify_error(&err),
        Err(err) => {
            busy.set(false);
            server_error.set(Some(err.message));
        }
    }
}

fn focus(parent: Option<impl AsRef<web_sys::Element>>, selector: &str) {
    let element = parent.and_then(|p| p.as_ref().query_selector(selector).ok().flatten());
    if let Some(element) = element.and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok()) {
        let _ = element.focus();
    }
}

/// Servicios de una máquina, archivados incluidos.
fn services_of(store: Store, host_id: String) -> Memo<Vec<Service>> {
    Memo::new(move |_| {
        store
            .overview
            .with(|o| o.iter().flat_map(|o| &o.services).filter(|s| s.host_id == host_id).cloned().collect())
    })
}

/// «4 servicios (1 archivado)».
fn count_text(services: &[Service]) -> String {
    let total = match services.len() {
        1 => "1 service".into(),
        n => format!("{n} services"),
    };
    match services.iter().filter(|s| s.archived).count() {
        0 => total,
        1 => format!("{total} (1 archived)"),
        n => format!("{total} ({n} archived)"),
    }
}

fn name_error(name: &str, editing: bool) -> Option<String> {
    if name.is_empty() {
        Some("Enter a name.".into())
    } else if name.chars().count() > MAX_NAME {
        Some(format!("The name accepts up to {MAX_NAME} characters."))
    } else if !editing && slugify(name).is_empty() {
        // El identificador sale del nombre y ya no cambia después.
        Some("The name needs at least one letter (a-z) or number.".into())
    } else {
        None
    }
}

fn tags_error(tags: &[String]) -> Option<String> {
    if tags.len() > MAX_TAGS {
        Some(format!("There are {} tags and the maximum is {MAX_TAGS}.", tags.len()))
    } else {
        tags.iter()
            .find(|t| t.chars().count() > MAX_TAG)
            .map(|t| format!("The tag “{t}” is over {MAX_TAG} characters."))
    }
}
