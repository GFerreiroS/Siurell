//! Lee y escribe calendarios iCal (RFC 5545): lo justo para saber qué hay en unos días y para cambiarlo.
use std::collections::HashSet;

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;
use rrule::{RRule, RRuleSet, Unvalidated};
use siurell_shared::{CalendarEvent, EventDraft, Repeat};

pub const MAX_TITLE: usize = 200;
/// Una línea no puede pasar de 75 bytes: el resto va en la siguiente, tras un espacio.
const MAX_LINE: usize = 74;
/// Veces que puede salir un mismo evento.
const MAX_REPEATS: u16 = 100;
/// Lo que Outlook llama de otra manera.
const WINDOWS_ZONES: &[(&str, Tz)] = &[
    ("Romance Standard Time", Tz::Europe__Madrid),
    ("W. Europe Standard Time", Tz::Europe__Berlin),
    ("Central Europe Standard Time", Tz::Europe__Budapest),
    ("Central European Standard Time", Tz::Europe__Warsaw),
    ("GMT Standard Time", Tz::Europe__London),
    ("GTB Standard Time", Tz::Europe__Bucharest),
    ("Eastern Standard Time", Tz::America__New_York),
    ("Central Standard Time", Tz::America__Chicago),
    ("Mountain Standard Time", Tz::America__Denver),
    ("Pacific Standard Time", Tz::America__Los_Angeles),
];

/// Los eventos de un archivo, cada uno con su identificador y tal como venían.
pub struct File {
    pub zone: Tz,
    /// El mismo identificador se repite si se ha cambiado algún día suelto de una serie.
    pub blocks: Vec<(String, String)>,
}

/// `None` si no es un calendario. `zone` vale para las horas que no dicen de dónde son.
pub fn split(text: &str, zone: Tz) -> Option<File> {
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if !text.get(..15).is_some_and(|start| start.eq_ignore_ascii_case("BEGIN:VCALENDAR")) {
        return None;
    }
    let mut file = File { zone, blocks: Vec::new() };
    let mut block: Option<String> = None;
    for line in text.lines().map(|line| line.trim_end_matches('\r')) {
        if line.eq_ignore_ascii_case("BEGIN:VEVENT") {
            block = Some(String::new());
        } else if let (None, Some((name, value))) = (&block, line.split_once(':'))
            && name.eq_ignore_ascii_case("X-WR-TIMEZONE")
        {
            file.zone = named_zone(value).unwrap_or(zone);
        }
        let Some(text) = &mut block else { continue };
        text.push_str(line);
        text.push_str("\r\n");
        if line.eq_ignore_ascii_case("END:VEVENT") {
            let text = block.take()?;
            // Sin fecha no se puede enseñar.
            if let Some(event) = read(&text).first().and_then(|lines| Event::new(lines, zone)) {
                file.blocks.push((event.uid, text));
            }
        }
    }
    Some(file)
}

/// Las líneas de cada evento, sin las de sus avisos: también llevan título y duración.
fn read(text: &str) -> Vec<Vec<Line>> {
    let mut raw: Vec<Vec<Line>> = Vec::new();
    // Las partes abiertas.
    let mut open: Vec<String> = Vec::new();
    for line in unfold(text).iter().filter_map(|line| Line::parse(line)) {
        match (line.name.as_str(), open.last().map(String::as_str)) {
            ("BEGIN", _) => {
                open.push(line.value.to_ascii_uppercase());
                if line.value.eq_ignore_ascii_case("VEVENT") {
                    raw.push(Vec::new());
                }
            }
            ("END", _) => drop(open.pop()),
            (_, Some("VEVENT")) => {
                if let Some(event) = raw.last_mut() {
                    event.push(line);
                }
            }
            _ => {}
        }
    }
    raw
}

/// Las veces que tocan el tramo los eventos de `text`, por orden.
pub fn between(text: &str, from: i64, to: i64, zone: Tz) -> Vec<CalendarEvent> {
    let events: Vec<Event> = read(text).iter().filter_map(|lines| Event::new(lines, zone)).collect();
    // Un día suelto que se ha movido sustituye al que tocaba en la serie.
    let moved: HashSet<(&str, i64)> =
        events.iter().filter_map(|e| Some((e.uid.as_str(), e.replaces?.timestamp()))).collect();
    let mut found = Vec::new();
    for event in events.iter().filter(|e| !e.cancelled) {
        let length = event.length.max(Duration::zero());
        for start in event.starts(from - length.num_seconds(), to) {
            let start = start.timestamp();
            let end = start + length.num_seconds();
            let replaced = event.replaces.is_none() && moved.contains(&(event.uid.as_str(), start));
            if replaced || start >= to || end.max(start + 1) <= from {
                continue;
            }
            found.push(CalendarEvent {
                id: 0,
                title: event.title.clone(),
                location: event.location.clone(),
                start,
                end,
                all_day: event.all_day,
                repeats: event.rule.is_some() || event.replaces.is_some() || !event.also.is_empty(),
                holiday: false,
            });
        }
    }
    found.sort_by_key(|e| (e.start, !e.all_day, e.end));
    found
}

/// El evento como se edita, con las horas de `zone`. `None` si no se puede leer.
pub fn draft(text: &str, own_zone: Tz, zone: Tz) -> Option<EventDraft> {
    let events: Vec<Event> = read(text).iter().filter_map(|lines| Event::new(lines, own_zone)).collect();
    let event = events.iter().find(|e| e.replaces.is_none()).or(events.first())?;
    let end = event.start + event.length.max(Duration::zero());
    let (start, end) = if event.all_day {
        // El final de iCal es el día siguiente.
        let last = (end - Duration::days(1)).max(event.start);
        (event.start.format("%Y-%m-%d").to_string(), last.format("%Y-%m-%d").to_string())
    } else {
        let local = |time: DateTime<Tz>| time.with_timezone(&zone).format("%Y-%m-%dT%H:%M").to_string();
        (local(event.start), local(end))
    };
    Some(EventDraft {
        title: event.title.clone(),
        location: event.location.clone(),
        all_day: event.all_day,
        start,
        end,
        repeat: match &event.rule {
            Some(rule) => repeat(rule),
            None if !event.also.is_empty() => Repeat::Custom,
            None => Repeat::Never,
        },
        zone: zone.name().into(),
    })
}

fn repeat(rule: &str) -> Repeat {
    // Ni el intervalo de uno en uno ni en qué día empieza la semana cambian nada.
    let mut parts =
        rule.split(';').filter(|p| !p.is_empty() && *p != "INTERVAL=1" && !p.starts_with("WKST="));
    match (parts.next(), parts.next()) {
        (Some("FREQ=DAILY"), None) => Repeat::Daily,
        (Some("FREQ=WEEKLY"), None) => Repeat::Weekly,
        (Some("FREQ=MONTHLY"), None) => Repeat::Monthly,
        (Some("FREQ=YEARLY"), None) => Repeat::Yearly,
        _ => Repeat::Custom,
    }
}

/// Los instantes en que empieza y acaba lo escrito.
fn times(draft: &EventDraft, zone: Tz) -> Result<(NaiveDateTime, NaiveDateTime), &'static str> {
    let wrong = "Those dates can't be read.";
    let (start, end) = if draft.all_day {
        let day = |text: &str| NaiveDate::parse_from_str(text, "%Y-%m-%d").map_err(|_| wrong);
        let end = day(&draft.end)?.succ_opt().ok_or(wrong)?;
        (day(&draft.start)?.and_time(NaiveTime::MIN), end.and_time(NaiveTime::MIN))
    } else {
        let time = |text: &str| NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M").map_err(|_| wrong);
        (time(&draft.start)?, time(&draft.end)?)
    };
    if !(1900..2200).contains(&start.year()) || !(1900..2200).contains(&end.year()) {
        return Err(wrong);
    }
    let instant = |time: NaiveDateTime| instant(&time.format("%Y%m%dT%H%M%S").to_string(), zone);
    if end < start || instant(end) < instant(start) || (draft.all_day && end == start) {
        return Err("It ends before it starts.");
    }
    Ok((start, end))
}

/// Escribe un evento. `old` es lo que había, para conservar lo que aquí no se enseña.
pub fn write(
    draft: &EventDraft,
    uid: &str,
    old: Option<(&str, Tz)>,
    now: DateTime<Utc>,
) -> Result<String, &'static str> {
    let zone: Tz = draft.zone.parse().map_err(|_| "That time zone doesn't exist.")?;
    let (start, end) = times(draft, zone)?;
    let before = old.and_then(|(text, own)| self::draft(text, own, zone));
    let same = before
        .as_ref()
        .is_some_and(|b| (b.all_day, &b.start, b.repeat) == (draft.all_day, &draft.start, draft.repeat));
    let time = |name: &str, time: NaiveDateTime| match (draft.all_day, zone) {
        (true, _) => format!("{name};VALUE=DATE:{}", time.format("%Y%m%d")),
        (_, Tz::UTC) => format!("{name}:{}Z", time.format("%Y%m%dT%H%M%S")),
        _ => format!("{name};TZID={}:{}", zone.name(), time.format("%Y%m%dT%H%M%S")),
    };
    let mut lines = vec![
        format!("DTSTAMP:{}", now.format("%Y%m%dT%H%M%SZ")),
        format!("SUMMARY:{}", escape(&draft.title)),
        time("DTSTART", start),
        time("DTEND", end),
    ];
    lines.extend(draft.location.as_ref().map(|text| format!("LOCATION:{}", escape(text))));
    lines.extend(match draft.repeat {
        Repeat::Daily => Some("RRULE:FREQ=DAILY".into()),
        Repeat::Weekly => Some("RRULE:FREQ=WEEKLY".into()),
        Repeat::Monthly => Some("RRULE:FREQ=MONTHLY".into()),
        Repeat::Yearly => Some("RRULE:FREQ=YEARLY".into()),
        Repeat::Never | Repeat::Custom => None,
    });
    let mut out = String::from("BEGIN:VEVENT\r\n");
    lines.iter().for_each(|line| push_folded(&mut out, line));
    let Some((text, _)) = old else {
        push_folded(&mut out, &format!("UID:{uid}"));
        return Ok(out + "END:VEVENT\r\n");
    };
    let replaced = |name: &str| match name {
        "DTSTAMP" | "SUMMARY" | "DTSTART" | "DTEND" | "DURATION" | "LOCATION" => true,
        "RRULE" | "RDATE" => draft.repeat != Repeat::Custom,
        // Los días quitados de la serie dejan de tener sentido si la serie cambia.
        "EXDATE" => !same,
        _ => false,
    };
    let mut blocks = text.split_inclusive("END:VEVENT\r\n").map(unfold);
    let is_moved = |block: &Vec<String>| {
        block.iter().filter_map(|line| Line::parse(line)).any(|line| line.name == "RECURRENCE-ID")
    };
    let (moved, main): (Vec<_>, Vec<_>) = blocks.by_ref().partition(is_moved);
    let mut depth = 0;
    for line in main.first().or(moved.first()).into_iter().flatten() {
        let name = Line::parse(line).map(|line| line.name).unwrap_or_default();
        match name.as_str() {
            "BEGIN" => depth += 1,
            "END" => depth -= 1,
            _ => {}
        }
        let own = depth == 1;
        let opening = name == "BEGIN" && depth == 1;
        if !opening && !(own && (replaced(&name) || name == "RECURRENCE-ID")) {
            push_folded(&mut out, line);
        }
    }
    if same && !main.is_empty() {
        for line in moved.iter().flatten() {
            push_folded(&mut out, line);
        }
    }
    Ok(out)
}

/// Un archivo con todos los eventos.
pub fn export(events: &[String]) -> String {
    let head = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Siurell//EN\r\nCALSCALE:GREGORIAN\r\n\
        X-WR-CALNAME:Siurell\r\n";
    format!("{head}{}END:VCALENDAR\r\n", events.concat())
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace(';', "\\;").replace(',', "\\,").replace('\n', "\\n")
}

fn push_folded(out: &mut String, line: &str) {
    let mut length = 0;
    for c in line.chars() {
        if length + c.len_utf8() > MAX_LINE {
            out.push_str("\r\n ");
            length = 1;
        }
        out.push(c);
        length += c.len_utf8();
    }
    out.push_str("\r\n");
}

/// Junta las líneas partidas: las que empiezan por un espacio siguen a la anterior.
fn unfold(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        match (line.strip_prefix([' ', '\t']), lines.last_mut()) {
            (Some(rest), Some(last)) => last.push_str(rest),
            _ => lines.push(line.to_string()),
        }
    }
    lines
}

/// `DTSTART;TZID=Europe/Madrid:20261225T100000`.
struct Line {
    name: String,
    params: Vec<(String, String)>,
    value: String,
}

impl Line {
    fn parse(line: &str) -> Option<Self> {
        // Los dos puntos y el punto y coma entre comillas son del parámetro.
        let (mut quoted, mut cuts, mut end) = (false, Vec::new(), None);
        for (i, c) in line.char_indices() {
            match c {
                '"' => quoted = !quoted,
                ';' if !quoted => cuts.push(i),
                ':' if !quoted => {
                    end = Some(i);
                    break;
                }
                _ => {}
            }
        }
        let end = end?;
        cuts.push(end);
        let params = cuts.windows(2).filter_map(|cut| {
            let (key, value) = line[cut[0] + 1..cut[1]].split_once('=')?;
            Some((key.to_ascii_uppercase(), value.trim_matches('"').to_string()))
        });
        Some(Self {
            name: line[..cuts[0]].to_ascii_uppercase(),
            params: params.collect(),
            value: line[end + 1..].trim().to_string(),
        })
    }

    fn param(&self, name: &str) -> Option<&str> {
        self.params.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
    }

    /// Los instantes de la línea y si son días enteros.
    fn times(&self, zone: Tz) -> (Vec<DateTime<Tz>>, bool) {
        let zone = self.param("TZID").and_then(named_zone).unwrap_or(zone);
        let mut all_day = false;
        let times = self.value.split(',').filter_map(|text| {
            // De un periodo solo interesa cuándo empieza.
            let text = text.split('/').next()?.trim();
            if let Ok(day) = NaiveDate::parse_from_str(text, "%Y%m%d") {
                all_day = true;
                return Some(Tz::UTC.from_utc_datetime(&day.and_time(NaiveTime::MIN)));
            }
            instant(text, zone)
        });
        (times.collect(), all_day)
    }
}

fn instant(text: &str, zone: Tz) -> Option<DateTime<Tz>> {
    let utc = text.strip_suffix(['Z', 'z']);
    let time = NaiveDateTime::parse_from_str(utc.unwrap_or(text), "%Y%m%dT%H%M%S").ok()?;
    if utc.is_some() {
        return Some(Tz::UTC.from_utc_datetime(&time).with_timezone(&zone));
    }
    // Al adelantar el reloj hay una hora que no existe: vale la siguiente.
    let local = zone.from_local_datetime(&time).earliest();
    local.or_else(|| zone.from_local_datetime(&(time + Duration::hours(1))).earliest())
}

fn named_zone(name: &str) -> Option<Tz> {
    let name = name.trim();
    if let Some((_, zone)) = WINDOWS_ZONES.iter().find(|(known, _)| *known == name) {
        return Some(*zone);
    }
    // Algunos programas ponen delante su propia ruta: `/mozilla.org/20050126_1/Europe/Madrid`.
    let parts: Vec<_> = name.split('/').collect();
    (0..parts.len()).find_map(|skip| parts[skip..].join("/").parse().ok())
}

/// Quita las barras de escape y los saltos de línea.
fn clean(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n' | 'N') => out.push(' '),
                Some(c) => out.push(c),
                None => {}
            },
            c => out.push(c),
        }
    }
    let words: Vec<_> = out.split_whitespace().collect();
    words.join(" ").chars().take(MAX_TITLE).collect()
}

/// `P1DT2H30M` o `P2W`.
fn duration(text: &str) -> Option<Duration> {
    let mut total = 0;
    let mut number = String::new();
    for c in text.trim_start_matches('+').strip_prefix('P')?.chars() {
        if c.is_ascii_digit() {
            number.push(c);
            continue;
        }
        let unit = match c {
            'T' => continue,
            'W' => 604_800,
            'D' => 86_400,
            'H' => 3600,
            'M' => 60,
            'S' => 1,
            _ => return None,
        };
        total += std::mem::take(&mut number).parse::<i32>().ok()? as i64 * unit;
    }
    Some(Duration::seconds(total))
}

struct Event {
    uid: String,
    title: String,
    location: Option<String>,
    start: DateTime<Tz>,
    all_day: bool,
    length: Duration,
    rule: Option<String>,
    also: Vec<DateTime<Tz>>,
    except: Vec<DateTime<Tz>>,
    /// El día de la serie al que sustituye.
    replaces: Option<DateTime<Tz>>,
    cancelled: bool,
}

impl Event {
    fn new(lines: &[Line], zone: Tz) -> Option<Self> {
        let find = |name: &str| lines.iter().find(|line| line.name == name);
        let first = |name: &str| find(name).and_then(|line| line.times(zone).0.first().copied());
        let all = |name: &str| {
            let lines = lines.iter().filter(|line| line.name == name);
            lines.flat_map(|line| line.times(zone).0).collect::<Vec<_>>()
        };
        let (starts, all_day) = find("DTSTART")?.times(zone);
        let start = *starts.first()?;
        let length = match (first("DTEND"), find("DURATION")) {
            (Some(end), _) => end.signed_duration_since(start),
            (_, Some(line)) => duration(&line.value)?,
            _ if all_day => Duration::days(1),
            _ => Duration::zero(),
        };
        let text = |name: &str| find(name).map(|line| clean(&line.value)).filter(|text| !text.is_empty());
        Some(Self {
            uid: find("UID").map(|line| line.value.clone()).unwrap_or_default(),
            title: text("SUMMARY").unwrap_or_else(|| "Busy".into()),
            location: text("LOCATION"),
            start,
            all_day,
            length,
            rule: find("RRULE").map(|line| line.value.clone()),
            also: all("RDATE"),
            except: all("EXDATE"),
            replaces: first("RECURRENCE-ID"),
            cancelled: find("STATUS").is_some_and(|line| line.value.eq_ignore_ascii_case("CANCELLED")),
        })
    }

    /// Todas las veces que empieza en el tramo.
    fn starts(&self, from: i64, to: i64) -> Vec<DateTime<Tz>> {
        if self.rule.is_none() && self.also.is_empty() {
            return vec![self.start];
        }
        let day = |at: i64| Some(DateTime::<Utc>::from_timestamp(at, 0)?.with_timezone(&rrule::Tz::UTC));
        let (Some(from), Some(to)) = (day(from), day(to)) else { return Vec::new() };
        let convert = |times: &[DateTime<Tz>]| -> Vec<DateTime<rrule::Tz>> {
            times.iter().map(|t| t.with_timezone(&t.timezone().into())).collect()
        };
        let start = self.start.with_timezone(&self.start.timezone().into());
        let mut set = RRuleSet::new(start).set_rdates(convert(&self.also)).set_exdates(convert(&self.except));
        if let Some(rule) = &self.rule {
            let rule = with_utc_end(rule, self.start.timezone());
            match rule.parse::<RRule<Unvalidated>>().and_then(|rule| rule.validate(start)) {
                Ok(rule) => set = set.rrule(rule),
                // Una regla rara no estropea el calendario: queda la primera vez.
                Err(_) => return vec![self.start],
            }
        } else {
            set = set.rdate(start);
        }
        let zone = self.start.timezone();
        let found = set.after(from).before(to).all(MAX_REPEATS).dates;
        found.into_iter().map(|t| t.with_timezone(&zone)).collect()
    }
}

/// La norma pide el final (`UNTIL`) en UTC, pero muchos programas ponen solo el día o la hora local.
fn with_utc_end(rule: &str, zone: Tz) -> String {
    let parts = rule.split(';').map(|part| {
        let Some(until) = part.strip_prefix("UNTIL=") else { return part.to_string() };
        let end = match NaiveDate::parse_from_str(until, "%Y%m%d") {
            Ok(day) => instant(&day.format("%Y%m%dT235959").to_string(), zone),
            Err(_) => instant(until, zone),
        };
        end.map_or_else(|| part.into(), |end| end.to_utc().format("UNTIL=%Y%m%dT%H%M%SZ").to_string())
    });
    parts.collect::<Vec<_>>().join(";")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> i64 {
        DateTime::parse_from_rfc3339(text).unwrap().timestamp()
    }

    /// Títulos y comienzos, en UTC, del 20 al 31 de diciembre de 2026.
    fn read(events: &str) -> Vec<(String, String)> {
        let text = format!("BEGIN:VCALENDAR\r\nX-WR-TIMEZONE:Europe/Madrid\r\n{events}END:VCALENDAR");
        let file = split(&text, Tz::UTC).unwrap();
        let text: String = file.blocks.into_iter().map(|(_, block)| block).collect();
        let found = between(&text, at("2026-12-20T00:00:00Z"), at("2026-12-31T00:00:00Z"), file.zone);
        let date = |at| DateTime::from_timestamp(at, 0).unwrap().format("%d %H:%M").to_string();
        found.into_iter().map(|e| (e.title, date(e.start))).collect()
    }

    fn event(lines: &str) -> String {
        let lines = lines.replace(' ', "\r\n").replace('_', " ");
        format!("BEGIN:VEVENT\r\n{lines}\r\nEND:VEVENT\r\n")
    }

    fn expect(events: &str, expected: &[(&str, &str)]) {
        let expected: Vec<_> = expected.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        assert_eq!(read(events), expected, "{events}");
    }

    #[test]
    fn horas_de_cualquier_sitio() {
        let text = [
            event("SUMMARY:Local DTSTART:20261225T100000"),
            event("SUMMARY:Utc DTSTART:20261225T100000Z"),
            event("SUMMARY:Lejos DTSTART;TZID=America/Toronto:20261225T100000"),
            event(r#"SUMMARY:Outlook DTSTART;TZID="Romance_Standard_Time":20261225T120000"#),
            event("SUMMARY:Mozilla DTSTART;TZID=/mozilla.org/1/Europe/London:20261225T130000"),
            event("SUMMARY:Entero DTSTART;VALUE=DATE:20261225 DTEND;VALUE=DATE:20261226"),
            event("SUMMARY:Fuera DTSTART:20270125T100000Z"),
            event("SUMMARY:Anulado STATUS:CANCELLED DTSTART:20261225T100000Z"),
        ];
        expect(
            &text.concat(),
            &[
                ("Entero", "25 00:00"),
                ("Local", "25 09:00"),
                ("Utc", "25 10:00"),
                ("Outlook", "25 11:00"),
                ("Mozilla", "25 13:00"),
                ("Lejos", "25 15:00"),
            ],
        );
    }

    #[test]
    fn los_que_se_repiten() {
        // Empezó en verano: sigue siendo a las 9 de allí, no a la misma hora UTC.
        let weekly = "UID:a SUMMARY:Clase DTSTART;TZID=Europe/Madrid:20260601T090000 DTEND;TZID=Europe/Madrid:20260601T100000 RRULE:FREQ=WEEKLY;BYDAY=MO,WE";
        expect(
            &event(weekly),
            &[("Clase", "21 08:00"), ("Clase", "23 08:00"), ("Clase", "28 08:00"), ("Clase", "30 08:00")],
        );
        // Uno anulado y otro cambiado de hora.
        let changed = event(&format!("{weekly} EXDATE;TZID=Europe/Madrid:20261221T090000"))
            + &event(
                "UID:a SUMMARY:Movida RECURRENCE-ID;TZID=Europe/Madrid:20261223T090000 DTSTART:20261224T170000Z",
            );
        expect(&changed, &[("Movida", "24 17:00"), ("Clase", "28 08:00"), ("Clase", "30 08:00")]);
        for until in ["20261223", "20261223T090000", "20261223T080000Z"] {
            let text = event(&format!("{weekly};UNTIL={until}"));
            expect(&text, &[("Clase", "21 08:00"), ("Clase", "23 08:00")]);
        }
        let birthday =
            event("SUMMARY:Cumple DTSTART;VALUE=DATE:19900226 RRULE:FREQ=YEARLY;BYMONTH=12;BYMONTHDAY=26");
        expect(&birthday, &[("Cumple", "26 00:00")]);
        expect(&event("SUMMARY:Rara DTSTART:20261225T100000Z RRULE:FREQ=NUNCA"), &[("Rara", "25 10:00")]);
        let dates = event("SUMMARY:Sueltos DTSTART:20261222T100000Z RDATE:20261224T100000Z,20270224T100000Z");
        expect(&dates, &[("Sueltos", "22 10:00"), ("Sueltos", "24 10:00")]);
    }

    #[test]
    fn el_que_ya_ha_empezado_y_lo_que_lleva_dentro() {
        let long = "SUMMARY:Viaje DTSTART;VALUE=DATE:20261215 DTEND;VALUE=DATE:20261222";
        expect(&event(long), &[("Viaje", "15 00:00")]);
        let ended = "SUMMARY:Ya_fue DTSTART:20261219T100000Z DURATION:PT2H30M";
        expect(&event(ended), &[]);
        // El título del aviso no es el del evento, y una línea larga viene partida.
        let alarm = "BEGIN:VALARM SUMMARY:Aviso DURATION:P9D END:VALARM SUMMARY:Cena\\,_con\r\n_todos DTSTART:20261224T200000Z";
        expect(&event(alarm), &[("Cena, contodos", "24 20:00")]);
    }

    #[test]
    fn lo_que_no_es_un_calendario() {
        for text in ["", "<html>", "BEGIN:VCARD", "BEGIN:VCALENDA"] {
            assert!(split(text, Tz::UTC).is_none());
        }
        let broken = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:ayer\nEND:VEVENT\nEND:VEVENT\nñ;;:\n";
        assert!(split(broken, Tz::UTC).unwrap().blocks.is_empty());
    }

    fn sample() -> EventDraft {
        EventDraft {
            title: "Cena; con, todos".into(),
            location: Some("Casa".into()),
            start: "2026-07-01T21:00".into(),
            end: "2026-07-01T23:30".into(),
            repeat: Repeat::Weekly,
            zone: "Europe/Madrid".into(),
            ..Default::default()
        }
    }

    #[test]
    fn se_escribe_y_se_vuelve_a_leer() {
        let now = DateTime::from_timestamp(0, 0).unwrap();
        let text = write(&sample(), "a", None, now).unwrap();
        assert_eq!(draft(&text, Tz::UTC, Tz::Europe__Madrid), Some(sample()));
        // En invierno sigue siendo a las nueve de allí.
        let found = between(&text, at("2026-12-20T00:00:00Z"), at("2026-12-31T00:00:00Z"), Tz::UTC);
        let starts: Vec<_> = found.iter().map(|e| (e.start, e.repeats)).collect();
        assert_eq!(starts, [(at("2026-12-23T20:00:00Z"), true), (at("2026-12-30T20:00:00Z"), true)]);

        let day = EventDraft {
            title: "Viaje ".repeat(20).trim().into(),
            all_day: true,
            start: "2026-12-30".into(),
            end: "2027-01-02".into(),
            repeat: Repeat::Never,
            ..sample()
        };
        let text = write(&day, "b", None, now).unwrap();
        assert!(text.lines().all(|line| line.len() <= 75), "{text}");
        assert_eq!(draft(&text, Tz::UTC, Tz::Europe__Madrid), Some(day.clone()));
        let found = between(&text, 0, i64::from(u32::MAX), Tz::UTC);
        assert_eq!((found[0].start, found[0].end), (at("2026-12-30T00:00:00Z"), at("2027-01-03T00:00:00Z")));

        let wrong = |change: fn(&mut EventDraft)| {
            let mut draft = sample();
            change(&mut draft);
            write(&draft, "a", None, now).is_err()
        };
        assert!(wrong(|d| d.end = "2026-07-01T20:00".into()));
        assert!(wrong(|d| d.start = "mañana".into()));
        assert!(wrong(|d| d.zone = "Luna/Cráter".into()));
        assert!(wrong(|d| d.start = "20260701".into()));
    }

    #[test]
    fn al_editar_no_se_pierde_lo_importado() {
        let now = DateTime::from_timestamp(0, 0).unwrap();
        let old = "BEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Clase\r\nDESCRIPTION:Traer libro\r\n\
            DTSTART;TZID=Europe/Madrid:20260601T090000\r\nDURATION:PT1H\r\nRRULE:FREQ=WEEKLY;BYDAY=MO,WE\r\n\
            EXDATE;TZID=Europe/Madrid:20260603T090000\r\nBEGIN:VALARM\r\nSUMMARY:Aviso\r\nEND:VALARM\r\nEND:VEVENT\r\n\
            BEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Movida\r\nRECURRENCE-ID;TZID=Europe/Madrid:20260608T090000\r\n\
            DTSTART:20260609T100000Z\r\nEND:VEVENT\r\n";
        let mut new = draft(old, Tz::UTC, Tz::Europe__Madrid).unwrap();
        assert_eq!((new.repeat, new.end.as_str()), (Repeat::Custom, "2026-06-01T10:00"));
        // Solo cambia el título: la serie, el día quitado y el movido siguen.
        new.title = "Clase de inglés".into();
        let text = write(&new, "a", Some((old, Tz::UTC)), now).unwrap();
        for kept in
            ["DESCRIPTION:Traer libro", "SUMMARY:Aviso", "BYDAY=MO,WE", "EXDATE", "SUMMARY:Movida", "UID:a"]
        {
            assert!(text.contains(kept), "{kept}\n{text}");
        }
        assert!(!text.contains("SUMMARY:Clase\r\n") && !text.contains("DURATION"), "{text}");
        assert_eq!(text.matches("BEGIN:VEVENT").count(), text.matches("END:VEVENT").count());
        assert_eq!(draft(&text, Tz::UTC, Tz::Europe__Madrid), Some(new.clone()));
        // Otra serie: lo de la anterior sobra.
        new.repeat = Repeat::Daily;
        let text = write(&new, "a", Some((old, Tz::UTC)), now).unwrap();
        assert!(!text.contains("EXDATE") && !text.contains("Movida") && !text.contains("BYDAY"), "{text}");
        assert!(text.contains("DESCRIPTION:Traer libro"));
        // Lo que se exporta se vuelve a importar igual.
        let file = split(&export(std::slice::from_ref(&text)), Tz::UTC).unwrap();
        assert_eq!(file.blocks, [("a".to_string(), text)]);
    }
}
