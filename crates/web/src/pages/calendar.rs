//! El calendario propio: el mes, lo del día elegido y el formulario de un evento. Los festivos vienen de fuera.
use std::{cmp::Ordering, time::Duration};

use leptos::{ev::SubmitEvent, html, prelude::*, task::spawn_local};
use siurell_shared::{CalendarEvent, EventDraft, Imported, MAX_CALENDAR_FILE, Repeat};

use crate::{
    icons::Icon,
    look::{clock, mallorqui, sunday_first},
    siurell::{self, say},
    store::{Store, use_store},
    ui::{Confirm, Modal, TextField},
};

const DAY: i64 = 86_400;
/// Hasta dónde llega «lo próximo».
const AHEAD: i64 = 30;
const MAX_NEXT: usize = 4;
/// Puntos por día.
const MAX_MARKS: usize = 3;
const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// Los días se cuentan desde el 1 de enero de 1970, que fue jueves.
pub fn weekday(day: i64) -> &'static str {
    let names = if mallorqui() { siurell::WEEKDAYS } else { WEEKDAYS };
    names[(day + 3).rem_euclid(7) as usize]
}

/// Tres letras.
pub fn short_weekday(day: i64) -> &'static str {
    if mallorqui() { siurell::SHORT_WEEKDAYS[(day + 3).rem_euclid(7) as usize] } else { &weekday(day)[..3] }
}

pub fn month_and_day(day: i64) -> (i64, i64) {
    let (_, month, number) = civil(day);
    (month, number)
}

fn month_name(month: i64) -> &'static str {
    let names = if mallorqui() { siurell::MONTHS } else { MONTHS };
    names[month as usize - 1]
}

/// `Mon 28 Dec`
fn short_date(day: i64) -> String {
    let (_, month, number) = civil(day);
    if mallorqui() {
        return format!("{} {number}/{month}", short_weekday(day));
    }
    format!("{} {number} {}", &weekday(day)[..3], &MONTHS[month as usize - 1][..3])
}

/// Año, mes (de 1 a 12) y día. Algoritmo de Howard Hinnant.
fn civil(day: i64) -> (i64, i64, i64) {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, doy - (153 * mp + 2) / 5 + 1)
}

fn day_of(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let yoe = year.rem_euclid(400);
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    year.div_euclid(400) * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// El primer día que se ve de un mes: el lunes de su primera semana, o el domingo.
fn first_shown((year, month): (i64, i64)) -> i64 {
    let first = day_of(year, month, 1);
    first - (first + 3 + i64::from(sunday_first())).rem_euclid(7)
}

/// Cuántos días se ven de un mes: cinco semanas, o seis si con cinco se quedaran días fuera.
fn days_shown((year, month): (i64, i64)) -> i64 {
    let (next_year, next_month) = move_month((year, month), 1);
    let used = day_of(next_year, next_month, 1) - first_shown((year, month));
    if used > 35 { 42 } else { 35 }
}

fn move_month((year, month): (i64, i64), by: i64) -> (i64, i64) {
    let months = year * 12 + month - 1 + by;
    (months.div_euclid(12), months.rem_euclid(12) + 1)
}

/// «Friday 25 December».
pub fn date(day: i64) -> String {
    let (_, month, number) = civil(day);
    if mallorqui() {
        return siurell::date(weekday(day), number, month_name(month));
    }
    format!("{} {number} {}", weekday(day), MONTHS[month as usize - 1])
}

/// `2026-12-25`.
fn iso(day: i64) -> String {
    let (year, month, day) = civil(day);
    format!("{year:04}-{month:02}-{day:02}")
}

pub fn now() -> i64 {
    (js_sys::Date::now() / 1000.0) as i64
}

fn local(at: i64) -> js_sys::Date {
    js_sys::Date::new(&(at as f64 * 1000.0).into())
}

pub fn time(at: i64) -> String {
    let date = local(at);
    clock(date.get_hours(), date.get_minutes())
}

/// Segundos que hay que sumar a UTC para tener la hora de quien mira, en ese momento del año.
pub fn offset(at: i64) -> i64 {
    (local(at).get_timezone_offset() * -60.0) as i64
}

pub fn today() -> i64 {
    let now = now();
    (now + offset(now)).div_euclid(DAY)
}

fn zone() -> String {
    let options = js_sys::Intl::DateTimeFormat::default().resolved_options();
    let zone = js_sys::Reflect::get(&options, &"timeZone".into()).ok().and_then(|zone| zone.as_string());
    zone.unwrap_or_else(|| "UTC".into())
}

/// Lo que se pide para ver esos días. Uno de más a cada lado: los que duran todo el día van en hora UTC.
fn range_path(from: i64, days: i64) -> String {
    format!("/calendar?from={}&to={}", (from - 1) * DAY, (from + days + 1) * DAY)
}

/// Primer y último día que ocupa. `offset` es la diferencia con UTC.
fn days(event: &CalendarEvent, offset: impl Fn(i64) -> i64) -> (i64, i64) {
    let last = (event.end - 1).max(event.start);
    if event.all_day {
        return (event.start.div_euclid(DAY), last.div_euclid(DAY));
    }
    ((event.start + offset(event.start)).div_euclid(DAY), (last + offset(last)).div_euclid(DAY))
}

fn on(events: &[CalendarEvent], day: i64, offset: impl Fn(i64) -> i64) -> Vec<CalendarEvent> {
    let touches = |event: &&CalendarEvent| {
        let (first, last) = days(event, &offset);
        (first..=last).contains(&day)
    };
    let mut found: Vec<_> = events.iter().filter(touches).cloned().collect();
    found.sort_by_key(|e| (!e.holiday, !e.all_day, e.start));
    found
}

/// Lo que comparten el mes, el día elegido y el formulario, que son paneles sueltos.
#[derive(Clone, Copy)]
pub struct Calendar {
    store: Store,
    current: RwSignal<i64>,
    selected: RwSignal<i64>,
    month: RwSignal<(i64, i64)>,
    events: RwSignal<Vec<CalendarEvent>>,
    next: RwSignal<Vec<CalendarEvent>>,
    error: RwSignal<Option<String>>,
    form: RwSignal<bool>,
    /// El que se edita; `None` si es nuevo.
    target: RwSignal<Option<i64>>,
}

impl Calendar {
    pub fn start() -> Self {
        let store = use_store();
        let next = store.last::<Vec<CalendarEvent>>(&range_path(today(), AHEAD)).unwrap_or_default();
        let (year, month, _) = civil(today());
        let calendar = Self {
            store,
            current: RwSignal::new(today()),
            selected: RwSignal::new(today()),
            month: RwSignal::new((year, month)),
            events: RwSignal::new(Vec::new()),
            next: RwSignal::new(next),
            error: RwSignal::new(None),
            form: RwSignal::new(false),
            target: RwSignal::new(None),
        };
        // A medianoche cambia el día.
        let timer = set_interval_with_handle(
            move || {
                if calendar.current.get_untracked() != today() {
                    calendar.current.set(today());
                }
            },
            Duration::from_secs(20),
        );
        on_cleanup(move || drop(timer.map(|timer| timer.clear())));
        Effect::new(move || {
            calendar.month.track();
            calendar.current.track();
            calendar.load();
        });
        calendar
    }

    fn load(self) {
        let Self { store, month, events, next, error, .. } = self;
        let shown = month.get_untracked();
        let path = range_path(first_shown(shown), days_shown(shown));
        // El mes que ya se ha visto sale al momento.
        if let Some(found) = store.last(&path) {
            events.set(found);
        }
        spawn_local(async move {
            let found = store.get::<Vec<CalendarEvent>>(&path).await;
            // Se ha pasado a otro mes mientras tanto.
            if month.try_get_untracked() != Some(shown) {
                return;
            }
            match found {
                Ok(found) => {
                    error.set(None);
                    if events.with_untracked(|old| *old != found) {
                        events.set(found);
                    }
                }
                Err(err) => error.set(Some(err.message)),
            }
        });
        spawn_local(async move {
            if let Ok(found) = store.get(&range_path(today(), AHEAD)).await {
                next.try_set(found);
            }
        });
    }

    fn edit(self, id: Option<i64>) {
        self.target.set(id);
        self.form.set(true);
    }

    fn go(self, day: i64) {
        let (year, number, _) = civil(day);
        self.selected.set(day);
        if self.month.get_untracked() != (year, number) {
            self.month.set((year, number));
        }
    }

    fn done(self, day: Option<i64>) {
        self.form.set(false);
        if let Some(day) = day {
            self.go(day);
        }
        self.load();
    }
}

#[component]
pub fn MonthCard() -> impl IntoView {
    let calendar = expect_context::<Calendar>();
    let Calendar { current, selected, month, events, error, .. } = calendar;
    // El mes nuevo entra por el lado hacia el que se va.
    let old = StoredValue::new(month.get_untracked());
    let grid = move || {
        let shown = month.get();
        let from = old.get_value();
        old.set_value(shown);
        let class = match shown.cmp(&from) {
            Ordering::Less => "month from-left",
            Ordering::Equal => "month",
            Ordering::Greater => "month from-right",
        };
        let first = first_shown(shown);
        let cells = move || {
            let today = current.get();
            let cells = (first..first + days_shown(shown)).map(|day| {
                let (_, number, date_number) = civil(day);
                let found = events.with(|events| on(events, day, offset));
                let (holidays, found): (Vec<_>, Vec<_>) = found.into_iter().partition(|e| e.holiday);
                let holiday = holidays.into_iter().map(|e| e.title).collect::<Vec<_>>().join(", ");
                let mut label = date(day);
                if !holiday.is_empty() {
                    label += &format!(", {holiday}");
                }
                if !found.is_empty() {
                    label += &format!(", {}", count(found.len()));
                }
                let marks = found.iter().take(MAX_MARKS).map(|_| view! { <i></i> }).collect_view();
                view! {
                    <button class="day" class:out=number != shown.1 class:today=day == today
                        class:holiday=!holiday.is_empty() title=holiday aria-label=label
                        aria-current=(day == today).then_some("date")
                        aria-pressed=move || (selected.get() == day).to_string() on:click=move |_| calendar.go(day)>
                        <b>{date_number}</b><span>{marks}</span>
                    </button>
                }
            });
            cells.collect_view()
        };
        view! { <div class=class>{cells}</div> }
    };
    // En el orden en que empieza la semana.
    let weekdays = move || {
        month.track();
        let first = if sunday_first() { 6 } else { 0 };
        (0..7)
            // El día 4 fue lunes.
            .map(|i| 4 + (first + i) % 7)
            .map(|day| view! { <abbr title=weekday(day)>{short_weekday(day)}</abbr> })
            .collect_view()
    };

    view! {
        <section class="card calendar" aria-label="Calendar">
            <header>
                <h2 aria-live="polite">{move || {
                    let (year, month) = month.get();
                    format!("{} {year}", month_name(month))
                }}</h2>
                <button class="bare" aria-label="Previous month" title="Previous month"
                    on:click=move |_| month.update(|m| *m = move_month(*m, -1))><Icon name="back" /></button>
                <button class="bare" on:click=move |_| calendar.go(today())>{move || say("Today", "Avui")}</button>
                <button class="bare" aria-label="Next month" title="Next month"
                    on:click=move |_| month.update(|m| *m = move_month(*m, 1))><Icon name="next" /></button>
            </header>
            {move || error.get().map(|text| view! { <p class="form-error" role="alert">{text}</p> })}
            <div class="weekdays">
                {weekdays}
            </div>
            {grid}
        </section>
    }
}

/// Lo del día elegido y lo que viene.
#[component]
pub fn AgendaCard() -> impl IntoView {
    let calendar = expect_context::<Calendar>();
    let Calendar { current, selected, events, next, .. } = calendar;
    let done = Callback::new(move |day| calendar.done(day));
    let line = move |event: CalendarEvent, day: i64| {
        let id = event.id;
        let (first, last) = days(&event, offset);
        let when = match day {
            _ if event.all_day => "All day".to_string(),
            _ if day > first && day < last => "All day".into(),
            _ if day > first => format!("Until {}", time(event.end)),
            _ => time(event.start),
        };
        let what = view! {
            <span><strong>{event.title}</strong>{event.location.map(|text| view! { <small>{text}</small> })}</span>
        };
        if event.holiday {
            return view! { <li class="holiday"><span>"Holiday"</span>{what}</li> }.into_any();
        }
        view! {
            <li><button class="bare" on:click=move |_| calendar.edit(Some(id))><span>{when}</span>{what}</button></li>
        }
        .into_any()
    };
    let chosen = move || {
        let day = selected.get();
        let found = events.with(|events| on(events, day, offset));
        if found.is_empty() {
            return view! { <p>{say("Nothing planned", "Res. A seure a sa fresca.")}</p> }.into_any();
        }
        let lines = found.into_iter().map(|event| line(event, day)).collect_view();
        view! { <ul role="list">{lines}</ul> }.into_any()
    };
    // Con hoy elegido, también lo que viene.
    let coming = move || {
        let today = current.get();
        if selected.get() != today {
            return None;
        }
        let mut found: Vec<_> = next
            .get()
            .into_iter()
            .filter(|e| (today + 1..=today + AHEAD).contains(&days(e, offset).0))
            .collect();
        found.sort_by_key(|e| (days(e, offset).0, !e.holiday, !e.all_day, e.start));
        found.truncate(MAX_NEXT);
        let lines = found.into_iter().map(|event| {
            let day = days(&event, offset).0;
            let when = if day == today + 1 { say("Tomorrow", "Demà").into() } else { short_date(day) };
            let what = view! {
                <span>{when}</span><strong>{event.title}</strong>
                {(!event.all_day).then(|| view! { <small>{time(event.start)}</small> })}
            };
            if event.holiday {
                return view! { <li class="holiday">{what}</li> }.into_any();
            }
            view! { <li><button class="bare" on:click=move |_| calendar.edit(Some(event.id))>{what}</button></li> }
                .into_any()
        });
        let lines = lines.collect_view();
        (!lines.is_empty())
            .then(|| view! { <div class="coming"><h3>{say("Coming up", "Més envant")}</h3><ul role="list">{lines}</ul></div> })
    };
    // Se vuelve a crear con cada día, y entra con una animación.
    let day_shown = Memo::new(move |_| selected.get());
    let details = move || {
        day_shown.track();
        view! { <div class="day-events">{chosen}{coming}</div> }
    };

    view! {
        <section class="card day-card" aria-label="Events">
            <header>
                <h2>{move || if selected.get() == current.get() { say("Today", "Avui").into() } else { date(selected.get()) }}</h2>
                <ImportButton done />
                <a class="button quiet round" href="/api/v1/calendar.ics" rel="external" download="calendar.ics"
                    aria-label="Export calendar" title="Export calendar"><Icon name="upload" /></a>
                <button class="round" aria-label="Add event" title="Add event" on:click=move |_| calendar.edit(None)>
                    <Icon name="plus" />
                </button>
            </header>
            {details}
        </section>
    }
}

/// El formulario de un evento, para los dos.
#[component]
pub fn EventForm() -> impl IntoView {
    let calendar = expect_context::<Calendar>();
    let Calendar { selected, form, target, .. } = calendar;
    let done = Callback::new(move |day| calendar.done(day));
    view! {
        <Modal open=form title=Signal::derive(move || {
            if target.get().is_some() { "Edit event" } else { "New event" }.to_string()
        })>
            <Editor id=target.get_untracked() day=selected.get_untracked() open=form done />
        </Modal>
    }
}

#[component]
fn ImportButton(done: Callback<Option<i64>>) -> impl IntoView {
    let store = use_store();
    let input = NodeRef::<html::Input>::new();
    let busy = RwSignal::new(false);
    let pick = move |_| {
        let Some(input) = input.get_untracked() else { return };
        let Some(file) = input.files().and_then(|files| files.get(0)) else { return };
        // Así se puede volver a elegir el mismo.
        input.set_value("");
        if file.size() > MAX_CALENDAR_FILE as f64 {
            return store.notify_text_error("That file is over 5 MB.".into());
        }
        busy.set(true);
        spawn_local(async move {
            let zone = String::from(js_sys::encode_uri_component(&zone()));
            match store.put_file::<Imported>(&format!("/calendar.ics?zone={zone}"), file).await {
                Ok(Imported { added: 0, updated: 0 }) => store.notify("That file has no events"),
                Ok(Imported { added, updated: 0 }) => store.notify(format!("{} added", count(added))),
                Ok(Imported { added: 0, .. }) => store.notify("Everything in that file was already here"),
                Ok(Imported { added, updated }) => {
                    store.notify(format!("{} added, {updated} already here", count(added)));
                }
                Err(err) => store.notify_error(&err),
            }
            busy.try_set(false);
            done.run(None);
        });
    };
    view! {
        <label class="button quiet round file-button" title="Import an .ics calendar">
            <input node_ref=input type="file" accept=".ics,text/calendar" aria-label="Import an .ics calendar"
                disabled=busy on:change=pick />
            <Icon name="download" />
        </label>
    }
}

fn count(n: usize) -> String {
    super::services::logic::count(n, "event", "events")
}

/// Parte la fecha y la hora, que se escriben en dos campos.
fn split(text: &str) -> (String, String) {
    text.split_once('T').map_or_else(|| (text.into(), String::new()), |(day, time)| (day.into(), time.into()))
}

#[component]
fn Editor(id: Option<i64>, day: i64, open: RwSignal<bool>, done: Callback<Option<i64>>) -> impl IntoView {
    let store = use_store();
    let draft = RwSignal::new(None::<EventDraft>);
    let error = RwSignal::new(None::<String>);
    let path = id.map(|id| format!("/calendar/events/{id}"));
    if let Some(path) = path {
        spawn_local(async move {
            let zone = String::from(js_sys::encode_uri_component(&zone()));
            match store.get::<EventDraft>(&format!("{path}?zone={zone}")).await {
                Ok(found) => drop(draft.try_set(Some(found))),
                Err(err) => drop(error.try_set(Some(err.message))),
            }
        });
    } else {
        // La próxima hora en punto, sin pasar al día siguiente.
        let hour = (local(now()).get_hours() + 1).min(22);
        let day = iso(day);
        draft.set(Some(EventDraft {
            start: format!("{day}T{hour:02}:00"),
            end: format!("{day}T{:02}:00", hour + 1),
            zone: zone(),
            ..Default::default()
        }));
    }
    move || match (draft.get(), error.get()) {
        (Some(draft), _) => view! { <Fields id draft open done /> }.into_any(),
        (None, Some(error)) => view! { <p class="form-error" role="alert">{error}</p> }.into_any(),
        (None, None) => view! { <p role="status">"Loading…"</p> }.into_any(),
    }
}

#[component]
fn Fields(
    id: Option<i64>,
    draft: EventDraft,
    open: RwSignal<bool>,
    done: Callback<Option<i64>>,
) -> impl IntoView {
    let store = use_store();
    let title = RwSignal::new(draft.title);
    let location = RwSignal::new(draft.location.unwrap_or_default());
    let all_day = RwSignal::new(draft.all_day);
    let repeat = RwSignal::new(draft.repeat);
    let or = |time: String, default: &str| if time.is_empty() { default.to_string() } else { time };
    let (start, end) = (split(&draft.start), split(&draft.end));
    let (start_day, start_time) = (RwSignal::new(start.0), RwSignal::new(or(start.1, "09:00")));
    let (end_day, end_time) = (RwSignal::new(end.0), RwSignal::new(or(end.1, "10:00")));
    // Al llevarlo a otro día, el final va detrás.
    Effect::new(move |_| {
        let start = start_day.get();
        if !start.is_empty() && end_day.with_untracked(|end| *end < start) {
            end_day.set(start);
        }
    });
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let custom = draft.repeat == Repeat::Custom;
    let repeats = draft.repeat != Repeat::Never;

    let save = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        let moment = |day: RwSignal<String>, time: RwSignal<String>| {
            let day = day.get_untracked();
            if all_day.get_untracked() { day } else { format!("{day}T{}", time.get_untracked()) }
        };
        let draft = EventDraft {
            title: title.get_untracked(),
            location: Some(location.get_untracked()),
            all_day: all_day.get_untracked(),
            start: moment(start_day, start_time),
            end: moment(end_day, end_time),
            repeat: repeat.get_untracked(),
            zone: zone(),
        };
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            let result = match id {
                Some(id) => store.put::<()>(&format!("/calendar/events/{id}"), &draft).await,
                None => store.post::<()>("/calendar/events", &draft).await,
            };
            busy.try_set(false);
            match result {
                Ok(()) => {
                    store.notify("Event saved");
                    // Un evento que se repite puede haber empezado hace años: se queda en el día que se miraba.
                    let first = id.is_none() || !repeats;
                    done.run(first.then(|| parse_day(&draft.start)).flatten());
                }
                Err(err) => drop(error.try_set(Some(err.message))),
            }
        });
    };
    let confirm = RwSignal::new(false);
    let delete = move |()| {
        let Some(id) = id else { return };
        spawn_local(async move {
            match store.delete(&format!("/calendar/events/{id}")).await {
                Ok(()) => {
                    store.notify("Event deleted");
                    done.run(None);
                }
                Err(err) => store.notify_error(&err),
            }
        });
    };
    let options = [
        (Repeat::Never, "Never"),
        (Repeat::Daily, "Every day"),
        (Repeat::Weekly, "Every week"),
        (Repeat::Monthly, "Every month"),
        (Repeat::Yearly, "Every year"),
        (Repeat::Custom, "As imported"),
    ];
    let options =
        options.into_iter().filter(|(value, _)| custom || *value != Repeat::Custom).collect::<Vec<_>>();
    let choose = {
        let options = options.clone();
        move |label: String| {
            if let Some((value, _)) = options.iter().find(|(_, name)| *name == label) {
                repeat.set(*value);
            }
        }
    };
    let name = title.get_untracked();

    view! {
        <form class="event-form" on:submit=save>
            <TextField label="Title" value=title required=true autofocus=id.is_none() />
            <label class="check"><input type="checkbox" bind:checked=all_day />"All day"</label>
            <div class="event-times" class:whole=move || all_day.get()>
                <TextField label="Starts" kind="date" value=start_day required=true />
                <Show when=move || !all_day.get()><TextField label="Start time" kind="time" value=start_time required=true /></Show>
                <TextField label="Ends" kind="date" value=end_day required=true />
                <Show when=move || !all_day.get()><TextField label="End time" kind="time" value=end_time required=true /></Show>
            </div>
            <div class="field">
                <label for="event-repeat">"Repeats"</label>
                <select id="event-repeat" on:change:target=move |ev| choose(ev.target().value())>
                    {options.into_iter().map(|(value, name)| view! {
                        <option value=name selected=value == repeat.get_untracked()>{name}</option>
                    }).collect_view()}
                </select>
            </div>
            <TextField label="Place" value=location />
            {repeats.then(|| view! { <p class="note">"Changes apply to every day it repeats."</p> })}
            {move || error.get().map(|text| view! { <p class="form-error" role="alert">{text}</p> })}
            <div class="actions">
                <button disabled=busy>{move || if busy.get() { "Saving…" } else { "Save event" }}</button>
                <button type="button" class="quiet" on:click=move |_| open.set(false)>"Cancel"</button>
                {id.map(|_| view! {
                    <button type="button" class="quiet danger" on:click=move |_| confirm.set(true)>"Delete"</button>
                })}
            </div>
        </form>
        <Confirm open=confirm title="Delete event" action="Delete" on_confirm=delete
            message=if repeats {
                format!("“{name}” and all the days it repeats will be deleted.")
            } else {
                format!("“{name}” will be deleted.")
            } />
    }
}

fn parse_day(text: &str) -> Option<i64> {
    let mut parts = text.get(..10)?.split('-').map(|part| part.parse().ok());
    Some(day_of(parts.next()??, parts.next()??, parts.next()??))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuentas_con_fechas() {
        // 25 de diciembre de 2026, viernes.
        assert_eq!(day_of(2026, 12, 25), 20_812);
        assert_eq!((weekday(20_812), date(20_812)), ("Friday", "Friday 25 December".into()));
        assert_eq!(parse_day("2026-12-25T10:00"), Some(20_812));
        for day in (-200_000..200_000).step_by(37) {
            let (y, m, d) = civil(day);
            assert_eq!(day_of(y, m, d), day);
        }
        // Diciembre de 2026 empieza en martes: se ve desde el lunes 30.
        assert_eq!(iso(first_shown((2026, 12))), "2026-11-30");
        assert_eq!(iso(first_shown((2027, 2))), "2027-02-01");
        // Febrero de 2027 cabe en cuatro semanas; agosto de 2026 empieza en sábado y necesita seis.
        assert_eq!([(2026, 12), (2027, 2), (2026, 8)].map(days_shown), [35, 35, 42]);
        assert_eq!((move_month((2026, 12), 1), move_month((2026, 1), -1)), ((2027, 1), (2025, 12)));
    }

    #[test]
    fn que_dias_ocupa_un_evento() {
        let event = |start, end, all_day| CalendarEvent { start, end, all_day, ..Default::default() };
        // De 23:30 a 00:30 de allí, una hora por delante de UTC.
        let late = event(10 * DAY + 81_000, 10 * DAY + 84_600, false);
        assert_eq!(days(&late, |_| 3600), (10, 11));
        // Justo hasta medianoche no llega al día siguiente.
        assert_eq!(days(&event(10 * DAY, 11 * DAY - 3600, false), |_| 3600), (10, 10));
        assert_eq!(days(&event(10 * DAY, 12 * DAY, true), |_| -36_000), (10, 11));
        assert_eq!(days(&event(10 * DAY, 10 * DAY, false), |_| 0), (10, 10));
        let list = [late.clone(), event(11 * DAY, 12 * DAY, true)];
        assert_eq!(on(&list, 11, |_| 3600), [list[1].clone(), late]);
        assert!(on(&list, 12, |_| 3600).is_empty());
    }
}
