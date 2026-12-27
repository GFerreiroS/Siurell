//! Claves de autorregistro, avisos por Discord y contraseña.
use std::time::Duration;

use gloo_timers::future::sleep;
use leptos::{ev::SubmitEvent, html, prelude::*, task::spawn_local, wasm_bindgen::JsCast};
use leptos_router::components::A;
use siurell_shared::{
    Discord, DiscordMuted, DiscordSet, EventKind, MAX_PASSWORD, MIN_PASSWORD, PasswordChange, ServicePatch,
    Token, TokenCreate,
};
use web_sys::HtmlElement;

use super::{
    appearance::{Formats, Logos},
    connect::Commands,
    found::{DeletedSection, IgnoredSection},
    holidays::HolidaySection,
    info::Now,
    security::SecuritySections,
    services::{
        groups::{GroupList, Kind},
        host_name,
        logic::{Key, key},
        set, with_services,
    },
    today::WeatherSection,
};
use crate::{
    look::use_look,
    store::use_store,
    ui::{Confirm, TextField, copy},
};

/// La pestaña de inicio y la copia de seguridad.
#[component]
pub fn General() -> impl IntoView {
    view! {
        <h1 class="home-sr">"Settings"</h1>
        <Formats />
        <WeatherSection />
        <HolidaySection />
        <HiddenSection />
        <BackupSection />
        <UpdateSection />
    }
}

/// Cómo se agrupan los servicios.
#[component]
pub fn ServiceSettings() -> impl IntoView {
    view! {
        <h1 class="home-sr">"Service settings"</h1>
        <section class="settings-section">
            <div>
                <h2>"Tags"</h2>
                <p>
                    "To filter services with one click. A service can have several. You can also add them by \
                    right-clicking a service."
                </p>
            </div>
            <GroupList kind=Kind::Tag />
        </section>
        <section class="settings-section">
            <div>
                <h2>"Sections"</h2>
                <p>
                    "The headings of the Services page. Each service is in one: if you don't choose it, Apps, or \
                    Background when it has no web page."
                </p>
            </div>
            <GroupList kind=Kind::Section />
        </section>
        <Logos />
        <IgnoredSection />
        <DeletedSection />
    }
}

#[component]
pub fn Alerts() -> impl IntoView {
    view! { <h1 class="home-sr">"Alerts"</h1><DiscordSection /> }
}

/// Quién puede entrar: las máquinas con su clave y la persona con su contraseña.
#[component]
pub fn Access() -> impl IntoView {
    view! {
        <h1 class="home-sr">"Access"</h1>
        <SecuritySections />
        <PasswordSection />
        <TokenSection />
    }
}

/// Los que se han quitado de los más usados.
#[component]
fn HiddenSection() -> impl IntoView {
    let store = use_store();
    let hidden = Memo::new(move |_| {
        with_services(store, |services| {
            let hidden = services.filter(|s| s.off_home && !s.archived);
            hidden.map(|s| (key(s), s.title().to_string())).collect::<Vec<_>>()
        })
    });
    let row = move |(key, name): (Key, String)| {
        let label = format!("Allow {name} on Home");
        let host = untrack(|| host_name(store, &key));
        let allow = move |_| {
            let (key, patch) = (key.clone(), ServicePatch { off_home: Some(false), ..Default::default() });
            set(store, key, patch);
        };
        view! {
            <li>
                <div><strong>{name}</strong><p>{host}</p></div>
                <button class="quiet" aria-label=label on:click=allow>"Allow"</button>
            </li>
        }
    };
    view! {
        <section class="settings-section">
            <div>
                <h2>"Removed from Home"</h2>
                <p>"Home shows the services you open the most, except these."</p>
            </div>
            <div>
                <Show when=move || hidden.read().is_empty()>
                    <p>"None. To remove one, right-click it."</p>
                </Show>
                <ul class="settings-tokens" role="list"><For each=move || hidden.get() key=Clone::clone children=row /></ul>
            </div>
        </section>
    }
}

/// Claves con las que cada máquina registra sus propios servicios.
#[component]
fn TokenSection() -> impl IntoView {
    let store = use_store();
    let tokens = RwSignal::new(store.last::<Vec<Token>>("/tokens").unwrap_or_default());
    let host = RwSignal::new(String::new());
    let created = RwSignal::new(None::<Token>);
    let busy = RwSignal::new(false);
    let revoking = RwSignal::new(None::<Token>);
    let confirm = RwSignal::new(false);

    let load = move || {
        spawn_local(async move {
            match store.get("/tokens").await {
                Ok(list) => drop(tokens.try_set(list)),
                Err(err) => store.notify_error(&err),
            }
        });
    };
    load();

    let hosts = Memo::new(move |_| {
        store.overview.with(|o| {
            o.iter().flat_map(|o| &o.hosts).map(|h| (h.id.clone(), h.name.clone())).collect::<Vec<_>>()
        })
    });
    let host_name = move |id: &str| {
        hosts.with(|h| {
            h.iter().find(|(host, _)| host == id).map_or_else(|| id.into(), |(_, name)| name.clone())
        })
    };
    let create = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() || host.with_untracked(String::is_empty) {
            return;
        }
        busy.set(true);
        spawn_local(async move {
            match store.post("/tokens", &TokenCreate { host_id: host.get_untracked() }).await {
                Ok(token) => {
                    created.set(Some(token));
                    load();
                }
                Err(err) => store.notify_error(&err),
            }
            busy.set(false);
        });
    };
    let revoke = move |()| {
        let Some(token) = revoking.get_untracked() else { return };
        spawn_local(async move {
            match store.delete(&format!("/tokens/{}", token.id)).await {
                Ok(()) => {
                    if created.with_untracked(|c| c.as_ref().is_some_and(|c| c.id == token.id)) {
                        created.set(None);
                    }
                    store.notify("Key revoked");
                }
                Err(err) => store.notify_error(&err),
            }
            load();
        });
    };

    view! {
        <section class="settings-section">
            <div>
                <h2>"Machine keys"</h2>
                <p>
                    "Each machine sends its status and its services with its own key. The easy way is to press \
                    Connect on the " <A href="/hosts">"Machines"</A> " page. Your own programs can use it too: "
                    <a href="/registration.md" target="_blank" rel="external">"instructions"</a> "."
                </p>
            </div>
            <div>
                <form on:submit=create>
                    <div class="field">
                        <label for="clave-maquina">"Machine"</label>
                        <select id="clave-maquina" required on:change:target=move |ev| host.set(ev.target().value())>
                            <option value="">"Choose a machine"</option>
                            {move || hosts.get().into_iter()
                                .map(|(id, name)| view! { <option value=id>{name}</option> }).collect_view()}
                        </select>
                    </div>
                    <div class="actions"><button disabled=busy>"Create key"</button></div>
                </form>
                {move || created.get().map(|token| view! { <NewToken name=host_name(&token.host_id) token /> })}
                <ul class="settings-tokens" role="list">
                    {move || tokens.get().into_iter().map(|token| {
                        let name = host_name(&token.host_id);
                        let used = match &token.last_used_at {
                            Some(date) => format!("used on {}", short_date(date)),
                            None => "never used".into(),
                        };
                        let about = format!("Created on {}, {used}", short_date(&token.created_at));
                        let label = format!("Revoke the key for {name}");
                        view! {
                            <li>
                                <div><strong>{name}</strong><p>{about}</p></div>
                                <button class="quiet danger" aria-label=label on:click=move |_| {
                                    revoking.set(Some(token.clone()));
                                    confirm.set(true);
                                }>"Revoke"</button>
                            </li>
                        }
                    }).collect_view()}
                </ul>
            </div>
            <Confirm open=confirm title="Revoke key" action="Revoke" on_confirm=revoke
                message="The machine won't be able to register services or report anymore. The ones already in the dashboard stay." />
        </section>
    }
}

/// La clave recién creada, que no se vuelve a enseñar.
#[component]
fn NewToken(name: String, token: Token) -> impl IntoView {
    let store = use_store();
    let secret = token.secret.clone().unwrap_or_default();
    let input = NodeRef::<html::Input>::new();
    let copy = move |_| {
        if input.get_untracked().is_some_and(|input| copy(&input.value())) {
            store.notify("Key copied");
        }
    };
    view! {
        <div class="settings-secret" role="status">
            <label for="clave-nueva">{format!("Key for {name}. Copy it now: it won't be shown again.")}</label>
            <div>
                <input node_ref=input id="clave-nueva" readonly value=token.secret />
                <button class="quiet" on:click=copy>"Copy"</button>
            </div>
            <p>"To connect the machine, paste this on it:"</p>
            <Commands secret />
        </div>
    }
}

/// «2026-12-24T09:00:00Z» → «24/12/2026».
fn short_date(rfc3339: &str) -> String {
    let date = rfc3339.split('T').next().unwrap_or_default();
    date.rsplit('-').collect::<Vec<_>>().join("/")
}

/// De qué se puede avisar, junto como lo entiende la persona.
const TOLD: &[(&str, &[EventKind])] = &[
    ("Services that go down", &[EventKind::Service]),
    ("Machines that stop responding", &[EventKind::Machine]),
    ("Disks almost full", &[EventKind::Disk]),
    ("High temperature or memory", &[EventKind::Temperature, EventKind::Memory]),
    ("Broken builds on GitHub", &[EventKind::Build]),
    ("New releases on GitHub", &[EventKind::Release]),
    ("Sign-ins from a new browser, and failed ones", &[EventKind::Login]),
];

/// Avisos de lo que sale en «Activity».
#[component]
fn DiscordSection() -> impl IntoView {
    let store = use_store();
    let state = RwSignal::new(store.last::<Discord>("/discord"));
    let webhook = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let load = move || async move {
        match store.get("/discord").await {
            Ok(new) => drop(state.try_set(Some(new))),
            Err(err) => store.notify_error(&err),
        }
    };
    spawn_local(load());
    let test = move || async move {
        match store.post::<()>("/discord/test", &()).await {
            Ok(()) => store.notify("Test sent: look at your Discord channel"),
            Err(err) => store.notify_error(&err),
        }
        load().await;
        busy.try_set(false);
    };
    let save = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match store.put::<()>("/discord", &DiscordSet { webhook: webhook.get_untracked() }).await {
                Ok(()) => {
                    webhook.try_set(String::new());
                    test().await;
                }
                Err(err) => {
                    error.try_set(Some(err.message));
                    busy.try_set(false);
                }
            }
        });
    };
    let turn_off = move |_| {
        spawn_local(async move {
            match store.delete("/discord").await {
                Ok(()) => store.notify("Discord alerts turned off"),
                Err(err) => store.notify_error(&err),
            }
            load().await;
        });
    };
    let mute = move |kinds: &'static [EventKind], on: bool| {
        let mut muted = state.with_untracked(|s| s.as_ref().map(|s| s.muted.clone())).unwrap_or_default();
        muted.retain(|kind| !kinds.contains(kind));
        if !on {
            muted.extend(kinds);
        }
        state.update(|s| s.iter_mut().for_each(|s| s.muted.clone_from(&muted)));
        spawn_local(async move {
            if let Err(err) = store.put::<()>("/discord/muted", &DiscordMuted { muted }).await {
                store.notify_error(&err);
                load().await;
            }
        });
    };
    let choices = move || {
        TOLD.iter().map(|(label, kinds)| {
            let on = move || state.with(|s| s.iter().all(|s| !kinds.iter().any(|kind| s.muted.contains(kind))));
            view! {
                <label class="check">
                    <input type="checkbox" prop:checked=on on:change:target=move |ev| mute(kinds, ev.target().checked()) />
                    {*label}
                </label>
            }
        }).collect_view()
    };
    let configured = Memo::new(move |_| state.with(|s| s.as_ref().map(|s| s.configured)));

    view! {
        <section class="settings-section">
            <div>
                <h2>"Discord alerts"</h2>
                <p>
                    "A message when something goes wrong and another when it's back to normal. Everything stays \
                    under Activity, sent or not."
                </p>
            </div>
            {move || match configured.get() {
                None => ().into_any(),
                Some(false) => view! {
                    <form on:submit=save aria-live="polite">
                        <TextField label="Webhook address" value=webhook error required=true
                            placeholder="https://discord.com/api/webhooks/…"
                            hint="In Discord: channel settings, Integrations, Webhooks, New Webhook, Copy Webhook URL." />
                        <div class="actions"><button disabled=busy>"Save and send a test"</button></div>
                    </form>
                }.into_any(),
                Some(true) => view! {
                    <div>
                        <fieldset class="settings-choices"><legend>"Send a message about"</legend>{choices}</fieldset>
                        {move || state.with(|s| s.as_ref().and_then(|s| s.error.clone())).map(|error| view! {
                            <p class="form-error">{format!("The last one couldn't be sent. {error}")}</p>
                        })}
                        <div class="actions">
                            <button class="quiet" disabled=busy on:click=move |_| {
                                busy.set(true);
                                spawn_local(test());
                            }>"Send a test"</button>
                            <button class="quiet danger" on:click=turn_off>"Turn off"</button>
                        </div>
                    </div>
                }.into_any(),
            }}
        </section>
    }
}

/// Todo en un archivo, por si se estropea la tarjeta.
#[component]
fn BackupSection() -> impl IntoView {
    let store = use_store();
    let input = NodeRef::<html::Input>::new();
    let file = RwSignal::new_local(None::<web_sys::File>);
    let confirm = RwSignal::new(false);
    let busy = RwSignal::new(false);
    let pick = move |_| {
        let Some(input) = input.get_untracked() else { return };
        let picked = input.files().and_then(|files| files.get(0));
        // Vacío, para poder elegir otra vez el mismo archivo.
        input.set_value("");
        if picked.is_some() {
            file.set(picked);
            confirm.set(true);
        }
    };
    let restore = move |()| {
        let Some(file) = file.get_untracked() else { return };
        busy.set(true);
        spawn_local(async move {
            match store.put_file("/backup", file).await {
                Ok(()) => {
                    store.notify("Restored. The dashboard is restarting…");
                    sleep(Duration::from_secs(6)).await;
                    // La sesión ya no vale: se entra con la contraseña de la copia.
                    let _ = window().location().reload();
                }
                Err(err) => store.notify_error(&err),
            }
            busy.try_set(false);
        });
    };
    view! {
        <section class="settings-section">
            <div>
                <h2>"Backup"</h2>
                <p>
                    "One file with your services, their order and images, the history and these settings, in case the \
                    disk breaks. It also holds secrets, such as the Discord webhook: keep it somewhere safe."
                </p>
            </div>
            <div>
                <div class="actions">
                    <a class="button" href="/api/v1/backup" rel="external" download>"Download backup"</a>
                    <label class="button quiet file-button">
                        <input node_ref=input type="file" accept=".db,application/vnd.sqlite3" disabled=busy on:change=pick />
                        {move || if busy.get() { "Restoring…" } else { "Restore from a file" }}
                    </label>
                </div>
            </div>
            <Confirm open=confirm title="Restore this backup" action="Restore" on_confirm=restore
                message=Signal::derive(move || format!(
                    "“{}” will replace everything there is now. The dashboard restarts and you sign in again, \
                    with the password that backup had.",
                    file.with(|f| f.as_ref().map(web_sys::File::name)).unwrap_or_default(),
                )) />
        </section>
    }
}

/// Si ha salido una versión nueva. Solo lo dice: se instala como cada uno lo tenga puesto.
#[component]
fn UpdateSection() -> impl IntoView {
    let store = use_store();
    let look = use_look();
    let now = Now::start();
    let update = RwSignal::new(store.last::<siurell_shared::Update>("/update"));
    let busy = RwSignal::new(false);
    spawn_local(async move {
        match store.get("/update").await {
            Ok(new) => drop(update.try_set(Some(new))),
            Err(err) => store.notify_error(&err),
        }
    });
    let check = move |_| {
        busy.set(true);
        spawn_local(async move {
            match store.post("/update", &()).await {
                Ok(new) => drop(update.try_set(Some(new))),
                Err(err) => store.notify_error(&err),
            }
            busy.try_set(false);
        });
    };
    let about = move || {
        update.get().map(|update| {
            let news = update.available().map(|version| {
                view! {
                    <strong>{format!("Siurell {version} is available. ")}</strong>
                    <a href=update.url.clone() target="_blank" rel="noopener external">"What's new"</a>
                    <br />
                }
            });
            let checked =
                update.checked_at.map(|at| format!(" Checked {}.", now.since_ms(at as f64 * 1000.0)));
            let failed = update.failed.then_some(" GitHub couldn't be reached.");
            view! { <p role="status">{news} {format!("You have {}.", update.version)} {checked} {failed}</p> }
        })
    };
    view! {
        <section class="settings-section">
            <div>
                <h2>"Updates"</h2>
                <p>
                    "Once a day Siurell asks GitHub if there is a new version and tells you here and under Activity. \
                    It never installs anything by itself."
                </p>
            </div>
            <div class="settings-choices">
                {about}
                <label class="check"><input type="checkbox" prop:checked=move || look.with(|look| !look.no_updates)
                    on:change:target=move |ev| look.change(|look| look.no_updates = !ev.target().checked()) />
                    <span>"Look for new versions"</span></label>
                <div class="actions">
                    <button class="quiet" disabled=busy on:click=check>
                        {move || if busy.get() { "Checking…" } else { "Check now" }}
                    </button>
                </div>
            </div>
        </section>
    }
}

#[component]
fn PasswordSection() -> impl IntoView {
    let store = use_store();
    let current = RwSignal::new(String::new());
    let new = RwSignal::new(String::new());
    let repeat = RwSignal::new(String::new());
    // Los avisos de longitud y repetición esperan al primer envío; después se corrigen al escribir.
    let submitted = RwSignal::new(false);
    let wrong_current = RwSignal::new(None::<String>);
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let form = NodeRef::<html::Form>::new();

    let new_error = Signal::derive(move || {
        let length = new.with(|p| p.chars().count());
        if !submitted.get() {
            None
        } else if length < MIN_PASSWORD {
            Some(format!("Use at least {MIN_PASSWORD} characters."))
        } else if length > MAX_PASSWORD {
            Some(format!("Use at most {MAX_PASSWORD} characters."))
        } else {
            None
        }
    });
    let repeat_error = Signal::derive(move || {
        (submitted.get() && repeat.get() != new.get())
            .then(|| "It doesn't match the new password.".to_string())
    });

    // Espera un fotograma: el campo se marca como inválido después de cambiar la señal.
    let focus_invalid = move || {
        request_animation_frame(move || {
            let field = form
                .try_get_untracked()
                .flatten()
                .and_then(|form| form.query_selector("[aria-invalid]").ok().flatten());
            if let Some(field) = field {
                let _ = field.unchecked_into::<HtmlElement>().focus();
            }
        });
    };

    let submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        submitted.set(true);
        wrong_current.set(None);
        error.set(None);
        if new_error.get_untracked().is_some() || repeat_error.get_untracked().is_some() {
            return focus_invalid();
        }
        busy.set(true);
        spawn_local(async move {
            let body = PasswordChange { current: current.get_untracked(), new: new.get_untracked() };
            let result = store.post::<()>("/password", &body).await;
            busy.set(false);
            match result {
                Ok(()) => {
                    submitted.set(false);
                    for field in [current, new, repeat] {
                        field.set(String::new());
                    }
                    store.notify("Password changed");
                }
                Err(err) if err.status == 403 && err.code != "invalid_csrf" => {
                    wrong_current.set(Some(err.message));
                    focus_invalid();
                }
                Err(err) => error.set(Some(err.message)),
            }
        });
    };

    view! {
        <section class="settings-section">
            <div>
                <h2>"Change the password"</h2>
                <p>
                    {format!("Use {MIN_PASSWORD} characters or more. ")}
                    "Changing it signs out all other browsers; this one stays signed in."
                </p>
            </div>
            // aria-live: el lector de pantalla lee los errores al aparecer.
            <form node_ref=form on:submit=submit aria-live="polite">
                // Los gestores de contraseñas necesitan un usuario para actualizar la clave guardada.
                <input type="text" name="username" autocomplete="username" value="admin" readonly hidden />
                <TextField label="Current password" value=current kind="password"
                    autocomplete="current-password" error=wrong_current required=true />
                <TextField label="New password" value=new kind="password"
                    autocomplete="new-password" error=new_error required=true />
                <TextField label="Repeat the new password" value=repeat kind="password"
                    autocomplete="new-password" error=repeat_error required=true />
                {move || error.get().map(|text| view! { <p class="form-error">{text}</p> })}
                <div class="actions">
                    <button disabled=busy>
                        {move || if busy.get() { "Changing…" } else { "Change password" }}
                    </button>
                </div>
            </form>
        </section>
    }
}
