//! Lo que cada máquina encuentra en marcha: contenedores y servicios del sistema.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const MAX_FOUND: usize = 150;
/// Segundos que vale lo que dice la máquina. Lo repite cada minuto.
pub const FOUND_TTL: u32 = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FoundKind {
    Docker,
    System,
}

/// `POST /api/v1/found`, con la clave de la máquina.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FoundReport {
    /// Lo que se ha podido mirar. De lo demás no se sabe si algo ha dejado de funcionar.
    pub checked: Vec<FoundKind>,
    pub services: Vec<Found>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Found {
    pub kind: FoundKind,
    pub name: String,
    /// La imagen del contenedor o la descripción del servicio.
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub unhealthy: bool,
    /// `http` o `https`, si tiene una página a la que se llega desde fuera.
    #[serde(default)]
    pub scheme: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    /// Lo que dicen sus etiquetas, `siurell.…` o `homepage.…`.
    #[serde(default, skip_serializing_if = "Labels::is_empty")]
    pub labels: Labels,
}

/// Con qué quiere salir un contenedor. Lo que falte se deduce de su imagen.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Labels {
    pub name: String,
    pub href: String,
    pub description: String,
    pub icon: String,
    pub group: String,
}

impl Labels {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// `POST /api/v1/latency`: milisegundos de cada servicio de la máquina que ha respondido.
pub type Latency = BTreeMap<String, u32>;

/// `GET /api/v1/found`: algo en marcha que aún no está en el dashboard.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    pub host_id: String,
    pub key: String,
    pub kind: FoundKind,
    pub name: String,
    pub about: String,
    /// Con el que se añadirá.
    pub title: String,
    /// El logo, por su nombre en Dashboard Icons, si se conoce el programa.
    pub icon: Option<String>,
    pub url: Option<String>,
    /// La persona ha dicho que no le interesa.
    pub ignored: bool,
}

/// `POST /api/v1/found/add`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FoundAdd {
    pub host_id: String,
    pub key: String,
}

/// `PUT /api/v1/found/ignored`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FoundIgnore {
    pub host_id: String,
    pub key: String,
    pub ignored: bool,
}

/// `POST /api/v1/lookup`: qué hay en una dirección.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lookup {
    pub url: String,
}

/// Lo que se ha podido averiguar. Vacío si no ha respondido.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Looked {
    pub name: Option<String>,
    pub description: Option<String>,
}

/// Lo que cabe en `POST /api/v1/import/read`.
pub const MAX_IMPORT: usize = 256 << 10;
pub const MAX_DRAFTS: usize = 300;

/// Un servicio leído de una lista o de la configuración de otro dashboard, antes de añadirlo.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Draft {
    pub name: String,
    pub url: String,
    pub description: String,
    pub icon: String,
    pub group: String,
}

/// `POST /api/v1/import/read`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportText {
    pub text: String,
}

/// `POST /api/v1/import`. Los de una máquina que ya se conoce van a ella; los demás, a `host_id`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Import {
    pub host_id: String,
    pub services: Vec<Draft>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportDone {
    pub added: usize,
    /// Ya estaban, o no se pueden añadir.
    pub skipped: usize,
}
