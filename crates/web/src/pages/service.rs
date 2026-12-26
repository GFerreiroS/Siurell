//! Alta y edición de un servicio.
use std::{
    net::{IpAddr, Ipv6Addr},
    time::Duration,
};

use gloo_timers::future::sleep;
use leptos::{ev::SubmitEvent, html, prelude::*, task::spawn_local};
use leptos_router::{
    NavigateOptions,
    components::A,
    hooks::{use_navigate, use_params_map, use_query_map},
};
use siurell_shared::{
    Host, HostCreate, Looked, Lookup, MAX_NAME, MAX_NETWORK, MAX_TAG, MAX_TAGS, MAX_TEXT, MAX_URL, NETBIRD,
    NETWORKS, Overview, Service, ServiceCreate, ServicePatch, Source, TAILSCALE, is_tailnet_host,
    is_valid_slug, parse_repository, slugify, split_tags,
};
use wasm_bindgen::JsCast;

use crate::{
    api::ApiResult,
    icons::{IconPicker, ImagePicker},
    pages::services::groups::Kind,
    reach::{Reach, probe, probe_text},
    store::{Store, use_store},
    ui::{Confirm, TextField, unique_id},
};

/// Valor de «Nueva máquina…» en la lista. No puede coincidir con un identificador real.
const NEW_HOST: &str = "+";

/// Espera a los datos y monta un formulario nuevo cada vez que cambian los parámetros.
/// Las recargas de `store.overview` no lo tocan: solo se lee al montarlo.
#[component]
pub fn ServicePage() -> impl IntoView {
    let store = use_store();
    let params = use_params_map();
    let query = use_query_map();
    let ready = Memo::new(move |_| store.overview.with(Option::is_some));

    move || {
        if !ready.get() {
            return view! { <Loading /> }.into_any();
        }
        let overview = store.overview.get_untracked().unwrap_or_default();
        let target = params.with(|p| Some((p.get("host")?, p.get("id")?)));
        let query = query.get();
        match target {
            None => {
                let host_id = if overview.hosts.is_empty() {
                    NEW_HOST.into()
                } else {
                    query
                        .get("host")
                        .filter(|id| overview.hosts.iter().any(|h| h.id == *id))
                        .unwrap_or_default()
                };
                let name = query.get("name").unwrap_or_default();
                let start = Service { host_id, name, url: query.get("url"), ..Service::default() };
                view! { <ServiceForm start is_new=true /> }.into_any()
            }
            Some((host, id)) => match overview.services.into_iter().find(|s| s.host_id == host && s.id == id)
            {
                Some(start) => view! { <ServiceForm start is_new=false /> }.into_any(),
                None => view! {
                    <h1>"That service doesn't exist"</h1>
                    <p>"It may have been deleted or moved to another machine."</p>
                    <p><A href="/services">"See services"</A></p>
                }
                .into_any(),
            },
        }
    }
}

#[component]
fn Loading() -> impl IntoView {
    let store = use_store();
    view! {
        <Show when=move || store.load_error.with(Option::is_some)
            fallback=|| view! { <p role="status">"Loading services…"</p> }>
            <h1>"Services couldn't be loaded"</h1>
            <p role="alert">{move || store.load_error.get()}</p>
            <button on:click=move |_| spawn_local(store.refresh())>"Try again"</button>
        </Show>
    }
}

#[component]
fn ServiceForm(start: Service, is_new: bool) -> impl IntoView {
    let store = use_store();
    let navigate = use_navigate();
    let f = Fields::new(&start);
    let start = StoredValue::new(start);

    let busy = RwSignal::new(false);
    let server_error = RwSignal::new(None::<String>);
    let deleting = RwSignal::new(false);
    let form = NodeRef::<html::Form>::new();
    let options = NodeRef::<html::Details>::new();

    let check = move || {
        let service = start.with_value(|start| f.read(start, is_new));
        let new_host = f.new_host();
        let errors = store.overview.with_untracked(|overview| {
            start.with_value(|start| {
                let original = (!is_new).then_some(start);
                find_errors(&service, new_host.as_ref(), original, overview.as_ref())
            })
        });
        (service, new_host, errors)
    };
    // Los errores aparecen al intentar guardar y desde entonces se corrigen mientras se escribe.
    let tried = RwSignal::new(false);
    let errors = Memo::new(move |_| if tried.get() { check().2 } else { Vec::new() });

    // La respuesta va con su dirección: si el campo ha cambiado, no se enseña.
    let reach = RwSignal::new(None::<(String, Reach)>);
    let reach_now = move || {
        let url = f.url.get();
        reach.get().filter(|(checked, _)| *checked == url).map(|(_, reach)| reach)
    };
    // Una dirección se revisa una vez: volver a hacerlo desharía lo que la persona haya cambiado después.
    let reviewed = StoredValue::new(start.with_value(|s| s.url.clone().filter(|_| !is_new)));
    // Lo último que propuso el formulario: mientras siga igual, la persona no lo ha tocado.
    let proposed_name = StoredValue::new(String::new());
    let proposed_host = StoredValue::new(String::new());
    let proposed_network = StoredValue::new(String::new());
    let review_url = move || {
        let url = complete_url(&f.url.get_untracked());
        if url != f.url.get_untracked() {
            f.url.set(url.clone());
        }
        let known = reviewed.with_value(|r| r.as_ref() == Some(&url));
        if url.is_empty() || known || url_error(&url).is_some() {
            return;
        }
        reviewed.set_value(Some(url.clone()));
        let host = split_url(&url).host;
        let (new_name, id) = store.overview.with_untracked(|o| {
            let hosts = o.as_ref().map_or(&[][..], |o| &o.hosts);
            (propose_name(hosts, host).unwrap_or_default(), find_host(hosts, host).unwrap_or_default())
        });
        let name = f.name.get_untracked();
        if name.trim().is_empty() || name == proposed_name.get_value() {
            proposed_name.set_value(new_name.clone());
            f.name.set(new_name);
        }
        if f.host.get_untracked() == proposed_host.get_value() {
            proposed_host.set_value(id.clone());
            f.host.set(id);
        }
        if f.network.get_untracked() == proposed_network.get_value() {
            let network = store.overview.with_untracked(|o| {
                propose_network(o.as_ref().map_or(&[][..], |o| &o.services), host).unwrap_or_default()
            });
            proposed_network.set_value(network.clone());
            f.network.set(network);
        }
        if is_new {
            // Lo que diga su página, si es de las que se conocen o tiene título.
            let body = Lookup { url: url.clone() };
            spawn_local(async move {
                let Ok(found) = store.post::<Looked>("/lookup", &body).await else { return };
                let same = f.url.try_get_untracked().is_some_and(|now| now == body.url);
                if let Some(name) =
                    found.name.filter(|_| same && f.name.get_untracked() == proposed_name.get_value())
                {
                    proposed_name.set_value(name.clone());
                    f.name.set(name);
                }
                if let Some(about) = found.description.filter(|_| same)
                    && f.description.with_untracked(String::is_empty)
                {
                    f.description.set(about);
                }
            });
        }
        reach.set(Some((url.clone(), Reach::Checking)));
        spawn_local(async move {
            // El resultado puede ocupar más líneas: que no mueva el formulario en mitad de una pulsación.
            sleep(Duration::from_millis(300)).await;
            let answer = probe(&url).await;
            reach.update(|r| {
                if let Some((checked, state)) = r
                    && *checked == url
                {
                    *state = answer;
                }
            });
        });
    };
    if is_new {
        review_url();
    }

    let leave = move || go_back(&navigate);
    let cancel = leave.clone();
    let after_delete = leave.clone();
    let submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        server_error.set(None);
        review_url();
        tried.set(true);
        let (mut service, new_host, found) = untrack(check);
        if !found.is_empty() {
            if let Some(options) = options.get_untracked()
                && found.iter().any(|(field, _)| field.in_options())
            {
                options.set_open(true);
            }
            // Un instante después, cuando los campos ya están marcados.
            request_animation_frame(move || {
                let first = form.try_get_untracked().flatten();
                let first = first.and_then(|form| form.query_selector("[aria-invalid=true]").ok().flatten());
                if let Some(field) = first.and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok()) {
                    let _ = field.focus();
                }
            });
            return;
        }
        busy.set(true);
        let original = start.get_value();
        let leave = leave.clone();
        spawn_local(async move {
            let result = async {
                if let Some(new_host) = new_host {
                    let host: Host = store.post("/hosts", &new_host).await?;
                    store.refresh().await;
                    // Si falla el servicio, la máquina ya está creada y queda elegida.
                    f.host.set(host.id.clone());
                    service.host_id = host.id;
                }
                if is_new {
                    return store.post::<Service>("/services", &to_create(service)).await.map(drop);
                }
                let patch = diff(&original, service);
                if patch == ServicePatch::default() {
                    return Ok(());
                }
                store.patch::<Service>(&path(&original), &patch).await.map(drop)
            }
            .await;
            finish(store, busy, server_error, leave, result, "Service saved").await;
        });
    };
    let delete = Callback::new(move |()| {
        busy.set(true);
        server_error.set(None);
        let path = start.with_value(path);
        let leave = after_delete.clone();
        spawn_local(async move {
            let result = store.delete(&path).await;
            finish(store, busy, server_error, leave, result, "Service deleted").await;
        });
    });

    let (title, about) = start.with_value(|s| (s.title().to_string(), (!is_new).then(|| about(s))));
    let heading = if is_new { "Add service".into() } else { format!("Edit {title}") };
    let hosts = Memo::new(move |_| {
        store.overview.with(|o| {
            let hosts = o.iter().flat_map(|o| &o.hosts);
            hosts.map(|h| (h.id.clone(), h.name.clone())).collect::<Vec<_>>()
        })
    });
    let host_error = error_of(errors, Field::Host);
    let host_id = unique_id("maquina");
    let host_note = format!("{host_id}-nota");
    let options_open = start.with_value(|s| {
        let texts = [&s.description, &s.icon, &s.repository, &s.docs_url, &s.version];
        !is_new && (s.image.is_some() || texts.iter().any(|t| t.is_some()))
    });

    view! {
        <form class="service-form" node_ref=form novalidate on:submit=submit>
            <h1>{heading}</h1>
            {is_new.then(|| view! {
                <p class="service-many">
                    <A href="/services/import">"Add many at once"</A> " or " <A href="/hosts">"connect a machine"</A>
                    " and it will tell what it runs."
                </p>
            })}
            <TextField label="Web address (optional)" value=f.url kind="url"
                placeholder="Paste the address" hint="Leave it empty if it has no web page: it will show under Background."
                autofocus=is_new error=error_of(errors, Field::Url)
                on:change=move |_| review_url()
                // Al pegar, el texto llega al campo justo después de este evento.
                on:paste=move |_| set_timeout(review_url, Default::default()) />
            <p class="service-reach" role="status" data-reach=move || reach_now().map(|r| format!("{r:?}"))>
                {move || reach_now().map_or("", |reach| probe_text(&f.url.read(), reach))}
            </p>
            <TextField label="Name" value=f.name required=true error=error_of(errors, Field::Name) />

            <div class="field" class:invalid=move || host_error.with(Option::is_some)>
                <label for=host_id.clone()>"Machine"</label>
                <select id=host_id required aria-describedby=host_note.clone()
                    aria-invalid=move || host_error.with(Option::is_some).then_some("true")
                    on:change:target=move |ev| f.host.set(ev.target().value())>
                    <option value="" prop:selected=move || f.host.with(String::is_empty)>"Choose a machine"</option>
                    {move || hosts.get().into_iter().map(|(id, name)| {
                        let value = id.clone();
                        view! { <option value=value prop:selected=move || f.host.with(|h| *h == id)>{name}</option> }
                    }).collect_view()}
                    <option value=NEW_HOST prop:selected=move || f.host.with(|h| h == NEW_HOST)>"New machine…"</option>
                </select>
                <p class="note" id=host_note>{move || host_error.get()}</p>
            </div>
            <Show when=move || f.host.with(|h| h == NEW_HOST)>
                <fieldset class="service-new-host">
                    <legend>"New machine"</legend>
                    <TextField label="Machine name" value=f.host_name required=true
                        error=error_of(errors, Field::HostName) />
                    <TextField label="Machine address (optional)" value=f.host_address
                        hint="An IP, its name or a note like “at home”."
                        error=error_of(errors, Field::HostAddress) />
                </fieldset>
            </Show>
            <TextField label="Tags (optional)" value=f.tags hint="To filter services. Separated by commas: web, backups."
                error=error_of(errors, Field::Tags) />
            <TagPicks value=f.tags />
            <NetworkField value=f.network error=error_of(errors, Field::Network) />

            {(!is_new).then(|| view! {
                <fieldset>
                    <legend>"On the home page"</legend>
                    <TextField label="Alias" value=f.alias hint="Shown instead of the name."
                        error=error_of(errors, Field::Alias) />
                    <TextField label="Section" value=f.section hint="Where it goes on the home page. Empty: Apps or Background." />
                    <Check label="Favorite" value=f.favorite />
                    <Check label="Never among the most used" value=f.off_home />
                    <Check label="Maintenance" value=f.maintenance />
                    <Check label="Archived (kept, but not shown among the services)" value=f.archived />
                </fieldset>
            })}

            <details node_ref=options open=options_open>
                <summary>"More options"</summary>
                <TextField label="Description" value=f.description error=error_of(errors, Field::Description) />
                <div class="service-pair">
                    <TextField label="Version" value=f.version error=error_of(errors, Field::Version) />
                    <TextField label="GitHub repository" value=f.repository placeholder="owner/repository"
                        error=error_of(errors, Field::Repository) />
                    <TextField label="Documentation" value=f.docs_url kind="url" placeholder="https://…"
                        error=error_of(errors, Field::Docs) />
                </div>
                {(!is_new).then(|| start.with_value(|s| view! {
                    <ImagePicker host=s.host_id.clone() id=s.id.clone() />
                }))}
                <IconPicker value=f.icon />
                {is_new.then(|| view! {
                    <TextField label="Identifier" value=f.id error=error_of(errors, Field::Id)
                        hint="Generated from the name if you leave it empty. It can't be changed later." />
                })}
            </details>

            <p class="form-error" role="alert">{move || server_error.get()}</p>
            // Al apretar un botón, el campo que se escribía no pierde el foco: su `change` movería el botón
            // y se perdería la pulsación. `submit` revisa la dirección por su cuenta.
            <div class="actions" on:mousedown=|ev| ev.prevent_default()>
                <button disabled=move || busy.get() aria-busy=move || busy.get().to_string()>
                    {move || match (busy.get(), is_new) {
                        (true, _) => "Saving…",
                        (_, true) => "Add service",
                        _ => "Save changes",
                    }}
                </button>
                <button type="button" class="quiet" on:click=move |_| cancel()>"Cancel"</button>
                {(!is_new).then(|| view! {
                    <button type="button" class="quiet danger" disabled=move || busy.get()
                        on:click=move |_| deleting.set(true)>"Delete"</button>
                })}
            </div>
            {about.map(|about| view! { <p class="note service-about">{about}</p> })}
        </form>
        <Confirm open=deleting title=format!("Delete “{title}”?") action="Delete" on_confirm=delete
            message="This deletes everything the dashboard keeps about this service: address, tags, alias and other data. The service will keep running on its machine, and if the machine keeps sending it, it won't come back: you can let it from Settings. This can't be undone; if you just want it out of sight, archive it." />
    }
}

/// Las etiquetas que ya hay, para no escribirlas.
#[component]
fn TagPicks(value: RwSignal<String>) -> impl IntoView {
    let store = use_store();
    let all = untrack(|| Kind::Tag.all(store));
    let picks = all.into_iter().map(|(tag, _)| {
        let (this, title) = (tag.clone(), format!("#{tag}"));
        let toggle = move |_| {
            value.update(|text| {
                let mut tags = split_tags(text);
                let before = tags.len();
                tags.retain(|own| *own != tag);
                if tags.len() == before {
                    tags.push(tag.clone());
                }
                *text = tags.join(", ");
            });
        };
        view! {
            <button type="button" class="bare home-tag" on:click=toggle
                aria-pressed=move || split_tags(&value.read()).contains(&this).to_string()>{title}</button>
        }
    });
    view! { <div class="home-tags" role="group" aria-label="Tags you already use">{picks.collect_view()}</div> }
}

/// Por qué red se llega. Siurell no hace nada con ella: solo lo dice donde hace falta.
#[component]
fn NetworkField(value: RwSignal<String>, error: Signal<Option<String>>) -> impl IntoView {
    const OTHER: &str = "+";
    let store = use_store();
    let mut names: Vec<_> = NETWORKS.map(String::from).into();
    let used = store.overview.with_untracked(|o| {
        o.iter().flat_map(|o| &o.services).filter_map(|s| s.network.clone()).collect::<Vec<_>>()
    });
    for name in used.into_iter().chain([value.get_untracked()]) {
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    let other = RwSignal::new(false);
    let id = unique_id("red");
    let options = names.into_iter().map(|name| {
        let this = name.clone();
        view! {
            <option value=name.clone() prop:selected=move || !other.get() && value.with(|v| *v == this)>{name.clone()}</option>
        }
    });
    view! {
        <div class="field">
            <label for=id.clone()>"Reached through"</label>
            <select id=id on:change:target=move |ev| {
                let chosen = ev.target().value();
                other.set(chosen == OTHER);
                value.set(if chosen == OTHER { String::new() } else { chosen });
            }>
                <option value="" prop:selected=move || !other.get() && value.with(String::is_empty)>"No VPN"</option>
                {options.collect_view()}
                <option value=OTHER prop:selected=move || other.get()>"Another…"</option>
            </select>
            <p class="note">"Only a label, to know what to connect when it doesn't respond."</p>
        </div>
        <Show when=move || other.get()>
            <TextField label="Name of the network" value autofocus=true error />
        </Show>
    }
}

#[component]
fn Check(label: &'static str, value: RwSignal<bool>) -> impl IntoView {
    view! { <label class="check"><input type="checkbox" bind:checked=value />{label}</label> }
}

/// Final común de guardar y eliminar. Si la persona ya se ha ido del formulario, solo se avisa.
async fn finish(
    store: Store,
    busy: RwSignal<bool>,
    server_error: RwSignal<Option<String>>,
    leave: impl Fn(),
    result: ApiResult<()>,
    done: &str,
) {
    match result {
        Ok(()) => {
            store.refresh().await;
            store.refresh_later();
            store.notify(done);
            if !busy.is_disposed() {
                leave();
            }
        }
        Err(err) if busy.is_disposed() => store.notify_error(&err),
        Err(err) => {
            server_error.set(Some(err.message));
            busy.set(false);
        }
    }
}

/// Vuelve a la página de la aplicación de la que se venía o, si se entró directamente, a la portada.
fn go_back(navigate: &impl Fn(&str, NavigateOptions)) {
    let history = window().history().ok();
    // El router guarda `undefined` en las entradas que crea; la que abre el navegador tiene `null`.
    // Con `#…` (el enlace «Ir al contenido») la anterior es esta misma página.
    let from_app = history.as_ref().and_then(|h| h.state().ok()).is_some_and(|state| state.is_undefined())
        && location().hash().is_ok_and(|hash| hash.is_empty());
    match history {
        Some(history) if from_app => drop(history.back()),
        _ => navigate("/services", NavigateOptions::default()),
    }
}

/// Lo que se está escribiendo.
#[derive(Clone, Copy)]
struct Fields {
    url: RwSignal<String>,
    name: RwSignal<String>,
    /// Identificador de la máquina, `NEW_HOST` o vacío si no se ha elegido.
    host: RwSignal<String>,
    host_name: RwSignal<String>,
    host_address: RwSignal<String>,
    network: RwSignal<String>,
    alias: RwSignal<String>,
    section: RwSignal<String>,
    favorite: RwSignal<bool>,
    off_home: RwSignal<bool>,
    maintenance: RwSignal<bool>,
    archived: RwSignal<bool>,
    description: RwSignal<String>,
    tags: RwSignal<String>,
    icon: RwSignal<Option<String>>,
    version: RwSignal<String>,
    repository: RwSignal<String>,
    docs_url: RwSignal<String>,
    id: RwSignal<String>,
}

impl Fields {
    fn new(s: &Service) -> Self {
        let optional = |value: &Option<String>| RwSignal::new(value.clone().unwrap_or_default());
        Self {
            url: optional(&s.url),
            name: RwSignal::new(s.name.clone()),
            host: RwSignal::new(s.host_id.clone()),
            host_name: RwSignal::new(String::new()),
            host_address: RwSignal::new(String::new()),
            network: optional(&s.network),
            alias: optional(&s.alias),
            section: optional(&s.section),
            favorite: RwSignal::new(s.favorite),
            off_home: RwSignal::new(s.off_home),
            maintenance: RwSignal::new(s.maintenance),
            archived: RwSignal::new(s.archived),
            description: optional(&s.description),
            tags: RwSignal::new(s.tags.join(", ")),
            icon: RwSignal::new(s.icon.clone()),
            version: optional(&s.version),
            repository: optional(&s.repository),
            docs_url: optional(&s.docs_url),
            id: RwSignal::new(s.id.clone()),
        }
    }

    /// El servicio de partida con lo escrito encima, ya normalizado.
    fn read(self, start: &Service, is_new: bool) -> Service {
        let name = self.name.get().trim().to_string();
        Service {
            host_id: self.host.get(),
            id: text(self.id)
                .filter(|_| is_new)
                .unwrap_or_else(|| if is_new { slugify(&name) } else { start.id.clone() }),
            name,
            url: text(self.url).map(|url| complete_url(&url)),
            description: text(self.description),
            icon: self.icon.get(),
            version: text(self.version),
            repository: text(self.repository).map(|r| parse_repository(&r).unwrap_or(r)),
            docs_url: text(self.docs_url).map(|url| complete_url(&url)),
            tags: split_tags(&self.tags.get()),
            network: text(self.network),
            alias: text(self.alias),
            section: text(self.section),
            favorite: self.favorite.get(),
            archived: self.archived.get(),
            off_home: self.off_home.get(),
            maintenance: self.maintenance.get(),
            ..start.clone()
        }
    }

    fn new_host(self) -> Option<HostCreate> {
        (self.host.get() == NEW_HOST).then(|| HostCreate {
            name: self.host_name.get().trim().into(),
            address: text(self.host_address),
            ..HostCreate::default()
        })
    }
}

/// Texto recortado; vacío equivale a `None`.
fn text(value: RwSignal<String>) -> Option<String> {
    value.with(|v| Some(v.trim().to_string()).filter(|v| !v.is_empty()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Url,
    Name,
    Host,
    HostName,
    HostAddress,
    Network,
    Alias,
    Description,
    Tags,
    Version,
    Repository,
    Docs,
    Id,
}

impl Field {
    /// ¿Está dentro de «Más opciones»?
    fn in_options(self) -> bool {
        use Field::*;
        matches!(self, Description | Version | Repository | Docs | Id)
    }
}

type Errors = Vec<(Field, String)>;

fn error_of(errors: Memo<Errors>, field: Field) -> Signal<Option<String>> {
    Signal::derive(move || errors.with(|e| e.iter().find(|(f, _)| *f == field).map(|(_, text)| text.clone())))
}

/// `original` es el servicio que se edita, o `None` en un alta.
fn find_errors(
    s: &Service,
    new_host: Option<&HostCreate>,
    original: Option<&Service>,
    overview: Option<&Overview>,
) -> Errors {
    let mut errors = Errors::new();
    let mut add = |field, text: &str| errors.push((field, text.to_string()));
    let too_long = |value: &Option<String>, max| value.as_ref().is_some_and(|v| v.chars().count() > max);

    if let Some(error) = s.url.as_deref().and_then(url_error) {
        add(Field::Url, error);
    }
    if s.name.is_empty() {
        add(Field::Name, "Enter a name.");
    } else if s.name.chars().count() > MAX_NAME {
        add(Field::Name, &format!("The name accepts up to {MAX_NAME} characters."));
    } else if s.id.is_empty() {
        add(
            Field::Id,
            "This name doesn't produce an identifier. Write one with unaccented letters or numbers.",
        );
    } else if !is_valid_slug(&s.id) {
        add(Field::Id, "Use only unaccented lowercase letters, numbers, hyphen and underscore (up to 64).");
    }

    if let Some(host) = new_host {
        let id = slugify(&host.name);
        let taken = overview.and_then(|o| o.hosts.iter().find(|h| h.id == id));
        if host.name.is_empty() {
            add(Field::HostName, "Enter the machine's name.");
        } else if host.name.chars().count() > MAX_NAME {
            add(Field::HostName, &format!("The name accepts up to {MAX_NAME} characters."));
        } else if id.is_empty() {
            add(Field::HostName, "Use at least one unaccented letter or number in the name.");
        } else if let Some(host) = taken {
            add(
                Field::HostName,
                &format!("The machine “{}” already exists. Choose it from the list.", host.name),
            );
        }
        if too_long(&host.address, MAX_TEXT) {
            add(Field::HostAddress, "The address is too long.");
        }
    } else if s.host_id.is_empty() {
        add(Field::Host, "Choose the machine where the service runs.");
    } else if original.is_none_or(|o| o.host_id != s.host_id)
        && let Some(twin) =
            overview.and_then(|o| o.services.iter().find(|x| x.host_id == s.host_id && x.id == s.id))
    {
        let (field, advice) = match original {
            None => (Field::Name, "Change the name or the identifier."),
            Some(_) => (Field::Host, "They can't both be on the same machine."),
        };
        add(
            field,
            &format!("“{}” already uses the identifier {} on that machine. {advice}", twin.title(), s.id),
        );
    }

    if too_long(&s.network, MAX_NETWORK) {
        add(Field::Network, &format!("The network accepts up to {MAX_NETWORK} characters."));
    }
    if too_long(&s.alias, MAX_NAME) {
        add(Field::Alias, &format!("The alias accepts up to {MAX_NAME} characters."));
    }
    if too_long(&s.description, MAX_TEXT) {
        add(Field::Description, &format!("The description accepts up to {MAX_TEXT} characters."));
    }
    if s.tags.len() > MAX_TAGS || s.tags.iter().any(|t| t.chars().count() > MAX_TAG) {
        add(Field::Tags, &format!("Up to {MAX_TAGS} tags of {MAX_TAG} characters."));
    }
    if too_long(&s.version, MAX_NAME) {
        add(Field::Version, &format!("The version accepts up to {MAX_NAME} characters."));
    }
    if s.repository.as_deref().is_some_and(|r| parse_repository(r).is_none()) {
        add(Field::Repository, "Enter owner/repository or paste the GitHub address.");
    }
    if let Some(error) = s.docs_url.as_deref().and_then(url_error) {
        add(Field::Docs, error);
    }
    errors
}

fn to_create(s: Service) -> ServiceCreate {
    ServiceCreate {
        host_id: s.host_id,
        id: Some(s.id),
        name: s.name,
        url: s.url,
        description: s.description,
        icon: s.icon,
        version: s.version,
        repository: s.repository,
        docs_url: s.docs_url,
        tags: s.tags,
        network: s.network,
        favorite: s.favorite,
    }
}

/// Solo lo que ha cambiado: el resto lo conserva el servidor.
fn diff(old: &Service, new: Service) -> ServicePatch {
    fn changed<T: PartialEq>(old: &T, new: T) -> Option<T> {
        (*old != new).then_some(new)
    }
    ServicePatch {
        host_id: changed(&old.host_id, new.host_id),
        name: changed(&old.name, new.name),
        url: changed(&old.url, new.url),
        description: changed(&old.description, new.description),
        icon: changed(&old.icon, new.icon),
        version: changed(&old.version, new.version),
        repository: changed(&old.repository, new.repository),
        docs_url: changed(&old.docs_url, new.docs_url),
        tags: changed(&old.tags, new.tags),
        network: changed(&old.network, new.network),
        alias: changed(&old.alias, new.alias),
        favorite: changed(&old.favorite, new.favorite),
        archived: changed(&old.archived, new.archived),
        off_home: changed(&old.off_home, new.off_home),
        maintenance: changed(&old.maintenance, new.maintenance),
        section: changed(&old.section, new.section),
        ..ServicePatch::default()
    }
}

fn path(service: &Service) -> String {
    format!("/services/{}/{}", service.host_id, service.id)
}

fn about(s: &Service) -> String {
    let source = match s.source {
        Source::Manual => "by hand",
        Source::Api => "through the API",
    };
    let (created, updated) = (short_date(&s.created_at), short_date(&s.updated_at));
    format!("Added {source} on {created}. Last changed: {updated}. Identifier: {}.", s.id)
}

/// «2026-12-24T09:00:00Z» → «24/12/2026».
fn short_date(rfc3339: &str) -> String {
    let date = rfc3339.split('T').next().unwrap_or_default();
    date.rsplit('-').collect::<Vec<_>>().join("/")
}

#[derive(Debug, PartialEq, Eq)]
struct UrlParts<'a> {
    scheme: Option<&'a str>,
    has_user: bool,
    host: &'a str,
    port: Option<&'a str>,
}

/// Separa lo justo para completar y proponer; la validación de verdad es del servidor.
fn split_url(url: &str) -> UrlParts<'_> {
    let (scheme, rest) = match url.split_once("://") {
        Some((scheme, rest)) if !scheme.contains(['/', '?', '#', '.', ':']) => (Some(scheme), rest),
        _ => (None, url),
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let (user, address) = match authority.rsplit_once('@') {
        Some((user, address)) => (Some(user), address),
        None => (None, authority),
    };
    // Los dos puntos de una IPv6 van entre corchetes y no separan el puerto.
    let port_at = address.rfind(':').filter(|at| !address[*at..].contains(']'));
    let (host, port) = match port_at {
        Some(at) => (&address[..at], Some(&address[at + 1..])),
        None => (address, None),
    };
    UrlParts { scheme, has_user: user.is_some(), host, port }
}

fn is_ip(host: &str) -> bool {
    host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok()
}

/// Añade http:// o https:// si falta. En una red doméstica, las IP, los nombres cortos y los
/// puertos sueltos rara vez tienen certificado.
fn complete_url(text: &str) -> String {
    let text = text.trim();
    if text.is_empty() || split_url(text).scheme.is_some() {
        return text.into();
    }
    let text = text.trim_start_matches('/');
    if text.parse::<Ipv6Addr>().is_ok() {
        return format!("http://[{text}]");
    }
    let UrlParts { host, port, .. } = split_url(text);
    let secure = match port {
        Some(port) => port == "443",
        None => host.contains('.') && !is_ip(host),
    };
    format!("{}://{text}", if secure { "https" } else { "http" })
}

fn url_error(url: &str) -> Option<&'static str> {
    let UrlParts { scheme, has_user, host, port } = split_url(url);
    if !scheme.is_some_and(|s| s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https")) {
        Some("The address has to start with http:// or https://.")
    } else if has_user {
        Some("Remove the username and password from the address.")
    } else if host.is_empty()
        || url.contains(|c: char| c.is_whitespace() || c.is_control())
        || port.is_some_and(|p| p.parse::<u16>().is_err())
    {
        Some("The address isn't valid. Example: https://git.mydomain.com")
    } else if url.len() > MAX_URL {
        Some("The address is too long.")
    } else {
        None
    }
}

/// «git.midominio.com» → «Git». Una IP o localhost no dicen nada del servicio.
fn name_from_host(host: &str) -> Option<String> {
    let host = host.to_lowercase();
    if is_ip(&host) || host == "localhost" {
        return None;
    }
    let label = host.strip_prefix("www.").unwrap_or(&host).split('.').next()?.replace(['-', '_'], " ");
    let mut chars = label.trim().chars();
    Some(chars.next()?.to_uppercase().chain(chars).collect())
}

/// Nombre para un servicio nuevo. Nada si la dirección solo nombra a la máquina: en Tailscale es lo
/// normal, y el segundo servicio de esa máquina chocaría con el primero.
fn propose_name(hosts: &[Host], host: &str) -> Option<String> {
    if is_tailnet_host(host) || find_host(hosts, host).is_some() {
        return None;
    }
    let is_host = |id: &str| hosts.iter().any(|h| h.id == id || slugify(&h.name) == id);
    name_from_host(host).filter(|name| !is_host(&slugify(name)))
}

/// Red de una dirección nueva: la de otro servicio de la misma máquina, o la que se reconoce. NetBird reparte
/// las mismas IP que Tailscale: se distinguen por lo que ya se use.
fn propose_network(services: &[Service], host: &str) -> Option<String> {
    let same_host =
        |s: &&Service| s.url.as_deref().is_some_and(|url| split_url(url).host.eq_ignore_ascii_case(host));
    if let Some(service) = services.iter().find(same_host) {
        return service.network.clone();
    }
    let uses = |name: &str| services.iter().any(|s| s.network.as_deref() == Some(name));
    let netbird = host.ends_with(".netbird.cloud")
        || host.ends_with(".netbird.selfhosted")
        || is_ip(host) && uses(NETBIRD) && !uses(TAILSCALE);
    match host {
        _ if netbird && (!is_ip(host) || is_tailnet_host(host)) => Some(NETBIRD.into()),
        _ if is_tailnet_host(host) => Some(TAILSCALE.into()),
        _ => None,
    }
}

/// Máquina cuya dirección o nombre coincide. En Tailscale el nombre es la primera parte del host.
fn find_host(hosts: &[Host], host: &str) -> Option<String> {
    let short = if is_ip(host) || !is_tailnet_host(host) { host } else { host.split('.').next()? };
    hosts
        .iter()
        .find(|h| {
            let address = h.address.as_deref().map(|a| split_url(a.trim()).host);
            address.is_some_and(|a| a.eq_ignore_ascii_case(host))
                || h.name.eq_ignore_ascii_case(short)
                || slugify(&h.name).eq_ignore_ascii_case(short)
        })
        .map(|h| h.id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completa_la_direccion() {
        for (text, url) in [
            ("", ""),
            (" git.midominio.com/x ", "https://git.midominio.com/x"),
            ("https://a.com", "https://a.com"),
            ("http://a.com", "http://a.com"),
            ("//a.com/x", "https://a.com/x"),
            ("a.com:443", "https://a.com:443"),
            ("a.com:8080/x", "http://a.com:8080/x"),
            ("a.com/?volver=http://b.com", "https://a.com/?volver=http://b.com"),
            ("nas", "http://nas"),
            ("localhost:3000", "http://localhost:3000"),
            ("192.168.1.5", "http://192.168.1.5"),
            ("[fd7a:115c:a1e0::1]:80", "http://[fd7a:115c:a1e0::1]:80"),
            ("fd7a:115c:a1e0::1", "http://[fd7a:115c:a1e0::1]"),
        ] {
            assert_eq!(complete_url(text), url);
        }
    }

    #[test]
    fn rechaza_direcciones_no_validas() {
        for url in ["https://a.com", "HTTP://nas:8096/web?a=1#b", "http://[::1]:80/"] {
            assert_eq!(url_error(url), None, "{url}");
        }
        for url in [
            "ftp://a.com",
            "javascript:alert(1)",
            "https://",
            "https://a b.com",
            "http://nas:puerto",
            "https://yo:clave@a.com",
        ] {
            assert!(url_error(url).is_some(), "{url}");
        }
        assert!(url_error(&complete_url("mailto:yo@a.com")).is_some());
    }

    #[test]
    fn propone_nombre() {
        for (host, name) in [
            ("git.midominio.com", Some("Git")),
            ("www.midominio.com", Some("Midominio")),
            ("RADIO-store.vercel.app", Some("Radio store")),
            ("nas", Some("Nas")),
            ("ñu.es", Some("Ñu")),
            ("192.168.1.5", None),
            ("[::1]", None),
            ("localhost", None),
        ] {
            assert_eq!(name_from_host(host).as_deref(), name, "{host}");
        }
    }

    fn hosts() -> [Host; 3] {
        [
            ("orion", "Orion O6N", "100.111.0.5"),
            ("vps", "Hetzner", "https://vps.midominio.com:22"),
            ("casa", "NAS", "en casa"),
        ]
        .map(|(id, name, address)| Host {
            id: id.into(),
            name: name.into(),
            address: Some(address.into()),
            ..Host::default()
        })
    }

    #[test]
    fn no_propone_el_nombre_de_la_maquina() {
        for host in ["nas", "nas.tail1.ts.net", "otra.tail1.ts.net", "vps.midominio.com", "nas.local"] {
            assert_eq!(propose_name(&hosts(), host), None, "{host}");
        }
        assert_eq!(propose_name(&hosts(), "git.midominio.com").as_deref(), Some("Git"));
        assert_eq!(propose_name(&[], "git.midominio.com").as_deref(), Some("Git"));
    }

    #[test]
    fn propone_maquina() {
        for (url_host, id) in [
            ("100.111.0.5", Some("orion")),
            ("orion-o6n.tail1.ts.net", Some("orion")),
            ("VPS.midominio.com", Some("vps")),
            ("nas", Some("casa")),
            ("nas.midominio.com", None),
            ("100.111.0.6", None),
        ] {
            assert_eq!(find_host(&hosts(), url_host).as_deref(), id, "{url_host}");
        }
    }

    #[test]
    fn propone_red() {
        let on = |url: &str, network: Option<&str>| Service {
            url: Some(url.into()),
            network: network.map(Into::into),
            ..Service::default()
        };
        let none: &[Service] = &[];
        let own = &[on("http://10.8.0.2:80/", Some("WireGuard")), on("http://100.64.0.7/", None)][..];
        let netbird = &[on("http://a.netbird.cloud/", Some("NetBird"))][..];
        for (services, host, network) in [
            (none, "100.64.0.2", Some("Tailscale")),
            (none, "nas.tail1.ts.net", Some("Tailscale")),
            (none, "nas.netbird.cloud", Some("NetBird")),
            (none, "10.8.0.2", None),
            (own, "10.8.0.2", Some("WireGuard")),
            (own, "100.64.0.7", None),
            (netbird, "100.64.0.2", Some("NetBird")),
            (netbird, "192.168.1.2", None),
            (netbird, "nas.tail1.ts.net", Some("Tailscale")),
        ] {
            assert_eq!(propose_network(services, host).as_deref(), network, "{host}");
        }
    }

    fn service(host_id: &str, name: &str) -> Service {
        Service { host_id: host_id.into(), id: slugify(name), name: name.into(), ..Service::default() }
    }

    fn fields(errors: Errors) -> Vec<Field> {
        errors.into_iter().map(|(field, _)| field).collect()
    }

    #[test]
    fn nombre_y_maquina_bastan() {
        assert_eq!(find_errors(&service("nas", "Git"), None, None, None), []);
        assert_eq!(fields(find_errors(&service("", ""), None, None, None)), [Field::Name, Field::Host]);
        assert_eq!(fields(find_errors(&service("nas", "日本"), None, None, None)), [Field::Id]);
    }

    #[test]
    fn avisa_de_identificadores_repetidos() {
        let overview = Overview {
            hosts: vec![Host { id: "nas".into(), name: "NAS".into(), ..Host::default() }],
            services: vec![service("nas", "Git")],
            ..Overview::default()
        };
        let git = service("nas", "Git");
        let check = |original| fields(find_errors(&git, None, original, Some(&overview)));
        assert_eq!(check(None), [Field::Name]);
        assert_eq!(check(Some(&git)), []);
        assert_eq!(check(Some(&service("vps", "Git"))), [Field::Host]);

        let new_host = HostCreate { name: "nas".into(), ..HostCreate::default() };
        let errors = find_errors(&service(NEW_HOST, "Web"), Some(&new_host), None, Some(&overview));
        assert_eq!(fields(errors), [Field::HostName]);
    }

    #[test]
    fn el_patch_solo_lleva_los_cambios() {
        let old = Service { url: Some("https://a.com".into()), ..service("nas", "Git") };
        assert_eq!(diff(&old, old.clone()), ServicePatch::default());
        let new = Service { url: None, favorite: true, ..old.clone() };
        let expected = ServicePatch { url: Some(None), favorite: Some(true), ..ServicePatch::default() };
        assert_eq!(diff(&old, new), expected);
    }

    #[test]
    fn fechas() {
        assert_eq!(short_date("2026-12-24T09:00:00Z"), "24/12/2026");
    }
}
