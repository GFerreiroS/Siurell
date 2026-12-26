//! Autorregistro: lo que envía cada máquina con su clave.
use serde::{Deserialize, Serialize};

use crate::{Info, Status, catalog::clearable};

pub const MIN_TTL: u32 = 30;
pub const MAX_TTL: u32 = 86_400;

/// `POST /api/v1/register`. La máquina es la de la clave. Omitir un campo lo conserva; `null` lo vacía.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Register {
    pub id: String,
    /// Obligatorio la primera vez.
    pub name: Option<String>,
    #[serde(deserialize_with = "clearable")]
    pub url: Option<Option<String>>,
    #[serde(deserialize_with = "clearable")]
    pub description: Option<Option<String>>,
    #[serde(deserialize_with = "clearable")]
    pub icon: Option<Option<String>>,
    #[serde(deserialize_with = "clearable")]
    pub version: Option<Option<String>>,
    #[serde(deserialize_with = "clearable")]
    pub repository: Option<Option<String>>,
    #[serde(deserialize_with = "clearable")]
    pub docs_url: Option<Option<String>>,
    pub tags: Option<Vec<String>>,
    #[serde(deserialize_with = "clearable")]
    pub network: Option<Option<String>>,
    /// Lo que había antes de `network`. Se sigue aceptando de quien ya lo envía.
    pub via_tailscale: Option<bool>,
    #[serde(deserialize_with = "clearable")]
    pub ttl_seconds: Option<Option<u32>>,
    /// Datos libres. Sustituyen a los anteriores.
    #[serde(deserialize_with = "clearable")]
    pub info: Option<Option<Info>>,
}

/// `POST /api/v1/heartbeat`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Heartbeat {
    pub id: String,
    /// `online` si no se indica. No admite `unknown` ni `stale`.
    pub status: Option<Status>,
    pub version: Option<String>,
    /// Datos libres. Sustituyen a los anteriores; omitirlos los conserva y `null` los borra.
    #[serde(default, deserialize_with = "clearable")]
    pub info: Option<Option<Info>>,
}

/// Respuesta de `register` y `heartbeat`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Registered {
    pub id: String,
    pub host_id: String,
    pub status: Status,
    pub created: bool,
    pub last_seen: Option<String>,
    /// La persona lo ha borrado en la web: no se guarda nada de lo enviado.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ignored: bool,
}

/// `GET /api/v1/forgotten`: un servicio borrado que su máquina puede seguir enviando.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Forgotten {
    pub host_id: String,
    pub id: String,
    pub name: String,
    pub deleted_at: String,
    /// La última vez que lo ha enviado desde entonces.
    pub last_seen: Option<String>,
}

/// Clave de una máquina (`GET /api/v1/tokens`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    pub id: i64,
    pub host_id: String,
    pub created_at: String,
    /// Se actualiza como mucho una vez por hora.
    pub last_used_at: Option<String>,
    /// La clave. Solo al crearla.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
}

/// `POST /api/v1/tokens`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenCreate {
    pub host_id: String,
}
