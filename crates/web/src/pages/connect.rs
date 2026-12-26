//! Conectar una máquina: una orden que se pega en ella y ya envía su estado y lo que tiene en marcha.
use leptos::{prelude::*, task::spawn_local};
use siurell_shared::{IMAGE, Token, TokenCreate};

use crate::{
    store::use_store,
    ui::{Modal, copy},
};

/// Algo para copiar entero.
#[component]
pub fn Command(text: String, label: &'static str) -> impl IntoView {
    let store = use_store();
    let shown = text.clone();
    let copy = move |_| {
        if copy(&text) {
            store.notify("Copied");
        }
    };
    view! {
        <div class="command">
            <pre tabindex="0" aria-label=label><code>{shown}</code></pre>
            <button type="button" class="quiet" on:click=copy>"Copy"</button>
        </div>
    }
}

/// Las órdenes con la clave ya puesta.
#[component]
pub fn Commands(secret: String) -> impl IntoView {
    let docker = RwSignal::new(false);
    let place = location();
    let origin = place.origin().unwrap_or_default();
    let here = place
        .hostname()
        .is_ok_and(|host| host == "localhost" || host.starts_with("127.") || host.ends_with(".localhost"));
    let direct = format!("curl -fsSL {origin}/install.sh | sudo sh -s -- {origin} {secret}");
    let contained = format!(
        "docker run -d --name siurell-agent --restart unless-stopped --network host \\
  -e SIURELL_URL={origin} -e SIURELL_TOKEN={secret} \\
  -v /var/run/docker.sock:/var/run/docker.sock:ro \\
  {IMAGE} agent"
    );
    let pick = move |on: bool, name: &'static str| {
        view! {
            <button type="button" class="bare" aria-pressed=move || (docker.get() == on).to_string()
                on:click=move |_| docker.set(on)>{name}</button>
        }
    };
    view! {
        <div class="choice" role="group" aria-label="How to install it">{pick(false, "Linux")}{pick(true, "Docker")}</div>
        {here.then(|| view! {
            <p class="form-error">
                "You opened Siurell at an address that only works on this computer. Open it by its name or IP on your \
                network first, or change it in the command."
            </p>
        })}
        <Show when=move || docker.get() fallback={
            let direct = direct.clone();
            move || view! {
                <Command text=direct.clone() label="Command for Linux" />
                <p class="note">
                    "For any Linux with systemd. It installs a small "
                    <a href="/agent.sh" target="_blank" rel="external">"script"</a>
                    " that only reads, and opens no ports. To take it away, run it with --remove."
                </p>
            }
        }>
            <Command text=contained.clone() label="Command for Docker" />
            <p class="note">"For a NAS, or when you'd rather not install anything. It finds containers, not other programs."</p>
        </Show>
    }
}

/// Crea una clave para esta máquina al abrirse y enseña qué pegar en ella.
#[component]
pub fn ConnectHost(
    open: RwSignal<bool>,
    #[prop(into)] host: Signal<Option<(String, String)>>,
) -> impl IntoView {
    let title = Signal::derive(move || {
        host.with(|host| host.as_ref().map(|(_, name)| format!("Connect {name}"))).unwrap_or_default()
    });
    view! { <Modal open title>{move || host.get().map(|(id, _)| view! { <Connecting id open /> })}</Modal> }
}

#[component]
fn Connecting(id: String, open: RwSignal<bool>) -> impl IntoView {
    let store = use_store();
    let token = RwSignal::new(None::<Token>);
    let error = RwSignal::new(None::<String>);
    let host = id.clone();
    spawn_local(async move {
        match store.post("/tokens", &TokenCreate { host_id: host }).await {
            Ok(new) => drop(token.try_set(Some(new))),
            Err(err) => drop(error.try_set(Some(err.message))),
        }
    });
    let connected = Memo::new(move |_| {
        store.overview.with(|o| {
            let host = o.iter().flat_map(|o| &o.hosts).find(|host| host.id == id);
            host.and_then(|host| host.machine).is_some_and(|machine| machine.online)
        })
    });
    // Mientras se espera se mira más a menudo.
    let poll = set_interval_with_handle(
        move || {
            if !connected.get_untracked() {
                spawn_local(store.refresh());
            }
        },
        std::time::Duration::from_secs(4),
    );
    on_cleanup(move || {
        if let Ok(poll) = poll {
            poll.clear();
        }
    });
    view! {
        <p>"Paste this on that machine. It will send how it is doing and which services it runs, and you choose which to add."</p>
        {move || error.get().map(|text| view! { <p class="form-error" role="alert">{text}</p> })}
        {move || token.get().map(|token| view! { <Commands secret=token.secret.unwrap_or_default() /> })}
        <p class="connect-state" role="status" class:on=move || connected.get()>
            {move || if connected.get() { "Connected. Its services will show up on the Services page." } else { "Waiting for it…" }}
        </p>
        <div class="actions"><button class="quiet" on:click=move |_| open.set(false)>"Done"</button></div>
    }
}
