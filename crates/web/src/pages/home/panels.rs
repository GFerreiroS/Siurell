//! Lo que se puede poner en Home.
use std::time::Duration;

use gloo_timers::future::sleep;
use leptos::{
    ev::SubmitEvent,
    html,
    prelude::*,
    task::{spawn_local, spawn_local_scoped_with_cancellation},
};
use siurell_shared::{Event, Hour, MAX_NOTE, Service, Status, Theme, Today, Weather};

use crate::{
    icons::{Icon, ServiceIcon, image_url},
    look::{clock, degrees, mallorqui, tab, use_look},
    pages::{
        activity::Problems,
        calendar::{date, now, short_weekday, time, today as this_day, weekday},
        info::{Fact, Now},
        services::{find, hide_from_home, host_name, logic::count, open_key, service_icon},
        today::PlaceForm,
        usage::{Gauge, Usage},
    },
    palette::search_web,
    reach::{Reach, use_reach},
    siurell::{self, Figure, say},
    store::use_store,
};

const REFRESH: Duration = Duration::from_secs(300);
/// Mientras el servidor aún no lo ha leído todo.
const RETRY: Duration = Duration::from_secs(8);
const EVENTS_REFRESH: Duration = Duration::from_secs(30);
/// Lo que cabe en el panel más alto.
const MAX_EVENTS: usize = 40;
const DAY: i64 = 86_400;

/// Busca en la web, en esta misma pestaña.
#[component]
pub fn WebSearch() -> impl IntoView {
    let look = use_look();
    let engine = move || look.with(|look| look.search);
    let input = NodeRef::<html::Input>::new();
    let search = move |ev: SubmitEvent| {
        ev.prevent_default();
        let Some(input) = input.get_untracked() else { return };
        let text = input.value();
        if text.trim().is_empty() {
            return drop(input.focus());
        }
        search_web(text.trim(), untrack(engine));
        // Al volver atrás, el buscador sale vacío.
        input.set_value("");
    };
    let label = move || format!("Search {}", engine().name());
    view! {
        <search>
            <form class="web-search" on:submit=search>
                <Icon name="search" />
                <input node_ref=input type="search" aria-label=label placeholder=label
                    autocomplete="off" enterkeyhint="search" />
                <button class="round" aria-label="Search" title="Search"><Icon name="next" /></button>
            </form>
        </search>
    }
}

/// Los que tienen página, por veces que se han abierto. Mientras no se cuente nada, los favoritos.
fn most_used(services: &[Service]) -> Vec<&Service> {
    let mut found: Vec<_> =
        services.iter().filter(|s| s.url.is_some() && !s.archived && !s.off_home).collect();
    found.sort_by_cached_key(|s| (std::cmp::Reverse(s.opens), !s.favorite, s.title().to_lowercase()));
    found
}

/// Columnas y filas de servicios que caben en un panel, según cómo los pinta cada tema.
fn room(theme: Theme, (w, h): (u8, u8)) -> (usize, usize) {
    let (w, h) = (usize::from(w), usize::from(h));
    let (columns, rows) = match theme {
        Theme::Cupertino => (w / 3, (h + 1) / 5),
        Theme::Game => (w, h / 4),
        Theme::Mosaic => (w.div_ceil(18), h.saturating_sub(2)),
        Theme::Desktop => (w / 2, h / 3),
        Theme::Paper => (w.div_ceil(12), h / 2),
        Theme::Brutal => (w.div_ceil(3), h / 4),
        Theme::Siurell => (w * 2 / 5, h.saturating_sub(1) / 4),
    };
    (columns.max(1), rows.max(1))
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Tile {
    place: usize,
    host: String,
    id: String,
    name: String,
    machine: Option<String>,
    port: Option<String>,
    url: Option<String>,
    icon: Option<String>,
    image: Option<String>,
    problem: Option<&'static str>,
}

/// El puerto de una dirección, si lo lleva escrito.
fn port(url: &str) -> Option<String> {
    let host = url.split_once("://")?.1.split(['/', '?', '#']).next()?;
    let port = host.rsplit_once(':')?.1;
    port.bytes().all(|b| b.is_ascii_digit()).then(|| port.into()).filter(|port: &String| !port.is_empty())
}

/// Con su aspa, o con el menú del clic derecho, se quita uno.
#[component]
pub fn MostUsed(#[prop(into)] size: Signal<(u8, u8)>) -> impl IntoView {
    let store = use_store();
    let reach = use_reach();
    let look = use_look();
    let theme = Memo::new(move |_| look.with(|look| look.theme));
    let room = Memo::new(move |_| room(theme.get(), size.get()));
    let tiles = Memo::new(move |_| {
        let (columns, rows) = room.get();
        store.overview.with(|o| {
            let services = most_used(o.as_ref().map_or(&[][..], |o| &o.services));
            let tile = |(place, s): (usize, &Service)| {
                let problem = match s.status {
                    _ if s.maintenance => None,
                    Status::Offline | Status::Stale => Some("Down"),
                    Status::Degraded => Some("Has problems"),
                    _ if reach.of(s) == Reach::Unreachable => Some("Not reachable from this device"),
                    _ => None,
                };
                Tile {
                    place,
                    host: s.host_id.clone(),
                    id: s.id.clone(),
                    name: s.title().into(),
                    machine: host_name(store, &(s.host_id.clone(), s.id.clone())),
                    port: s.url.as_deref().and_then(port),
                    url: s.url.clone(),
                    icon: s.icon.clone(),
                    image: image_url(s),
                    problem,
                }
            };
            services.into_iter().take(columns * rows).enumerate().map(tile).collect::<Vec<_>>()
        })
    });
    // Donde se ve su número, se abren con esa tecla.
    let list = NodeRef::<html::Ul>::new();
    let keys = window_event_listener(leptos::ev::keydown, move |ev| {
        if !matches!(theme.get_untracked(), Theme::Game | Theme::Mosaic)
            || ev.ctrl_key()
            || ev.alt_key()
            || ev.meta_key()
            || ev.repeat()
        {
            return;
        }
        let busy = document().query_selector("dialog[open], .editing").ok().flatten().is_some();
        let typing = document()
            .active_element()
            .is_some_and(|focused| matches!(focused.tag_name().as_str(), "INPUT" | "TEXTAREA" | "SELECT"));
        let Some(number) = ev.key().parse::<usize>().ok().filter(|n| *n < 10 && !busy && !typing) else {
            return;
        };
        let link = format!("li:nth-child({}) > a", if number == 0 { 10 } else { number });
        let link = list.get_untracked().and_then(|list| list.query_selector(&link).ok().flatten());
        if let Some(link) = link {
            use wasm_bindgen::JsCast;
            link.unchecked_into::<web_sys::HtmlElement>().click();
        }
    });
    on_cleanup(move || keys.remove());
    let tile = move |tile: Tile| {
        let Tile { place, host, id, name, machine, port, url, icon, image, problem } = tile;
        let open = format!("{host}/{id}");
        let (key, menu) = ((host, id), open.clone());
        view! {
            <li data-menu=menu class:down=problem.is_some()>
                <a href=url target=tab()
                    rel="noopener noreferrer" data-open=open
                    title=problem.map_or_else(|| name.clone(), |problem| format!("{name}: {problem}"))>
                    <ServiceIcon name=name.clone() icon image />
                    <span class="tile-name">{name.clone()}</span>
                    {problem.map(|text| view! { <i role="img" aria-label=text></i> })}
                    // Solo en algunos temas.
                    {(place < 10).then(|| view! { <kbd class="tile-key" aria-hidden="true">{(place + 1) % 10}</kbd> })}
                    <small class="tile-machine">{machine}</small>
                    <small class="tile-port">{port}</small>
                    <small class="tile-state" aria-hidden="true">{if problem.is_some() { "down" } else { "up" }}</small>
                </a>
                <button class="round" title="Remove from here"
                    aria-label=format!("Remove {name} from here") on:click=move |_| hide_from_home(store, key.clone())><Icon name="close" /></button>
            </li>
        }
    };
    view! {
        <ul class="launcher" role="list" aria-label="Most used services" node_ref=list
            style=("--columns", move || room.get().0.to_string()) style=("--rows", move || room.get().1.to_string())>
            <For each=move || tiles.get() key=Clone::clone children=tile />
            // La barra de un juego enseña también los huecos.
            {move || (theme.get() == Theme::Game).then(|| {
                let (columns, rows) = room.get();
                (tiles.with(Vec::len)..columns * rows).map(|_| view! { <li class="slot" aria-hidden="true"></li> }).collect_view()
            })}
        </ul>
    }
}

fn local(at: i64) -> js_sys::Date {
    js_sys::Date::new(&(at as f64 * 1000.0).into())
}

/// La hora, que avanza sola.
fn ticking() -> RwSignal<i64> {
    let at = RwSignal::new(now());
    let timer = set_interval_with_handle(move || at.set(now()), Duration::from_secs(1));
    on_cleanup(move || drop(timer.map(|timer| timer.clear())));
    at
}

#[component]
pub fn Clock() -> impl IntoView {
    let at = ticking();
    let clock = Memo::new(move |_| time(at.get()));
    let chars = move || clock.with(|clock| clock.len().to_string());
    // En el pueblo también se dice.
    let said = move || {
        mallorqui().then(|| {
            let now = local(at.get());
            view! { <p class="clock-said">{siurell::hour(now.get_hours(), now.get_minutes())}</p> }
        })
    };
    view! { <time class="clock" style=("--chars", chars)>{clock}</time>{said} }
}

#[component]
pub fn Greeting() -> impl IntoView {
    let at = ticking();
    let greeting = Memo::new(move |_| greeting(local(at.get()).get_hours()));
    let date = Memo::new(move |_| {
        at.track();
        date(this_day())
    });
    view! { <header class="greeting"><h1>{greeting}</h1><p>{date}</p>{move || mallorqui().then(|| view! { <Figure /> })}</header> }
}

fn greeting(hour: u32) -> &'static str {
    match hour {
        5..12 => say("Good morning", "Bon dia"),
        12..18 => say("Good afternoon", "Bones tardes"),
        18..23 => say("Good evening", "Bon vespre"),
        _ => say("Good night", "Bona nit"),
    }
}

/// Si va todo bien, una línea. Si no, qué falla.
#[component]
pub fn StatusLine() -> impl IntoView {
    let store = use_store();
    let reach = use_reach();
    let numbers = Memo::new(move |_| {
        store.overview.with(|o| {
            let o = o.as_ref()?;
            let services = o.services.iter().filter(|s| !s.archived).count();
            Some((services, o.hosts.len(), o.problems.is_empty()))
        })
    });
    let lost = Memo::new(move |_| {
        store.overview.with(|o| {
            let services = o.iter().flat_map(|o| &o.services).filter(|s| !s.archived && !s.maintenance);
            let lost = services.filter(|s| reach.of(s) == Reach::Unreachable);
            lost.map(|s| s.title().to_string()).collect::<Vec<_>>()
        })
    });
    view! {
        <p class="start-status">
            <Problems />
            {move || numbers.get().map(|(services, hosts, fine)| view! {
                {fine.then(|| view! { <strong>{say("Everything is fine", "Tot rutlla")}</strong> })}
                <a href="/services">{format!(
                    "{} on {}", count(services, "service", "services"), count(hosts, "machine", "machines")
                )}</a>
            })}
            {move || lost.with(|lost| (!lost.is_empty()).then(|| view! {
                <span>"Not reachable from here: "{lost.join(", ")}</span>
            }))}
        </p>
    }
}

/// El tiempo de la ciudad elegida, o el formulario para elegirla.
#[component]
pub fn WeatherPanel() -> impl IntoView {
    let store = use_store();
    let today = RwSignal::new(store.last::<Today>("/today"));
    let error = RwSignal::new(None::<String>);
    let load = move || async move {
        match store.get::<Today>("/today").await {
            Ok(new) => {
                error.try_set(None);
                if today.try_with_untracked(|old| old.as_ref() != Some(&new)) == Some(true) {
                    today.set(Some(new));
                }
            }
            Err(err) => drop(error.try_set(Some(err.message))),
        }
    };
    spawn_local_scoped_with_cancellation(async move {
        loop {
            // Con la pestaña oculta no se consulta el servidor.
            if !document().hidden() {
                load().await;
            }
            let pending = today.with_untracked(|t| t.as_ref().is_none_or(|t| t.pending));
            sleep(if pending { RETRY } else { REFRESH }).await;
        }
    });
    let reload = Callback::new(move |()| spawn_local(load()));
    let place = Memo::new(move |_| today.with(|t| t.as_ref()?.place.clone().map(|p| p.name)));
    let weather = Memo::new(move |_| today.with(|t| t.as_ref()?.weather.clone()));
    let weather_error = Memo::new(move |_| today.with(|t| t.as_ref()?.weather_error.clone()));
    // Con otro tema puede ir en otro idioma.
    let language = Memo::new(|_| mallorqui());
    move || {
        // Con `track` no valdría: sin leerlo, no sabe de qué depende.
        let _ = language.get();
        match (today.with(Option::is_some), place.get(), weather.get()) {
            (false, ..) => {
                let error = error.get().map(|error| view! { <p class="form-error" role="alert">{error}</p> });
                view! { <section class="card"><h2>"Weather"</h2>{error}</section> }.into_any()
            }
            (true, Some(name), Some(weather)) => view! { <WeatherCard name weather /> }.into_any(),
            (true, Some(name), None) => view! {
                <section class="card"><h2>{name}</h2>
                    <p>{move || weather_error.get().unwrap_or_else(|| "Asking for the weather…".into())}</p>
                </section>
            }
            .into_any(),
            (true, None, _) => view! {
                <section class="card"><h2>"Weather"</h2><PlaceForm done=reload /></section>
            }
            .into_any(),
        }
    }
}

/// Qué se ve en el cielo: dibujo, color y nombre. Códigos de la Organización Meteorológica Mundial.
fn sky(hour: &Hour) -> (&'static str, &'static str) {
    match hour.code {
        0 if hour.sunny => ("sun", "Sunny"),
        0 => ("moon", "Clear"),
        1 | 2 if hour.sunny => ("cloud-sun", if hour.code == 1 { "Mostly sunny" } else { "Partly cloudy" }),
        1 | 2 => ("cloud-moon", if hour.code == 1 { "Mostly clear" } else { "Partly cloudy" }),
        3 => ("cloud", "Cloudy"),
        45 | 48 => ("fog", "Fog"),
        51..=57 => ("drizzle", "Drizzle"),
        61..=67 => ("rain", "Rain"),
        80..=82 => ("rain", "Showers"),
        71..=77 | 85 | 86 => ("snow", "Snow"),
        95.. => ("storm", "Thunderstorm"),
        _ => ("cloud", ""),
    }
}

#[component]
fn WeatherCard(name: String, weather: Weather) -> impl IntoView {
    let (icon, words) = sky(&weather.now);
    let shift = i64::from(weather.utc_offset);
    let place = |at: i64| (at + shift).div_euclid(DAY);
    // Sin una clase `day`: es la de los días del calendario.
    let class = match icon {
        _ if !weather.now.sunny => "card weather night",
        "sun" | "cloud-sun" => "card weather",
        _ => "card weather grey",
    };
    // Con el reloj de 12 horas, «2 PM».
    let hour_name = |hour: u32| clock(hour, 0).replacen(":00 ", " ", 1);
    let hours = weather.hours.iter().skip(1).step_by(2).take(6).map(|hour| {
        let (icon, words) = sky(hour);
        view! {
            <li>
                <span>{hour_name((hour.at + shift).div_euclid(3600).rem_euclid(24) as u32)}</span>
                <span title=words><Icon name=icon /></span>
                <b>{degrees(hour.temp)}</b>
            </li>
        }
    });
    let today = place(weather.at);
    let coldest = weather.days.iter().take(6).map(|day| day.min).fold(f64::INFINITY, f64::min);
    let hottest = weather.days.iter().take(6).map(|day| day.max).fold(f64::NEG_INFINITY, f64::max);
    // Dónde cae una temperatura entre la más baja y la más alta de esos días.
    let along = move |temp: f64| (temp - coldest) / (hottest - coldest).max(1.0) * 100.0;
    let days = weather.days.iter().take(6).map(|day| {
        let number = place(day.at);
        let (icon, words) = sky(&Hour { code: day.code, sunny: true, ..Default::default() });
        let name = if number == today { say("Today", "Avui") } else { short_weekday(number) };
        let rain = day.rain.filter(|rain| *rain >= 10).map(|rain| format!(", {rain}% chance of rain"));
        let words = format!("{words}{}", rain.unwrap_or_default());
        view! {
            <li>
                <span>{name}</span>
                <span title=words><Icon name=icon /></span>
                <b>{degrees(day.max)}</b>
                <span class="weather-min">{degrees(day.min)}</span>
                <i aria-hidden="true"><i style:left=format!("{:.0}%", along(day.min))
                    style:right=format!("{:.0}%", 100.0 - along(day.max))></i></i>
            </li>
        }
    });
    let feels = if mallorqui() {
        siurell::weather(words, weather.feels, &degrees(weather.feels))
    } else {
        format!("{words}, feels like {}", degrees(weather.feels))
    };
    let old = now() - weather.at > 2 * 3600;
    view! {
        <section class=class aria-label=format!("Weather in {name}")>
            <div class="weather-now">
                {if mallorqui() && icon.ends_with("sun") {
                    view! { <img class="ensaimada" src="/app/siurell/ensaimada.webp" alt="" /> }.into_any()
                } else {
                    view! { <Icon name=icon /> }.into_any()
                }}
                <p class="weather-temp">{degrees(weather.now.temp)}</p>
                <div>
                    <h2>{name.clone()}</h2>
                    <p>{feels}</p>
                    {old.then(|| view! { <p>{format!("From {}, it couldn't be updated", time(weather.at))}</p> })}
                </div>
            </div>
            <ul role="list" aria-label="Next hours">{hours.collect_view()}</ul>
            <ul class="weather-days" role="list" aria-label="Next days">{days.collect_view()}</ul>
        </section>
    }
}

/// Las máquinas que envían su estado.
#[component]
pub fn Machines() -> impl IntoView {
    let store = use_store();
    let machines = Memo::new(move |_| {
        store.overview.with(|o| {
            let own = o.as_ref().and_then(|o| o.own_host.as_ref());
            let hosts = o.iter().flat_map(|o| &o.hosts);
            let path = |id: &String| if Some(id) == own { "/system".into() } else { format!("/hosts/{id}") };
            hosts.filter_map(|h| Some((path(&h.id), h.name.clone(), h.machine?))).collect::<Vec<_>>()
        })
    });
    let rows = move || {
        let row = |(path, name, machine)| {
            let mood = mallorqui().then(|| view! { <small class="mood">{siurell::mood(machine)}</small> });
            view! { <li><a href=path><Gauge machine /><div><h3>{name}</h3><Usage machine />{mood}</div></a></li> }
        };
        machines.get().into_iter().map(row).collect_view()
    };
    let none = move || {
        machines.with(Vec::is_empty).then(|| view! { <p>"No machine is sending its numbers yet."</p> })
    };
    view! {
        <section class="card machine-list" aria-label="Machines">{none}<ul role="list">{rows}</ul></section>
    }
}

/// Lo último que ha pasado, una línea cada cosa.
#[component]
pub fn ActivityPanel() -> impl IntoView {
    let store = use_store();
    let events = RwSignal::new(store.last::<Vec<Event>>("/events").unwrap_or_default());
    spawn_local_scoped_with_cancellation(async move {
        loop {
            if !document().hidden()
                && let Ok(new) = store.get::<Vec<Event>>("/events").await
                && events.with_untracked(|old| *old != new)
            {
                events.set(new);
            }
            sleep(EVENTS_REFRESH).await;
        }
    });
    let line = |event: &Event| {
        let at = |text: &str| (js_sys::Date::parse(text) / 1000.0) as i64;
        let start = at(&event.started_at);
        let days = this_day() - at_day(start);
        let when = match days {
            0 => time(start),
            1 => "Yesterday".into(),
            2..7 => weekday(this_day() - days).into(),
            _ => format!("{days} days ago"),
        };
        let class = match event.ended_at {
            None => "bad",
            Some(_) if event.url.is_some() => "news",
            Some(_) => "over",
        };
        view! {
            <li class=class><time>{when}</time><span><b>{event.title.clone()}</b>" "<small>{event.detail.clone()}</small></span></li>
        }
    };
    view! {
        <section class="card feed" aria-label="Activity">
            <h2><a href="/activity">"Activity"</a></h2>
            {move || events.with(Vec::is_empty).then(|| view! { <p>"Nothing has happened yet."</p> })}
            <ul role="list">{move || events.with(|events| events.iter().take(MAX_EVENTS).map(line).collect_view())}</ul>
        </section>
    }
}

/// El día, en el sitio de quien mira.
fn at_day(at: i64) -> i64 {
    (at + crate::pages::calendar::offset(at)).div_euclid(DAY)
}

/// Un papel para escribir. Se guarda al salir de él.
#[component]
pub fn Note(#[prop(into)] text: Signal<String>, save: Callback<String>) -> impl IntoView {
    view! {
        <section class="card note-card" aria-label="Note">
            <textarea aria-label="Note" placeholder="Write something…" maxlength=MAX_NOTE prop:value=text
                on:change:target=move |ev| save.run(ev.target().value())></textarea>
        </section>
    }
}

/// Los datos que envía un servicio.
#[component]
pub fn OneService(#[prop(into)] key: Signal<String>) -> impl IntoView {
    let store = use_store();
    let now = expect_context::<Now>();
    let service = Memo::new(move |_| {
        let key = key.get();
        find(store, &key.split_once('/').map(|(host, id)| (host.into(), id.into()))?)
    });
    let known = Memo::new(move |_| service.with(Option::is_some));
    let service = Memo::new(move |_| service.get().unwrap_or_default());
    let facts = Memo::new(move |_| {
        service
            .with(|s| s.info.as_ref().map(|info| now.highlights(info, s.card.as_deref())).unwrap_or_default())
    });
    let key = move || service.with(|s| open_key(&(s.host_id.clone(), s.id.clone())));
    let fact = |Fact { name, text, level }| view! { <div><dt>{name}</dt><dd class=level>{text}</dd></div> };
    view! {
        <section class="card one-service" aria-label="Service" data-menu=key>
            <Show when=move || known.get() fallback=|| view! { <p>"Choose a service: right-click, Edit Home."</p> }>
                <a class="one-title" href=move || service.with(|s| s.url.clone()) rel="noopener noreferrer" data-open=key
                    target=tab()>
                    {service_icon(service)}<h2>{move || service.with(|s| s.title().to_string())}</h2>
                </a>
                {move || {
                    let facts = facts.get();
                    if facts.is_empty() {
                        let about = service.with(|s| s.description.clone());
                        return view! { <p>{about.unwrap_or_else(|| "It doesn't send any data.".into())}</p> }.into_any();
                    }
                    view! { <dl class="home-facts">{facts.into_iter().map(fact).collect_view()}</dl> }.into_any()
                }}
            </Show>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primero_lo_que_mas_se_abre() {
        let service = |name: &str, opens, favorite| Service {
            name: name.into(),
            url: Some("http://x".into()),
            opens,
            favorite,
            ..Default::default()
        };
        let services = [
            service("b", 0, false),
            service("A", 0, false),
            service("favorito", 0, true),
            service("usado", 3, false),
            Service { archived: true, ..service("archivado", 9, true) },
            Service { off_home: true, ..service("quitado", 9, true) },
            Service { url: None, ..service("sin página", 9, true) },
        ];
        let names: Vec<_> = most_used(&services).iter().map(|s| s.title()).collect();
        assert_eq!(names, ["usado", "favorito", "A", "b"]);
    }

    #[test]
    fn cuantos_caben() {
        assert_eq!(room(Theme::Cupertino, (24, 5)), (8, 1));
        assert_eq!(room(Theme::Game, (10, 5)), (10, 1));
        assert_eq!(room(Theme::Paper, (3, 1)), (1, 1));
        assert_eq!(room(Theme::Brutal, (16, 9)), (6, 2));
        assert_eq!(room(Theme::Siurell, (10, 10)), (4, 2));
        assert_eq!(
            (port("http://a:80/b"), port("https://a.b/c:1"), port("https://[::1]/")),
            (Some("80".into()), None, None)
        );
    }

    #[test]
    fn saludos() {
        assert_eq!((greeting(4), greeting(5), greeting(20)), ("Good night", "Good morning", "Good evening"));
    }

    #[test]
    fn todos_los_cielos_tienen_dibujo() {
        for code in [0, 1, 2, 3, 45, 48, 51, 57, 61, 67, 71, 77, 80, 82, 85, 86, 95, 96, 99] {
            for sunny in [true, false] {
                let (_, words) = sky(&Hour { code, sunny, ..Default::default() });
                assert!(!words.is_empty(), "{code}");
            }
        }
    }
}
