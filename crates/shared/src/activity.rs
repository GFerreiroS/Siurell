//! Lo que pasa en los servicios, las máquinas y los repositorios, y los avisos por Discord.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EventKind {
    Service,
    Machine,
    Disk,
    Temperature,
    Memory,
    /// Versión nueva de un repositorio.
    Release,
    /// Compilación rota de un repositorio.
    Build,
    /// Alguien ha entrado, o lo ha intentado demasiado.
    Login,
}

/// Un problema, o una novedad si empieza y acaba a la vez.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub id: i64,
    pub kind: EventKind,
    pub host_id: Option<String>,
    pub service_id: Option<String>,
    pub title: String,
    pub detail: String,
    pub url: Option<String>,
    pub started_at: String,
    /// `None` si sigue pasando.
    pub ended_at: Option<String>,
}

/// `GET /api/v1/discord`. La dirección es secreta: nunca se devuelve.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Discord {
    pub configured: bool,
    /// Por qué falló el último aviso.
    pub error: Option<String>,
    /// De esto no se avisa.
    #[serde(default)]
    pub muted: Vec<EventKind>,
}

/// `PUT /api/v1/discord/muted`: la lista entera.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscordMuted {
    pub muted: Vec<EventKind>,
}

/// `PUT /api/v1/discord`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiscordSet {
    pub webhook: String,
}
