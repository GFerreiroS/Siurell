//! Un tema propio: sobre cuál se apoya y qué cambia. Todo lo que falta sale del de base. Es lo que se guarda y lo
//! que se comparte en un archivo; la web lo convierte en CSS.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{Panel, Theme, look::check_panels};

pub const MAX_THEMES: usize = 20;
/// CSS escrito a mano, en bytes.
pub const MAX_CSS: usize = 32 << 10;
/// Para reconocer el archivo de un tema.
pub const THEME_FORMAT: &str = "siurell-theme-1";

/// Una lista cerrada de opciones, con el nombre que ve la persona.
macro_rules! choices {
    ($(#[$about:meta])* $name:ident { $($option:ident => $label:literal,)* }) => {
        $(#[$about])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($option,)* }

        impl $name {
            pub const ALL: &[Self] = &[$(Self::$option,)*];

            pub fn name(self) -> &'static str {
                match self { $(Self::$option => $label,)* }
            }
        }
    };
}

choices! {
    /// Los colores de un tema. Uno para el modo claro y otro para el oscuro.
    Color {
        Bg => "Background",
        Bg2 => "Second background",
        Raised => "Cards",
        Ink => "Text",
        Soft => "Quiet text",
        Line => "Lines",
        Accent => "Main color",
        Good => "Working",
        Warn => "Problems",
        Menu => "Menu",
        MenuInk => "Menu text",
        Button => "Quiet buttons",
        ButtonInk => "Text of quiet buttons",
        Field => "Fields",
        Window => "Windows",
        Icon => "Behind the icons",
        Cpu => "Processor",
        Ram => "Memory",
        Disk => "Disk",
    }
}

choices! {
    Part {
        Card => "Cards",
        Menu => "Menu",
        Button => "Buttons",
        Field => "Fields",
        Window => "Windows",
        Icon => "Icons",
    }
}

choices! {
    Shadow {
        None => "None",
        Soft => "Soft",
        Deep => "Deep",
        Hard => "Hard",
        Glow => "Glow",
        Raised => "Raised",
        Sunken => "Sunken",
    }
}

choices! {
    Font {
        System => "Your device's",
        Condensed => "Fira Sans Condensed",
        Mono => "JetBrains Mono",
        Book => "Literata",
        Classic => "Tahoma",
        Rounded => "Rounded",
        Serif => "Georgia",
        Poster => "Impact",
        Hand => "Handwritten",
        Wide => "Archivo",
    }
}

choices! {
    Case {
        Normal => "As written",
        Lower => "lower case",
        Upper => "UPPER CASE",
    }
}

choices! {
    Edge {
        Top => "Top",
        Bottom => "Bottom",
        Left => "Left",
        Right => "Right",
    }
}

choices! {
    Align {
        Start => "Start",
        Center => "Center",
        End => "End",
    }
}

choices! {
    Labels {
        Both => "Icon and name",
        Icons => "Only icons",
        Names => "Only names",
    }
}

choices! {
    Back {
        Plain => "One color",
        Gradient => "Gradient",
        Dots => "Dots",
        Grid => "Grid",
        Stripes => "Stripes",
        Picture => "Your picture",
    }
}

choices! {
    /// Cómo se dibuja el uso de una máquina.
    Gauge {
        Rings => "Rings",
        Orbs => "Orbs",
        Console => "Console",
        Leds => "LED meter",
        Dial => "Dial",
        Columns => "Columns",
        Pie => "Pie",
        Blocks => "Blocks",
        // El último: el editor no lo enseña hasta que se encuentra.
        Whistles => "Siurells",
    }
}

choices! {
    /// Dónde sale el buscador y con qué forma.
    Launcher {
        Center => "In the middle",
        Start => "Start menu",
        Strip => "Line at the top",
        Grid => "Whole screen",
        Side => "On one side",
    }
}

choices! {
    IconShape {
        Soft => "Soft",
        Round => "Round",
        Square => "Square",
        Bare => "None",
    }
}

choices! {
    PanelTitles {
        Hide => "Hidden",
        Plain => "Plain",
        Bar => "Bar",
    }
}

choices! {
    /// Cómo aparece algo.
    Enter {
        None => "None",
        Fade => "Fade",
        Pop => "Pop",
        Zoom => "Zoom out",
        Rise => "Rise",
        Drop => "Drop",
        Left => "From the left",
        Right => "From the right",
        Flip => "Flip",
        Blur => "Focus",
        Unfold => "Unfold",
        Swing => "Swing",
    }
}

choices! {
    Feel {
        Soft => "Soft",
        Snappy => "Snappy",
        Bouncy => "Bouncy",
        Steady => "Steady",
        Steps => "In steps",
    }
}

choices! {
    /// Lo que hace algo que se puede pulsar al pasar por encima.
    Hover {
        None => "Nothing",
        Lift => "Lift",
        Grow => "Grow",
        Tilt => "Tilt",
        Glow => "Glow",
        Shake => "Shake",
    }
}

/// La forma de una pieza. Las medidas, en píxeles.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Shape {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius: Option<u8>,
    /// Grosor del borde.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow: Option<Shadow>,
    /// Cuánto tapa lo que hay detrás, en tanto por ciento.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub solid: Option<u8>,
    /// Desenfoque de lo que hay detrás.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blur: Option<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Letters {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<Font>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub titles: Option<Font>,
    /// Tanto por ciento. Con la letra crece todo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u8>,
    /// Grosor de los títulos.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub case: Option<Case>,
}

/// Dónde va el menú en una pantalla ancha. En el teléfono siempre va abajo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Menu {
    pub edge: Edge,
    pub align: Align,
    pub labels: Labels,
    /// Separado del borde. Si no, ocupa el lado entero.
    pub floating: bool,
}

impl Menu {
    /// Lo más parecido al del tema.
    pub fn of(theme: Theme) -> Self {
        let (edge, align, labels, floating) = match theme {
            Theme::Cupertino => (Edge::Top, Align::Center, Labels::Both, true),
            Theme::Game => (Edge::Bottom, Align::End, Labels::Both, true),
            Theme::Mosaic | Theme::Paper => (Edge::Top, Align::Start, Labels::Names, false),
            Theme::Siurell => (Edge::Top, Align::Center, Labels::Both, false),
            Theme::Desktop => (Edge::Bottom, Align::Start, Labels::Both, false),
            Theme::Brutal => (Edge::Left, Align::Start, Labels::Both, false),
        };
        Self { edge, align, labels, floating }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Backdrop {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<Back>,
    /// Del degradado o de las rayas, en grados.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub angle: Option<u16>,
    /// Cuánto tapa la imagen el color de fondo, en tanto por ciento.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub veil: Option<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Motion {
    /// Las piezas de una página.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enter: Option<Enter>,
    /// Los iconos de Home.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icons: Option<Enter>,
    /// Las ventanas y el buscador.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub windows: Option<Enter>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feel: Option<Feel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hover: Option<Hover>,
    /// Lo que dura cada una, en milisegundos.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time: Option<u16>,
    /// Lo que espera cada pieza a la anterior, en milisegundos.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<u16>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Style {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub light: BTreeMap<Color, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub dark: BTreeMap<Color, String>,
    pub back: Backdrop,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub shapes: BTreeMap<Part, Shape>,
    pub letters: Letters,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub menu: Option<Menu>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon_shape: Option<IconShape>,
    /// Tanto por ciento.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon_size: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gauge: Option<Gauge>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launcher: Option<Launcher>,
    /// Dónde salen los avisos.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub toasts: Option<(Edge, Align)>,
    pub motion: Motion,
    /// Entre los paneles de Home, en píxeles.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap: Option<u8>,
    /// Lo más ancha que puede ser una página, en rem. En Home, también.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub titles: Option<PanelTitles>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnTheme {
    #[serde(default)]
    pub id: u32,
    pub name: String,
    pub base: Theme,
    #[serde(default)]
    pub style: Style,
    /// Los paneles de Home. `None`: los del tema de base.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panels: Option<Vec<Panel>>,
    /// CSS que se añade al final.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub css: String,
}

/// Lo que hay en el archivo de un tema.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeFile {
    pub format: String,
    pub theme: OwnTheme,
}

/// Los límites de cada medida: los mismos en el editor y al guardar.
pub mod range {
    pub const RADIUS: (u16, u16) = (0, 48);
    pub const BORDER: (u16, u16) = (0, 8);
    pub const PERCENT: (u16, u16) = (0, 100);
    pub const BLUR: (u16, u16) = (0, 40);
    pub const SIZE: (u16, u16) = (75, 150);
    pub const WEIGHT: (u16, u16) = (200, 900);
    pub const ANGLE: (u16, u16) = (0, 360);
    pub const TIME: (u16, u16) = (80, 1500);
    pub const STEP: (u16, u16) = (0, 200);
    pub const GAP: (u16, u16) = (0, 48);
    pub const WIDTH: (u16, u16) = (56, 200);
    pub const ICON: (u16, u16) = (50, 160);
}

/// `#rrggbb`.
pub fn is_color(text: &str) -> bool {
    text.len() == 7 && text.starts_with('#') && text.bytes().skip(1).all(|b| b.is_ascii_hexdigit())
}

impl OwnTheme {
    /// Qué no se puede guardar.
    pub fn check(&self) -> Result<(), String> {
        let name = &self.name;
        if name.trim().is_empty() || name.chars().count() > 40 || name.chars().any(char::is_control) {
            return Err("A theme needs a name of up to 40 characters.".into());
        }
        if self.css.len() > MAX_CSS {
            return Err(format!("The CSS of a theme can take up to {} KB.", MAX_CSS >> 10));
        }
        let style = &self.style;
        if let Some(bad) = style.light.values().chain(style.dark.values()).find(|color| !is_color(color)) {
            return Err(format!(
                "“{}” isn't a color like #1a5fb0.",
                bad.chars().take(20).collect::<String>()
            ));
        }
        let mut sizes = vec![
            ("text size", style.letters.size.map(u16::from), range::SIZE),
            ("title weight", style.letters.weight, range::WEIGHT),
            ("angle", style.back.angle, range::ANGLE),
            ("picture", style.back.veil.map(u16::from), range::PERCENT),
            ("icon size", style.icon_size.map(u16::from), range::ICON),
            ("animation time", style.motion.time, range::TIME),
            ("animation step", style.motion.step, range::STEP),
            ("gap", style.gap.map(u16::from), range::GAP),
            ("width", style.width.map(u16::from), range::WIDTH),
        ];
        for shape in style.shapes.values() {
            sizes.push(("corner", shape.radius.map(u16::from), range::RADIUS));
            sizes.push(("border", shape.border.map(u16::from), range::BORDER));
            sizes.push(("opacity", shape.solid.map(u16::from), range::PERCENT));
            sizes.push(("blur", shape.blur.map(u16::from), range::BLUR));
        }
        for (what, value, (min, max)) in sizes {
            if value.is_some_and(|value| value < min || value > max) {
                return Err(format!("The {what} of a theme goes from {min} to {max}."));
            }
        }
        self.panels.as_deref().map_or(Ok(()), check_panels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_tema_que_no_cambia_nada_ocupa_poco() {
        let theme = OwnTheme { id: 1, name: "Mío".into(), ..Default::default() };
        let text = serde_json::to_string(&theme).unwrap();
        assert_eq!(
            text,
            r#"{"id":1,"name":"Mío","base":"cupertino","style":{"back":{},"letters":{},"motion":{}}}"#
        );
        assert_eq!(serde_json::from_str::<OwnTheme>(&text).unwrap(), theme);
        assert_eq!(
            serde_json::from_str::<OwnTheme>(r#"{"name":"Mío","base":"game"}"#).unwrap().base,
            Theme::Game
        );
        assert!(theme.check().is_ok());
    }

    #[test]
    fn lo_que_no_se_puede_guardar() {
        let theme = |json: &str| {
            serde_json::from_str::<OwnTheme>(&format!(r#"{{"name":"a","base":"paper",{json}}}"#)).unwrap()
        };
        for good in
            [r##""style":{"light":{"menu_ink":"#A0b1c2"}}"##, r#""style":{"shapes":{"card":{"radius":48}}}"#]
        {
            assert_eq!(theme(good).check(), Ok(()));
        }
        for bad in [
            r#""style":{"dark":{"bg":"red"}}"#,
            r##""style":{"dark":{"bg":"#12345é"}}"##,
            r#""style":{"shapes":{"card":{"radius":49}}}"#,
            r#""style":{"motion":{"time":20}}"#,
        ] {
            assert!(theme(bad).check().is_err(), "{bad}");
        }
        assert!(OwnTheme { css: "a".repeat(MAX_CSS + 1), ..theme(r#""css":"""#) }.check().is_err());
        assert!(OwnTheme { name: " ".into(), ..theme(r#""css":"""#) }.check().is_err());
    }
}
