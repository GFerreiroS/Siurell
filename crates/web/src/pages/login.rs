//! Entrada con contraseña. La primera vez se crea aquí, o por consola si así se ha instalado.
use std::time::Duration;

use gloo_timers::future::sleep;
use leptos::{ev::SubmitEvent, html, prelude::*, task::spawn_local, wasm_bindgen::JsCast};
use siurell_shared::{
    LoginRequest, MAX_PASSWORD, MIN_PASSWORD, PasskeyChallenge, Session, Setup as SetupRequest,
};
use web_sys::{AbortController, HtmlInputElement};

use crate::{
    api::ApiErr,
    look::{tab_icon, use_look},
    passkey,
    store::use_store,
    ui::TextField,
};

#[component]
pub fn Login() -> impl IntoView {
    let store = use_store();
    let needs_setup = Memo::new(move |_| store.session.with(|s| s.as_ref().is_some_and(|s| s.needs_setup)));
    view! {
        <main class="login">
            <Show when=move || needs_setup.get() fallback=|| view! { <PasswordForm /> }>
                <Setup />
            </Show>
        </main>
    }
}

#[component]
fn PasswordForm() -> impl IntoView {
    let store = use_store();
    let password = RwSignal::new(String::new());
    let error = RwSignal::new(None::<ApiErr>);
    let busy = RwSignal::new(false);
    let form = NodeRef::<html::Form>::new();

    let code = RwSignal::new(String::new());
    // Se pregunta cuando el servidor dice que hace falta.
    let needs_code = RwSignal::new(false);
    // Lo incorrecto se señala en su campo; lo demás no es culpa de lo escrito.
    let message = move |field: &'static str| {
        let wrong = ["invalid_password", "invalid_code"];
        error
            .get()
            .filter(|err| if field.is_empty() { !wrong.contains(&&*err.code) } else { err.code == field })
            .map(|err| err.message)
    };

    // La pregunta que hay en pantalla. El navegador no admite dos a la vez.
    let asking = StoredValue::new_local(None::<AbortController>);
    let stop = move || {
        if let Some(asked) = asking.try_update_value(Option::take).flatten() {
            asked.abort();
        }
    };
    on_cleanup(stop);

    let submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        // Ha preferido la contraseña.
        stop();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            let code = needs_code.get_untracked().then(|| code.get_untracked());
            let body = LoginRequest { password: password.get_untracked(), code };
            let err = match store.post::<Session>("/login", &body).await {
                Ok(session) => return store.session.set(Some(session)),
                Err(err) => err,
            };
            let not_configured = err.status == 409;
            busy.set(false);
            if err.code == "code_needed" {
                // Al aparecer, el campo se lleva el foco.
                return needs_code.set(true);
            }
            let field =
                if err.code == "invalid_code" { "[autocomplete=one-time-code]" } else { "[type=password]" };
            error.set(Some(err));
            // Seleccionado, se puede reescribir o volver a enviar con Enter.
            let input = form.get_untracked().and_then(|form| form.query_selector(field).ok().flatten());
            if let Some(input) = input {
                input.unchecked_into::<HtmlInputElement>().select();
            }
            if not_configured && let Ok(session) = store.get("/session").await {
                store.session.set(Some(session));
            }
        });
    };

    // Solo se ofrece si hay alguna para esta dirección.
    let has_passkey = Memo::new(move |_| {
        passkey::supported() && store.session.with(|s| s.as_ref().is_some_and(|s| s.passkeys))
    });
    // `alone`: nadie ha pulsado el botón. Mientras tanto se puede escribir la contraseña, y cerrar la pregunta no
    // es un error.
    let ask = move |alone: bool| {
        stop();
        let Ok(abort) = AbortController::new() else { return };
        let signal = abort.signal();
        asking.set_value(Some(abort));
        spawn_local(async move {
            // Una pestaña abierta por detrás espera a que se mire.
            while alone && document().hidden() && !signal.aborted() {
                sleep(Duration::from_millis(300)).await;
            }
            if signal.aborted() {
                return;
            }
            if !alone {
                busy.set(true);
                error.set(None);
            }
            let own = |message| ApiErr { status: 0, code: String::new(), message };
            let signed = async {
                let start = store.get::<PasskeyChallenge>("/login/passkey").await?;
                passkey::sign(&start, &signal).await.map_err(own)
            };
            let proof = match signed.await {
                Ok(proof) => proof,
                Err(err) => {
                    if !alone {
                        busy.try_set(false);
                        error.try_set(Some(err));
                    }
                    return;
                }
            };
            if signal.aborted() {
                return;
            }
            busy.set(true);
            match store.post::<Session>("/login/passkey", &proof).await {
                Ok(session) => store.session.set(Some(session)),
                Err(err) => {
                    busy.try_set(false);
                    error.try_set(Some(err));
                }
            }
        });
    };
    Effect::new(move |_| {
        if has_passkey.get() && !store.left_on_purpose() {
            ask(true);
        }
    });
    let use_passkey = move |_| {
        if !busy.get_untracked() {
            ask(false);
        }
    };

    view! {
        <img class="login-mark" src=mark() alt="" />
        <h1>"Siurell"</h1>
        // aria-live: el lector de pantalla lee «Comprobando…» y los errores al aparecer.
        <form node_ref=form on:submit=submit aria-live="polite">
            // Los gestores de contraseñas necesitan un usuario para guardar la clave.
            <input type="text" name="username" autocomplete="username" value="admin" readonly hidden />
            <TextField label="Password" value=password kind="password" autocomplete="current-password"
                error=Signal::derive(move || message("invalid_password")) required=true autofocus=true />
            <Show when=move || needs_code.get()>
                <TextField label="Code of your authenticator app" value=code autocomplete="one-time-code"
                    hint="Or one of your recovery codes, if you don't have the phone."
                    error=Signal::derive(move || message("invalid_code")) required=true autofocus=true />
            </Show>
            {move || message("").map(|text| view! { <p class="form-error">{text}</p> })}
            <div class="actions">
                <button disabled=busy>{move || if busy.get() { "Checking…" } else { "Sign in" }}</button>
                <Show when=move || has_passkey.get()>
                    <button type="button" class="quiet" disabled=busy on:click=use_passkey>"Use a passkey"</button>
                </Show>
            </div>
        </form>
    }
}

/// La primera contraseña.
#[component]
fn Setup() -> impl IntoView {
    let store = use_store();
    let in_web = store.session.with_untracked(|s| s.as_ref().is_some_and(|s| s.setup_in_web));
    if in_web { view! { <Create /> }.into_any() } else { view! { <InConsole /> }.into_any() }
}

#[component]
fn Create() -> impl IntoView {
    let store = use_store();
    let password = RwSignal::new(String::new());
    let repeat = RwSignal::new(String::new());
    let tried = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let short = Memo::new(move |_| {
        let length = password.with(|p| p.chars().count());
        let problem = match length {
            _ if !tried.get() => return None,
            ..MIN_PASSWORD => format!("Use at least {MIN_PASSWORD} characters."),
            MIN_PASSWORD..=MAX_PASSWORD => return None,
            _ => format!("Use at most {MAX_PASSWORD} characters."),
        };
        Some(problem)
    });
    let different = Memo::new(move |_| {
        (tried.get() && password.get() != repeat.get())
            .then(|| "The two passwords aren't the same.".to_string())
    });
    let submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        tried.set(true);
        error.set(None);
        if busy.get_untracked()
            || short.with_untracked(Option::is_some)
            || different.with_untracked(Option::is_some)
        {
            return;
        }
        busy.set(true);
        spawn_local(async move {
            let body = SetupRequest { password: password.get_untracked() };
            match store.post::<Session>("/setup", &body).await {
                Ok(session) => store.session.set(Some(session)),
                Err(err) => {
                    busy.set(false);
                    error.set(Some(err.message));
                }
            }
        });
    };
    view! {
        <img class="login-mark" src=mark() alt="" />
        <h1>"Welcome to Siurell"</h1>
        <p>{format!("Choose a password to protect it: {MIN_PASSWORD} characters or more.")}</p>
        <form novalidate on:submit=submit aria-live="polite">
            <input type="text" name="username" autocomplete="username" value="admin" readonly hidden />
            <TextField label="Password" value=password kind="password" autocomplete="new-password"
                error=short required=true autofocus=true />
            <TextField label="Repeat it" value=repeat kind="password" autocomplete="new-password"
                error=different required=true />
            {move || error.get().map(|text| view! { <p class="form-error">{text}</p> })}
            <div class="actions">
                <button disabled=busy>{move || if busy.get() { "Saving…" } else { "Continue" }}</button>
            </div>
        </form>
    }
}

/// Quien lo ha instalado ha preferido que no se pueda crear desde la web.
#[component]
fn InConsole() -> impl IntoView {
    let store = use_store();
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let check = move |_| {
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            let problem = match store.get::<Session>("/session").await {
                Ok(session) if session.needs_setup => "There is still no password.".into(),
                Ok(session) => return store.session.set(Some(session)),
                Err(err) => err.message,
            };
            busy.set(false);
            error.set(Some(problem));
        });
    };
    view! {
        <h1>"The password isn't set yet"</h1>
        <p>"Here it isn't created from the web. On the machine that runs Siurell, run:"</p>
        <code class="login-command">"siurell set-password"</code>
        <div aria-live="polite">
            {move || error.get().map(|text| view! { <p class="form-error">{text}</p> })}
            <div class="actions">
                <button disabled=busy on:click=check>
                    {move || if busy.get() { "Checking…" } else { "I've created it" }}
                </button>
            </div>
        </div>
    }
}

/// El icono elegido en este navegador.
fn mark() -> impl Fn() -> String {
    let look = use_look();
    move || tab_icon(look.with(|look| look.icon), look.dark())
}
