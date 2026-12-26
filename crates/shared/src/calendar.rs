//! El calendario propio, que se guarda en el servidor.
use serde::{Deserialize, Serialize};

/// Tamaño máximo de un archivo `.ics`.
pub const MAX_CALENDAR_FILE: usize = 5 << 20;

/// `GET /api/v1/calendar?from=&to=`: cada vez que toca un evento.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarEvent {
    /// 0 si es un festivo.
    pub id: i64,
    pub title: String,
    pub location: Option<String>,
    /// Segundos desde 1970. Si dura todo el día, la medianoche UTC de esa fecha: es el mismo día en todas
    /// partes.
    pub start: i64,
    /// No incluido.
    pub end: i64,
    pub all_day: bool,
    pub repeats: bool,
    /// Viene de fuera y no se puede cambiar. En `location`, de dónde es si no es de todo el país.
    #[serde(default)]
    pub holiday: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Repeat {
    #[default]
    Never,
    Daily,
    Weekly,
    Monthly,
    Yearly,
    /// Una regla importada que no cabe en las anteriores. Al guardar se queda como está.
    Custom,
}

/// Un evento tal como se escribe: `POST /api/v1/calendar/events` y `GET` y `PUT` con su número.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventDraft {
    pub title: String,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub all_day: bool,
    /// `2026-12-25T21:00`, o `2026-12-25` si dura todo el día.
    pub start: String,
    /// Igual. Si dura todo el día, es el último día, incluido.
    pub end: String,
    #[serde(default)]
    pub repeat: Repeat,
    /// De dónde son las horas: `Europe/Madrid`.
    pub zone: String,
}

/// Resultado de `PUT /api/v1/calendar.ics`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Imported {
    pub added: usize,
    /// Ya estaban y se han puesto al día.
    pub updated: usize,
}
