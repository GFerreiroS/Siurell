//! Cómo quiere ver la web la persona: tema, color, formatos y los paneles de Home.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::theme::{Gauge, Launcher, MAX_THEMES, OwnTheme, is_color};

/// Casillas de Home. A lo alto caben estas sin desplazar la página; puede haber más.
pub const COLUMNS: u8 = 24;
pub const ROWS: u8 = 24;
/// Hasta dónde se puede bajar un panel.
pub const MAX_ROWS: u8 = 96;
pub const MAX_PANELS: usize = 40;
/// Texto de una nota.
pub const MAX_NOTE: usize = 2000;
pub const MAX_PREFERENCES: usize = 1 << 20;
pub const MAX_WALLPAPER: usize = 6 << 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    Cupertino,
    Game,
    Mosaic,
    Desktop,
    Paper,
    Brutal,
    /// No sale en la lista hasta que se encuentra.
    Siurell,
}

impl Theme {
    pub const ALL: [Self; 7] =
        [Self::Cupertino, Self::Game, Self::Mosaic, Self::Desktop, Self::Paper, Self::Brutal, Self::Siurell];

    /// El valor de `data-theme` en la página.
    pub fn id(self) -> &'static str {
        match self {
            Self::Cupertino => "cupertino",
            Self::Game => "game",
            Self::Mosaic => "mosaic",
            Self::Desktop => "desktop",
            Self::Paper => "paper",
            Self::Brutal => "brutal",
            Self::Siurell => "siurell",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Cupertino => "Cupertino",
            Self::Game => "Game",
            Self::Mosaic => "Mosaic",
            Self::Desktop => "Desktop",
            Self::Paper => "Paper",
            Self::Brutal => "Neobrutalism",
            Self::Siurell => "Siurell",
        }
    }

    /// Los que solo se entienden de una forma: `true` es oscuro.
    pub fn always_dark(self) -> Option<bool> {
        match self {
            Self::Game => Some(true),
            Self::Desktop => Some(false),
            _ => None,
        }
    }

    pub fn gauge(self) -> Gauge {
        match self {
            Self::Cupertino => Gauge::Rings,
            Self::Game => Gauge::Orbs,
            Self::Mosaic => Gauge::Console,
            Self::Desktop => Gauge::Leds,
            Self::Paper => Gauge::Dial,
            Self::Brutal => Gauge::Blocks,
            Self::Siurell => Gauge::Whistles,
        }
    }

    pub fn launcher(self) -> Launcher {
        match self {
            Self::Desktop => Launcher::Start,
            Self::Mosaic => Launcher::Strip,
            Self::Brutal => Launcher::Side,
            Self::Siurell => Launcher::Grid,
            _ => Launcher::Center,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// El del dispositivo.
    #[default]
    Auto,
    Light,
    Dark,
}

/// El icono de la web, en la pestaña y al instalarla. Los archivos están en `crates/web/app/icons`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppIcon {
    #[default]
    Rider,
    RiderBlue,
    RiderBlack,
    Close,
    Farmer,
    Horse,
}

impl AppIcon {
    pub const ALL: [Self; 6] =
        [Self::Rider, Self::RiderBlue, Self::RiderBlack, Self::Close, Self::Farmer, Self::Horse];

    pub fn id(self) -> &'static str {
        match self {
            Self::Rider => "rider",
            Self::RiderBlue => "rider_blue",
            Self::RiderBlack => "rider_black",
            Self::Close => "close",
            Self::Farmer => "farmer",
            Self::Horse => "horse",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Rider => "Rider",
            Self::RiderBlue => "Rider, on blue",
            Self::RiderBlack => "Rider, on black",
            Self::Close => "Rider, up close",
            Self::Farmer => "Farmer",
            Self::Horse => "Horse",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchEngine {
    #[default]
    Google,
    DuckDuckGo,
    Bing,
    Brave,
    Startpage,
}

impl SearchEngine {
    pub const ALL: [Self; 5] = [Self::Google, Self::DuckDuckGo, Self::Bing, Self::Brave, Self::Startpage];

    pub fn name(self) -> &'static str {
        match self {
            Self::Google => "Google",
            Self::DuckDuckGo => "DuckDuckGo",
            Self::Bing => "Bing",
            Self::Brave => "Brave Search",
            Self::Startpage => "Startpage",
        }
    }

    /// Lo que va delante de lo que se busca.
    pub fn url(self) -> &'static str {
        match self {
            Self::Google => "https://www.google.com/search?q=",
            Self::DuckDuckGo => "https://duckduckgo.com/?q=",
            Self::Bing => "https://www.bing.com/search?q=",
            Self::Brave => "https://search.brave.com/search?q=",
            Self::Startpage => "https://www.startpage.com/do/search?q=",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelKind {
    Greeting,
    Clock,
    Search,
    Status,
    Services,
    Calendar,
    Agenda,
    Weather,
    Machines,
    Activity,
    Notes,
    /// Los datos de un servicio: `setting` es `máquina/id`.
    Service,
    /// Una foto con guasa, para quien ha encontrado el siurell.
    Meme,
}

impl PanelKind {
    pub const ALL: [Self; 13] = [
        Self::Greeting,
        Self::Clock,
        Self::Search,
        Self::Status,
        Self::Services,
        Self::Calendar,
        Self::Agenda,
        Self::Weather,
        Self::Machines,
        Self::Activity,
        Self::Notes,
        Self::Service,
        Self::Meme,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Greeting => "Greeting",
            Self::Clock => "Clock",
            Self::Search => "Search",
            Self::Status => "Status",
            Self::Services => "Services",
            Self::Calendar => "Calendar",
            Self::Agenda => "Agenda",
            Self::Weather => "Weather",
            Self::Machines => "Machines",
            Self::Activity => "Activity",
            Self::Notes => "Note",
            Self::Service => "One service",
            Self::Meme => "Meme",
        }
    }

    /// Ancho y alto por debajo de los que no se entendería.
    pub fn min(self) -> (u8, u8) {
        match self {
            Self::Status => (4, 1),
            Self::Greeting | Self::Clock | Self::Search => (3, 2),
            Self::Services => (3, 3),
            Self::Calendar => (5, 7),
            Self::Weather => (4, 3),
            Self::Agenda | Self::Machines | Self::Activity | Self::Notes | Self::Service | Self::Meme => {
                (4, 3)
            }
        }
    }

    /// Con qué tamaño se añade.
    pub fn size(self) -> (u8, u8) {
        match self {
            Self::Greeting => (7, 2),
            Self::Clock => (5, 2),
            Self::Search => (8, 2),
            Self::Status => (12, 1),
            Self::Services => (12, 5),
            Self::Calendar => (8, 14),
            Self::Agenda => (8, 10),
            Self::Weather => (6, 8),
            Self::Machines | Self::Activity => (6, 7),
            Self::Notes => (6, 5),
            Self::Service => (5, 5),
            Self::Meme => (5, 7),
        }
    }

    /// Los demás solo tienen sentido una vez.
    pub fn many(self) -> bool {
        matches!(self, Self::Notes | Self::Service)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    /// Distinto en cada panel de un tema.
    pub id: u32,
    pub kind: PanelKind,
    pub x: u8,
    pub y: u8,
    pub w: u8,
    pub h: u8,
    /// El texto de una nota o qué servicio enseña.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub setting: String,
}

impl Panel {
    pub fn new(id: u32, kind: PanelKind, (x, y, w, h): Place) -> Self {
        Self { id, kind, x, y, w, h, setting: String::new() }
    }

    pub fn bottom(&self) -> u8 {
        self.y.saturating_add(self.h)
    }

    fn touches(&self, other: &Self) -> bool {
        self.x < other.x + other.w
            && other.x < self.x + self.w
            && self.y < other.bottom()
            && other.y < self.bottom()
    }

    /// Dentro de la cuadrícula y con un tamaño en el que se entienda.
    pub fn fit(&mut self) {
        let (min_w, min_h) = self.kind.min();
        self.w = self.w.clamp(min_w, COLUMNS);
        self.h = self.h.clamp(min_h, MAX_ROWS);
        self.x = self.x.min(COLUMNS - self.w);
        self.y = self.y.min(MAX_ROWS - self.h);
    }
}

/// Deja `first` donde está y baja lo que haya debajo hasta que nada se pise.
pub fn settle(panels: &[Panel], first: u32) -> Vec<Panel> {
    let mut order: Vec<usize> = (0..panels.len()).collect();
    order.sort_by_key(|&i| (panels[i].id != first, panels[i].y, panels[i].x));
    let mut placed: Vec<Panel> = Vec::with_capacity(panels.len());
    for i in order {
        let mut panel = panels[i].clone();
        while let Some(below) = placed.iter().filter(|other| panel.touches(other)).map(Panel::bottom).max() {
            panel.y = below;
        }
        placed.push(panel);
    }
    // En el orden de antes: cada uno conserva su sitio en la página.
    let mut settled = panels.to_vec();
    for panel in &mut settled {
        panel.y = placed.iter().find(|other| other.id == panel.id).map_or(panel.y, |other| other.y);
    }
    settled
}

/// El primer hueco donde cabe uno nuevo, de arriba abajo. Si no hay, debajo de todo.
pub fn free_spot(panels: &[Panel], (w, h): (u8, u8)) -> (u8, u8) {
    let end = panels.iter().map(Panel::bottom).max().unwrap_or(0).max(ROWS);
    let free = |x, y| {
        let new = Panel::new(0, PanelKind::Notes, (x, y, w, h));
        !panels.iter().any(|panel| panel.touches(&new))
    };
    let spots = (0..=end.saturating_sub(h)).flat_map(|y| (0..=COLUMNS - w).map(move |x| (x, y)));
    spots.into_iter().find(|&(x, y)| free(x, y)).unwrap_or((0, end.min(MAX_ROWS - h)))
}

/// `GET` y `PUT /api/v1/preferences`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Preferences {
    /// Cómo se llama esta web en la pestaña del navegador. Vacío: Siurell.
    pub title: String,
    pub icon: AppIcon,
    pub theme: Theme,
    /// El tema propio que está puesto. `theme` es entonces el de base.
    pub own: Option<u32>,
    pub themes: Vec<OwnTheme>,
    /// Ha encontrado el tema escondido.
    pub siurell: bool,
    pub mode: Mode,
    /// `#rrggbb`. `None`: el del tema.
    pub accent: Option<String>,
    /// La versión de la imagen de fondo. La pone el servidor.
    pub wallpaper: Option<String>,
    pub search: SearchEngine,
    /// Los servicios se abren en la misma pestaña.
    pub same_tab: bool,
    pub clock_12h: bool,
    pub fahrenheit: bool,
    pub sunday_first: bool,
    /// No buscar fuera el logo de cada servicio.
    pub no_logos: bool,
    /// No preguntar si ha salido una versión de Siurell.
    pub no_updates: bool,
    /// Los paneles de Home en cada tema. El que no está usa los suyos.
    pub panels: BTreeMap<Theme, Vec<Panel>>,
}

impl Preferences {
    /// Qué no se puede guardar.
    pub fn check(&self) -> Result<(), String> {
        if self.title.chars().count() > 40 {
            return Err("The name can have up to 40 characters.".into());
        }
        if self.accent.as_deref().is_some_and(|text| !is_color(text)) {
            return Err("The color has to look like #1a5fb0.".into());
        }
        if self.themes.len() > MAX_THEMES {
            return Err(format!("There can be up to {MAX_THEMES} themes of your own."));
        }
        for (i, theme) in self.themes.iter().enumerate() {
            theme.check()?;
            if self.themes[..i].iter().any(|other| other.id == theme.id) {
                return Err("Two themes have the same id.".into());
            }
        }
        if self.own.is_some() && self.own_theme().is_none_or(|own| own.base != self.theme) {
            return Err("That theme doesn't exist.".into());
        }
        self.panels.values().try_for_each(|panels| check_panels(panels))
    }

    pub fn own_theme(&self) -> Option<&OwnTheme> {
        self.own.and_then(|id| self.themes.iter().find(|theme| theme.id == id))
    }

    /// Los paneles de Home que tocan ahora.
    pub fn home(&self) -> Vec<Panel> {
        let own = self.own_theme().and_then(|own| own.panels.clone());
        own.or_else(|| self.panels.get(&self.theme).cloned()).unwrap_or_else(|| default_panels(self.theme))
    }

    /// `None`: los de siempre.
    pub fn set_home(&mut self, panels: Option<Vec<Panel>>) {
        let (id, theme) = (self.own, self.theme);
        if let Some(own) = self.themes.iter_mut().find(|own| Some(own.id) == id) {
            own.panels = panels;
        } else if let Some(panels) = panels.filter(|panels| *panels != default_panels(theme)) {
            self.panels.insert(theme, panels);
        } else {
            self.panels.remove(&theme);
        }
    }

    pub fn gauge(&self) -> Gauge {
        self.own_theme().and_then(|own| own.style.gauge).unwrap_or(self.theme.gauge())
    }

    pub fn launcher(&self) -> Launcher {
        self.own_theme().and_then(|own| own.style.launcher).unwrap_or(self.theme.launcher())
    }
}

pub(crate) fn check_panels(panels: &[Panel]) -> Result<(), String> {
    if panels.len() > MAX_PANELS {
        return Err(format!("Home can have up to {MAX_PANELS} panels."));
    }
    for (i, panel) in panels.iter().enumerate() {
        let mut fitted = panel.clone();
        fitted.fit();
        if fitted != *panel {
            return Err(format!("The {} panel doesn't fit there.", panel.kind.name()));
        }
        if panel.setting.chars().count() > MAX_NOTE {
            return Err(format!("A note can have up to {MAX_NOTE} characters."));
        }
        if panels[..i].iter().any(|other| other.id == panel.id) {
            return Err("Two panels have the same id.".into());
        }
    }
    Ok(())
}

/// Columna, fila, ancho y alto.
type Place = (u8, u8, u8, u8);

/// Los paneles con los que empieza cada tema.
pub fn default_panels(theme: Theme) -> Vec<Panel> {
    use PanelKind::*;
    let panels: &[(PanelKind, Place)] = match theme {
        Theme::Cupertino => &[
            (Greeting, (0, 0, 7, 2)),
            (Search, (7, 0, 10, 2)),
            (Clock, (17, 0, 7, 2)),
            (Status, (0, 2, 24, 2)),
            (Services, (0, 4, 24, 5)),
            (Calendar, (0, 9, 9, 15)),
            (Agenda, (9, 9, 9, 15)),
            (Weather, (18, 9, 6, 8)),
            (Machines, (18, 17, 6, 7)),
        ],
        Theme::Game => &[
            (Machines, (0, 0, 5, 8)),
            (Status, (7, 0, 10, 2)),
            (Clock, (19, 0, 5, 2)),
            (Calendar, (19, 2, 5, 8)),
            (Weather, (19, 10, 5, 5)),
            (Agenda, (19, 15, 5, 6)),
            (Activity, (0, 14, 7, 8)),
            (Search, (0, 22, 7, 2)),
            (Services, (7, 19, 10, 5)),
        ],
        Theme::Mosaic => &[
            (Services, (0, 0, 14, 14)),
            (Clock, (14, 0, 5, 5)),
            (Weather, (19, 0, 5, 8)),
            (Search, (14, 5, 5, 3)),
            (Calendar, (14, 8, 5, 8)),
            (Agenda, (19, 8, 5, 8)),
            (Machines, (0, 14, 14, 10)),
            (Activity, (14, 16, 10, 8)),
        ],
        Theme::Desktop => &[
            (Services, (0, 0, 4, 24)),
            (Machines, (5, 1, 10, 8)),
            (Calendar, (16, 1, 7, 10)),
            (Activity, (5, 10, 10, 13)),
            (Agenda, (16, 11, 7, 7)),
            (Weather, (16, 18, 7, 5)),
        ],
        Theme::Paper => &[
            (Clock, (0, 0, 14, 10)),
            (Weather, (15, 0, 9, 8)),
            (Greeting, (0, 10, 14, 3)),
            (Services, (0, 14, 14, 10)),
            (Agenda, (15, 9, 9, 9)),
            (Machines, (15, 18, 9, 6)),
        ],
        Theme::Brutal => &[
            (Clock, (0, 0, 9, 7)),
            (Weather, (9, 0, 7, 7)),
            (Calendar, (16, 0, 8, 13)),
            (Search, (0, 7, 16, 2)),
            (Services, (0, 9, 16, 9)),
            (Machines, (0, 18, 9, 6)),
            (Activity, (9, 18, 7, 6)),
            (Agenda, (16, 13, 8, 11)),
        ],
        // Encima de los servicios está la cabra, y debajo se ve el pueblo.
        Theme::Siurell => &[
            (Greeting, (0, 0, 7, 13)),
            (Clock, (7, 0, 10, 4)),
            (Search, (7, 4, 10, 2)),
            (Services, (7, 8, 10, 9)),
            (Meme, (7, 17, 5, 7)),
            (Weather, (17, 0, 7, 7)),
            (Calendar, (17, 7, 7, 9)),
            (Agenda, (17, 16, 7, 8)),
            (Machines, (0, 13, 7, 11)),
        ],
    };
    panels.iter().zip(1..).map(|((kind, place), id)| Panel::new(id, *kind, *place)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_de_serie_caben_sin_pisarse() {
        for theme in Theme::ALL {
            let panels = default_panels(theme);
            let all = Preferences { panels: [(theme, panels.clone())].into(), ..Default::default() };
            assert_eq!(all.check(), Ok(()), "{theme:?}");
            assert!(panels.iter().all(|p| p.bottom() <= ROWS), "{theme:?}");
            for (i, panel) in panels.iter().enumerate() {
                assert!(!panels[..i].iter().any(|other| panel.touches(other)), "{theme:?} {panel:?}");
            }
            assert_eq!(settle(&panels, 1), panels);
        }
    }

    #[test]
    fn al_soltar_uno_encima_los_demas_bajan() {
        let panel = |id, place| Panel::new(id, PanelKind::Notes, place);
        let panels = [panel(1, (0, 0, 6, 4)), panel(2, (0, 4, 6, 4)), panel(3, (12, 0, 6, 4))];
        let mut moved = panels.clone();
        // El 3 cae entre los dos: el 1 baja, y empuja al 2.
        (moved[2].x, moved[2].y) = (2, 2);
        let settled = settle(&moved, 3);
        assert_eq!(settled.iter().map(|p| (p.id, p.y)).collect::<Vec<_>>(), [(1, 6), (2, 10), (3, 2)]);
        // Al lado no molesta a nadie.
        (moved[2].x, moved[2].y) = (6, 2);
        assert_eq!(settle(&moved, 3), moved);
    }

    #[test]
    fn el_primer_hueco() {
        let panels =
            [Panel::new(1, PanelKind::Notes, (0, 0, 20, 4)), Panel::new(2, PanelKind::Notes, (0, 4, 24, 20))];
        assert_eq!(free_spot(&panels, (4, 4)), (20, 0));
        assert_eq!(free_spot(&panels, (5, 4)), (0, 24));
        assert_eq!(free_spot(&[], (5, 4)), (0, 0));
    }

    #[test]
    fn lo_que_no_se_guarda() {
        let bad = |change: fn(&mut Preferences)| {
            let mut preferences = Preferences::default();
            preferences.panels.insert(Theme::Game, default_panels(Theme::Game));
            change(&mut preferences);
            preferences.check().is_err()
        };
        assert!(!bad(|p| p.accent = Some("#1A5fb0".into())));
        assert!(bad(|p| p.accent = Some("red".into())));
        assert!(bad(|p| p.accent = Some("#ñññ".into())));
        assert!(bad(|p| p.title = "x".repeat(41)));
        assert!(bad(|p| p.panels.get_mut(&Theme::Game).unwrap()[0].x = 23));
        assert!(bad(|p| p.panels.get_mut(&Theme::Game).unwrap()[0].id = 2));
        // Un tema va como clave de un objeto JSON.
        let text = r#"{"theme":"game","panels":{"paper":[{"id":1,"kind":"clock","x":0,"y":0,"w":5,"h":2}]}}"#;
        let read: Preferences = serde_json::from_str(text).unwrap();
        assert_eq!((read.theme, read.panels[&Theme::Paper].len(), read.check()), (Theme::Game, 1, Ok(())));
    }
}
