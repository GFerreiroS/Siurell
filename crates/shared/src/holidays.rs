//! De dónde son los festivos del calendario.
use serde::{Deserialize, Serialize};

/// Un país por línea, con las regiones que tienen festivos propios: `ES|Spain|ES-AN=Andalucía|…`. Son los de
/// Nager.Date con los nombres de ISO 3166-2. A los que le faltan, `IN|India|@indian`, los pone el calendario
/// público de Google con ese nombre.
const COUNTRIES: &str = include_str!("countries.txt");

/// De esta región se saben también los de cada municipio.
pub const REGION_WITH_TOWNS: &str = "ES-IB";

/// `GET` y `PUT /api/v1/holidays`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HolidaySource {
    /// `ES`.
    pub country: Option<String>,
    /// `ES-IB`.
    pub region: Option<String>,
    pub town: Option<String>,
    /// La dirección de un calendario `.ics`: lo de un pueblo, un colegio o un país que falte.
    pub calendar: Option<String>,
}

impl HolidaySource {
    /// Quita lo que no puede ser: una región de otro país, o un municipio de otra región.
    pub fn tidy(mut self) -> Self {
        self.country = self.country.filter(|code| country(code).is_some());
        let regions = self.country.as_deref().map(regions).unwrap_or_default();
        self.region = self.region.filter(|region| regions.iter().any(|(code, _)| code == region));
        let towns = self.region.as_deref() == Some(REGION_WITH_TOWNS);
        self.town = self.town.filter(|town| towns && !town.is_empty() && town.len() <= 100);
        self
    }
}

/// Respuesta de `PUT /api/v1/holidays`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HolidaysFound {
    /// Días de este año y el que viene.
    pub days: usize,
    /// Qué no se ha podido leer.
    pub error: Option<String>,
}

/// Código y nombre de cada país.
pub fn countries() -> impl Iterator<Item = (&'static str, &'static str)> {
    COUNTRIES.lines().filter_map(|line| {
        let mut fields = line.split('|');
        Some((fields.next()?, fields.next()?))
    })
}

pub fn country(code: &str) -> Option<&'static str> {
    countries().find(|(found, _)| *found == code).map(|(_, name)| name)
}

/// Código y nombre de las regiones con festivos propios.
pub fn regions(country: &str) -> Vec<(&'static str, &'static str)> {
    let line = COUNTRIES.lines().find(|line| line.split('|').next() == Some(country));
    line.into_iter()
        .flat_map(|line| line.split('|').skip(2))
        .filter_map(|region| region.split_once('='))
        .collect()
}

/// El calendario de un país que no está en Nager.Date.
pub fn country_calendar(country: &str) -> Option<String> {
    let line = COUNTRIES.lines().find(|line| line.split('|').next() == Some(country))?;
    let name = line.split('|').nth(2)?.strip_prefix('@')?;
    Some(format!(
        "https://calendar.google.com/calendar/ical/en.{name}.official%23holiday%40group.v.calendar.google.com/public/basic.ics"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paises_y_regiones() {
        assert!(countries().count() > 200);
        assert_eq!(country("JP"), Some("Japan"));
        assert!(regions("ES").contains(&("ES-IB", "Illes Balears")));
        assert_eq!((regions("JP"), regions("nada")), (vec![], vec![]));
        assert!(country_calendar("IN").unwrap().contains("/en.indian.official%23"));
        assert_eq!((country_calendar("ES"), country_calendar("JP"), regions("IN")), (None, None, vec![]));
        for (code, _) in countries() {
            assert!(regions(code).iter().all(|(region, name)| region.starts_with(code) && !name.is_empty()));
        }
    }

    #[test]
    fn solo_lo_que_encaja() {
        let source = |country: &str, region: &str, town: &str| HolidaySource {
            country: Some(country.into()),
            region: Some(region.into()),
            town: Some(town.into()),
            calendar: None,
        };
        let palma = source("ES", "ES-IB", "Palma");
        assert_eq!(palma.clone().tidy(), palma);
        let other = source("DE", "ES-IB", "Palma").tidy();
        assert_eq!((other.country.as_deref(), other.region, other.town), (Some("DE"), None, None));
        assert_eq!(source("XX", "", "").tidy(), HolidaySource::default());
    }
}
