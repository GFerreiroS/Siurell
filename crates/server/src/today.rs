//! Pregunta fuera por el tiempo (Open-Meteo, sin clave). Lo último está en la RAM.
use std::time::Duration;

use serde::Deserialize;
use siurell_shared::{Day, Hour, Place, Today, Weather};
use tokio::sync::Mutex;

use crate::{
    api::events::setting,
    app::AppState,
    db::Db,
    error::ApiResult,
    http::{self, Failure},
};

/// Clave en `settings`.
pub const PLACE: &str = "weather_place";
const REFRESH: Duration = Duration::from_secs(15 * 60);
/// Si algo ha fallado.
const RETRY: Duration = Duration::from_secs(2 * 60);
const HOURS: usize = 24;

#[derive(Default)]
pub struct Cache(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    /// Con el sitio del que es: al cambiar de ciudad, el anterior no vale.
    weather: Option<(Place, Weather)>,
    weather_error: Option<String>,
}

pub async fn run(state: AppState) {
    tokio::time::sleep(Duration::from_secs(1)).await;
    // Recién encendida la máquina, la red tarda un poco en estar lista.
    let mut retry = Duration::from_secs(20);
    loop {
        let fine = refresh(&state).await.unwrap_or_else(|err| {
            eprintln!("can't update the weather: {err}");
            false
        });
        tokio::time::sleep(if fine { REFRESH } else { retry }).await;
        retry = RETRY;
    }
}

/// Devuelve si ha ido bien.
async fn refresh(state: &AppState) -> ApiResult<bool> {
    Ok(match place(&state.db).await? {
        Some(place) => refresh_weather(state, place).await,
        None => true,
    })
}

pub async fn place(db: &Db) -> ApiResult<Option<Place>> {
    Ok(setting(db, PLACE).await?.and_then(|json| serde_json::from_str(&json).ok()))
}

pub async fn refresh_weather(state: &AppState, place: Place) -> bool {
    let result = forecast(&place).await;
    let mut inner = state.today.0.lock().await;
    match result {
        Ok(weather) => {
            inner.weather = Some((place, weather));
            inner.weather_error = None;
            true
        }
        Err(err) => {
            inner.weather_error = Some(explain(&err));
            false
        }
    }
}

/// El de la demo, que no pregunta a nadie: un día de invierno con algo de lluvia por la tarde.
pub async fn invent(state: &AppState) {
    let Ok(Some(place)) = place(&state.db).await else { return };
    let now = crate::memory::now();
    let hour = |at: i64| {
        let time = at.rem_euclid(86_400) / 3600;
        let wet = (15..19).contains(&time);
        Hour {
            at,
            temp: 11.0 + 4.0 * ((time as f64 - 14.0) / 24.0 * std::f64::consts::TAU).cos(),
            code: if wet { 61 } else { [0, 2, 1][(time / 8) as usize] },
            sunny: (8..18).contains(&time),
            rain: Some(if wet { 70 } else { 10 }),
        }
    };
    let midnight = now - now.rem_euclid(86_400);
    let days = [
        (2, 7.0, 15.0, 70),
        (1, 6.0, 16.0, 10),
        (0, 5.0, 17.0, 0),
        (3, 8.0, 15.0, 20),
        (61, 9.0, 13.0, 80),
        (80, 8.0, 14.0, 55),
        (1, 6.0, 15.0, 5),
    ];
    let days = days.into_iter().zip(0..).map(|((code, min, max, rain), n)| Day {
        at: midnight + n * 86_400,
        code,
        min,
        max,
        rain: Some(rain),
    });
    let weather = Weather {
        at: now,
        utc_offset: 0,
        now: hour(now),
        feels: hour(now).temp - 1.5,
        hours: (0..HOURS as i64).map(|n| hour(now - now % 3600 + n * 3600)).collect(),
        days: days.collect(),
    };
    state.today.0.lock().await.weather = Some((place, weather));
}

pub fn explain(err: &Failure) -> String {
    match err.status {
        Some(status) => format!("The weather service answered with error {status}."),
        None => "The weather service can't be reached from the server.".into(),
    }
}

impl Cache {
    pub async fn show(&self, place: Option<Place>) -> Today {
        let inner = self.0.lock().await;
        let weather = inner.weather.as_ref().filter(|(of, _)| Some(of) == place.as_ref());
        Today {
            pending: place.is_some() && weather.is_none() && inner.weather_error.is_none(),
            weather: weather.map(|(_, weather)| weather.clone()),
            weather_error: inner.weather_error.clone().filter(|_| place.is_some()),
            place,
        }
    }
}

pub async fn search(query: &str) -> Result<Vec<Place>, Failure> {
    let query: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
    let url = format!("https://geocoding-api.open-meteo.com/v1/search?count=8&language=en&name={query}");
    Ok(places(http::call(url, None).await?))
}

fn places(found: serde_json::Value) -> Vec<Place> {
    #[derive(Deserialize)]
    struct Found {
        name: String,
        latitude: f64,
        longitude: f64,
        admin1: Option<String>,
        country: Option<String>,
    }
    // Sin resultados no viene la lista.
    let found: Vec<Found> = serde_json::from_value(found["results"].clone()).unwrap_or_default();
    let places = found.into_iter().map(|p| Place {
        region: [p.admin1.filter(|region| *region != p.name), p.country]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(", "),
        name: p.name,
        latitude: p.latitude,
        longitude: p.longitude,
    });
    places.collect()
}

async fn forecast(place: &Place) -> Result<Weather, Failure> {
    // Con dos decimales (un kilómetro) sobra, y no se dice dónde vive nadie.
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={:.2}&longitude={:.2}\
         &current=temperature_2m,apparent_temperature,weather_code,is_day\
         &hourly=temperature_2m,weather_code,is_day,precipitation_probability\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max\
         &timezone=auto&timeformat=unixtime&forecast_days=6",
        place.latitude, place.longitude
    );
    let answer = http::call(url, None).await?;
    read_forecast(answer).ok_or(Failure { status: None, retry_after: None })
}

fn read_forecast(answer: serde_json::Value) -> Option<Weather> {
    #[derive(Deserialize)]
    struct Answer {
        utc_offset_seconds: i32,
        current: Current,
        hourly: Hourly,
        daily: Daily,
    }
    #[derive(Deserialize)]
    struct Current {
        time: i64,
        temperature_2m: f64,
        apparent_temperature: f64,
        weather_code: u8,
        is_day: u8,
    }
    #[derive(Deserialize)]
    struct Hourly {
        time: Vec<i64>,
        temperature_2m: Vec<Option<f64>>,
        weather_code: Vec<Option<u8>>,
        is_day: Vec<Option<u8>>,
        precipitation_probability: Vec<Option<u8>>,
    }
    #[derive(Deserialize)]
    struct Daily {
        time: Vec<i64>,
        weather_code: Vec<Option<u8>>,
        temperature_2m_max: Vec<Option<f64>>,
        temperature_2m_min: Vec<Option<f64>>,
        precipitation_probability_max: Vec<Option<u8>>,
    }
    fn get<T: Copy>(list: &[Option<T>], i: usize) -> Option<T> {
        list.get(i).copied().flatten()
    }
    let Answer { utc_offset_seconds, current, hourly, daily } = serde_json::from_value(answer).ok()?;
    let hours = hourly.time.iter().enumerate().filter(|(_, at)| **at > current.time).filter_map(|(i, at)| {
        Some(Hour {
            at: *at,
            temp: get(&hourly.temperature_2m, i)?,
            code: get(&hourly.weather_code, i)?,
            sunny: get(&hourly.is_day, i)? == 1,
            rain: get(&hourly.precipitation_probability, i),
        })
    });
    let days = daily.time.iter().enumerate().filter_map(|(i, at)| {
        Some(Day {
            at: *at,
            code: get(&daily.weather_code, i)?,
            min: get(&daily.temperature_2m_min, i)?,
            max: get(&daily.temperature_2m_max, i)?,
            rain: get(&daily.precipitation_probability_max, i),
        })
    });
    Some(Weather {
        at: current.time,
        utc_offset: utc_offset_seconds,
        now: Hour {
            at: current.time,
            temp: current.temperature_2m,
            code: current.weather_code,
            sunny: current.is_day == 1,
            rain: None,
        },
        feels: current.apparent_temperature,
        hours: hours.take(HOURS).collect(),
        days: days.collect(),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn lee_el_tiempo() {
        let answer = json!({
            "utc_offset_seconds": 3600, "timezone": "Europe/Madrid",
            "current": {"time": 7200, "interval": 900, "temperature_2m": 9.4, "apparent_temperature": 7.0,
                "weather_code": 61, "is_day": 0},
            "hourly": {"time": [3600, 7200, 10800, 14400], "temperature_2m": [1.0, 2.0, 3.0, null],
                "weather_code": [0, 0, 3, 3], "is_day": [0, 0, 1, 1],
                "precipitation_probability": [0, 0, null, 5]},
            "daily": {"time": [0], "weather_code": [80], "temperature_2m_max": [11.2],
                "temperature_2m_min": [3.0], "precipitation_probability_max": [90]},
        });
        let weather = read_forecast(answer).unwrap();
        assert_eq!((weather.now.temp, weather.now.sunny, weather.feels), (9.4, false, 7.0));
        // Solo lo que queda por venir y está completo.
        assert_eq!(weather.hours, [Hour { at: 10800, temp: 3.0, code: 3, sunny: true, rain: None }]);
        assert_eq!(weather.days, [Day { at: 0, code: 80, min: 3.0, max: 11.2, rain: Some(90) }]);
        assert!(read_forecast(json!({"error": true})).is_none());
    }

    #[test]
    fn lee_los_sitios() {
        let found = json!({"results": [
            {"name": "Madrid", "latitude": 40.4, "longitude": -3.7, "admin1": "Madrid", "country": "Spain"},
            {"name": "Madrid", "latitude": 1.0, "longitude": 2.0, "admin1": "Iowa", "country": "United States"},
        ]});
        let regions: Vec<_> = places(found).into_iter().map(|p| p.region).collect();
        assert_eq!(regions, ["Spain", "Iowa, United States"]);
        assert!(places(json!({"generationtime_ms": 1})).is_empty());
    }

    #[tokio::test]
    async fn al_cambiar_de_ciudad_no_sale_la_anterior() {
        let place = |name: &str| Place { name: name.into(), ..Default::default() };
        let cache = Cache::default();
        cache.0.lock().await.weather = Some((place("Gijón"), Weather::default()));
        assert!(cache.show(Some(place("Gijón"))).await.weather.is_some());
        assert!(cache.show(Some(place("Vigo"))).await.weather.is_none());
        assert!(cache.show(None).await.weather.is_none());
    }
}
