//! Conectar una máquina: una orden que se pega en ella y ya envía su estado y lo que tiene en marcha.
use leptos::{prelude::*, task::spawn_local};
use siurell_shared::{Host, IMAGE, Token, TokenCreate};
use wasm_bindgen::JsCast;
use web_sys::HtmlDetailsElement;

use super::ssh::{OverSsh, Task};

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
                <p class="note">"For any Linux with systemd."</p>
                <details class="more"><summary>"What it installs"</summary><WhatGoesIn /></details>
            }
        }>
            <Command text=contained.clone() label="Command for Docker" />
            <p class="note">"For a NAS, or when you'd rather not install anything. It finds containers, not other programs."</p>
        </Show>
    }
}

/// Un archivo público del servidor, para leerlo aquí mismo antes de instalar nada.
#[component]
pub fn Source(path: &'static str, title: &'static str) -> impl IntoView {
    let text = RwSignal::new(None::<String>);
    let load = move |ev: leptos::ev::Event| {
        let opened = ev.current_target().is_some_and(|el| el.unchecked_into::<HtmlDetailsElement>().open());
        if !opened || text.with_untracked(Option::is_some) {
            return;
        }
        spawn_local(async move {
            let answer = async { gloo_net::http::Request::get(path).send().await?.text().await };
            text.try_set(Some(answer.await.unwrap_or_else(|_| "It couldn't be loaded. Try again.".into())));
        });
    };
    view! {
        <details class="more" on:toggle=load>
            <summary>{title}</summary>
            <pre class="source" tabindex="0"><code>{move || text.get().unwrap_or_else(|| "Loading…".into())}</code></pre>
        </details>
    }
}

/// Qué deja el instalador en una máquina, archivo por archivo. Tiene que decir lo mismo que `install.sh`.
#[component]
pub fn WhatGoesIn() -> impl IntoView {
    const FILES: [(&str, &str); 4] = [
        ("/usr/local/bin/siurell-agent", "The script, about 300 lines you can read below."),
        (
            "/etc/siurell.env",
            "The address of Siurell and a key that only works for this machine. Only root can read it.",
        ),
        (
            "siurell-agent.service",
            "Every 10 seconds it sends processor, memory, disks, temperature and network. It runs as a user without permissions.",
        ),
        (
            "siurell-services.service",
            "Every minute it sends which containers and services are running, and how long they take to answer. It runs as root, \
             because Docker requires it, with the system read-only.",
        ),
    ];
    let files = FILES.map(|(file, about)| view! { <li><code>{file}</code><p>{about}</p></li> });
    view! {
        <ul class="goes-in" role="list">{files.collect_view()}</ul>
        <p class="note">"Nothing else changes. It opens no ports and takes no orders: it only sends."</p>
        <Source path="/agent.sh" title="Read the script" />
        <Source path="/install.sh" title="Read the installer" />
    }
}

/// Lo que lleva una máquina que ya está conectada, y cómo quitárselo.
#[component]
pub fn InstalledHere(#[prop(into)] host: Signal<Option<Host>>, removing: RwSignal<bool>) -> impl IntoView {
    let origin = location().origin().unwrap_or_default();
    let command = format!("curl -fsSL {origin}/install.sh | sudo sh -s -- --remove");
    view! {
        <details class="more installed-here">
            <summary>"What Siurell has installed here"</summary>
            <WhatGoesIn />
            <h3>"Take it off"</h3>
            <p>"Siurell can do it over SSH, or paste this on the machine:"</p>
            <Command text=command label="Command to remove it" />
            <p class="note">"If you connected it with the Docker command, it's all in one container: docker rm -f siurell-agent"</p>
            <button class="quiet" on:click=move |_| removing.set(true)>"Take it off over SSH"</button>
        </details>
        <Modal open=removing title="Take the script off">
            {host.get_untracked().map(|host| view! { <OverSsh host task=Task::Remove open=removing /> })}
        </Modal>
    }
}

/// Conectar una que ya está en el dashboard.
#[component]
pub fn ConnectHost(
    open: RwSignal<bool>,
    #[prop(into)] host: Signal<Option<Host>>,
    /// Pegando una orden, en vez de por SSH. Crea una clave: solo si se elige.
    by_hand: RwSignal<bool>,
) -> impl IntoView {
    let title = Signal::derive(move || {
        host.with(|host| host.as_ref().map(|host| format!("Connect {}", host.name))).unwrap_or_default()
    });
    view! {
        <Modal open title>
            {move || host.get().map(|host| {
                let id = StoredValue::new(host.id.clone());
                view! {
                    <Show when=move || by_hand.get() fallback=move || view! {
                        <OverSsh host=host.clone() task=Task::Connect open by_hand other="Paste a command instead" />
                    }>
                        <Connecting id=id.get_value() open />
                    </Show>
                }
            })}
        </Modal>
    }
}

/// Crea una clave para esta máquina al abrirse y enseña qué pegar en ella.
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
