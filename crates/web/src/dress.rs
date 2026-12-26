//! De un tema propio a CSS. Va después de las hojas de los temas y con un selector más preciso, así que gana.
use std::fmt::Write;

use siurell_shared::{OwnTheme, Theme, theme::*};

use crate::look::ink_on;

/// Todo cuelga de aquí. Los temas de fábrica usan, como mucho, dos atributos.
const ROOT: &str = ":root[data-own][data-theme][data-mode]";
const CARD: &str = ":is(.card, .page :not(.cards) > .home-part .group, .cards .group > li, .hosts-item, .settings-section, .github-card, .trace, .api-list, .activity-part ul, .versions table, .page dl:not(.home-facts), .info-tile, .info-wide)";
const BUTTON: &str = ":is(button, .button):not(.bare, .day, .home-open, .swatch, .theme-option, .topbar *, .menu *, .chooser-list *, .choice *, .launcher *, .coming *, .day-events *, .home-part h2 *, .places *, .grip *)";
const FIELD: &str = ":is(input:not([type=\"checkbox\"], [type=\"radio\"], [type=\"color\"], [type=\"file\"]), select, textarea):not(.palette *, .note-card *)";
const WINDOW: &str = ":is(dialog, .menu)";
const TITLE: &str = ":is(h1, h2, h3, .side-title, .clock, .panel-title)";
const HOVER: &str = ":is(.launcher li > a, .hosts-item, .github-card, .cards .group > li, .theme-option)";

/// Los colores que se ven en este tema con el modo que toca.
pub fn colors(own: &OwnTheme, dark: bool) -> &std::collections::BTreeMap<Color, String> {
    if own.base.always_dark().unwrap_or(dark) { &own.style.dark } else { &own.style.light }
}

pub fn css(own: &OwnTheme, dark: bool) -> String {
    let style = &own.style;
    let colors = colors(own, dark);
    let mut out = Sheet(String::new());
    let mut vars = String::new();
    for (color, value) in colors {
        let extra = match color {
            Color::Bg => format!("--bg: {value}; --on-bg: {};", ink_on(value)),
            Color::Bg2 => format!("--bg2: {value};"),
            Color::Raised => format!(
                "--raised: {value}; --frame: {value}e6; --panel: {value}f0; --solid: {value}; --slot: {value}; --loud: {value}; --loud-ink: var(--ink); --face: color-mix(in srgb, {value} 86%, var(--ink)); --selected: {value};"
            ),
            Color::Ink => format!(
                "--ink: {value}; --fill: {value}17; --fill-strong: {value}2e; --halo: 0 0 3px {};",
                // Lo contrario de la letra.
                ink_on(value)
            ),
            Color::Soft => format!("--soft: {value};"),
            Color::Line => format!("--line: {value};"),
            Color::Accent => format!("--accent: {value}; --on-accent: {};", ink_on(value)),
            Color::Good => format!("--live: {value}; --good-text: {value};"),
            Color::Warn => format!("--warn: {value}; --on-warn: {};", ink_on(value)),
            Color::Cpu => format!("--cpu: {value};"),
            Color::Ram => format!("--ram: {value};"),
            Color::Disk => format!("--disk: {value};"),
            // Estos van en su pieza.
            Color::Menu
            | Color::MenuInk
            | Color::Button
            | Color::ButtonInk
            | Color::Field
            | Color::Window
            | Color::Icon => continue,
        };
        vars.push_str(&extra);
    }
    let letters = &style.letters;
    let percent = |value: u8| f64::from(value) / 100.0;
    if let Some(size) = letters.size {
        let _ = write!(vars, "--size: {};", percent(size));
    }
    if let Some(size) = style.icon_size {
        let _ = write!(vars, "--icon-size: {};", percent(size));
    }
    let motion = &style.motion;
    for (name, enter) in [("--enter", motion.enter), ("--enter-icons", motion.icons)] {
        if let Some(enter) = enter {
            let _ = write!(vars, "{name}: {};", keyframes(enter));
        }
    }
    if let Some(feel) = motion.feel {
        let _ = write!(vars, "--feel: {};", easing(feel));
    }
    if let Some(time) = motion.time {
        let _ = write!(vars, "--time: {time}ms;");
    }
    if let Some(step) = motion.step {
        let _ = write!(vars, "--step: {step}ms;");
    }
    out.rule("", &vars);

    backdrop(own, dark, &mut out);
    if let Some(font) = letters.font {
        out.rule(" body", &format!("font-family: {};", family(font)));
    }
    let mut titles = String::new();
    if let Some(font) = letters.titles {
        let _ = write!(titles, "font-family: {};", family(font));
    }
    if let Some(weight) = letters.weight {
        let _ = write!(titles, "font-weight: {weight};");
    }
    if let Some(case) = letters.case {
        let case = match case {
            Case::Normal => "none",
            Case::Lower => "lowercase",
            Case::Upper => "uppercase",
        };
        let _ = write!(titles, "text-transform: {case};");
    }
    out.rule(&format!(" {TITLE}"), &titles);

    if own.base == Theme::Siurell && style.menu.is_some() {
        // Fuera la cuerda y los banderines.
        out.wide(" .topbar", "background: var(--raised);");
        out.wide(" .topbar > :is(a, button)", "background: none; color: var(--ink); clip-path: none;");
    }
    if own.base == Theme::Brutal && style.menu.is_some() {
        // Su columna lleva una raya a la derecha, y los botones la suya.
        out.wide(" .topbar, & .topbar > :is(a, button)", "border: 0;");
    }
    let color = |color: Color| colors.get(&color).map(String::as_str);
    for part in Part::ALL {
        let shape = style.shapes.get(part).cloned().unwrap_or_default();
        let (select, fill, ink, default) = match part {
            // Los demás ya usan `--raised`, y en alguno hay tarjetas sin fondo a propósito. Papel no tiene ninguno.
            Part::Card => {
                (CARD, color(Color::Raised).filter(|_| own.base == Theme::Paper), None, "var(--raised)")
            }
            Part::Menu => (".topbar", color(Color::Menu), color(Color::MenuInk), "var(--raised)"),
            Part::Button => (BUTTON, None, None, "var(--fill)"),
            Part::Field => (FIELD, color(Color::Field), None, "var(--fill)"),
            Part::Window => (WINDOW, color(Color::Window), None, "var(--raised)"),
            Part::Icon => (".service-icon", color(Color::Icon), None, "var(--tint)"),
        };
        let mut face = String::new();
        let solid = shape.solid.filter(|_| *part != Part::Button);
        if fill.is_some() || solid.is_some() {
            let fill = fill.unwrap_or(default);
            let solid = solid.unwrap_or(100);
            // El tiempo lleva el color del cielo.
            let target =
                if *part == Part::Card { format!(" {CARD}:not(.weather)") } else { format!(" {select}") };
            out.rule(&target, &format!("background: color-mix(in srgb, {fill} {solid}%, transparent);"));
        }
        if let Some(blur) = shape.blur {
            let _ = write!(face, "-webkit-backdrop-filter: blur({blur}px); backdrop-filter: blur({blur}px);");
        }
        if let Some(border) = shape.border {
            let _ = write!(face, "border: {border}px solid var(--line);");
        }
        if let Some(shadow) = shape.shadow {
            let _ = write!(face, "box-shadow: {};", shadow_css(shadow));
        }
        if let Some(ink) = ink {
            let _ = write!(face, "color: {ink};");
        }
        if *part == Part::Menu {
            // En el teléfono ocupa todo el ancho, abajo.
            let _ = write!(face, "{}", radius(shape.radius));
            out.wide(&format!(" {select}"), &face);
            if let Some(ink) = ink {
                out.rule(" .topbar", &format!("--menu-ink: {ink};"));
                out.rule(" .topbar :is(a, button, .icon)", &format!("color: {ink};"));
            }
            if let Some(corner) = shape.radius {
                let corner = corner.saturating_sub(4);
                out.wide(" .topbar :is(a, button)", &format!("border-radius: {corner}px !important;"));
            }
        } else {
            face.push_str(&radius(shape.radius));
            out.rule(&format!(" {select}"), &face);
        }
    }
    let mut quiet = String::new();
    if let Some(fill) = color(Color::Button) {
        let _ = write!(quiet, "background: {fill};");
    }
    if let Some(ink) = color(Color::ButtonInk) {
        let _ = write!(quiet, "color: {ink};");
    }
    out.rule(&format!(" {BUTTON}.quiet:not(.danger)"), &quiet);
    if let Some(shape) = style.icon_shape {
        out.rule(
            " .service-icon",
            match shape {
                IconShape::Soft => "border-radius: 26% !important; overflow: hidden;",
                IconShape::Round => "border-radius: 50% !important; overflow: hidden;",
                IconShape::Square => "border-radius: 0 !important;",
                IconShape::Bare => "background: none; box-shadow: none; border: 0; padding: 0;",
            },
        );
        if shape == IconShape::Bare {
            out.rule(
                " .service-icon:not(.picture)",
                "color: color-mix(in srgb, var(--tint) 70%, var(--ink));",
            );
        }
    }

    if let Some(menu) = style.menu {
        place_menu(menu, &mut out);
    }
    if let Some((edge, align)) = style.toasts.or(style.menu.map(|_| (Edge::Bottom, Align::Center))) {
        toasts(edge, align, style.menu, &mut out);
    }
    if let Some(gap) = style.gap {
        out.rule(" .start", &format!("--gap: {gap}px;"));
    }
    if let Some(width) = style.width {
        out.rule(" main, & main:has(.start)", &format!("max-width: {width}rem; margin-inline: auto;"));
    }
    if let Some(titles) = style.titles {
        panel_titles(titles, &mut out);
    }
    if let Some(enter) = motion.windows {
        let closed = match enter {
            Enter::None | Enter::Fade | Enter::Blur => "none",
            Enter::Pop => "scale(0.7)",
            Enter::Zoom => "scale(1.25)",
            Enter::Rise => "translateY(4rem)",
            Enter::Drop => "translateY(-4rem)",
            Enter::Left => "translateX(-6rem)",
            Enter::Right => "translateX(6rem)",
            Enter::Flip => "perspective(60rem) rotateX(-70deg)",
            Enter::Unfold => "scaleY(0.05)",
            Enter::Swing => "translateY(-2rem) rotate(-9deg)",
        };
        let time = if enter == Enter::None { "0.01s" } else { "var(--time, 0.4s)" };
        out.wide(
            " dialog",
            &format!(
                "--closed: {closed}; transition: transform {time} var(--feel, var(--spring)), opacity calc({time} * 0.6), overlay {time} allow-discrete, display {time} allow-discrete;"
            ),
        );
    }
    if let Some(hover) = motion.hover {
        out.rule(" .launcher a:hover .service-icon", "transform: none;");
        out.rule(
            &format!(" {HOVER}"),
            "transition: translate 0.25s var(--feel, var(--ease)), scale 0.25s var(--feel, var(--ease)), rotate 0.25s var(--feel, var(--ease)), box-shadow 0.25s;",
        );
        out.rule(
            &format!(" {HOVER}:hover"),
            match hover {
                Hover::None => "",
                Hover::Lift => "translate: 0 -5px;",
                Hover::Grow => "scale: 1.05;",
                Hover::Tilt => "rotate: -2deg; scale: 1.02;",
                Hover::Glow => "box-shadow: 0 0 1.4rem color-mix(in srgb, var(--accent) 65%, transparent);",
                Hover::Shake => "animation: shake 0.4s;",
            },
        );
    }
    out.0
}

struct Sheet(String);

impl Sheet {
    fn rule(&mut self, select: &str, body: &str) {
        if !body.is_empty() {
            // Varios selectores: cada uno cuelga de la raíz.
            let select = select.replace('&', ROOT);
            let _ = writeln!(self.0, "{ROOT}{select} {{ {body} }}");
        }
    }

    /// Fuera del teléfono.
    fn wide(&mut self, select: &str, body: &str) {
        if !body.is_empty() {
            self.0.push_str("@media (min-width: 45.01rem) { ");
            self.rule(select, body);
            self.0.push_str("}\n");
        }
    }
}

fn radius(radius: Option<u8>) -> String {
    radius.map(|radius| format!("border-radius: {radius}px !important;")).unwrap_or_default()
}

pub fn family(font: Font) -> &'static str {
    match font {
        Font::System => "-apple-system, BlinkMacSystemFont, system-ui, sans-serif",
        Font::Condensed => "\"Fira Sans Condensed\", \"Arial Narrow\", sans-serif",
        Font::Mono => "\"JetBrains Mono\", ui-monospace, monospace",
        Font::Book => "Literata, Georgia, serif",
        Font::Classic => "Tahoma, \"MS Sans Serif\", Arimo, \"Liberation Sans\", Arial, sans-serif",
        Font::Rounded => {
            "ui-rounded, \"SF Pro Rounded\", \"Arial Rounded MT Bold\", Nunito, Quicksand, system-ui, sans-serif"
        }
        Font::Wide => "Archivo, \"Arial Black\", system-ui, sans-serif",
        Font::Serif => "Georgia, \"Times New Roman\", \"Liberation Serif\", serif",
        Font::Poster => {
            "Impact, Haettenschweiler, \"Arial Narrow Bold\", \"Fira Sans Condensed\", sans-serif"
        }
        Font::Hand => {
            "\"Segoe Print\", \"Bradley Hand\", \"Marker Felt\", \"Comic Neue\", \"Comic Sans MS\", cursive"
        }
    }
}

pub fn keyframes(enter: Enter) -> &'static str {
    match enter {
        Enter::None => "none",
        Enter::Fade => "enter-fade",
        Enter::Pop => "enter-pop",
        Enter::Zoom => "enter-zoom",
        Enter::Rise => "enter-rise",
        Enter::Drop => "enter-drop",
        Enter::Left => "enter-left",
        Enter::Right => "enter-right",
        Enter::Flip => "enter-flip",
        Enter::Blur => "enter-blur",
        Enter::Unfold => "enter-unfold",
        Enter::Swing => "enter-swing",
    }
}

fn easing(feel: Feel) -> &'static str {
    match feel {
        Feel::Soft => "cubic-bezier(0.22, 1, 0.36, 1)",
        Feel::Snappy => "cubic-bezier(0.2, 0, 0, 1)",
        Feel::Bouncy => "linear(0, 0.45 10%, 1.02 22%, 1.17 31%, 1.1 42%, 0.98 56%, 0.96 64%, 1.01 82%, 1)",
        Feel::Steady => "linear",
        Feel::Steps => "steps(6)",
    }
}

fn shadow_css(shadow: Shadow) -> &'static str {
    match shadow {
        Shadow::None => "none",
        Shadow::Soft => "0 0.3rem 1.2rem #00000026",
        Shadow::Deep => "0 1rem 2.6rem #0000006b",
        Shadow::Hard => "0.35rem 0.35rem 0 var(--ink)",
        Shadow::Glow => "0 0 1.3rem color-mix(in srgb, var(--accent) 55%, transparent)",
        Shadow::Raised => "inset 2px 2px #ffffffa6, inset -2px -2px #00000073",
        Shadow::Sunken => "inset 2px 2px #00000073, inset -2px -2px #ffffffa6",
    }
}

fn backdrop(own: &OwnTheme, dark: bool, out: &mut Sheet) {
    let back = &own.style.back;
    if let Some(veil) = back.veil {
        out.rule("", &format!("--veil: {veil}%;"));
    }
    let Some(kind) = back.kind else { return };
    if !colors(own, dark).contains_key(&Color::Bg2) {
        out.rule("", "--bg2: color-mix(in srgb, var(--bg) 82%, var(--ink));");
    }
    let angle = back.angle.unwrap_or(160);
    let image = match kind {
        Back::Plain => "var(--bg)".into(),
        Back::Gradient => format!("linear-gradient({angle}deg, var(--bg), var(--bg2)) fixed var(--bg)"),
        Back::Dots => "radial-gradient(circle, var(--bg2) 2px, #0000 2.5px) 0 0 / 22px 22px var(--bg)".into(),
        Back::Grid => "linear-gradient(var(--bg2) 1px, #0000 1px) 0 0 / 28px 28px, linear-gradient(90deg, var(--bg2) 1px, #0000 1px) 0 0 / 28px 28px var(--bg)".into(),
        Back::Stripes => {
            format!("repeating-linear-gradient({angle}deg, var(--bg) 0 18px, var(--bg2) 18px 36px) fixed")
        }
        Back::Picture => {
            "linear-gradient(color-mix(in srgb, var(--bg) var(--veil, 40%), transparent) 0 0), var(--wallpaper, var(--art, none)) center / cover fixed var(--bg)".into()
        }
    };
    out.rule(" body", &format!("background: {image};"));
}

/// Lo que ocupa el menú en su lado, en rem.
fn thickness(menu: Menu) -> f64 {
    let bar = match (menu.edge, menu.labels) {
        (Edge::Top | Edge::Bottom, _) => 3.0,
        (_, Labels::Icons) => 3.6,
        _ => 11.0,
    };
    if menu.floating { bar + 0.75 } else { bar }
}

fn edge_name(edge: Edge) -> &'static str {
    match edge {
        Edge::Top => "top",
        Edge::Bottom => "bottom",
        Edge::Left => "left",
        Edge::Right => "right",
    }
}

fn place_menu(menu: Menu, out: &mut Sheet) {
    let row = matches!(menu.edge, Edge::Top | Edge::Bottom);
    let size = thickness(menu);
    let away = if menu.floating { "0.75rem" } else { "0" };
    // El lápiz de Home va en la punta del menú, y el menú le deja sitio.
    let (inset, translate) = match (menu.edge, menu.floating, menu.align) {
        (Edge::Top, false, _) => ("0 0 auto".into(), "none"),
        (Edge::Bottom, false, _) => ("auto 0 0".into(), "none"),
        (Edge::Left, false, _) => ("0 auto 0 0".into(), "none"),
        (Edge::Right, false, _) => ("0 0 0 auto".into(), "none"),
        (edge, true, align) => {
            let (start, end, middle) = match align {
                Align::Start => ("1.25rem", "auto", "0"),
                Align::Center => ("50%", "auto", "-50%"),
                Align::End => ("auto", "3.6rem", "0"),
            };
            match edge {
                Edge::Top => {
                    (format!("{away} {end} auto {start}"), if middle == "0" { "none" } else { "-50% 0" })
                }
                Edge::Bottom => {
                    (format!("auto {end} {away} {start}"), if middle == "0" { "none" } else { "-50% 0" })
                }
                Edge::Left => {
                    (format!("{start} auto {end} {away}"), if middle == "0" { "none" } else { "0 -50%" })
                }
                Edge::Right => {
                    (format!("{start} {away} {end} auto"), if middle == "0" { "none" } else { "0 -50%" })
                }
            }
        }
    };
    let justify = match menu.align {
        Align::Start => "start",
        Align::Center => "center",
        Align::End => "end",
    };
    let (direction, padding) = match (row, menu.floating) {
        (true, true) => ("row", "0.25rem"),
        (true, false) => ("row", "0.25rem 3.6rem 0.25rem 0.6rem"),
        (false, true) => ("column", "0.35rem"),
        (false, false) => ("column", "0.6rem 0.35rem 3.6rem"),
    };
    let width = match (row, menu.floating) {
        (true, true) => "fit-content".into(),
        (true, false) => "auto".into(),
        (false, _) => format!("{}rem", size - if menu.floating { 0.75 } else { 0.0 }),
    };
    out.wide(
        " .topbar",
        &format!(
            "position: fixed; inset: {inset}; translate: {translate}; flex-direction: {direction}; align-items: stretch; justify-content: {justify}; gap: 0.2rem; width: {width}; height: fit-content; margin: 0; padding: {padding};"
        ),
    );
    if row && !menu.floating {
        out.wide(" .topbar", "border-radius: 0;");
    }
    if !row {
        // En vertical, la píldora de Cupertino sería un huevo.
        out.wide(
            " .topbar",
            if menu.floating { "border-radius: 1.1rem;" } else { "height: auto; border-radius: 0;" },
        );
        out.wide(" .topbar > :is(a, button)", "border-radius: 0.7rem;");
    }
    out.wide(" .topbar::before, & .topbar > button::before, & .topbar a::before", "display: none;");
    let line = if row { "center" } else { "start" };
    out.wide(
        " .topbar > :is(a, button)",
        &format!(
            "flex: none; flex-direction: row; justify-content: {line}; gap: 0.5rem; width: auto; min-width: 0; height: auto; min-height: 2.35rem; margin: 0; padding: 0 0.8rem; font-size: 0.9375rem;"
        ),
    );
    out.wide(
        " .topbar > a[aria-current], & .topbar > a[aria-current] *",
        "color: var(--menu-ink, var(--ink));",
    );
    out.wide(" .topbar > a[aria-current]", "background: color-mix(in srgb, var(--accent) 22%, transparent);");
    out.wide(" .topbar .icon", "display: block; width: 1.15rem; height: 1.15rem;");
    match menu.labels {
        Labels::Both => {}
        Labels::Names => out.wide(" .topbar a > .icon", "display: none;"),
        Labels::Icons => {
            out.wide(
                " .topbar > :is(a, button)",
                "position: relative; justify-content: center; gap: 0; font-size: 0;",
            );
            out.wide(" .topbar > button::after, & .topbar kbd", "display: none;");
            out.wide(
                " .topbar .activity-count",
                "position: absolute; top: 0; right: 0; font-size: 0.6875rem;",
            );
        }
    }
    let edge = edge_name(menu.edge);
    out.wide(" body", &format!("padding: 0; padding-{edge}: {size}rem;"));
    let taken = if row { size } else { 0.0 };
    out.wide(" main, & main:has(.start)", "padding-top: 1.1rem; padding-bottom: 1.1rem;");
    out.wide(
        " .side",
        &format!(
            "top: {}rem; max-height: calc(100dvh - {}rem);",
            if menu.edge == Edge::Top { size + 1.1 } else { 1.1 },
            taken + 2.2
        ),
    );
    // Lo que queda para las 24 filas de Home.
    out.0.push_str("@media (min-width: 64rem) { ");
    out.rule(" .start", &format!("--row: max(1.3rem, (100dvh - {}rem) / 24);", taken + 2.2));
    out.0.push_str("}\n");
    if !row && !menu.floating {
        // El lápiz cae sobre el menú, y es de la página.
        out.wide(" .page:has(.board-edit)", "position: relative; z-index: 6;");
    }
    let pencil = match menu.edge {
        Edge::Top => "0.6rem 0.9rem auto auto",
        Edge::Bottom => "auto 0.9rem 0.6rem auto",
        Edge::Left => "auto auto 0.7rem 0.9rem",
        Edge::Right => "auto 0.9rem 0.7rem auto",
    };
    out.wide(
        " .board-edit.quiet",
        &format!(
            "inset: {pencil}; width: 2.25rem; height: 2.25rem; background: none; box-shadow: none; color: inherit;"
        ),
    );
    out.wide(" body:has(.board-edit) .topbar", &format!("padding: {padding}; margin: 0;"));
}

fn toasts(edge: Edge, align: Align, menu: Option<Menu>, out: &mut Sheet) {
    let beside = |side: Edge| match menu.filter(|menu| menu.edge == side) {
        Some(menu) => format!("{}rem", thickness(menu) + 0.8),
        None => "1.25rem".into(),
    };
    let across = match align {
        Align::Start => "start",
        Align::Center => "center",
        Align::End => "end",
    };
    let (left, right) = (beside(Edge::Left), beside(Edge::Right));
    let body = match edge {
        Edge::Top => format!("inset: {} {right} auto {left}; justify-items: {across};", beside(Edge::Top)),
        Edge::Bottom => {
            format!("inset: auto {right} {} {left}; justify-items: {across};", beside(Edge::Bottom))
        }
        Edge::Left | Edge::Right => format!(
            "inset: {} {right} {} {left}; align-content: {across}; justify-items: {};",
            beside(Edge::Top),
            beside(Edge::Bottom),
            if edge == Edge::Left { "start" } else { "end" }
        ),
    };
    out.wide(" .toast-area", &body);
}

fn panel_titles(titles: PanelTitles, out: &mut Sheet) {
    let select = " .board-cards > .panel";
    match titles {
        PanelTitles::Hide => {
            out.rule(&format!("{select} .panel-title"), "display: none;");
            out.rule(&format!("{select} .panel-body"), "height: 100%;");
        }
        PanelTitles::Plain | PanelTitles::Bar => {
            let look = if titles == PanelTitles::Bar {
                "background: var(--accent); color: var(--on-accent);"
            } else {
                "background: none; color: var(--soft);"
            };
            out.rule(
                &format!("{select} .panel-title"),
                &format!("display: flex; align-items: center; position: relative; inset: auto; height: 1.7rem; margin: 0; padding: 0 0.7rem; font-size: 0.875rem; {look}"),
            );
            out.rule(&format!("{select} .panel-body"), "height: calc(100% - 1.7rem);");
        }
    }
}

/// El CSS escrito a mano cuelga de la raíz del tema: `.card { … }` gana sin tener que pelearse. Lo que solo vale
/// fuera, como `@keyframes`, se deja fuera.
pub fn nest(css: &str) -> String {
    let (mut inside, mut outside) = (String::new(), String::new());
    let mut block = String::new();
    let mut depth = 0_usize;
    let mut chars = css.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
                block.push(' ');
            }
            '"' | '\'' => {
                block.push(c);
                while let Some(inner) = chars.next() {
                    block.push(inner);
                    match inner {
                        '\\' => block.extend(chars.next()),
                        // Sin cerrar, una cadena acaba con la línea.
                        _ if inner == c || inner == '\n' => break,
                        _ => {}
                    }
                }
            }
            // Las que sobran cerrarían lo que las envuelve.
            '}' if depth == 0 => {}
            '{' => {
                depth += 1;
                block.push(c);
            }
            '}' | ';' => {
                block.push(c);
                depth -= usize::from(c == '}');
                if depth == 0 {
                    let text = block.trim_start();
                    let apart = ["@keyframes", "@-webkit-keyframes", "@font-face", "@property"];
                    if apart.iter().any(|name| text.starts_with(name)) {
                        outside.push_str(text);
                    } else if let Some(rest) =
                        [":root", "html"].iter().find_map(|root| text.strip_prefix(root))
                    {
                        inside.push('&');
                        inside.push_str(rest);
                    } else {
                        inside.push_str(text);
                    }
                    block.clear();
                }
            }
            _ => block.push(c),
        }
    }
    if depth > 0 {
        inside.push_str(block.trim_start());
        inside.push_str(&"}".repeat(depth));
    }
    format!("{outside}\n{ROOT} {{ {inside} }}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme(base: &str, style: &str) -> OwnTheme {
        serde_json::from_str(&format!(r#"{{"name":"a","base":"{base}","style":{style}}}"#)).unwrap()
    }

    #[test]
    fn sin_cambios_no_hay_css() {
        assert_eq!(css(&theme("paper", "{}"), false), "");
    }

    #[test]
    fn los_colores_son_los_del_modo() {
        let style = r##"{"light":{"accent":"#ffffff"},"dark":{"accent":"#000000"}}"##;
        let mode = |base, dark| css(&theme(base, style), dark);
        assert!(mode("cupertino", false).contains("--accent: #ffffff; --on-accent: #000;"));
        assert!(mode("cupertino", true).contains("--accent: #000000; --on-accent: #fff;"));
        // Estos solo tienen uno.
        assert_eq!(mode("game", false), mode("game", true));
        assert!(mode("game", false).contains("#000000") && mode("desktop", true).contains("#ffffff"));
    }

    /// Con todo puesto, cada llave tiene su pareja, y todo cuelga de la raíz.
    #[test]
    fn todas_las_opciones_dan_css_entero() {
        for edge in Edge::ALL {
            for align in Align::ALL {
                for floating in [true, false] {
                    let mut own = OwnTheme { base: Theme::Game, name: "a".into(), ..Default::default() };
                    let all = Shape {
                        radius: Some(9),
                        border: Some(1),
                        shadow: Some(Shadow::Hard),
                        solid: Some(50),
                        blur: Some(8),
                    };
                    own.style.shapes = Part::ALL.iter().map(|part| (*part, all.clone())).collect();
                    own.style.dark = Color::ALL.iter().map(|color| (*color, "#123456".into())).collect();
                    own.style.menu =
                        Some(Menu { edge: *edge, align: *align, labels: Labels::Icons, floating });
                    own.style.toasts = Some((*edge, *align));
                    own.style.titles = Some(PanelTitles::Bar);
                    own.style.motion.windows = Some(Enter::Flip);
                    own.style.motion.hover = Some(Hover::Tilt);
                    let css = css(&own, false);
                    assert_eq!(css.matches('{').count(), css.matches('}').count());
                    for line in css.lines().filter(|line| *line != "}") {
                        assert!(line.starts_with(ROOT) || line.starts_with("@media"), "{line}");
                        assert!(!line.contains('&'), "{line}");
                    }
                }
            }
        }
    }

    #[test]
    fn el_css_a_mano_no_se_sale() {
        let nested = nest(
            ":root { --a: 1 } /* } */ .b::after { content: \"}\" } } @keyframes x { to { opacity: 0 } } @media (width > 1px) { .c { color: red",
        );
        assert_eq!(
            nested,
            format!(
                "@keyframes x {{ to {{ opacity: 0 }} }}\n{ROOT} {{ & {{ --a: 1 }}.b::after {{ content: \"}}\" }}@media (width > 1px) {{ .c {{ color: red}}}} }}"
            )
        );
        assert_eq!(nest(""), format!("\n{ROOT} {{  }}"));
    }
}
