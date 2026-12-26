//! Festivos del país, la región y el municipio que se elijan. Los da Nager.Date; los de los municipios de las
//! Illes Balears, los datos abiertos del Govern, y el resto, un calendario `.ics`.
use std::{collections::BTreeMap, time::Duration};

use chrono::{DateTime, Datelike, NaiveDate, Utc};
use chrono_tz::Tz;
use serde::Deserialize;
use siurell_shared::{
    CalendarEvent, HolidaySource, HolidaysFound, REGION_WITH_TOWNS, country_calendar, regions,
};

use crate::{
    api::events::setting,
    app::AppState,
    db::Db,
    error::ApiResult,
    http::{self, Failure},
    ics,
};

/// Clave en `settings`.
pub const SOURCE: &str = "holidays";
const REFRESH: Duration = Duration::from_secs(24 * 3600);
const RETRY: Duration = Duration::from_secs(15 * 60);
/// Los de todo el país y los del calendario no llevan sitio al enseñarlos.
const COUNTRY: &str = "country";
const CALENDAR: &str = "calendar";
/// Un calendario que no es de festivos podría traer miles.
const MAX_DAYS: usize = 200;
const DAY: i64 = 86_400;

type Days = BTreeMap<NaiveDate, String>;

pub async fn run(state: AppState) {
    // La red del servidor tarda un poco en estar lista.
    tokio::time::sleep(Duration::from_secs(25)).await;
    loop {
        let fine = match refresh(&state.db).await {
            Ok(found) => found.error.is_none(),
            Err(err) => {
                eprintln!("can't update the holidays: {err}");
                false
            }
        };
        tokio::time::sleep(if fine { REFRESH } else { RETRY }).await;
    }
}

pub async fn source(db: &Db) -> ApiResult<HolidaySource> {
    Ok(setting(db, SOURCE).await?.and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default())
}

/// Los de este año y el que viene. Lo que no se ha podido leer se queda como estaba.
pub async fn refresh(db: &Db) -> ApiResult<HolidaysFound> {
    let source = source(db).await?;
    let year = Utc::now().year();
    let mut error = None;
    for year in [year, year + 1] {
        if let Some(country) = source.country.as_ref().filter(|code| country_calendar(code).is_none()) {
            let url = format!("https://date.nager.at/api/v3/PublicHolidays/{year}/{country}");
            match http::call(url, None).await.map(|answer| read_general(answer, source.region.as_deref())) {
                Ok((general, region)) if !general.is_empty() => {
                    save(db, year, COUNTRY, &general).await?;
                    let name = source.region.as_deref().and_then(|code| {
                        regions(country).into_iter().find(|(found, _)| *found == code).map(|(_, name)| name)
                    });
                    if let Some(name) = name {
                        save(db, year, name, &region).await?;
                    }
                }
                Ok(_) => {}
                Err(_) => error = Some("The holidays of that country can't be read right now."),
            }
        }
        if let Some(town) = &source.town {
            match towns(year).await {
                Ok(Some(csv)) => save(db, year, town, &read_town(&csv, town, year)).await?,
                Ok(None) => {}
                Err(_) => error = Some("The holidays of that town can't be read right now."),
            }
        }
    }
    let calendars = [
        (
            COUNTRY,
            source.country.as_deref().and_then(country_calendar),
            "The holidays of that country can't be read right now.",
        ),
        (CALENDAR, source.calendar.clone(), "There is no calendar at that address."),
    ];
    for (place, url, problem) in calendars {
        let Some(url) = url else { continue };
        let file = http::text(url).await.ok();
        match file.and_then(|text| read_calendar(&text, year)) {
            Some(days) => {
                for year in [year, year + 1] {
                    let days = days.iter().filter(|(day, _)| day.year() == year);
                    save(db, year, place, &days.map(|(day, name)| (*day, name.clone())).collect()).await?;
                }
            }
            None => error = Some(problem),
        }
    }
    let days: i64 = sqlx::query_scalar("SELECT count(DISTINCT day) FROM holidays WHERE day >= ?")
        .bind(format!("{year}-01-01"))
        .fetch_one(db)
        .await?;
    Ok(HolidaysFound { days: days as usize, error: error.map(Into::into) })
}

/// Al cambiar de sitio, los de antes sobran.
pub async fn forget(db: &Db) -> ApiResult<()> {
    sqlx::query("DELETE FROM holidays").execute(db).await?;
    Ok(())
}

/// Todos los municipios de las islas. `None` si los de ese año aún no están publicados: salen en otoño.
async fn towns(year: i32) -> Result<Option<String>, Failure> {
    let url = format!(
        "https://intranet.caib.es/opendatacataleg/api/3/action/package_show\
         ?id=calendari-laboral-general-i-local-illes-balears-{year}"
    );
    let dataset = match http::call(url, None).await {
        Err(Failure { status: Some(404), .. }) => return Ok(None),
        answer => answer?,
    };
    let resources = dataset["result"]["resources"].as_array().into_iter().flatten();
    let file = resources.filter(|r| r["format"] == "CSV").find_map(|r| r["url"].as_str());
    // La dirección viene de fuera: solo se sigue si es suya.
    let Some(file) = file.filter(|url| url.starts_with("https://intranet.caib.es/")) else { return Ok(None) };
    http::text(file.into()).await.map(Some)
}

/// Los nombres de los municipios de una región, si de ella se saben.
pub async fn town_names(region: &str) -> Result<Vec<String>, Failure> {
    if region != REGION_WITH_TOWNS {
        return Ok(Vec::new());
    }
    let csv = towns(Utc::now().year()).await?.unwrap_or_default();
    let mut names: Vec<String> = local_lines(&csv).map(|(town, ..)| town.into()).collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup_by_key(|name| name.to_lowercase());
    Ok(names)
}

/// Los de todo el país y los de la región.
fn read_general(answer: serde_json::Value, region: Option<&str>) -> (Days, Days) {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Found {
        date: String,
        local_name: String,
        global: bool,
        counties: Option<Vec<String>>,
        #[serde(default)]
        types: Vec<String>,
    }
    let found: Vec<Found> = serde_json::from_value(answer).unwrap_or_default();
    let (mut general, mut own) = (Days::new(), Days::new());
    for day in found {
        let Ok(date) = day.date.parse() else { continue };
        // Los que solo se celebran, o solo cierran los bancos o los colegios, no son fiesta.
        if !day.types.is_empty() && !day.types.iter().any(|kind| kind == "Public") {
            continue;
        }
        // El único de España que viene sin traducir.
        let name = match (day.local_name.as_str(), region) {
            ("Feast of Saint Stephen", Some(region)) if region.starts_with("ES-") => "San Esteban",
            (name, _) => name,
        };
        if day.global {
            put(&mut general, date, name);
        } else if day.counties.is_some_and(|all| all.iter().any(|county| Some(county.as_str()) == region)) {
            put(&mut own, date, name);
        }
    }
    (general, own)
}

/// Dos fiestas el mismo día van juntas.
fn put(days: &mut Days, date: NaiveDate, name: &str) {
    let name: String = name.trim().chars().take(100).collect();
    if name.is_empty() {
        return;
    }
    let old = days.entry(date).or_default();
    if old.is_empty() {
        *old = name;
    } else if !old.contains(&name) && old.len() < 200 {
        *old = format!("{old}, {name}");
    }
}

/// Municipio, fecha y nombre de cada fiesta local. Columnas: isla, ámbito, municipio, localidad, fecha y nombre.
fn local_lines(csv: &str) -> impl Iterator<Item = (&str, &str, &str)> {
    csv.lines().filter_map(|line| {
        let mut fields = line.splitn(6, ',').map(|field| field.trim().trim_matches('"'));
        let (_, scope, town) = (fields.next()?, fields.next()?, fields.next()?);
        let (_, day, name) = (fields.next()?, fields.next()?, fields.next()?);
        (scope == "Local").then_some((town, day, name))
    })
}

fn read_town(csv: &str, town: &str, year: i32) -> Days {
    let mut days = Days::new();
    let same = |found: &str| found.to_lowercase() == town.to_lowercase();
    for (_, day, name) in local_lines(csv).filter(|(found, ..)| same(found)) {
        if let Some(date) = date(day, year) {
            put(&mut days, date, name);
        }
    }
    days
}

/// Los de este año y el que viene de un archivo `.ics`. `None` si no lo es.
fn read_calendar(text: &str, year: i32) -> Option<Days> {
    let file = ics::split(text, Tz::UTC)?;
    let start = |year| {
        NaiveDate::from_ymd_opt(year, 1, 1).map(|day| day.and_time(Default::default()).and_utc().timestamp())
    };
    let (from, to) = (start(year)?, start(year + 2)?);
    let mut days = Days::new();
    for (_, block) in &file.blocks {
        for event in ics::between(block, from, to, file.zone) {
            let (first, last) = (event.start.max(from), event.end.min(to).max(event.start + 1) - 1);
            for day in first.div_euclid(DAY)..=last.div_euclid(DAY) {
                if days.len() >= MAX_DAYS {
                    return Some(days);
                }
                if let Some(date) = DateTime::from_timestamp(day * DAY, 0) {
                    put(&mut days, date.date_naive(), &event.title);
                }
            }
        }
    }
    Some(days)
}

/// La fecha va en catalán: «20 de gener».
fn date(text: &str, year: i32) -> Option<NaiveDate> {
    const MONTHS: [&str; 12] = [
        "gener", "febrer", "març", "abril", "maig", "juny", "juliol", "agost", "setembre", "octubre",
        "novembre", "desembre",
    ];
    // Otros años, 24/06/2024.
    if let Ok(date) = NaiveDate::parse_from_str(text, "%d/%m/%Y") {
        return Some(date).filter(|date| date.year() == year);
    }
    let (day, rest) = text.split_once(' ')?;
    let month = MONTHS.iter().position(|month| rest.ends_with(month))?;
    NaiveDate::from_ymd_opt(year, month as u32 + 1, day.parse().ok()?)
}

async fn save(db: &Db, year: i32, place: &str, days: &Days) -> ApiResult<()> {
    let mut tx = db.begin().await?;
    sqlx::query("DELETE FROM holidays WHERE place = ? AND day BETWEEN ? AND ?")
        .bind(place)
        .bind(format!("{year}-01-01"))
        .bind(format!("{year}-12-31"))
        .execute(&mut *tx)
        .await?;
    for (day, name) in days {
        sqlx::query("INSERT INTO holidays (day, place, name) VALUES (?, ?, ?)")
            .bind(day.to_string())
            .bind(place)
            .bind(name)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Los que tocan entre dos momentos, como eventos de todo el día.
pub async fn between(db: &Db, from: i64, to: i64) -> ApiResult<Vec<CalendarEvent>> {
    let rows: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT unixepoch(day) AS start, place, name FROM holidays
         WHERE unixepoch(day) < ? AND unixepoch(day) + 86400 > ?",
    )
    .bind(to)
    .bind(from)
    .fetch_all(db)
    .await?;
    let events = rows.into_iter().map(|(start, place, title)| CalendarEvent {
        title,
        location: (place != COUNTRY && place != CALENDAR).then_some(place),
        start,
        end: start + DAY,
        all_day: true,
        holiday: true,
        ..Default::default()
    });
    Ok(events.collect())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::app::testing::TestApp;

    #[test]
    fn lee_los_generales() {
        let answer = json!([
            {"date": "2026-12-25", "localName": "Navidad", "global": true, "counties": null, "types": ["Public"]},
            {"date": "2026-12-24", "localName": "Nochebuena", "global": true, "counties": null, "types": ["Bank"]},
            {"date": "2026-12-26", "localName": "Feast of Saint Stephen", "global": false,
                "counties": ["ES-CT", "ES-IB"]},
            {"date": "2026-02-28", "localName": "Día de Andalucía", "global": false, "counties": ["ES-AN"]},
        ]);
        let (spain, islands) = read_general(answer.clone(), Some("ES-IB"));
        assert_eq!(spain.into_values().collect::<Vec<_>>(), ["Navidad"]);
        assert_eq!(islands.into_values().collect::<Vec<_>>(), ["San Esteban"]);
        assert!(read_general(answer, None).1.is_empty());
        assert!(read_general(json!({"error": "no"}), None).0.is_empty());
    }

    #[test]
    fn lee_los_de_un_municipio() {
        let csv = "Illa,Àmbit,Municipi,Localitat,Data,Nom festa\r\n\
            Illes Balears,Nacional,Illes Balears,Illes Balears,1 de gener,Cap d’any\r\n\
            Mallorca,Local,Palma,Palma,20 de gener,Sant Sebastià\r\n\
            Mallorca,Local,Palma,Palma,12 d'abril,Prova\r\n\
            Mallorca,Local,Bunyola,Palmanyola,21 de setembre,Sant Mateu\r\n\
            MALLORCA,Local,PALMA,Palma,26/12/2027,\"Sant Esteve, segona Festa\"\r\n\
            Mallorca,Local,Palma,Palma,31 de febrer,No existe\r\n";
        let days: Vec<_> =
            read_town(csv, "Palma", 2027).into_iter().map(|(day, name)| format!("{day} {name}")).collect();
        assert_eq!(
            days,
            ["2027-01-20 Sant Sebastià", "2027-04-12 Prova", "2027-12-26 Sant Esteve, segona Festa"]
        );
    }

    #[test]
    fn lee_un_calendario() {
        let event = |uid: &str, rest: &str| format!("BEGIN:VEVENT\r\nUID:{uid}\r\n{rest}\r\nEND:VEVENT\r\n");
        let text = format!(
            "BEGIN:VCALENDAR\r\n{}{}{}END:VCALENDAR\r\n",
            event("a", "DTSTART;VALUE=DATE:20270101\r\nDTEND;VALUE=DATE:20270103\r\nSUMMARY:New Year"),
            event("b", "DTSTART;VALUE=DATE:20270101\r\nDTEND;VALUE=DATE:20270102\r\nSUMMARY:Other"),
            event("c", "DTSTART;VALUE=DATE:20200606\r\nDTEND;VALUE=DATE:20200607\r\nSUMMARY:Old"),
        );
        let days = read_calendar(&text, 2026).unwrap();
        let days: Vec<_> = days.into_iter().map(|(day, name)| format!("{day} {name}")).collect();
        assert_eq!(days, ["2027-01-01 New Year, Other", "2027-01-02 New Year"]);
        assert!(read_calendar("<html>", 2026).is_none());
    }

    #[tokio::test]
    async fn salen_en_el_calendario() {
        let app = TestApp::admin().await;
        let day = |text: &str, name: &str| Days::from([(text.parse().unwrap(), name.to_string())]);
        save(&app.state.db, 2026, COUNTRY, &day("2026-12-25", "Vieja")).await.unwrap();
        save(&app.state.db, 2026, COUNTRY, &day("2026-12-25", "Navidad")).await.unwrap();
        save(&app.state.db, 2027, "Palma", &day("2027-01-20", "Sant Sebastià")).await.unwrap();
        let (_, events) = app.call("GET", "/api/v1/calendar?from=1798160000&to=1798200000", None).await;
        assert_eq!(
            events,
            json!([{"id": 0, "title": "Navidad", "location": null, "start": 1798156800, "end": 1798243200,
                "all_day": true, "repeats": false, "holiday": true}])
        );
        let (_, events) = app.call("GET", "/api/v1/calendar?from=1800000000&to=1801000000", None).await;
        assert_eq!((&events[0]["title"], &events[0]["location"]), (&json!("Sant Sebastià"), &json!("Palma")));
    }
}
