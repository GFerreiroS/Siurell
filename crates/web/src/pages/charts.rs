//! Gráficos de una máquina, en directo o de los últimos días: el procesador (entero o por núcleo) y sus otras
//! medidas. Todos comparten el eje del tiempo: al señalar un momento en uno se ve en los demás.
use std::collections::HashMap;

use futures::future::join_all;
use leptos::{ev, prelude::*, task::spawn_local_scoped_with_cancellation};
use siurell_shared::{History, Moment, amount};

use super::info::{moment, plain};
use crate::store::use_store;

const VIEW_KEY: &str = "cpu-view";
/// Con más segundos entre dos muestras, la línea se corta: no se sabe qué pasó.
const MAX_GAP: f64 = 90.0;

/// Lo que se puede ver del historial, en días.
const DAYS: &[(u32, &str)] = &[(1, "1 day"), (7, "1 week"), (14, "2 weeks")];
const DAY: f64 = 86_400.0;
/// Desde qué uso empieza cada tono de un núcleo. Más seguidos abajo, donde está casi siempre.
const LEVELS: [f64; 9] = [2.0, 5.0, 10.0, 20.0, 30.0, 45.0, 60.0, 75.0, 90.0];

#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    /// Segundos desde 1970. En el historial, la mitad de su tramo.
    at: f64,
    value: f64,
    /// En directo son iguales a `value`.
    low: f64,
    high: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Line {
    /// Segundos que resume cada punto. `None` en directo.
    step: Option<f64>,
    spots: Vec<Spot>,
}

impl Line {
    /// El punto de ese momento, si lo hay.
    fn near(&self, at: f64) -> Option<Spot> {
        let away = |s: &Spot| (s.at - at).abs();
        let nearest = self.spots.iter().min_by(|a, b| away(a).total_cmp(&away(b)))?;
        (away(nearest) <= self.step.unwrap_or(MAX_GAP)).then_some(*nearest)
    }

    /// Lo que se enseña sin señalar nada: en directo, lo último; en el historial, la media de todo.
    fn now(&self) -> Option<f64> {
        let last = self.spots.last()?.value;
        let average = || self.spots.iter().map(|s| s.value).sum::<f64>() / self.spots.len() as f64;
        Some(if self.step.is_some() { average() } else { last })
    }

    fn peak(&self, start: f64) -> f64 {
        self.spots.iter().filter(|s| s.at >= start).map(|s| s.high).fold(0.0, f64::max)
    }

    /// Cuándo empieza el tramo de un punto.
    fn moment(&self, spot: Spot) -> String {
        moment((spot.at - self.step.unwrap_or_default() / 2.0) * 1000.0)
    }
}

/// Los días que se han traído. Mientras llegan otros, se siguen viendo estos.
struct Past {
    days: u32,
    end: f64,
    lines: HashMap<String, Result<Line, String>>,
}

/// Lo que comparten todos los gráficos.
#[derive(Clone, Copy)]
struct Frame {
    range: Memo<(f64, f64)>,
    ticks: Memo<Vec<(f64, String)>>,
    /// El momento señalado.
    chosen: RwSignal<Option<f64>>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Cpu,
    Core(usize),
    Memory,
    Swap,
    Temp,
    Load,
    Download,
    Upload,
    /// Su lugar en la lista de discos.
    Disk(usize),
}

impl Kind {
    fn read(self, moment: &Moment) -> Option<f64> {
        match self {
            Self::Cpu => Some(moment.cpu),
            Self::Core(i) => moment.cores.get(i).copied(),
            Self::Memory => Some(moment.mem_used_kib as f64),
            Self::Swap => Some(moment.swap_used_kib as f64),
            Self::Temp => moment.temp_c,
            Self::Load => moment.load,
            Self::Download => moment.net_rx,
            Self::Upload => moment.net_tx,
            Self::Disk(i) => moment.disks_used_kib.get(i).map(|kib| *kib as f64),
        }
    }

    /// Dónde está en el historial.
    fn field(self) -> String {
        match self {
            Self::Cpu => "/cpu".into(),
            Self::Core(i) => format!("/cores/{i}"),
            Self::Memory => "/mem_used_kib".into(),
            Self::Swap => "/swap_used_kib".into(),
            Self::Temp => "/temp_c".into(),
            Self::Load => "/load".into(),
            Self::Download => "/net_rx".into(),
            Self::Upload => "/net_tx".into(),
            Self::Disk(i) => format!("/disks/{i}/used_kib"),
        }
    }

    fn text(self, value: f64) -> String {
        match self {
            Self::Cpu | Self::Core(_) => format!("{value:.0}%"),
            Self::Memory | Self::Swap | Self::Disk(_) => size(value),
            Self::Temp => format!("{value:.0} °C"),
            Self::Load => plain(&((value * 100.0).round() / 100.0).into()),
            Self::Download | Self::Upload => speed(value),
        }
    }

    /// Lo mínimo que abarca un gráfico sin tope, para que lo insignificante no parezca mucho.
    fn floor(self) -> f64 {
        match self {
            Self::Download | Self::Upload => 10_000.0,
            _ => 1.0,
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct Metric {
    pub kind: Kind,
    pub name: String,
    /// Lo alto del gráfico. Sin tope, lo más alto que se ve.
    pub max: Option<f64>,
}

impl Metric {
    pub fn new(kind: Kind, name: impl Into<String>, max: Option<f64>) -> Self {
        Self { kind, name: name.into(), max }
    }
}

#[component]
pub fn Charts(
    /// De la más antigua a la más reciente.
    #[prop(into)]
    samples: Signal<Vec<Moment>>,
    /// Cuántos núcleos tiene.
    cores: Memo<usize>,
    /// Lo que se ve debajo del procesador.
    metrics: Memo<Vec<Metric>>,
    /// Lo que se puede ver en directo: segundos y nombre. Empieza por el primero.
    windows: &'static [(f64, &'static str)],
    /// Ruta del historial. Vacía si no lo hay.
    history: String,
) -> impl IntoView {
    let store = use_store();
    let storage = || web_sys::window().and_then(|w| w.local_storage().ok().flatten());
    let by_core = RwSignal::new(
        storage().and_then(|s| s.get_item(VIEW_KEY).ok().flatten()).as_deref() == Some("cores"),
    );
    let set_by_core = move |on: bool| {
        by_core.set(on);
        if let Some(storage) = storage() {
            let _ = storage.set_item(VIEW_KEY, if on { "cores" } else { "total" });
        }
    };
    let shown_cores = Memo::new(move |_| if by_core.get() && cores.get() > 1 { cores.get() } else { 0 });

    let window = RwSignal::new(windows[0].0);
    let days = RwSignal::new(None::<u32>);
    let has_history = !history.is_empty();
    let history = StoredValue::new(history);
    let past = RwSignal::new(None::<Past>);
    let needed = Memo::new(move |_| {
        let kinds = [Kind::Cpu].into_iter().chain((0..shown_cores.get()).map(Kind::Core));
        kinds.chain(metrics.get().into_iter().map(|m| m.kind)).map(Kind::field).collect::<Vec<_>>()
    });
    Effect::new(move || {
        let mut fields = needed.get();
        let Some(days) = days.get() else {
            past.set(None);
            return;
        };
        // Si algo cambia a medias, la petición se cancela y se vuelve a pedir lo que falte.
        past.with_untracked(|past| {
            if let Some(past) = past.as_ref().filter(|p| p.days == days) {
                fields.retain(|field| !past.lines.contains_key(field));
            }
        });
        if fields.is_empty() {
            return;
        }
        spawn_local_scoped_with_cancellation(async move {
            let base = history.get_value();
            let new = join_all(fields.into_iter().map(|field| {
                let url = format!("{base}?field={field}&days={days}");
                async move {
                    let line = store.get::<History>(&url).await.map(line_of);
                    (field, line.map_err(|err| err.message))
                }
            }))
            .await;
            past.update(|past| match past {
                Some(past) if past.days == days => past.lines.extend(new),
                _ => {
                    let end = js_sys::Date::now() / 1000.0;
                    *past = Some(Past { days, end, lines: new.into_iter().collect() });
                }
            });
        });
    });

    let line = move |kind: Kind| {
        Memo::new(move |_| {
            if let Some(past) = past.read().as_ref() {
                return past
                    .lines
                    .get(&kind.field())
                    .and_then(|l| l.as_ref().ok())
                    .cloned()
                    .unwrap_or_default();
            }
            let spot = |moment: &Moment| {
                let value = kind.read(moment)?;
                Some(Spot { at: moment.at as f64, value, low: value, high: value })
            };
            Line { step: None, spots: samples.with(|samples| samples.iter().filter_map(spot).collect()) }
        })
    };
    let range = Memo::new(move |_| {
        if let Some(past) = past.read().as_ref() {
            // Con menos historial del que se pide, se ve lo que hay.
            let start = |l: &Line| Some(l.spots.first()?.at - l.step? / 2.0);
            let starts = past.lines.values().flatten().filter_map(start);
            let start = starts.fold(f64::INFINITY, f64::min);
            let oldest = past.end - f64::from(past.days) * DAY;
            return (if start.is_finite() { start.max(oldest) } else { oldest }, past.end);
        }
        let end = samples.with(|s| s.last().map_or(0.0, |last| last.at as f64));
        (end - window.get(), end)
    });
    let ticks = Memo::new(move |_| {
        let (start, end) = range.get();
        let offset = |at: f64| -js_sys::Date::new(&(at * 1000.0).into()).get_timezone_offset() * 60.0;
        let (step, ticks) = ticks((start, end), offset);
        ticks.into_iter().map(|at| ((at - start) / (end - start) * 100.0, tick_label(at, step))).collect()
    });
    let frame = Frame { range, ticks, chosen: RwSignal::new(None) };

    let loading = Memo::new(move |_| {
        let past = past.read();
        days.get().is_some_and(|days| {
            let lines = past.as_ref().filter(|past| past.days == days).map(|past| &past.lines);
            lines.is_none_or(|lines| needed.read().iter().any(|field| !lines.contains_key(field)))
        })
    });
    let title = Signal::derive(move || {
        if loading.get() {
            return "Loading…".to_string();
        }
        let past = past.read();
        let Some(past) = past.as_ref() else { return "Total usage".into() };
        let step = past.lines.values().flatten().filter(|l| !l.spots.is_empty()).find_map(|l| l.step);
        step.map_or("No history yet. It's saved every minute.".into(), |step| {
            format!("Average of every {}, lowest and highest", step_name(step))
        })
    });
    let error =
        move || past.with(|p| p.as_ref()?.lines.values().find_map(|line| line.as_ref().err().cloned()));
    let choice = move |label: &'static str, on: Signal<bool>, pick: Callback<()>| {
        view! {
            <button class="bare" aria-pressed=move || on.get().to_string() on:click=move |_| pick.run(())>{label}</button>
        }
    };

    view! {
        <section class="cpu">
            <header>
                <h2>"Processor"</h2>
                <Show when=move || { cores.get() > 1 }>
                    <div class="choice" role="group" aria-label="What to show">
                        {choice("Overall", Signal::derive(move || !by_core.get()), Callback::new(move |()| set_by_core(false)))}
                        {choice("Per core", by_core.into(), Callback::new(move |()| set_by_core(true)))}
                    </div>
                </Show>
                {has_history.then(|| view! {
                    <div class="choice" role="group" aria-label="Time range">
                        {windows.iter().map(|&(secs, name)| choice(
                            name,
                            Signal::derive(move || days.get().is_none() && window.get() == secs),
                            Callback::new(move |()| {
                                window.set(secs);
                                days.set(None);
                            }),
                        )).collect_view()}
                        {DAYS.iter().map(|&(count, name)| choice(
                            name,
                            Signal::derive(move || days.get() == Some(count)),
                            Callback::new(move |()| days.set(Some(count))),
                        )).collect_view()}
                    </div>
                })}
            </header>
            {move || error().map(|message| view! { <p class="form-error" role="alert">{message}</p> })}
            <Trace metric=Metric::new(Kind::Cpu, "Total usage", Some(100.0)) title line=line(Kind::Cpu) frame>
                {move || (shown_cores.get() > 0).then(|| {
                    let lines = (0..shown_cores.get()).map(|i| line(Kind::Core(i))).collect();
                    view! { <Cores lines frame /> }
                })}
            </Trace>
            <div class="metrics">
                {move || metrics.get().into_iter().map(|metric| {
                    let (title, line) = (metric.name.clone(), line(metric.kind));
                    view! { <Trace metric title line frame /> }
                }).collect_view()}
            </div>
        </section>
    }
}

fn line_of(history: History) -> Line {
    let step = f64::from(history.step.unwrap_or_default());
    let spot = |p: siurell_shared::Point| {
        let value = amount(&p.value)?.value;
        let at = js_sys::Date::parse(&p.at) / 1000.0 + step / 2.0;
        Some(Spot { at, value, low: p.min.unwrap_or(value), high: p.max.unwrap_or(value) })
    };
    Line { step: Some(step), spots: history.points.into_iter().filter_map(spot).collect() }
}

fn choose(ev: &ev::PointerEvent, frame: Frame) {
    let Some(target) = ev.current_target() else { return };
    let area = wasm_bindgen::JsCast::unchecked_into::<web_sys::Element>(target).get_bounding_client_rect();
    let (start, end) = frame.range.get_untracked();
    let x = (f64::from(ev.client_x()) - area.left()) / area.width().max(1.0);
    frame.chosen.set(Some(start + x.clamp(0.0, 1.0) * (end - start)));
}

/// Una línea con el valor actual o el del momento señalado. En el historial, también entre qué valores se movió.
#[component]
fn Trace(
    metric: Metric,
    #[prop(into)] title: Signal<String>,
    line: Memo<Line>,
    frame: Frame,
    /// Lo que va entre la línea y las horas.
    #[prop(optional)]
    children: Option<Children>,
) -> impl IntoView {
    let Metric { kind, name, max } = metric;
    let Frame { range, ticks, chosen } = frame;
    let picked = Memo::new(move |_| chosen.get().and_then(|at| line.with(|l| l.near(at))));
    // De un disco interesa lo que ocupa ahora, no su media.
    let filled = matches!(kind, Kind::Disk(_));
    let value = move || match chosen.get() {
        Some(_) => picked.get().map(|spot| spot.value),
        None if filled => line.with(|l| l.spots.last().map(|spot| spot.value)),
        None => line.with(Line::now),
    };
    let peak = Memo::new(move |_| line.with(|l| l.peak(range.get().0)));
    let top = Memo::new(move |_| max.unwrap_or_else(|| nice(peak.get().max(kind.floor()))));
    let paths = Memo::new(move |_| line.with(|line| draw(line, range.get(), top.get())));
    let detail = move || {
        let past = line.with(|l| l.step.is_some());
        if chosen.get().is_some() {
            let spot = picked.get()?;
            let at = line.with(|l| l.moment(spot));
            return Some(if past { format!("{at}, max {}", kind.text(spot.high)) } else { at });
        }
        let value = value()?;
        let peak = kind.text(peak.get());
        Some(match (kind, max) {
            _ if past && !filled => format!("on average, max {peak}"),
            (Kind::Cpu | Kind::Core(_), _) => return None,
            (Kind::Memory | Kind::Swap | Kind::Disk(_), Some(max)) => {
                format!("{:.0}% of {}", value * 100.0 / max.max(1.0), kind.text(max))
            }
            _ => format!("max {peak}"),
        })
    };
    let about = move || value().map(|value| format!("{name}: {}", kind.text(value)));
    let grid = move || {
        let lines = ticks.with(|t| t.iter().map(|(x, _)| format!("M{x:.2} 0V100")).collect::<String>());
        format!("M0 1H100M0 50H100{lines}")
    };
    view! {
        <figure class="trace" class:big=kind == Kind::Cpu>
            <figcaption>
                <span>{title}</span>
                <strong>{move || value().map_or("—".into(), |value| kind.text(value))}</strong>
                <small>{detail}</small>
            </figcaption>
            <div class="chart">
                <div class="chart-scale" aria-hidden="true">
                    <span>{move || kind.text(top.get())}</span>
                    <span>{move || kind.text(top.get() / 2.0)}</span>
                    <span>"0"</span>
                </div>
                <svg viewBox="0 0 100 100" preserveAspectRatio="none" role="img" aria-label=about
                    on:pointermove=move |ev| choose(&ev, frame) on:pointerdown=move |ev| choose(&ev, frame)
                    on:pointerleave=move |_| chosen.set(None)>
                    <path class="chart-grid" d=grid />
                    <path class="trace-band" d=move || paths.with(|p| p.band.clone()) />
                    <path class="trace-area" d=move || paths.with(|p| p.area.clone()) />
                    <path class="trace-line" d=move || paths.with(|p| p.line.clone()) />
                    {move || picked.get().map(|spot| {
                        let (x, y) = place((spot.at, spot.value), range.get(), top.get());
                        view! {
                            <path class="info-cross" d=format!("M{x:.2} 0V100") />
                            <path class="info-dot" d=format!("M{x:.2} {y:.2}h0") />
                        }
                    })}
                </svg>
                {children.map(|children| children())}
                <div class="chart-times" aria-hidden="true">
                    {move || ticks.get().into_iter().filter(|(x, _)| (3.0..=97.0).contains(x)).map(|(x, text)| view! {
                        <span style:left=format!("{x:.2}%")>{text}</span>
                    }).collect_view()}
                </div>
            </div>
        </figure>
    }
}

/// Una fila por núcleo: cuanto más oscuro, más trabajo.
#[component]
fn Cores(lines: Vec<Memo<Line>>, frame: Frame) -> impl IntoView {
    let Frame { range, chosen, .. } = frame;
    let count = lines.len();
    let height = format!("{}rem", count as f64 * if count > 8 { 1.375 } else { 2.0 });
    let values = lines
        .iter()
        .map(|&line| {
            let value = move || match chosen.get() {
                Some(at) => line.with(|l| l.near(at)).map(|spot| spot.value),
                None => line.with(Line::now),
            };
            view! { <span>{move || value().map_or("—".into(), |value| Kind::Cpu.text(value))}</span> }
        })
        .collect_view();
    let paths = Memo::new(move |_| {
        let mut paths = [const { String::new() }; LEVELS.len() + 1];
        for (row, line) in lines.iter().enumerate() {
            line.with(|line| shade(line, range.get(), row, &mut paths));
        }
        paths
    });
    let cross = move || {
        let (start, end) = range.get();
        let x = (chosen.get()? - start) / (end - start).max(1.0) * 100.0;
        Some(view! { <path class="info-cross" d=format!("M{x:.2} 0V{count}") /> })
    };
    view! {
        <p class="cores-key">
            "Each core"
            <span aria-hidden="true">
                "0%"
                <svg viewBox="0 0 10 1" preserveAspectRatio="none">
                    {(0..=LEVELS.len()).map(|level| view! {
                        <path class=format!("heat heat-{level}") d=format!("M{level} 0h1v1h-1z") />
                    }).collect_view()}
                </svg>
                "100%"
            </span>
        </p>
        <div class="cores-names">{(1..=count).map(|i| view! { <span>{i}</span> }).collect_view()}</div>
        <svg class="cores-map" viewBox=format!("0 0 100 {count}") preserveAspectRatio="none" style:height=height
            role="img" aria-label="Usage of each core over time"
            on:pointermove=move |ev| choose(&ev, frame) on:pointerdown=move |ev| choose(&ev, frame)
            on:pointerleave=move |_| chosen.set(None)>
            {(0..=LEVELS.len()).map(|level| view! {
                <path class=format!("heat heat-{level}") d=move || paths.with(|p| p[level].clone()) />
            }).collect_view()}
            {cross}
        </svg>
        <div class="cores-values">{values}</div>
    }
}

/// Añade a cada tono los tramos de un núcleo. Los seguidos del mismo tono van en una sola pieza.
fn shade(line: &Line, (start, end): (f64, f64), row: usize, paths: &mut [String]) {
    let x = |at: f64| ((at - start) / (end - start).max(1.0) * 100.0).clamp(0.0, 100.0);
    let mut pieces: Vec<(f64, f64, usize)> = Vec::new();
    let mut previous = f64::NEG_INFINITY;
    for spot in &line.spots {
        let (from, to) = match line.step {
            Some(step) => (spot.at - step / 2.0, spot.at + step / 2.0),
            // En directo cada muestra cuenta lo que ha pasado desde la anterior.
            None => (if spot.at - previous <= MAX_GAP { previous } else { spot.at }, spot.at),
        };
        previous = spot.at;
        let (from, to) = (x(from), x(to));
        if to <= from {
            continue;
        }
        let level = LEVELS.iter().filter(|limit| spot.value >= **limit).count();
        match pieces.last_mut() {
            Some(last) if last.2 == level && from - last.1 < 0.001 => last.1 = to,
            _ => pieces.push((from, to, level)),
        }
    }
    for (from, to, level) in pieces {
        paths[level] += &format!("M{from:.2} {row}.05H{to:.2}V{row}.95H{from:.2}Z");
    }
}

fn place((at, value): (f64, f64), (start, end): (f64, f64), top: f64) -> (f64, f64) {
    (
        (at - start) / (end - start).max(1.0) * 100.0,
        99.0 - (value / top.max(f64::MIN_POSITIVE)).clamp(0.0, 1.0) * 98.0,
    )
}

#[derive(Default, PartialEq)]
struct Paths {
    line: String,
    /// Lo que queda debajo de la línea.
    area: String,
    /// Entre lo más bajo y lo más alto. Solo en el historial.
    band: String,
}

/// Lo anterior al principio no se dibuja, y donde faltan datos la línea se corta.
fn draw(line: &Line, range: (f64, f64), top: f64) -> Paths {
    let visible: Vec<_> = line.spots.iter().filter(|s| s.at >= range.0).collect();
    let max_gap = line.step.map_or(MAX_GAP, |step| step * 1.5);
    let mut paths = Paths::default();
    for piece in visible.chunk_by(|a, b| b.at - a.at <= max_gap) {
        let trace = |value: fn(&Spot) -> f64| {
            piece
                .iter()
                .map(move |s| place((s.at, value(s)), range, top))
                .map(|(x, y)| format!("{x:.2} {y:.2}"))
        };
        let path = trace(|s| s.value).collect::<Vec<_>>().join("L");
        // Un punto suelto también se ve: `h0` con la punta redonda.
        paths.line += &format!("M{path}h0");
        if let [first, .., last] = piece {
            let x = |spot: &Spot| place((spot.at, 0.0), range, top).0;
            paths.area += &format!("M{:.2} 100L{path}L{:.2} 100Z", x(first), x(last));
            if line.step.is_some() {
                let edge: Vec<_> = trace(|s| s.high).chain(trace(|s| s.low).rev()).collect();
                paths.band += &format!("M{}Z", edge.join("L"));
            }
        }
    }
    paths
}

/// Cada cuánto va una marca del eje, y dónde: en horas redondas del reloj de quien mira.
fn ticks((start, end): (f64, f64), offset: impl Fn(f64) -> f64) -> (f64, Vec<f64>) {
    const STEPS: [f64; 10] =
        [30.0, 120.0, 600.0, 1800.0, 3600.0, 10_800.0, 14_400.0, 43_200.0, DAY, 2.0 * DAY];
    let step = STEPS.into_iter().find(|step| (end - start) / step <= 7.0).unwrap_or(2.0 * DAY);
    if end <= start {
        return (step, Vec::new());
    }
    let first = ((start + offset(start)) / step).ceil() as i64;
    let at = |i: i64| i as f64 * step - offset(i as f64 * step);
    (step, (first..).map(at).take_while(|at| *at <= end).collect())
}

fn tick_label(at: f64, step: f64) -> String {
    const WEEK: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let date = js_sys::Date::new(&(at * 1000.0).into());
    let (hours, minutes) = (date.get_hours(), date.get_minutes());
    if step >= DAY || (hours, minutes) == (0, 0) && step >= 3600.0 {
        let day = WEEK.get(date.get_day() as usize).copied().unwrap_or_default();
        return format!("{day} {}", date.get_date());
    }
    if step < 60.0 {
        return format!("{hours:02}:{minutes:02}:{:02}", date.get_seconds());
    }
    format!("{hours:02}:{minutes:02}")
}

fn step_name(step: f64) -> String {
    match step as u32 {
        ..=60 => "minute".into(),
        1800 => "half hour".into(),
        3600.. => "hour".into(),
        secs => format!("{} minutes", secs / 60),
    }
}

/// Un número redondo desde el que cabe `value`.
fn nice(value: f64) -> f64 {
    let unit = 10f64.powf(value.log10().floor());
    [1.0, 2.0, 4.0, 6.0, 8.0].into_iter().map(|n| n * unit).find(|top| *top >= value).unwrap_or(10.0 * unit)
}

fn scaled(value: f64, step: f64, units: &[&str]) -> String {
    let mut value = value;
    let mut units = units.iter();
    let mut unit = units.next().copied().unwrap_or_default();
    for next in units {
        if value.abs() < step {
            break;
        }
        value /= step;
        unit = next;
    }
    let digits = if value.abs() < 100.0 && value.fract() != 0.0 { 1 } else { 0 };
    format!("{value:.digits$} {unit}")
}

fn size(kib: f64) -> String {
    scaled(kib, 1024.0, &["KiB", "MiB", "GiB", "TiB"])
}

fn speed(bytes: f64) -> String {
    scaled(bytes, 1000.0, &["B/s", "KB/s", "MB/s", "GB/s"])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unidades() {
        for (kib, text) in
            [(0.0, "0 KiB"), (512.0, "512 KiB"), (503_888.0, "492 MiB"), (32_593_756.0, "31.1 GiB")]
        {
            assert_eq!(size(kib), text);
        }
        assert_eq!((speed(13_559.0), speed(1e9)), ("13.6 KB/s".into(), "1 GB/s".into()));
        assert_eq!((Kind::Load.text(0.25999), Kind::Temp.text(48.4)), ("0.26".into(), "48 °C".into()));
    }

    /// Cada medida se lee del directo y del historial en el mismo sitio.
    #[test]
    fn el_directo_y_el_historial_coinciden() {
        let report = siurell_shared::MachineReport {
            cpu: 1.0,
            cores: vec![2.0, 3.0],
            mem_used_kib: 4,
            swap_used_kib: 5,
            temp_c: Some(6.0),
            load: Some(7.0),
            net_rx: Some(8.0),
            net_tx: Some(9.0),
            disks: vec![siurell_shared::Disk { used_kib: 10, ..Default::default() }],
            ..Default::default()
        };
        let (json, now) = (serde_json::to_value(&report).unwrap(), Moment::new(0, &report));
        let kinds = [Kind::Cpu, Kind::Core(1), Kind::Memory, Kind::Swap, Kind::Temp, Kind::Load];
        for kind in kinds.into_iter().chain([Kind::Download, Kind::Upload, Kind::Disk(0)]) {
            let field = kind.field();
            assert_eq!(json.pointer(&field).and_then(|v| v.as_f64()), kind.read(&now), "{field}");
        }
    }

    fn line(step: Option<f64>, spots: &[(f64, f64)]) -> Line {
        let spot = |&(at, value): &(f64, f64)| Spot { at, value, low: value - 1.0, high: value + 1.0 };
        Line { step, spots: spots.iter().map(spot).collect() }
    }

    #[test]
    fn la_linea_se_corta_en_los_huecos() {
        let mut points = line(None, &[(-5.0, 1.0), (0.0, 0.0), (50.0, 100.0), (200.0, 50.0)]);
        let paths = draw(&points, (0.0, 200.0), 100.0);
        assert_eq!(paths.line, "M0.00 99.00L25.00 1.00h0M100.00 50.00h0");
        assert_eq!(paths.area, "M0.00 100L0.00 99.00L25.00 1.00L25.00 100Z");
        assert_eq!(paths.band, "");
        points.step = Some(100.0);
        let paths = draw(&points, (0.0, 200.0), 100.0);
        assert_eq!(paths.line.matches('M').count(), 1);
        assert_eq!(paths.band.matches('L').count(), 5);
        assert!(draw(&Line::default(), (0.0, 1.0), 100.0) == Paths::default());
    }

    #[test]
    fn lo_senalado_y_lo_que_se_ve_sin_senalar() {
        let mut points = line(None, &[(0.0, 10.0), (60.0, 30.0)]);
        assert_eq!((points.now(), points.near(50.0).map(|s| s.value)), (Some(30.0), Some(30.0)));
        assert_eq!(points.near(500.0), None);
        points.step = Some(60.0);
        assert_eq!((points.now(), points.peak(0.0)), (Some(20.0), 31.0));
        assert_eq!(Line::default().now(), None);
    }

    #[test]
    fn cada_nucleo_en_su_tono() {
        let mut paths = vec![String::new(); LEVELS.len() + 1];
        shade(&line(Some(10.0), &[(5.0, 1.0), (15.0, 0.0), (25.0, 100.0)]), (0.0, 40.0), 2, &mut paths);
        assert_eq!(paths[0], "M0.00 2.05H50.00V2.95H0.00Z");
        assert_eq!(paths[9], "M50.00 2.05H75.00V2.95H50.00Z");
        assert!(paths[1..9].iter().all(String::is_empty));
    }

    #[test]
    fn marcas_en_horas_redondas() {
        let summer = |_: f64| 7200.0;
        assert_eq!(ticks((0.0, 14.0 * DAY), summer).0, 2.0 * DAY);
        assert_eq!(
            ticks((0.0, DAY), summer),
            (14_400.0, [2, 6, 10, 14, 18, 22].map(|h| h as f64 * 3600.0).to_vec())
        );
        assert!(ticks((5.0, 5.0), summer).1.is_empty());
        assert_eq!([0.3, 1.0, 2.94, 9.0, 13_000.0].map(nice), [0.4, 1.0, 4.0, 10.0, 20_000.0]);
    }
}
