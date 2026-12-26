//! Repositorios de GitHub que se siguen.
use serde::{Deserialize, Serialize};

use crate::Info;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub name: String,
    pub url: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Repository {
    /// `propietario/repositorio`.
    pub full_name: String,
    pub description: Option<String>,
    /// Descargas, estrellas, incidencias…
    pub info: Info,
    pub release: Option<Link>,
    /// Compilaciones de la rama principal cuya última vez ha fallado.
    pub failing: Vec<Link>,
    /// Cuándo se leyó por última vez.
    pub synced_at: String,
    /// Por qué falló el último intento. Lo demás es lo último que se supo.
    pub error: Option<String>,
}

/// `POST /api/v1/repositories`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepositoryAdd {
    /// `propietario/repositorio` o su dirección en github.com.
    pub repository: String,
}
