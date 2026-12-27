//! Si ha salido una versión de Siurell más nueva que la instalada.
use serde::{Deserialize, Serialize};

use crate::newer;

/// `GET` y `POST /api/v1/update`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Update {
    /// La instalada.
    pub version: String,
    /// La última publicada. `None` si aún no se sabe.
    pub latest: Option<String>,
    /// Qué cambia en ella.
    pub url: Option<String>,
    /// Cuándo se preguntó, en segundos desde 1970.
    pub checked_at: Option<i64>,
    /// Falló la última pregunta: `latest` es de antes.
    pub failed: bool,
}

impl Update {
    /// La que hay para instalar, si es más nueva.
    pub fn available(&self) -> Option<&str> {
        self.latest.as_deref().filter(|latest| newer(latest, &self.version))
    }
}
