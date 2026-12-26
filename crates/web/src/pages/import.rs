//! Añadir muchos servicios de una vez.
use leptos::{ev::SubmitEvent, prelude::*, task::spawn_local};
use leptos_router::{components::A, hooks::use_navigate};
use siurell_shared::{Draft, Host, HostCreate, Import as Body, ImportDone, ImportText};

use super::{
    found::FoundNotice,
    services::logic::{count, short_address},
};
use crate::{
    icons::Icon,
    store::use_store,
    ui::{TextField, unique_id},
};

#[component]
pub fn Import() -> impl IntoView {
    let store = use_store();
    let navigate = use_navigate();
    let text = RwSignal::new(String::new());
    let drafts = RwSignal::new(Vec::<Draft>::new());
    let host = RwSignal::new(String::new());
    let new_host = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);

    let hosts = Memo::new(move |_| {
        store.overview.with(|o| {
            let hosts = o.iter().flat_map(|o| &o.hosts);
            hosts.map(|h| (h.id.clone(), h.name.clone())).collect::<Vec<_>>()
        })
    });
    // Lo normal es que estén donde el dashboard.
    let chosen = StoredValue::new(false);
    Effect::new(move || {
        let own = store.overview.with(|o| o.as_ref().and_then(|o| o.own_host.clone()));
        if let Some(id) = own.or_else(|| hosts.read().first().map(|(id, _)| id.clone()))
            && !chosen.get_value()
        {
            chosen.set_value(true);
            host.set(id);
        }
    });
    let read = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match store.post::<Vec<Draft>>("/import/read", &ImportText { text: text.get_untracked() }).await {
                Ok(found) if found.is_empty() => error.set(Some("Paste at least one address.".into())),
                Ok(found) => drafts.set(found),
                Err(err) => error.set(Some(err.message)),
            }
            busy.try_set(false);
        });
    };
    let add = move |_| {
        if busy.get_untracked() {
            return;
        }
        let navigate = navigate.clone();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            let result = async {
                let mut host_id = host.get_untracked();
                if host_id.is_empty() {
                    let name = new_host.get_untracked().trim().to_string();
                    let body = HostCreate { name, ..HostCreate::default() };
                    host_id = store.post::<Host>("/hosts", &body).await?.id;
                    host.set(host_id.clone());
                }
                store.post::<ImportDone>("/import", &Body { host_id, services: drafts.get_untracked() }).await
            };
            match result.await {
                Ok(done) => {
                    let mut said = format!("{} added", count(done.added, "service", "services"));
                    if done.skipped > 0 {
                        said += &format!(", {} already here", done.skipped);
                    }
                    store.notify(said);
                    store.refresh().await;
                    store.refresh_later();
                    navigate("/services", Default::default());
                }
                Err(err) => {
                    error.try_set(Some(err.message));
                    busy.try_set(false);
                }
            }
        });
    };
    let add = StoredValue::new_local(add);
    let area = unique_id("campo");
    let machine = unique_id("campo");
    let lines = move || {
        let line = |(i, draft): (usize, Draft)| {
            let about = short_address(&draft.url);
            let place = if draft.group.is_empty() { draft.description.clone() } else { draft.group.clone() };
            let label = format!("Leave out {}", draft.name);
            view! {
                <li>
                    <div><strong>{draft.name}</strong><span>{about}</span><span>{place}</span></div>
                    <button type="button" class="bare" aria-label=label
                        on:click=move |_| drafts.update(|all| drop(all.remove(i)))><Icon name="close" /></button>
                </li>
            }
        };
        drafts.get().into_iter().enumerate().map(line).collect_view()
    };
    view! {
        <div class="service-form">
            <h1>"Add many services"</h1>
            <FoundNotice />
            <Show when=move || drafts.with(Vec::is_empty) fallback=move || view! {
                <ul class="found-list" role="list">{lines}</ul>
                <div class="field">
                    <label for=machine.clone()>"Machine"</label>
                    <select id=machine.clone() on:change:target=move |ev| host.set(ev.target().value())>
                        {move || hosts.get().into_iter().map(|(id, name)| {
                            let value = id.clone();
                            view! { <option value=value prop:selected=move || host.with(|h| *h == id)>{name}</option> }
                        }).collect_view()}
                        <option value="" prop:selected=move || host.with(String::is_empty)>"New machine…"</option>
                    </select>
                    <p class="note">"Where they run. If another machine has the address of one of them, that one goes there."</p>
                </div>
                <Show when=move || host.with(String::is_empty)>
                    <TextField label="Machine name" value=new_host required=true />
                </Show>
                <p class="form-error" role="alert">{move || error.get()}</p>
                <div class="actions">
                    <button type="button" disabled=busy on:click=move |ev| add.with_value(|add| add(ev))>
                        {move || if busy.get() { "Adding…".into() } else {
                            format!("Add {}", count(drafts.with(Vec::len), "service", "services"))
                        }}
                    </button>
                    <button type="button" class="quiet" on:click=move |_| drafts.set(Vec::new())>"Back"</button>
                </div>
            }>
                <form on:submit=read>
                    <div class="field">
                        <label for=area.clone()>"Addresses"</label>
                        <textarea id=area.clone() rows="10" spellcheck="false" required
                            placeholder="http://192.168.1.10:8096\nhttp://192.168.1.10:8123" bind:value=text></textarea>
                        <p class="note">
                            "One per line, with its name if you want. You can also paste the services.yaml of Homepage, \
                            the conf.yml of Dashy or the config.yml of Homer."
                        </p>
                    </div>
                    <p class="form-error" role="alert">{move || error.get()}</p>
                    <div class="actions">
                        <button disabled=busy>{move || if busy.get() { "Looking…" } else { "Continue" }}</button>
                        <A href="/services/new" attr:class="button quiet">"Add just one"</A>
                    </div>
                </form>
            </Show>
        </div>
    }
}
