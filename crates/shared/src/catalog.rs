//! Máquinas y servicios.
use serde::{Deserialize, Deserializer, Serialize};

use crate::{CardField, Event, Info, MachineSummary};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Unknown,
    Online,
    Offline,
    Degraded,
    Stale,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    #[default]
    Manual,
    Api,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Host {
    pub id: String,
    pub name: String,
    /// Texto libre: IP, nombre en la VPN, «en casa»…
    pub address: Option<String>,
    pub tags: Vec<String>,
    /// Incluye los archivados.
    pub service_count: u32,
    /// `None` si nunca ha enviado su estado.
    #[serde(default)]
    pub machine: Option<MachineSummary>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Service {
    pub host_id: String,
    pub id: String,
    pub name: String,
    pub url: Option<String>,
    pub description: Option<String>,
    pub icon: Option<String>,
    /// Versión de su imagen, que manda sobre `icon`. Está en `GET /api/v1/services/{host}/{id}/icon?v=…`.
    #[serde(default)]
    pub image: Option<String>,
    pub version: Option<String>,
    /// `propietario/repositorio` de GitHub.
    pub repository: Option<String>,
    pub docs_url: Option<String>,
    pub tags: Vec<String>,
    /// Red por la que se llega: «Tailscale», «WireGuard»… Es solo una etiqueta.
    #[serde(default)]
    pub network: Option<String>,
    pub source: Source,
    pub status: Status,
    pub last_seen: Option<String>,
    /// Segundos que vale una señal del servicio. Sin él, el estado es `unknown`.
    #[serde(default)]
    pub ttl_seconds: Option<u32>,
    /// Lo último que ha enviado el servicio sobre sí mismo, con los campos que quiera.
    #[serde(default)]
    pub info: Option<Info>,
    /// Cuándo llegó `info`.
    #[serde(default)]
    pub info_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    // Preferencias del administrador
    pub alias: Option<String>,
    pub favorite: bool,
    pub archived: bool,
    /// Veces que se ha abierto desde la web en los últimos 30 días.
    #[serde(default)]
    pub opens: u32,
    /// No sale entre los más usados, por mucho que se abra.
    #[serde(default)]
    pub off_home: bool,
    pub maintenance: bool,
    /// 0 si no se ha ordenado a mano: va detrás de los que sí.
    pub sort_order: i64,
    /// Grupo de la portada. `None`: el que le toca según tenga web o no.
    #[serde(default)]
    pub section: Option<String>,
    /// Datos de su tarjeta. `None`: los primeros.
    #[serde(default)]
    pub card: Option<Vec<CardField>>,
}

impl Service {
    /// Nombre que se enseña: el alias manda sobre el nombre.
    pub fn title(&self) -> &str {
        self.alias.as_deref().unwrap_or(&self.name)
    }
}

/// `GET /api/v1/overview`: todo lo que necesita la portada, archivados incluidos.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Overview {
    pub hosts: Vec<Host>,
    /// Cuál de ellas es donde funciona el dashboard.
    #[serde(default)]
    pub own_host: Option<String>,
    pub services: Vec<Service>,
    /// Funciona dentro de una imagen propia, con una imagen de la que se sabe qué lleva.
    #[serde(default)]
    pub appliance: bool,
    /// Lo que va mal ahora mismo.
    #[serde(default)]
    pub problems: Vec<Event>,
}

/// `POST /api/v1/hosts`. Sin `id` se genera a partir del nombre.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HostCreate {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub address: Option<String>,
    pub tags: Vec<String>,
}

/// `POST /api/v1/services`. Sin `id` se genera a partir del nombre.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServiceCreate {
    pub host_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub url: Option<String>,
    pub description: Option<String>,
    pub icon: Option<String>,
    pub version: Option<String>,
    pub repository: Option<String>,
    pub docs_url: Option<String>,
    pub tags: Vec<String>,
    pub network: Option<String>,
    pub favorite: bool,
}

/// Campo opcional de un PATCH: omitido = `None`, `null` = `Some(None)`.
pub type Clearable<T> = Option<Option<T>>;

pub(crate) fn clearable<'de, T, D>(deserializer: D) -> Result<Clearable<T>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// `PATCH /api/v1/hosts/{id}`. Omitir un campo lo conserva; `null` lo vacía.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HostPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(deserialize_with = "clearable", skip_serializing_if = "Option::is_none")]
    pub address: Clearable<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
}

/// `PATCH /api/v1/services/{host}/{id}`. Omitir un campo lo conserva; `null` lo vacía.
/// `host_id` mueve el servicio a otra máquina.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServicePatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(deserialize_with = "clearable", skip_serializing_if = "Option::is_none")]
    pub url: Clearable<String>,
    #[serde(deserialize_with = "clearable", skip_serializing_if = "Option::is_none")]
    pub description: Clearable<String>,
    #[serde(deserialize_with = "clearable", skip_serializing_if = "Option::is_none")]
    pub icon: Clearable<String>,
    #[serde(deserialize_with = "clearable", skip_serializing_if = "Option::is_none")]
    pub version: Clearable<String>,
    #[serde(deserialize_with = "clearable", skip_serializing_if = "Option::is_none")]
    pub repository: Clearable<String>,
    #[serde(deserialize_with = "clearable", skip_serializing_if = "Option::is_none")]
    pub docs_url: Clearable<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(deserialize_with = "clearable", skip_serializing_if = "Option::is_none")]
    pub network: Clearable<String>,
    #[serde(deserialize_with = "clearable", skip_serializing_if = "Option::is_none")]
    pub alias: Clearable<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub favorite: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub maintenance: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub off_home: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort_order: Option<i64>,
    #[serde(deserialize_with = "clearable", skip_serializing_if = "Option::is_none")]
    pub section: Clearable<String>,
    #[serde(deserialize_with = "clearable", skip_serializing_if = "Option::is_none")]
    pub card: Clearable<Vec<CardField>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_distingue_omitido_de_null() {
        let patch: ServicePatch = serde_json::from_str(r#"{"url":null,"alias":"x"}"#).unwrap();
        assert_eq!(patch.url, Some(None));
        assert_eq!(patch.alias, Some(Some("x".into())));
        assert_eq!(patch.description, None);
        assert_eq!(serde_json::to_string(&patch).unwrap(), r#"{"url":null,"alias":"x"}"#);
    }
}
