//! Conectar una máquina por SSH, paso a paso: quién es, qué tiene, qué se le va a instalar y hecho.
use std::collections::BTreeSet;

use leptos::{ev::SubmitEvent, prelude::*, task::spawn_local};
use siurell_shared::{
    Host, Proposal, Secret, SshAccess, SshAsk, SshDone, SshHello, SshInstall, SshLook, SshRemove, SshRemoved,
    SshRoot, is_tailnet_host,
};

use super::{
    connect::{Command, Source, WhatGoesIn},
    services::logic::{count, short_address},
};
use crate::{
    api::ApiResult,
    store::use_store,
    ui::{TextField, unique_id},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Task {
    Connect,
    Remove,
}

#[derive(Clone, PartialEq)]
enum Step {
    /// Dirección y usuario.
    Where,
    /// Es esta, y así se entra.
    Who(SshHello),
    /// Esto es lo que hay.
    Inside(SshLook),
    Connected(SshDone),
    Removed(SshRemoved),
}

/// Lo que se va escribiendo. Vive solo en esta ventana.
#[derive(Clone, Copy)]
struct Fields {
    address: RwSignal<String>,
    port: RwSignal<String>,
    user: RwSignal<String>,
    with_key: RwSignal<bool>,
    password: RwSignal<String>,
    key: RwSignal<String>,
    passphrase: RwSignal<String>,
    sudo: RwSignal<String>,
    dashboard: RwSignal<String>,
    name: RwSignal<String>,
    chosen: RwSignal<BTreeSet<String>>,
}

impl Fields {
    fn access(self, fingerprint: String) -> SshAccess {
        let secret = |field: RwSignal<String>| Secret(field.get_untracked());
        let with_key = self.with_key.get_untracked();
        let only = |on: bool, field| if on { secret(field) } else { Secret::default() };
        SshAccess {
            address: self.address.get_untracked().trim().into(),
            port: self.port.get_untracked().trim().parse().ok(),
            user: self.user.get_untracked().trim().into(),
            fingerprint,
            password: only(!with_key, self.password),
            key: only(with_key, self.key),
            passphrase: only(with_key, self.passphrase),
            sudo: secret(self.sudo),
        }
    }

    fn forget(self) {
        for field in [self.password, self.key, self.passphrase, self.sudo] {
            field.try_set(String::new());
        }
    }
}

#[component]
pub fn OverSsh(
    /// Una que ya está en el dashboard.
    #[prop(optional, into)]
    host: Option<Host>,
    task: Task,
    open: RwSignal<bool>,
    /// La otra manera de hacerlo, sin SSH, y cómo se llama.
    #[prop(optional)]
    by_hand: Option<RwSignal<bool>>,
    #[prop(optional)] other: &'static str,
) -> impl IntoView {
    let store = use_store();
    let known = StoredValue::new(host.clone());
    let place = location();
    let f = Fields {
        address: RwSignal::new(host.and_then(|host| host.address).unwrap_or_default()),
        port: RwSignal::new("22".into()),
        user: RwSignal::new(String::new()),
        with_key: RwSignal::new(false),
        password: RwSignal::new(String::new()),
        key: RwSignal::new(String::new()),
        passphrase: RwSignal::new(String::new()),
        sudo: RwSignal::new(String::new()),
        dashboard: RwSignal::new(place.origin().unwrap_or_default()),
        name: RwSignal::new(String::new()),
        chosen: RwSignal::default(),
    };
    on_cleanup(move || f.forget());
    let step = RwSignal::new(Step::Where);
    let fingerprint = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let host_id = move || known.with_value(|host| host.as_ref().map(|host| host.id.clone()));

    let start = move || {
        busy.set(true);
        error.set(None);
    };
    let hello = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        let port = f.port.get_untracked();
        if !port.trim().is_empty() && port.trim().parse::<u16>().is_err() {
            error.set(Some("The port is a number from 1 to 65535.".into()));
            return;
        }
        start();
        spawn_local(async move {
            let result: ApiResult<SshHello> = store.post("/ssh/hello", &f.access(String::new())).await;
            if let Some(hello) = settle(busy, error, result) {
                fingerprint.set(hello.fingerprint.clone());
                f.with_key.set(hello.key && !hello.password);
                step.set(Step::Who(hello));
            }
        });
    };
    let look = move || {
        if busy.get_untracked() {
            return;
        }
        start();
        let ask = SshAsk {
            access: f.access(fingerprint.get_untracked()),
            dashboard: f.dashboard.get_untracked(),
            host_id: host_id(),
        };
        spawn_local(async move {
            let result: ApiResult<SshLook> = store.post("/ssh/look", &ask).await;
            if let Some(look) = settle(busy, error, result) {
                if f.name.with_untracked(String::is_empty) {
                    f.name.set(look.name.clone());
                }
                // Lo que tiene página es lo que se suele querer.
                let pages = look.services.iter().filter(|service| service.url.is_some());
                f.chosen.set(pages.map(|service| service.key.clone()).collect());
                step.set(Step::Inside(look));
            }
        });
    };
    let remove = move || {
        if busy.get_untracked() {
            return;
        }
        start();
        let ask = SshRemove { access: f.access(fingerprint.get_untracked()), host_id: host_id() };
        spawn_local(async move {
            let result: ApiResult<SshRemoved> = store.post("/ssh/remove", &ask).await;
            if let Some(done) = settle(busy, error, result) {
                f.forget();
                step.set(Step::Removed(done));
                store.refresh().await;
            }
        });
    };
    let install = move || {
        if busy.get_untracked() {
            return;
        }
        start();
        let ask = SshInstall {
            access: f.access(fingerprint.get_untracked()),
            dashboard: f.dashboard.get_untracked(),
            host_id: host_id(),
            name: f.name.get_untracked(),
            add: f.chosen.get_untracked().into_iter().collect(),
        };
        spawn_local(async move {
            let result: ApiResult<SshDone> = store.post("/ssh/install", &ask).await;
            if let Some(done) = settle(busy, error, result) {
                f.forget();
                step.set(Step::Connected(done));
                store.refresh_later();
                store.refresh().await;
            }
        });
    };
    let enter = move |ev: SubmitEvent| {
        ev.prevent_default();
        match task {
            Task::Connect => look(),
            Task::Remove => remove(),
        }
    };
    let problem = move || error.get().map(|text| view! { <p class="form-error" role="alert">{text}</p> });
    let instead = move || {
        by_hand.map(|by_hand| view! {
            <button type="button" class="bare other-way" on:click=move |_| by_hand.set(true)>{other}</button>
        })
    };
    let back = move |_| {
        error.set(None);
        step.set(Step::Where);
    };
    // Lo escrito viaja de este navegador a Siurell: sin https, solo va cifrado si hay una VPN por medio.
    let exposed = place.protocol().is_ok_and(|protocol| protocol == "http:")
        && place.hostname().is_ok_and(|host| {
            let local = host == "localhost" || host.starts_with("127.") || host.ends_with(".localhost");
            !local && !is_tailnet_host(&host)
        });

    move || {
        match step.get() {
        Step::Where => view! {
            <form class="ssh" novalidate on:submit=hello>
                <p>{match task {
                    Task::Connect => "Siurell signs in once over SSH, shows you what it finds, and installs a small script only if you say so.",
                    Task::Remove => "Siurell signs in once over SSH and removes its script and its key from the machine.",
                }}</p>
                <TextField label="Address" value=f.address required=true autofocus=true placeholder="192.168.1.10" />
                <div class="ssh-pair">
                    <TextField label="User" value=f.user required=true placeholder="ana" />
                    <TextField label="Port" value=f.port />
                </div>
                {problem}
                <div class="actions">
                    <button disabled=busy>{move || if busy.get() { "Looking for it…" } else { "Continue" }}</button>
                    <button type="button" class="quiet" on:click=move |_| open.set(false)>"Cancel"</button>
                </div>
                {instead}
            </form>
        }
        .into_any(),

        Step::Who(hello) => {
            let file = match hello.kind.split('-').collect::<Vec<_>>()[..] {
                ["ssh", "ed25519"] => "ed25519",
                ["ecdsa", ..] => "ecdsa",
                _ => "rsa",
            };
            let check = format!("ssh-keygen -lf /etc/ssh/ssh_host_{file}_key.pub");
            let user = f.user.get_untracked();
            let both = hello.key && hello.password;
            let closed = !hello.open && !hello.key && !hello.password;
            view! {
                <form class="ssh" novalidate on:submit=enter>
                    <h3>"Is it your machine?"</h3>
                    <p>"This is the fingerprint of what answered:"</p>
                    <p class="fingerprint"><code>{hello.fingerprint}</code></p>
                    <p class="note">"To be sure, run this on the machine and see if it says the same:"</p>
                    <Command text=check label="Command to see its fingerprint" />
                    {if hello.open {
                        view! { <p>{format!("It lets {user} in without a password.")}</p> }.into_any()
                    } else if closed {
                        view! { <p class="form-error">"It doesn't accept a password or a key. Paste the command instead."</p> }.into_any()
                    } else {
                        view! {
                            {both.then(|| view! {
                                <div class="choice" role="group" aria-label="How to sign in">
                                    <button type="button" class="bare" aria-pressed=move || (!f.with_key.get()).to_string()
                                        on:click=move |_| f.with_key.set(false)>"Password"</button>
                                    <button type="button" class="bare" aria-pressed=move || f.with_key.get().to_string()
                                        on:click=move |_| f.with_key.set(true)>"Private key"</button>
                                </div>
                            })}
                            <Show when=move || f.with_key.get() fallback=move || view! {
                                <SecretField label="Password" value=f.password />
                            }>
                                <KeyField value=f.key />
                                <SecretField label="Passphrase of the key (if it has one)" value=f.passphrase />
                            </Show>
                        }
                        .into_any()
                    }}
                    <Show when=move || hello.open || f.with_key.get()>
                        <SecretField label="Password for sudo (if it asks for one)" value=f.sudo />
                    </Show>
                    <p class="promise">
                        "Used now and forgotten. Siurell doesn't save it: not in its database, its logs or its backups."
                    </p>
                    {exposed.then(|| view! {
                        <p class="caution">
                            "This page isn't on https, so what you write here travels to Siurell in the clear unless you're \
                             on a VPN. On a network you don't trust, paste the command instead."
                        </p>
                    })}
                    {(task == Task::Connect).then(|| view! {
                        <Source path="/look.sh" title="Read what it asks the machine. It installs nothing yet" />
                    })}
                    {problem}
                    <div class="actions">
                        <button disabled=move || busy.get() || closed>
                            {move || match (task, busy.get()) {
                                (Task::Connect, true) => "Looking around…",
                                (Task::Connect, false) => "Yes, look inside",
                                (Task::Remove, true) => "Removing…",
                                (Task::Remove, false) => "Yes, take it off",
                            }}
                        </button>
                        <button type="button" class="quiet" on:click=back>"Back"</button>
                    </div>
                    {instead}
                </form>
            }
            .into_any()
        }

        Step::Inside(seen) => {
            let is_new = seen.host_id.is_none();
            let user = f.user.get_untracked();
            // Lo que impide instalar y no se arregla desde aquí.
            let blocked = if !seen.missing.is_empty() {
                Some(format!("It doesn't have {}. Install it there and look again.", seen.missing.join(" or ")))
            } else if !seen.systemd {
                Some("It has no systemd, so the script can't be installed this way. Paste the Docker command instead.".into())
            } else if seen.root == SshRoot::No {
                Some(format!("Installing takes root, and {user} can't use sudo. Sign in with another user."))
            } else {
                None
            };
            let asks = blocked.is_none() && seen.root == SshRoot::Password;
            let tried = [f.password, f.sudo].iter().any(|field| field.with_untracked(|text| !text.is_empty()));
            let lost = blocked.is_none() && !seen.reaches;
            let ready = blocked.is_none() && !asks && !lost;
            let title = [seen.name.clone(), seen.system.clone()];
            let title = title.into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join(", ");
            let services = StoredValue::new(seen.services);
            view! {
                <form class="ssh" novalidate on:submit=move |ev| {
                    ev.prevent_default();
                    if ready { install() } else { look() }
                }>
                    <p class="connect-state on">{title}</p>
                    {seen.installed.then(|| view! { <p class="note">"It already has the script: this will update it and give it a new key."</p> })}
                    {ready.then(|| is_new.then(|| view! { <TextField label="Name in Siurell" value=f.name required=true /> }))}
                    <h3>{match services.with_value(Vec::len) {
                        0 => "Nothing new found running".into(),
                        n => format!("{} found. Choose which to add", count(n, "service", "services")),
                    }}</h3>
                    <ul class="ssh-found" role="list">
                        {services.get_value().into_iter().map(|service| view! { <Pick service chosen=f.chosen /> }).collect_view()}
                    </ul>
                    {blocked.map(|text| view! { <p class="form-error" role="alert">{text}</p> })}
                    {asks.then(|| view! {
                        <SecretField label="Password for sudo" value=f.sudo />
                        <p class="note">{if tried {
                            format!("Installing takes root. sudo didn't accept the password, or {user} isn't allowed to use it.")
                        } else {
                            "Installing takes root, and sudo asks for a password on this machine.".into()
                        }}</p>
                    })}
                    {lost.then(|| view! {
                        <TextField label="Address of Siurell as that machine sees it" value=f.dashboard kind="url" />
                        <p class="form-error">"The machine can't reach Siurell at this address. Try its IP, or its name on the VPN."</p>
                    })}
                    {ready.then(|| view! {
                        <h3>"What will be installed"</h3>
                        <WhatGoesIn />
                    })}
                    {problem}
                    <div class="actions">
                        <button disabled=busy>
                            {move || match (ready, busy.get()) {
                                (true, false) => "Install and connect",
                                (true, true) => "Installing…",
                                (false, false) => "Look again",
                                (false, true) => "Looking around…",
                            }}
                        </button>
                        <button type="button" class="quiet" on:click=move |_| open.set(false)>"Cancel"</button>
                    </div>
                    {instead}
                </form>
            }
            .into_any()
        }

        Step::Connected(done) => view! {
            <p class="connect-state on" role="status">
                {match done.added {
                    0 => "Connected. It's already sending its status.".to_string(),
                    n => format!("Connected, with {}.", count(n, "service", "services")),
                }}
            </p>
            {(done.added < f.chosen.with_untracked(BTreeSet::len)).then(|| view! {
                <p class="caution">"Not everything you chose could be added yet. What's left shows up on the Services page."</p>
            })}
            <p>
                "How you signed in is already forgotten. What is installed, and how to take it off, stays on "
                <a href=format!("/hosts/{}", done.host_id)>"the machine's page"</a> "."
            </p>
            <details class="more"><summary>"What the installer said"</summary><pre class="source"><code>{done.log}</code></pre></details>
            <div class="actions"><button on:click=move |_| open.set(false)>"Done"</button></div>
        }
        .into_any(),

        Step::Removed(done) => view! {
            <p class="connect-state on" role="status">{done.log}</p>
            <p>"The machine and its services stay in Siurell. You can connect it again whenever you want."</p>
            <div class="actions"><button on:click=move |_| open.set(false)>"Done"</button></div>
        }
        .into_any(),
    }
    }
}

/// La ventana puede haberse cerrado mientras se esperaba.
fn settle<T>(busy: RwSignal<bool>, error: RwSignal<Option<String>>, result: ApiResult<T>) -> Option<T> {
    if busy.try_set(false).is_some() {
        return None;
    }
    result.map_err(|err| error.set(Some(err.message))).ok()
}

/// Que el navegador tampoco la guarde.
#[component]
fn SecretField(label: &'static str, value: RwSignal<String>) -> impl IntoView {
    view! { <TextField label value kind="password" autocomplete="new-password" /> }
}

#[component]
fn KeyField(value: RwSignal<String>) -> impl IntoView {
    let id = unique_id("clave");
    view! {
        <div class="field">
            <label for=id.clone()>"Private key"</label>
            <textarea id=id rows="4" spellcheck="false" autocomplete="off" bind:value=value
                placeholder="-----BEGIN OPENSSH PRIVATE KEY-----"></textarea>
            <p class="note">"The whole file, for example what this shows on your computer: cat ~/.ssh/id_ed25519"</p>
        </div>
    }
}

#[component]
fn Pick(service: Proposal, chosen: RwSignal<BTreeSet<String>>) -> impl IntoView {
    let about = service.url.as_deref().map(short_address).unwrap_or_else(|| service.about.clone());
    let key = StoredValue::new(service.key);
    let toggle = move |_| {
        chosen.update(|chosen| {
            let key = key.get_value();
            if !chosen.remove(&key) {
                chosen.insert(key);
            }
        });
    };
    view! {
        <li><label class="check">
            <input type="checkbox" prop:checked=move || key.with_value(|key| chosen.read().contains(key)) on:change=toggle />
            <span><strong>{service.title}</strong><small>{about}</small></span>
        </label></li>
    }
}
