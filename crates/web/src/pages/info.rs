//! Los datos libres de un servicio o una máquina, pintados según su forma, y el historial de cada uno.
use std::collections::BTreeSet;

use leptos::{ev, prelude::*, task::spawn_local_scoped_with_cancellation};
use serde_json::Value;
use siurell_shared::{Amount, CardField, History, Info, Point, amount};

use crate::store::use_store;

/// Más hondo se enseña como texto.
const MAX_DEPTH: usize = 3;
/// Filas de una tabla, líneas de una lista y cambios de un historial.
const MAX_ROWS: usize = 50;
const MINUTE: f64 = 60_000.0;
/// Datos que enseña una tarjeta sin abrirla.
const HIGHLIGHTS: usize = 4;
/// Las que se pasan del nombre al valor: `"Memoria (MB)": 73` se lee «Memoria, 73 MB».
const UNITS: &[&str] = &[
    "%", "B", "KB", "MB", "GB", "TB", "KiB", "MiB", "GiB", "TiB", "KB/s", "MB/s", "GB/s", "kbps", "Mbps",
    "Gbps", "ms", "s", "min", "h", "°C", "W", "V", "A", "Hz", "MHz", "GHz", "fps", "€", "$",
];

/// Hora actual, para que «hace 5 min» no se quede parado.
#[derive(Clone, Copy)]
pub struct Now(RwSignal<f64>);

impl Now {
    pub fn start() -> Self {
        let now = RwSignal::new(js_sys::Date::now());
        let timer = set_interval_with_handle(
            move || now.set(js_sys::Date::now()),
            std::time::Duration::from_secs(30),
        );
        on_cleanup(move || drop(timer.map(|timer| timer.clear())));
        Self(now)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Shape {
    /// Un solo valor, o una lista corta de valores.
    Line,
    /// Una lista larga, con un valor por línea.
    List,
    Table,
    /// Título de los campos que lleva dentro.
    Group,
}

/// Un dato: dónde está y cómo se pinta. El valor se lee aparte, para no rehacer la fila cada vez que cambia.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Field {
    /// Puntero JSON (RFC 6901).
    pointer: String,
    name: String,
    unit: Option<String>,
    shape: Shape,
}

fn fields(info: &Info) -> Vec<Field> {
    let mut found = Vec::new();
    collect(info, "", 0, &mut found);
    found
}

/// Primero los valores sueltos: lo que va detrás de un grupo parecería suyo.
fn collect(info: &Info, parent: &str, depth: usize, found: &mut Vec<Field>) {
    let mut inner = Vec::new();
    for (key, value) in info {
        let pointer = format!("{parent}/{}", key.replace('~', "~0").replace('/', "~1"));
        let inside = value.as_object().filter(|inside| !inside.is_empty() && depth + 1 < MAX_DEPTH);
        let shape = match value {
            _ if inside.is_some() => Shape::Group,
            Value::Array(items) if !items.is_empty() && items.iter().all(Value::is_object) => Shape::Table,
            Value::Array(_) if plain(value).chars().count() > 80 => Shape::List,
            _ => Shape::Line,
        };
        let (name, unit) = name_and_unit(key, value);
        let list = if shape == Shape::Line { &mut *found } else { &mut inner };
        list.push(Field { pointer: pointer.clone(), name, unit, shape });
        if let Some(inside) = inside {
            collect(inside, &pointer, depth + 1, &mut inner);
        }
    }
    found.append(&mut inner);
}

fn name_and_unit(key: &str, value: &Value) -> (String, Option<String>) {
    let split = key.trim().strip_suffix(')').and_then(|key| key.rsplit_once(" ("));
    match split {
        Some((name, unit)) if value.is_number() && UNITS.contains(&unit) => (label(name), Some(unit.into())),
        _ => (label(key), None),
    }
}

/// `ultima_copia` y `ultimaCopia` se leen «Ultima copia».
fn label(key: &str) -> String {
    let mut text = String::new();
    let mut previous = ' ';
    let mut chars = key.trim().chars().map(|c| if matches!(c, '_' | '-') { ' ' } else { c }).peekable();
    while let Some(c) = chars.next() {
        if text.is_empty() {
            text.extend(c.to_uppercase());
        } else if c.is_uppercase() && previous.is_lowercase() {
            text.push(' ');
            // Unas siglas se quedan en mayúsculas: `usoCPU`.
            if chars.peek().is_some_and(|next| next.is_lowercase()) {
                text.extend(c.to_lowercase());
            } else {
                text.push(c);
            }
        } else if c != ' ' || previous != ' ' {
            text.push(c);
        }
        previous = c;
    }
    text
}

/// Cualquier valor en una línea. Las fechas las traduce `Now`, que sabe la hora.
pub fn plain(value: &Value) -> String {
    match value {
        Value::Null => "—".into(),
        Value::Bool(true) => "yes".into(),
        Value::Bool(false) => "no".into(),
        Value::Number(n) => number(&n.to_string()),
        Value::String(text) => match amount(value) {
            Some(Amount { value, max: Some(max), unit }) => {
                let value = number(&value.to_string());
                let part = if text.contains('/') {
                    format!(" / {}", number(&max.to_string()))
                } else {
                    String::new()
                };
                join(&format!("{value}{part}"), &unit)
            }
            _ => text.clone(),
        },
        Value::Array(items) if items.is_empty() => "—".into(),
        Value::Array(items) if items.iter().all(|i| !i.is_array() && !i.is_object()) => {
            items.iter().map(plain).collect::<Vec<_>>().join(", ")
        }
        Value::Object(inside) if inside.is_empty() => "—".into(),
        other => other.to_string(),
    }
}

/// `73%`, `48 GB` o solo `3`.
fn join(amount: &str, unit: &str) -> String {
    let space = if matches!(unit, "" | "%") { "" } else { " " };
    format!("{amount}{space}{unit}")
}

/// `12840.5` se lee «12,840.5». Con cuatro cifras no lleva coma: así un año sigue siendo un año.
fn number(text: &str) -> String {
    if text.contains(['e', 'E']) {
        return text.into();
    }
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let (sign, digits) = whole.strip_prefix('-').map_or(("", whole), |digits| ("-", digits));
    let mut out = sign.to_string();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && digits.len() > 4 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    // Un cálculo puede traer 0.30000000000000004.
    let keep = fraction.find(|c| c != '0').map_or(0, |zeros| zeros + 3);
    let fraction = fraction[..fraction.len().min(keep)].trim_end_matches('0');
    if fraction.is_empty() { out } else { format!("{out}.{fraction}") }
}

/// Milisegundos de una fecha con hora, `2026-12-24T10:00:00Z` o `2026-12-24 10:00`.
fn date(value: &Value) -> Option<f64> {
    let text = value.as_str()?;
    looks_like_date(text).then(|| js_sys::Date::parse(text)).filter(|ms| ms.is_finite())
}

fn looks_like_date(text: &str) -> bool {
    let shape: String = text.chars().take(16).map(|c| if c.is_ascii_digit() { '0' } else { c }).collect();
    text.len() <= 40 && matches!(shape.as_str(), "0000-00-00T00:00" | "0000-00-00 00:00")
}

/// `minutes` es negativo si la fecha está por llegar.
fn ago(minutes: f64) -> String {
    let count = |n: f64, one: &str, many: &str| {
        let n = n.floor();
        format!("{n} {}", if n == 1.0 { one } else { many })
    };
    let far = minutes.abs();
    let text = match far {
        _ if far < 1.0 => return "just now".into(),
        _ if far < 60.0 => format!("{} min", far.floor()),
        _ if far < 48.0 * 60.0 => count(far / 60.0, "hour", "hours"),
        _ => count(far / 1440.0, "day", "days"),
    };
    if minutes > 0.0 { format!("{text} ago") } else { format!("in {text}") }
}

/// «hoy 12:40» o «24 dic 12:40», en la hora de quien mira.
pub fn moment(ms: f64) -> String {
    const MONTHS: [&str; 12] =
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let date = js_sys::Date::new(&ms.into());
    let today = js_sys::Date::new_0();
    let time = crate::look::clock(date.get_hours(), date.get_minutes());
    if date.to_date_string() == today.to_date_string() {
        return format!("today {time}");
    }
    let month = MONTHS.get(date.get_month() as usize).copied().unwrap_or_default();
    let year = if date.get_full_year() == today.get_full_year() {
        String::new()
    } else {
        format!(" {}", date.get_full_year())
    };
    format!("{} {month}{year} {time}", date.get_date())
}

impl Now {
    /// Reactivo solo si es una fecha.
    fn text(self, value: &Value) -> String {
        date(value).map_or_else(|| plain(value), |ms| ago((self.0.get() - ms) / MINUTE))
    }

    /// El valor de un campo, con su unidad.
    fn read(self, name: &str, unit: Option<&str>, value: &Value) -> String {
        match unit {
            Some(unit) => join(&plain(value), unit),
            // Un puerto no es una cantidad: sin coma de miles.
            None if value.is_number() && matches!(name, "Puerto" | "Port") => value.to_string(),
            None => self.text(value),
        }
    }

    pub fn since(self, rfc3339: &str) -> String {
        self.since_ms(js_sys::Date::parse(rfc3339))
    }

    pub fn since_ms(self, ms: f64) -> String {
        ago((self.0.get() - ms) / MINUTE)
    }

    /// Los datos de una tarjeta: los que haya elegido la persona o, si no, los primeros que sean cortos.
    pub fn highlights(self, info: &Info, card: Option<&[CardField]>) -> Vec<Fact> {
        let fact = |key: &str, value: &Value, level| {
            let (name, unit) = name_and_unit(key, value);
            let text = self.read(&name, unit.as_deref(), value);
            Fact { name, text, level }
        };
        if let Some(card) = card {
            let chosen = card.iter().filter_map(|field| {
                let value = info.get(&field.name).filter(|value| simple(value))?;
                Some(fact(&field.name, value, quantity(value).and_then(|value| field.level(value))))
            });
            return chosen.collect();
        }
        info.iter()
            .filter(|(_, value)| simple(value))
            .map(|(key, value)| fact(key, value, None))
            .filter(Fact::short)
            .take(HIGHLIGHTS)
            .collect()
    }

    /// Todo lo que podría salir en una tarjeta.
    pub fn choices(self, info: &Info) -> Vec<CardChoice> {
        let first = self.highlights(info, None);
        let simple = info.iter().filter(|(_, value)| simple(value));
        simple
            .map(|(key, value)| {
                let label = name_and_unit(key, value).0;
                CardChoice {
                    first: first.iter().any(|fact| fact.name == label),
                    number: quantity(value).is_some(),
                    key: key.clone(),
                    label,
                }
            })
            .collect()
    }
}

/// Un dato de una tarjeta, ya escrito.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    pub name: String,
    pub text: String,
    /// `ok`, `warn` o `bad`, si la persona le ha puesto límites.
    pub level: Option<&'static str>,
}

impl Fact {
    fn short(&self) -> bool {
        self.name.chars().count() + self.text.chars().count() <= 38
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardChoice {
    /// Como lo envía el servicio.
    pub key: String,
    pub label: String,
    /// Sale si no se elige nada.
    pub first: bool,
    pub number: bool,
}

/// Cabe en una tarjeta: ni tablas, ni grupos, ni enlaces.
fn simple(value: &Value) -> bool {
    !value.is_null() && !value.is_array() && !value.is_object() && web_link(value).is_none()
}

/// El número que se compara con los límites. De «71 / 3070 GB» cuenta el porcentaje.
fn quantity(value: &Value) -> Option<f64> {
    let Amount { value, max, .. } = amount(value)?;
    Some(max.filter(|max| *max > 0.0).map_or(value, |max| value * 100.0 / max))
}

/// Solo http y https: es texto que llega de fuera.
fn web_link(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| {
        (text.starts_with("https://") || text.starts_with("http://")) && !text.contains(char::is_whitespace)
    })
}

#[component]
pub fn InfoPanel(
    /// Ruta del historial de cada dato, y dónde empiezan los datos dentro de él.
    history: String,
    #[prop(optional)] prefix: &'static str,
    info: Memo<Option<Info>>,
    #[prop(optional, into)] at: Signal<Option<String>>,
) -> impl IntoView {
    let now = expect_context::<Now>();
    let history = StoredValue::new(history);
    let list = Memo::new(move |_| info.with(|info| info.as_ref().map(fields).unwrap_or_default()));
    view! {
        <Show when=move || !list.read().is_empty()>
            <div class="info">
                <For each=move || list.get() key=Clone::clone let:field>
                    <Row field history prefix info />
                </For>
                {move || at.get().map(|at| view! { <p class="info-at">"Received " {now.since(&at)}</p> })}
            </div>
        </Show>
    }
}

#[component]
fn Row(
    field: Field,
    history: StoredValue<String>,
    prefix: &'static str,
    info: Memo<Option<Info>>,
) -> impl IntoView {
    let now = expect_context::<Now>();
    let Field { pointer, name, unit, shape } = field;
    let path = StoredValue::new(pointer);
    let value = Memo::new(move |_| {
        info.with(|info| path.with_value(|path| find(info.as_ref()?, path).cloned())).unwrap_or_default()
    });
    match shape {
        Shape::Group => view! { <h4>{name}</h4> }.into_any(),
        Shape::Table => view! {
            <div class="info-wide">
                <span class="info-name">{name}</span>
                {move || value.with(|value| table(now, value))}
            </div>
        }
        .into_any(),
        Shape::List => view! {
            <div class="info-wide">
                <span class="info-name">{name}</span>
                <ul>{move || value.with(|value| {
                    let items = value.as_array().map_or(&[][..], Vec::as_slice);
                    let lines = items.iter().take(MAX_ROWS).map(|item| view! { <li>{now.text(item)}</li> });
                    (lines.collect_view(), rest(items.len()).map(|text| view! { <li class="info-rest">{text}</li> }))
                })}</ul>
            </div>
        }
        .into_any(),
        Shape::Line => {
            let open = RwSignal::new(false);
            // Lo que se puede abrir: un solo valor que no sea ya un enlace.
            let single = Memo::new(move |_| {
                value.with(|v| !v.is_array() && !v.is_object() && web_link(v).is_none())
            });
            let bar = move || {
                value.with(|value| {
                    let amount = amount(value)?;
                    Some((amount.value, amount.max?))
                })
            };
            let title = name.clone();
            let label = name.clone();
            let text = Memo::new(move |_| value.with(|value| now.read(&label, unit.as_deref(), value)));
            view! {
                <div class="info-tile" class:open=move || open.get() && single.get()>
                    {move || {
                        let name = name.clone();
                        if single.get() {
                            view! {
                                <button class="info-line" aria-expanded=move || open.get().to_string()
                                    title="See how it has changed" on:click=move |_| open.update(|open| *open = !*open)>
                                    <span class="info-name">{name}</span>
                                    <span class="info-value">{text}</span>
                                </button>
                            }.into_any()
                        } else {
                            view! {
                                <div class="info-line">
                                    <span class="info-name">{name}</span>
                                    <span class="info-value">{move || value.with(|v| match web_link(v) {
                                        Some(url) => view! {
                                            <a href=url.to_string() target="_blank" rel="noopener noreferrer">{url.to_string()}</a>
                                        }.into_any(),
                                        None => text.into_any(),
                                    })}</span>
                                </div>
                            }.into_any()
                        }
                    }}
                    {move || bar().map(|(value, max)| view! {
                        <progress aria-hidden="true" max=max.to_string() value=value.to_string()></progress>
                    })}
                    <Show when=move || open.get() && single.get()>
                        <PastValues url=history.get_value() field=format!("{prefix}{}", path.get_value()) title=title.clone() value />
                    </Show>
                </div>
            }
            .into_any()
        }
    }
}

/// Como `Value::pointer`, pero desde los campos sueltos.
fn find<'a>(info: &'a Info, pointer: &str) -> Option<&'a Value> {
    let mut keys = pointer.split('/').skip(1).map(|key| key.replace("~1", "/").replace("~0", "~"));
    let first = info.get(&keys.next()?)?;
    keys.try_fold(first, |value, key| value.get(&key))
}

fn rest(total: usize) -> Option<String> {
    (total > MAX_ROWS).then(|| format!("And {} more.", total - MAX_ROWS))
}

fn table(now: Now, value: &Value) -> impl IntoView + use<> {
    let rows: Vec<&Info> = value.as_array().into_iter().flatten().filter_map(Value::as_object).collect();
    let mut seen = BTreeSet::new();
    let columns: Vec<&String> =
        rows.iter().flat_map(|row| row.keys()).filter(|key| seen.insert(*key)).collect();
    // Los números, alineados a la derecha para compararlos.
    let class = |column: &String| {
        let mut values = rows.iter().filter_map(|row| row.get(column)).filter(|v| !v.is_null()).peekable();
        (values.peek().is_some() && values.all(|v| amount(v).is_some())).then_some("number")
    };
    let head =
        columns.iter().map(|c| view! { <th scope="col" class=class(c)>{label(c)}</th> }).collect_view();
    let body = rows
        .iter()
        .take(MAX_ROWS)
        .map(|row| {
            let cells = columns
                .iter()
                .map(|c| {
                    let cell = row.get(*c).map(|value| match web_link(value) {
                        Some(url) => view! {
                            <a href=url.to_string() target="_blank" rel="noopener noreferrer">{url.to_string()}</a>
                        }
                        .into_any(),
                        None => now.text(value).into_any(),
                    });
                    view! { <td class=class(c)>{cell}</td> }
                })
                .collect_view();
            view! { <tr>{cells}</tr> }
        })
        .collect_view();
    view! {
        <div class="info-table">
            <table><thead><tr>{head}</tr></thead><tbody>{body}</tbody></table>
        </div>
        {rest(rows.len()).map(|text| view! { <p class="info-rest">{text}</p> })}
    }
}

/// Historial de un dato. Se vuelve a pedir cuando cambia `value`.
#[component]
pub fn PastValues(url: String, field: String, title: String, value: Memo<Value>) -> impl IntoView {
    let store = use_store();
    let history = RwSignal::new(None::<Result<History, String>>);
    let url = StoredValue::new(format!("{url}?field={}", String::from(js_sys::encode_uri_component(&field))));
    let load = move || {
        let url = url.get_value();
        spawn_local_scoped_with_cancellation(async move {
            let new = store.get::<History>(&url).await.map_err(|err| err.message);
            // Si falla una recarga, vale lo que ya se veía.
            if new.is_ok() || !matches!(history.get_untracked(), Some(Ok(_))) {
                history.set(Some(new));
            }
        });
    };
    Effect::new(move || {
        value.track();
        load();
    });
    let title = StoredValue::new(title);
    view! {
        <div class="info-past">
            {move || match history.get() {
                None => view! { <p role="status">"Loading…"</p> }.into_any(),
                Some(Err(message)) => view! { <p role="alert">{message}</p> }.into_any(),
                Some(Ok(history)) => {
                    let points = history.points;
                    match plot(&points) {
                        _ if points.is_empty() => view! { <p>"No history yet."</p> }.into_any(),
                        Some(values) => view! { <Chart points values title=title.get_value() /> }.into_any(),
                        None => view! { <Changes points /> }.into_any(),
                    }
                }
            }}
        </div>
    }
}

/// Cantidades de cada punto, en la misma unidad. `None` si no se pueden comparar o no hay nada que dibujar.
fn plot(points: &[Point]) -> Option<Vec<f64>> {
    let amounts = points.iter().map(|p| amount(&p.value)).collect::<Option<Vec<_>>>()?;
    let same = amounts.iter().all(|a| a.unit == amounts[0].unit);
    let values = amounts
        .iter()
        .map(|a| if same { Some(a.value) } else { Some(a.value * bytes(&a.unit)?) })
        .collect::<Option<Vec<_>>>()?;
    (values.len() > 1 && values.iter().any(|v| *v != values[0])).then_some(values)
}

/// `48 GB` y `900 MB` se pueden comparar.
fn bytes(unit: &str) -> Option<f64> {
    let unit = unit.to_uppercase();
    let (prefix, base) = match unit.strip_suffix("IB") {
        Some(prefix) => (prefix, 1024f64),
        None => (unit.strip_suffix('B')?, 1000.0),
    };
    let power = ["", "K", "M", "G", "T", "P"].iter().position(|p| *p == prefix)?;
    Some(base.powi(power as i32))
}

#[component]
fn Chart(points: Vec<Point>, values: Vec<f64>, title: String) -> impl IntoView {
    let times: Vec<f64> = points.iter().map(|p| js_sys::Date::parse(&p.at)).collect();
    let texts: Vec<String> = points.iter().map(|p| plain(&p.value)).collect();
    let pick = |better: fn(f64, f64) -> bool| {
        (1..values.len()).fold(0, |best, i| if better(values[i], values[best]) { i } else { best })
    };
    let (low, high) = (pick(|a, b| a < b), pick(|a, b| a > b));
    let places = place(&times, &values);
    let line = places.iter().map(|(x, y)| format!("{x:.2},{y:.2}")).collect::<Vec<_>>().join(" ");
    let last = points.len() - 1;
    let (top, bottom) = (texts[high].clone(), texts[low].clone());
    let about = format!("{title}: between {bottom} and {top}. Now, {}.", texts[last]);
    let start = moment(times[0]);

    // Punto señalado con el ratón o el dedo.
    let chosen = RwSignal::new(None::<usize>);
    let places = StoredValue::new(places);
    let choose = move |ev: ev::PointerEvent| {
        let Some(target) = ev.current_target() else { return };
        let area =
            wasm_bindgen::JsCast::unchecked_into::<web_sys::Element>(target).get_bounding_client_rect();
        let x = (f64::from(ev.client_x()) - area.left()) / area.width().max(1.0) * 100.0;
        chosen.set(places.with_value(|places| nearest(places, x)));
    };
    let caption = move || match chosen.get() {
        Some(i) => format!("{}: {}", moment(times[i]), texts[i]),
        None => "Point at the chart to see the value at that time".into(),
    };
    view! {
        <p class="info-pointed" aria-hidden="true">{caption}</p>
        <div class="info-chart">
            <div class="info-scale" aria-hidden="true"><span>{top}</span><span>{bottom}</span></div>
            <svg viewBox="0 0 100 100" preserveAspectRatio="none" role="img" aria-label=about
                on:pointermove=choose on:pointerdown=choose on:pointerleave=move |_| chosen.set(None)>
                <polyline points=line />
                {move || chosen.get().map(|i| places.with_value(|places| {
                    let (x, y) = places[i];
                    view! {
                        <path class="info-cross" d=format!("M{x:.2} 0V100") />
                        // Una línea sin largo y con punta redonda: un círculo que no se deforma al estirar.
                        <path class="info-dot" d=format!("M{x:.2} {y:.2}h0") />
                    }
                }))}
            </svg>
            <div class="info-times" aria-hidden="true"><span>{start}</span><span>"now"</span></div>
        </div>
    }
}

/// Coordenadas de 0 a 100, con aire arriba y abajo para que no se corte la línea.
fn place(times: &[f64], values: &[f64]) -> Vec<(f64, f64)> {
    let range = |list: &[f64]| {
        let low = list.iter().copied().fold(f64::INFINITY, f64::min);
        let high = list.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        (low, if high > low { high - low } else { 1.0 })
    };
    let ((start, length), (low, height)) = (range(times), range(values));
    let points = times.iter().zip(values);
    points.map(|(t, v)| ((t - start) / length * 100.0, 95.0 - (v - low) / height * 90.0)).collect()
}

fn nearest(places: &[(f64, f64)], x: f64) -> Option<usize> {
    let far = |i: &usize| (places[*i].0 - x).abs();
    (0..places.len()).min_by(|a, b| far(a).total_cmp(&far(b)))
}

/// Lo que no es una cantidad: cada valor y desde cuándo.
#[component]
fn Changes(points: Vec<Point>) -> impl IntoView {
    let now = expect_context::<Now>();
    let mut changes: Vec<Point> = Vec::new();
    for point in points {
        if changes.last().is_none_or(|last| last.value != point.value) {
            changes.push(point);
        }
    }
    if let [only] = changes.as_slice() {
        return view! { <p>{format!("No changes since {}.", moment(js_sys::Date::parse(&only.at)))}</p> }
            .into_any();
    }
    let total = changes.len();
    let lines = changes.into_iter().rev().take(MAX_ROWS).map(|point| {
        let value = move || match date(&point.value) {
            Some(ms) => moment(ms),
            None => now.text(&point.value),
        };
        view! { <li><span>{moment(js_sys::Date::parse(&point.at))}</span><span>{value}</span></li> }
    });
    view! {
        <ul class="info-changes">{lines.collect_view()}</ul>
        {rest(total).map(|text| view! { <p>{text}</p> })}
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn info(value: Value) -> Info {
        value.as_object().cloned().unwrap()
    }

    #[test]
    fn cada_dato_segun_su_forma() {
        let info = info(json!({
            "en_cola": 3,
            "a/b": {"libre": "61%", "c": {"d": {"e": 1}}},
            "tabla": [{"x": 1}],
            "cortas": ["a", "b"],
            "largas": ["a".repeat(50), "b".repeat(50)],
            "vacio": {},
        }));
        let found = fields(&info);
        let shapes: Vec<_> = found.iter().map(|f| (f.pointer.as_str(), f.shape)).collect();
        assert_eq!(
            shapes,
            [
                ("/en_cola", Shape::Line),
                ("/cortas", Shape::Line),
                ("/vacio", Shape::Line),
                ("/a~1b", Shape::Group),
                ("/a~1b/libre", Shape::Line),
                ("/a~1b/c", Shape::Group),
                ("/a~1b/c/d", Shape::Line),
                ("/tabla", Shape::Table),
                ("/largas", Shape::List),
            ]
        );
        assert_eq!(find(&info, "/a~1b/libre"), Some(&json!("61%")));
        assert_eq!(find(&info, "/no/esta"), None);
    }

    #[test]
    fn nombres_legibles() {
        for (key, name) in [
            ("en_cola", "En cola"),
            ("última copia", "Última copia"),
            ("ultimaCopia", "Ultima copia"),
            ("usoCPU", "Uso CPU"),
            ("cpu", "Cpu"),
            ("a__b-", "A b "),
            ("", ""),
        ] {
            assert_eq!(label(key), name);
        }
    }

    #[test]
    fn la_unidad_va_con_el_valor() {
        for (key, value, name, unit) in [
            ("Memoria (MB)", json!(73), "Memoria", Some("MB")),
            ("Login (5555)", json!(1), "Login (5555)", None),
            ("Memoria (MB)", json!("73 MB"), "Memoria (MB)", None),
            ("(MB)", json!(1), "(MB)", None),
        ] {
            assert_eq!(name_and_unit(key, &value), (name.into(), unit.map(Into::into)));
        }
    }

    #[test]
    fn valores_en_una_linea() {
        for (value, text) in [
            (json!(1284), "1284"),
            (json!(12840), "12,840"),
            (json!(-1234567.5), "-1,234,567.5"),
            (json!(0.1 + 0.2), "0.3"),
            (json!(0.000123), "0.000123"),
            (json!(48.0), "48"),
            (json!("100004 / 100000"), "100,004 / 100,000"),
            (json!("71.3 / 3070.7 GB"), "71.3 / 3070.7 GB"),
            (json!("0.0%"), "0%"),
            (json!("16.10"), "16.10"),
            (json!(true), "yes"),
            (json!(null), "—"),
            (json!([]), "—"),
            (json!(["a", 2]), "a, 2"),
            (json!({"a": 1}), r#"{"a":1}"#),
        ] {
            assert_eq!(plain(&value), text);
        }
    }

    #[test]
    fn fechas_y_enlaces() {
        assert!(looks_like_date("2026-12-24T10:00:00Z") && looks_like_date("2026-12-24 10:00"));
        assert!(!looks_like_date("2026-12-24") && !looks_like_date("Token caducado"));
        for (minutes, text) in [
            (0.5, "just now"),
            (5.9, "5 min ago"),
            (61.0, "1 hour ago"),
            (300.0, "5 hours ago"),
            (3.0 * 1440.0, "3 days ago"),
            (-120.0, "in 2 hours"),
        ] {
            assert_eq!(ago(minutes), text);
        }
        assert!(web_link(&json!("https://x.dev/a")).is_some());
        for bad in ["javascript:alert(1)", "http://a b", "ftp://x"] {
            assert_eq!(web_link(&json!(bad)), None);
        }
    }

    #[test]
    fn solo_dibuja_lo_comparable() {
        let plot = |values: &[Value]| {
            let points: Vec<_> =
                values.iter().map(|v| Point { value: v.clone(), ..Point::default() }).collect();
            plot(&points)
        };
        assert_eq!(plot(&[json!(1), json!(2.5)]), Some(vec![1.0, 2.5]));
        assert_eq!(plot(&[json!("900 MB"), json!("1,2 GB")]), Some(vec![9e8, 1.2e9]));
        assert_eq!(plot(&[json!("3 min"), json!("2 horas")]), None);
        assert_eq!(plot(&[json!(1), json!("error")]), None);
        assert_eq!(plot(&[json!(1), json!(1)]), None);
        assert_eq!(plot(&[]), None);
    }

    #[test]
    fn el_grafico_ocupa_el_ancho() {
        let places = place(&[10.0, 20.0, 30.0], &[5.0, 5.0, 7.0]);
        assert_eq!(places, [(0.0, 95.0), (50.0, 95.0), (100.0, 5.0)]);
        assert_eq!(nearest(&places, 60.0), Some(1));
        assert_eq!(place(&[1.0], &[4.0]), [(0.0, 95.0)]);
    }
}
