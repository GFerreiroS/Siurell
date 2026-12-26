//! Cómo se ordena la portada y cuánto tiempo ha funcionado cada servicio.
use serde::{Deserialize, Serialize};

/// Datos que caben en una tarjeta.
pub const MAX_CARD: usize = 6;
pub const MAX_SECTION: usize = 40;

/// Un dato de la tarjeta. Se pone verde, amarillo o rojo si tiene algún límite.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CardField {
    /// Tal como lo envía el servicio en `info`.
    pub name: String,
    /// Los límites avisan al bajar en vez de al subir.
    pub below: bool,
    pub warn: Option<f64>,
    pub bad: Option<f64>,
}

impl CardField {
    /// `ok`, `warn` o `bad`. `None` si no tiene límites.
    pub fn level(&self, value: f64) -> Option<&'static str> {
        if self.warn.is_none() && self.bad.is_none() {
            return None;
        }
        let past = |limit: Option<f64>| {
            limit.is_some_and(|limit| if self.below { value <= limit } else { value >= limit })
        };
        Some(match () {
            () if past(self.bad) => "bad",
            () if past(self.warn) => "warn",
            () => "ok",
        })
    }
}

/// `PUT /api/v1/layout`: el orden completo de la portada.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub services: Vec<LayoutItem>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutItem {
    pub host_id: String,
    pub id: String,
    /// `None`: «Apps» o «Background», según tenga web o no.
    #[serde(default)]
    pub section: Option<String>,
}

/// Horas y días que cuenta `Uptime`.
pub const UPTIME_HOURS: usize = 24;
pub const UPTIME_DAYS: usize = 30;

/// `GET /api/v1/uptime`: parte del tiempo que ha funcionado un servicio, de 0 a 1.
/// `None` es un tramo en el que aún no se vigilaba.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Uptime {
    pub host_id: String,
    pub id: String,
    pub day: Option<f64>,
    pub month: Option<f64>,
    /// La última es la hora que acaba ahora.
    pub hours: Vec<Option<f64>>,
    pub days: Vec<Option<f64>>,
    /// Milisegundos que tarda en responder, medidos por su máquina.
    pub latency: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colores_de_un_dato() {
        let up = CardField { warn: Some(75.0), bad: Some(90.0), ..Default::default() };
        assert_eq!([10.0, 75.0, 95.0].map(|v| up.level(v)), [Some("ok"), Some("warn"), Some("bad")]);
        let down = CardField { below: true, bad: Some(0.0), ..Default::default() };
        assert_eq!([3.0, 0.0].map(|v| down.level(v)), [Some("ok"), Some("bad")]);
        assert_eq!(CardField::default().level(5.0), None);
    }
}
