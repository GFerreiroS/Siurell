//! Barras con el tiempo que ha funcionado un servicio.
use leptos::prelude::*;
use siurell_shared::Uptime;

/// `99.98%`. Una caída, por corta que sea, nunca se redondea al 100 %.
pub fn percent(part: f64) -> String {
    if part >= 1.0 {
        return "100%".into();
    }
    let text = format!("{:.2}", (part * 10_000.0).floor() / 100.0);
    format!("{}%", text.trim_end_matches('0').trim_end_matches('.'))
}

/// Una rayita por tramo, la última es ahora. Decorativa: el porcentaje va escrito al lado.
#[component]
pub fn UptimeBar(parts: Vec<Option<f64>>, unit: &'static str) -> impl IntoView {
    let count = parts.len();
    let marks = parts.into_iter().enumerate().map(|(i, part)| {
        let class = match part {
            None => "",
            Some(part) if part >= 1.0 => "ok",
            Some(part) if part >= 0.9 => "warn",
            Some(_) => "bad",
        };
        let when = match count - 1 - i {
            0 => format!("This {unit}"),
            1 => format!("1 {unit} ago"),
            n => format!("{n} {unit}s ago"),
        };
        let title = format!("{when}: {}", part.map_or("not watched yet".into(), percent));
        view! { <i class=class title=title></i> }
    });
    view! { <span class="uptime-bar" aria-hidden="true">{marks.collect_view()}</span> }
}

/// Las dos barras de la ficha.
#[component]
pub fn UptimePanel(uptime: Uptime) -> impl IntoView {
    let row = |name: &'static str, total: Option<f64>, parts: Vec<Option<f64>>, unit: &'static str| {
        view! {
            <p><span>{name}</span><b>{total.map(percent)}</b></p>
            <UptimeBar parts unit />
        }
    };
    let new = uptime.days.iter().any(Option::is_none);
    view! {
        <section class="uptime" aria-label="Uptime">
            {row("Up in the last 24 hours", uptime.day, uptime.hours, "hour")}
            {row("Up in the last 30 days", uptime.month, uptime.days, "day")}
            {new.then(|| view! { <p class="note">"Gray: it wasn't being watched yet."</p> })}
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn una_caida_corta_se_nota() {
        for (part, text) in [(1.0, "100%"), (0.99999, "99.99%"), (0.995, "99.5%"), (0.5, "50%"), (0.0, "0%")]
        {
            assert_eq!(percent(part), text);
        }
    }
}
