//! Lo que enseña la pestaña de inicio además de los servicios y el calendario: el tiempo.
use serde::{Deserialize, Serialize};

/// Resultado de `GET /api/v1/places?q=` y cuerpo de `PUT /api/v1/weather`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    pub name: String,
    /// Región y país, para distinguir dos sitios que se llaman igual.
    #[serde(default)]
    pub region: String,
    pub latitude: f64,
    pub longitude: f64,
}

/// `GET /api/v1/today`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Today {
    /// La ciudad elegida, aunque aún no se sepa qué tiempo hace.
    pub place: Option<Place>,
    pub weather: Option<Weather>,
    /// Por qué falló el último intento.
    pub weather_error: Option<String>,
    /// Aún no se ha leído: el servidor acaba de arrancar.
    pub pending: bool,
}

/// Temperaturas en grados Celsius y fechas en segundos desde 1970.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Weather {
    pub at: i64,
    /// Diferencia de la ciudad con UTC, en segundos.
    pub utc_offset: i32,
    pub now: Hour,
    pub feels: f64,
    /// Las próximas 24 horas.
    pub hours: Vec<Hour>,
    pub days: Vec<Day>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Hour {
    pub at: i64,
    pub temp: f64,
    /// Código de la Organización Meteorológica Mundial.
    pub code: u8,
    /// ¿Es de día?
    pub sunny: bool,
    /// Probabilidad de lluvia, en tanto por ciento.
    pub rain: Option<u8>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Day {
    /// Comienzo del día en la ciudad.
    pub at: i64,
    pub code: u8,
    pub min: f64,
    pub max: f64,
    pub rain: Option<u8>,
}
