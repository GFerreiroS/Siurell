//! Claves de acceso, verificación en dos pasos y navegadores en los que se ha entrado.
use leptos::{ev::SubmitEvent, prelude::*, task::spawn_local};
use qrcodegen::{QrCode, QrCodeEcc};
use siurell_shared::{
    NewPasskey, OpenSession, Passkey, PasskeyChallenge, PasskeyStart, RecoveryCodes, Security, Session,
    TwoStepOff, TwoStepOn, TwoStepSecret,
};

use super::info::moment;
use crate::{
    passkey,
    store::use_store,
    ui::{Modal, TextField, copy},
};

#[component]
pub fn SecuritySections() -> impl IntoView {
    let store = use_store();
    let security = RwSignal::new(store.last::<Security>("/security"));
    let load = Callback::new(move |()| {
        spawn_local(async move {
            match store.get::<Security>("/security").await {
                Ok(new) => drop(security.try_set(Some(new))),
                Err(err) => store.notify_error(&err),
            }
        });
    });
    load.run(());
    view! {
        {(!store.demo()).then(|| view! { <PasskeySection security load /> })}
        <TwoStepSection security load />
        <SessionSection security load />
    }
}

#[component]
fn PasskeySection(security: RwSignal<Option<Security>>, load: Callback<()>) -> impl IntoView {
    let store = use_store();
    let adding = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let passkeys =
        Memo::new(move |_| security.with(|s| s.as_ref().map(|s| s.passkeys.clone())).unwrap_or_default());
    let password_alone =
        move || security.with(|s| s.as_ref().is_some_and(|s| !s.two_step && !s.passkeys.is_empty()));
    let remove = move |id: String| {
        busy.set(true);
        spawn_local(async move {
            match store.delete(&format!("/passkeys/{id}")).await {
                Ok(()) => store.notify("Removed. Delete it from your password manager too"),
                Err(err) => store.notify_error(&err),
            }
            busy.try_set(false);
            load.run(());
        });
    };
    let row = move |passkey: Passkey| {
        let label = format!("Remove the passkey in {}", passkey.name);
        let when = match &passkey.used_at {
            Some(at) => format!("Last used {}", moment(js_sys::Date::parse(at))),
            None => format!("Added {}", moment(js_sys::Date::parse(&passkey.created_at))),
        };
        view! {
            <li>
                <div><strong>{passkey.name}</strong><p>{when}", at "{passkey.site}</p></div>
                <button class="quiet" aria-label=label disabled=busy on:click=move |_| remove(passkey.id.clone())>
                    "Remove"
                </button>
            </li>
        }
    };
    view! {
        <section class="settings-section">
            <div>
                <h2>"Passkeys"</h2>
                <p>
                    "Get in with your password manager, your fingerprint or your face, without writing the password or \
                    any code. Nobody can guess them, and they don't work on a fake page."
                </p>
            </div>
            <div>
                <Show when=move || passkeys.with(|p| !p.is_empty())>
                    <ul class="settings-tokens" role="list">{move || passkeys.get().into_iter().map(row).collect_view()}</ul>
                </Show>
                {if passkey::supported() {
                    view! {
                        <div class="actions"><button on:click=move |_| adding.set(true)>"Add a passkey"</button></div>
                    }.into_any()
                } else {
                    view! {
                        <p class="note">
                            "To add one, open Siurell through https and with a name, such as https://home.example.com. \
                            Browsers don't allow them otherwise."
                        </p>
                    }.into_any()
                }}
                <Show when=password_alone>
                    <p class="note">"The password still works by itself. With two-step sign-in, it won't be enough."</p>
                </Show>
            </div>
            <Modal open=adding title="Add a passkey"><AddPasskey open=adding load /></Modal>
        </section>
    }
}

#[component]
fn AddPasskey(open: RwSignal<bool>, load: Callback<()>) -> impl IntoView {
    let store = use_store();
    let password = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        error.set(None);
        let body = PasskeyStart { password: password.get_untracked() };
        spawn_local(async move {
            let result = async {
                let start = store
                    .post::<PasskeyChallenge>("/passkeys/new", &body)
                    .await
                    .map_err(|err| err.message)?;
                let new: NewPasskey = passkey::create(&start).await?;
                store.post::<()>("/passkeys", &new).await.map_err(|err| err.message)
            };
            let result = result.await;
            busy.try_set(false);
            match result {
                Ok(()) => {
                    open.try_set(false);
                    store.notify("Passkey added");
                    load.run(());
                }
                Err(message) => drop(error.try_set(Some(message))),
            }
        });
    };
    view! {
        <form novalidate on:submit=submit>
            <p>"Then your browser or your password manager will ask where to keep it."</p>
            <TextField label="Your Siurell password" value=password kind="password" autocomplete="current-password" required=true autofocus=true />
            {move || error.get().map(|text| view! { <p class="form-error" role="alert">{text}</p> })}
            <div class="actions">
                <button disabled=busy>{move || if busy.get() { "Waiting…" } else { "Continue" }}</button>
                <button type="button" class="quiet" on:click=move |_| open.set(false)>"Cancel"</button>
            </div>
        </form>
    }
}

#[component]
fn TwoStepSection(security: RwSignal<Option<Security>>, load: Callback<()>) -> impl IntoView {
    let (adding, removing) = (RwSignal::new(false), RwSignal::new(false));
    let on = Memo::new(move |_| security.with(|s| s.as_ref().map(|s| (s.two_step, s.codes_left))));
    view! {
        <section class="settings-section">
            <div>
                <h2>"Two-step sign-in"</h2>
                <p>
                    "Besides the password, a code from your phone. Whoever guesses or steals the password still \
                    can't get in."
                </p>
            </div>
            <div>
                {move || on.get().map(|(on, left)| if on {
                    view! {
                        <p class="connect-state on">"It's on"</p>
                        <p>{match left {
                            0 => "You have no recovery codes left. Turn it off and on again to get new ones.".to_string(),
                            1 => "You have 1 recovery code left. Turn it off and on again to get new ones.".to_string(),
                            n => format!("You have {n} recovery codes left, in case you lose the phone."),
                        }}</p>
                        <div class="actions">
                            <button class="quiet" on:click=move |_| removing.set(true)>"Turn it off"</button>
                        </div>
                    }.into_any()
                } else {
                    view! { <button on:click=move |_| adding.set(true)>"Set it up"</button> }.into_any()
                })}
            </div>
            <Modal open=adding title="Two-step sign-in"><TurnOn open=adding load /></Modal>
            <Modal open=removing title="Turn off two-step sign-in"><TurnOff open=removing load /></Modal>
        </section>
    }
}

#[component]
fn TurnOn(open: RwSignal<bool>, load: Callback<()>) -> impl IntoView {
    let store = use_store();
    let secret = RwSignal::new(None::<String>);
    let (password, code) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let codes = RwSignal::new(None::<Vec<String>>);
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    spawn_local(async move {
        match store.get::<TwoStepSecret>("/two-step").await {
            Ok(new) => drop(secret.try_set(Some(new.secret))),
            Err(err) => drop(error.try_set(Some(err.message))),
        }
    });
    let submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        let Some(secret) = secret.get_untracked().filter(|_| !busy.get_untracked()) else { return };
        busy.set(true);
        error.set(None);
        let body = TwoStepOn { password: password.get_untracked(), secret, code: code.get_untracked() };
        spawn_local(async move {
            let result = store.put::<RecoveryCodes>("/two-step", &body).await;
            busy.try_set(false);
            match result {
                Ok(new) => {
                    codes.try_set(Some(new.codes));
                    load.run(());
                }
                Err(err) => drop(error.try_set(Some(err.message))),
            }
        });
    };
    move || {
        match codes.get() {
        Some(codes) => view! { <Recovery codes open /> }.into_any(),
        None => view! {
            <form class="two-step" novalidate on:submit=submit>
                <p>
                    "Scan this with an authenticator app, such as Aegis, 2FAS, Google Authenticator or your password \
                    manager."
                </p>
                {move || secret.get().map(|secret| {
                    let site = location().hostname().unwrap_or_default();
                    let uri = format!("otpauth://totp/Siurell:{site}?secret={secret}&issuer=Siurell");
                    let spaced = secret.as_bytes().chunks(4).map(String::from_utf8_lossy).collect::<Vec<_>>().join(" ");
                    view! {
                        <Qr text=uri />
                        <details class="more">
                            <summary>"I can't scan it"</summary>
                            <p class="note">"Write this key in the app instead:"</p>
                            <p class="fingerprint"><code>{spaced}</code></p>
                        </details>
                    }
                })}
                <TextField label="Code the app shows" value=code autocomplete="one-time-code" placeholder="123 456" required=true />
                <TextField label="Your Siurell password" value=password kind="password" autocomplete="current-password" required=true />
                {move || error.get().map(|text| view! { <p class="form-error" role="alert">{text}</p> })}
                <div class="actions">
                    <button disabled=busy>{move || if busy.get() { "Checking…" } else { "Turn it on" }}</button>
                    <button type="button" class="quiet" on:click=move |_| open.set(false)>"Cancel"</button>
                </div>
            </form>
        }
        .into_any(),
    }
    }
}

/// Solo se ven aquí: después el servidor solo sabe comprobarlos.
#[component]
fn Recovery(codes: Vec<String>, open: RwSignal<bool>) -> impl IntoView {
    let store = use_store();
    let text = codes.join("\n");
    let save = move |_| {
        if copy(&text) {
            store.notify("Recovery codes copied");
        }
    };
    view! {
        <p class="connect-state on" role="status">"It's on"</p>
        <p>
            "If you lose the phone, each of these codes works once instead of the app. Keep them outside of it: they \
            won't be shown again."
        </p>
        <ul class="recovery" role="list">
            {codes.into_iter().map(|code| view! { <li><code>{code}</code></li> }).collect_view()}
        </ul>
        <div class="actions">
            <button on:click=save>"Copy them"</button>
            <button class="quiet" on:click=move |_| open.set(false)>"I've saved them"</button>
        </div>
    }
}

#[component]
fn TurnOff(open: RwSignal<bool>, load: Callback<()>) -> impl IntoView {
    let store = use_store();
    let (password, code) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        error.set(None);
        let body = TwoStepOff { password: password.get_untracked(), code: code.get_untracked() };
        spawn_local(async move {
            let result = store.post::<()>("/two-step/off", &body).await;
            busy.try_set(false);
            match result {
                Ok(()) => {
                    open.try_set(false);
                    store.notify("Two-step sign-in is off");
                    load.run(());
                }
                Err(err) => drop(error.try_set(Some(err.message))),
            }
        });
    };
    view! {
        <form novalidate on:submit=submit>
            <p>"From then on, the password alone will be enough to get in."</p>
            <TextField label="Code of the app, or a recovery code" value=code autocomplete="one-time-code" required=true />
            <TextField label="Your Siurell password" value=password kind="password" autocomplete="current-password" required=true />
            {move || error.get().map(|text| view! { <p class="form-error" role="alert">{text}</p> })}
            <div class="actions">
                <button disabled=busy>{move || if busy.get() { "Checking…" } else { "Turn it off" }}</button>
                <button type="button" class="quiet" on:click=move |_| open.set(false)>"Cancel"</button>
            </div>
        </form>
    }
}

/// Se dibuja en el navegador: el secreto no pasa por ningún otro sitio. Siempre negro sobre blanco, para que lo lean
/// todas las cámaras.
#[component]
fn Qr(text: String) -> impl IntoView {
    let code = QrCode::encode_text(&text, QrCodeEcc::Medium).ok()?;
    let size = code.size();
    let dark =
        (0..size).flat_map(|y| (0..size).map(move |x| (x, y))).filter(|(x, y)| code.get_module(*x, *y));
    let path: String = dark.map(|(x, y)| format!("M{} {}h1v1h-1z", x + 4, y + 4)).collect();
    let side = size + 8;
    Some(view! {
        <svg class="qr" viewBox=format!("0 0 {side} {side}") role="img" aria-label="QR code for the authenticator app"
            shape-rendering="crispEdges">
            <rect width=side height=side fill="#fff" />
            <path d=path fill="#000" />
        </svg>
    })
}

#[component]
fn SessionSection(security: RwSignal<Option<Security>>, load: Callback<()>) -> impl IntoView {
    let store = use_store();
    let busy = RwSignal::new(false);
    let logout = move || {
        busy.set(true);
        spawn_local(async move {
            match store.post::<()>("/logout", &()).await {
                Ok(()) => {
                    store.overview.set(None);
                    store.session.set(Some(Session::default()));
                }
                Err(err) => {
                    busy.set(false);
                    store.notify_error(&err);
                }
            }
        });
    };
    let close = move |path: String| {
        busy.set(true);
        spawn_local(async move {
            match store.delete(&path).await {
                Ok(()) => store.notify("Signed out"),
                Err(err) => store.notify_error(&err),
            }
            busy.try_set(false);
            load.run(());
        });
    };
    let sessions = move || security.with(|s| s.as_ref().map(|s| s.sessions.clone()).unwrap_or_default());
    let row = move |session: OpenSession| {
        let current = session.current;
        let browser = session.browser.clone().unwrap_or_else(|| "Unknown browser".into());
        let label = format!("Sign out {browser}");
        let when = match (&session.seen_at, current) {
            (_, true) => "This browser".into(),
            (Some(at), _) => format!("Last seen {}", moment(js_sys::Date::parse(at))),
            (None, _) => format!("Signed in {}", moment(js_sys::Date::parse(&session.created_at))),
        };
        let from = session.address.map(|address| format!(", from {address}"));
        view! {
            <li>
                <div><strong>{browser}</strong><p>{when}{from}</p></div>
                <button class="quiet" aria-label=label disabled=busy on:click=move |_| {
                    if current { logout() } else { close(format!("/sessions/{}", session.id)) }
                }>"Sign out"</button>
            </li>
        }
    };
    view! {
        <section class="settings-section">
            <div>
                <h2>"Where you're signed in"</h2>
                <p>"If you don't recognize one, sign it out and change the password."</p>
            </div>
            <div>
                <ul class="settings-tokens" role="list">{move || sessions().into_iter().map(row).collect_view()}</ul>
                <Show when=move || { sessions().len() > 2 }>
                    <div class="actions">
                        <button class="quiet" disabled=busy on:click=move |_| close("/sessions".into())>
                            "Sign out everywhere else"
                        </button>
                    </div>
                </Show>
            </div>
        </section>
    }
}
