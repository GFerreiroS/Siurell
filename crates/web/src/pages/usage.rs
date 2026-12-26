//! Uso de una máquina de un vistazo: el dibujo de cada tema y los porcentajes.
use leptos::prelude::*;
use siurell_shared::{MachineSummary, theme};

use crate::look::use_look;

/// De fuera adentro: procesador, memoria y disco. Es decorativo: los números están en `Usage`.
#[component]
pub fn Gauge(machine: MachineSummary) -> impl IntoView {
    let look = use_look();
    let kind = Memo::new(move |_| look.with(|look| look.gauge()));
    move || draw(kind.get(), machine)
}

pub fn draw(kind: theme::Gauge, machine: MachineSummary) -> AnyView {
    use theme::Gauge::{Blocks, Columns, Console, Dial, Leds, Orbs, Pie, Rings, Whistles};
    let on = |value: Option<u8>| value.filter(|_| machine.online).map(|value| value.min(100));
    let parts = [("g-cpu", on(machine.cpu)), ("g-ram", on(machine.memory)), ("g-disk", on(machine.disk))];
    let class = match kind {
        Rings => return rings(parts),
        Dial => return dial(parts),
        Whistles => return whistles(parts),
        Orbs => "gauge gauge-orbs",
        Console => "gauge gauge-console",
        Leds => "gauge gauge-leds",
        Columns => "gauge gauge-columns",
        Pie => "gauge gauge-pie",
        Blocks => "gauge gauge-blocks",
    };
    let parts = parts.map(|(name, value)| {
        view! { <span class=name style=("--value", format!("{}%", value.unwrap_or(0)))><i></i></span> }
    });
    view! { <span class=class aria-hidden="true">{parts.collect_view()}</span> }.into_any()
}

type Parts = [(&'static str, Option<u8>); 3];

fn rings(parts: Parts) -> AnyView {
    let circles = parts.into_iter().zip([33, 24, 15]).map(|((name, value), radius)| {
        view! {
            <circle class=format!("track {name}") cx="37" cy="37" r=radius />
            {value.map(|value| view! {
                // Sin un mínimo, un 0 % con punta redonda no se vería.
                <circle class=name cx="37" cy="37" r=radius pathLength="100"
                    stroke-dasharray=format!("{} 100", value.max(1)) />
            })}
        }
    });
    view! { <svg class="gauge gauge-rings" viewBox="0 0 74 74" aria-hidden="true">{circles.collect_view()}</svg> }
        .into_any()
}

/// Un reloj grabado: la aguja larga es el procesador, la ancha la memoria y la corta el disco.
fn dial(parts: Parts) -> AnyView {
    let ticks = (0..=20).map(|i| {
        let long = i % 5 == 0;
        view! { <line x1="37" x2="37" y1="3" y2=if long { "10" } else { "6.5" } class:long=long transform=format!("rotate({} 37 40)", turn(i * 5)) /> }
    });
    let hands = parts.into_iter().zip([13, 20, 27]).filter_map(|((name, value), end)| {
        let turn = format!("{}deg", turn(value?));
        Some(view! { <line class=name x1="37" x2="37" y1="40" y2=end style=("--turn", turn) /> })
    });
    view! {
        <svg class="gauge gauge-dial" viewBox="0 0 74 74" aria-hidden="true">
            <g>{ticks.collect_view()}</g>{hands.collect_view()}<circle cx="37" cy="40" r="3" />
        </svg>
    }
    .into_any()
}

/// Tres siurells que se pintan desde los pies: quien monta es el procesador; su bestia, la memoria; y la señora, el
/// disco.
fn whistles(parts: Parts) -> AnyView {
    const RIDER: &str = "M9 15C9 12 13 12 14 9C15 3 25 3 26 9C27 12 31 12 31 15C31 18 26 18 25 18C25 22 27 23 28 27L31 50H35V56H5V50H9L12 27C13 23 15 22 15 18C14 18 9 18 9 15Z";
    const BEAST: &str = "M12 6L15 14L18 6L21 15C23 18 22 24 21 27H31C38 27 38 34 36 41L33 37V50H36V56H5V50H8V27L2 25C0 22 3 18 7 17C9 16 10 15 10 13Z";
    const LADY: &str = "M20 3C25 3 28 7 27 12C26 15 25 16 24 17C29 18 31 22 34 27C35 30 31 32 29 29L27 27C28 35 34 44 36 50V56H4V50C6 44 12 35 13 27L11 29C9 32 5 30 6 27C9 22 11 18 16 17C15 16 14 15 13 12C12 7 15 3 20 3Z";
    let figures = parts.into_iter().zip([RIDER, BEAST, LADY]).map(|((name, value), body)| {
        view! {
            <svg class=name viewBox="0 0 40 60" style=("--value", format!("{}%", value.unwrap_or(0)))>
                <path class="clay" d=body /><path class="paint" d=body /><path class="edge" d=body />
                <path class="dots" d="M17 32L19 37M22 32L24 37M17 42L19 47M22 42L24 47" />
            </svg>
        }
    });
    view! { <span class="gauge gauge-whistles" aria-hidden="true">{figures.collect_view()}</span> }.into_any()
}

/// De 0 a 100, los grados desde arriba: tres cuartos de vuelta.
fn turn(value: u8) -> i32 {
    i32::from(value) * 27 / 10 - 135
}

#[component]
pub fn Usage(machine: MachineSummary) -> impl IntoView {
    if !machine.online {
        return view! { <p class="usage lost">"No signal"</p> }.into_any();
    }
    let lines = [("CPU", machine.cpu), ("RAM", machine.memory), ("Disk", machine.disk)];
    let lines = lines
        .into_iter()
        .filter_map(|(name, value)| {
            let text = format!("{}%", value?);
            // Algún tema lo dibuja como una barra.
            Some(view! { <span class=format!("use-{}", name.to_lowercase()) style=("--value", text.clone())>{name}" "<b>{text.clone()}</b>" "</span> })
        });
    view! { <p class="usage">{lines.collect_view()}</p> }.into_any()
}
