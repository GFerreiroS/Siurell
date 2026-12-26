//! Historial de los servicios y las máquinas en la RAM. Es una copia: todo está también en la base de datos.
//! Se llena al arrancar y con cada aviso; si no cabe, sale el servicio que lleva más tiempo sin usarse.
use std::{collections::HashMap, sync::Arc};

use serde_json::{Number, Value};
use siurell_shared::{HISTORY_DAYS, Info, Point, amount_of};
use sqlx::{AssertSqlSafe, Row, sqlite::SqliteRow};
use tokio::{sync::Mutex, time::Instant};

use crate::{api::services::Key, db::Db};

/// Lo que se deja libre para el sistema: el servidor no tiene swap.
const RESERVE: usize = 128 << 20;
const MIN_LIMIT: usize = 16 << 20;
/// Más puntos no caben en el ancho de un gráfico.
pub const MAX_POINTS: usize = 400;
const KEEP_SECS: i64 = HISTORY_DAYS as i64 * 86_400;

/// Un valor suelto. Los textos iguales y seguidos se comparten.
#[derive(Clone, Debug, PartialEq)]
enum Cell {
    Null,
    Bool(bool),
    Number(Number),
    Text(Arc<str>),
}

#[derive(Clone, Debug, PartialEq)]
struct Sample {
    /// Segundos desde 1970.
    at: i64,
    cell: Cell,
}

#[derive(Default)]
struct Series {
    /// Por puntero JSON, del más antiguo al más reciente.
    fields: HashMap<String, Vec<Sample>>,
    /// Hora de la última muestra.
    last: i64,
    bytes: usize,
    /// De una máquina interesa cada elemento de sus listas (núcleos y discos). De un servicio, no.
    lists: bool,
}

struct Entry {
    series: Series,
    used: Instant,
}

pub struct Memory {
    limit: usize,
    services: Mutex<HashMap<(String, String), Entry>>,
    /// Lo tiene quien está leyendo de la base.
    loading: Mutex<()>,
}

impl Memory {
    /// `available` es la memoria libre del sistema.
    pub fn new(available: usize) -> Self {
        Self::with_limit(available.saturating_sub(RESERVE).max(MIN_LIMIT))
    }

    fn with_limit(limit: usize) -> Self {
        Self { limit, services: Mutex::default(), loading: Mutex::default() }
    }

    pub fn limit(&self) -> usize {
        self.limit
    }

    pub async fn bytes(&self) -> usize {
        self.services.lock().await.values().map(|e| e.series.bytes).sum()
    }

    /// Trae a la RAM todo lo guardado, hasta que no quepa más.
    pub async fn fill(&self, db: &Db) -> Result<(), sqlx::Error> {
        let keys = sqlx::query(
            "SELECT host_id, service_id, max(at) AS last FROM service_info GROUP BY 1, 2
             UNION ALL SELECT host_id, '', max(at) FROM machine_info GROUP BY 1 ORDER BY last DESC",
        )
        .try_map(|row: SqliteRow| Ok(Key { host: row.try_get(0)?, id: row.try_get(1)? }))
        .fetch_all(db)
        .await?;
        for key in keys {
            if self.bytes().await > self.limit / 4 * 3 {
                break;
            }
            self.history(db, &key, "").await?;
        }
        Ok(())
    }

    /// Anota una muestra ya guardada en la base. Si el servicio no está en la RAM, se leerá al pedirlo.
    pub async fn add(&self, key: &Key, at: i64, info: &Info) {
        let mut services = self.services.lock().await;
        let name = (key.host.clone(), key.id.clone());
        let Some(entry) = services.get_mut(&name) else { return };
        // Si el reloj ha ido hacia atrás, la base ya tiene el orden correcto.
        if at < entry.series.last {
            services.remove(&name);
            return;
        }
        entry.series.push(at, info);
        self.make_room(&mut services, &name);
    }

    /// El servicio se ha borrado o ha cambiado de máquina.
    pub async fn forget(&self, key: &Key) {
        self.services.lock().await.remove(&(key.host.clone(), key.id.clone()));
    }

    /// Quita lo que tiene más de dos semanas.
    pub async fn prune(&self, now: i64) {
        for entry in self.services.lock().await.values_mut() {
            entry.series.prune(now - KEEP_SECS);
        }
    }

    /// Un dato, abreviado para un gráfico.
    pub async fn history(&self, db: &Db, key: &Key, field: &str) -> Result<Vec<Point>, sqlx::Error> {
        let samples = self.samples(db, key, field, now() - KEEP_SECS).await?;
        Ok(shorten(samples).into_iter().map(Sample::into_point).collect())
    }

    /// Una cantidad de los últimos días, resumida en tramos iguales, y cuántos segundos dura cada uno.
    pub async fn summary(
        &self,
        db: &Db,
        key: &Key,
        field: &str,
        days: u32,
    ) -> Result<(u32, Vec<Point>), sqlx::Error> {
        let now = now();
        let samples = self.samples(db, key, field, now - i64::from(days) * 86_400).await?;
        // Con pocos datos los tramos son más cortos.
        let step = step_for(samples.first().map_or(0, |first| now - first.at));
        Ok((step, summarize(&samples, i64::from(step))))
    }

    /// Todo lo que hay de un dato desde `cutoff`.
    async fn samples(
        &self,
        db: &Db,
        key: &Key,
        field: &str,
        cutoff: i64,
    ) -> Result<Vec<Sample>, sqlx::Error> {
        let name = (key.host.clone(), key.id.clone());
        let read = |entry: &mut Entry| {
            entry.used = Instant::now();
            let samples = entry.series.fields.get(field).map(Vec::as_slice).unwrap_or_default();
            samples[samples.partition_point(|s| s.at < cutoff)..].to_vec()
        };
        let mut known = self.services.lock().await.get_mut(&name).map(read);
        if known.is_none() {
            // De una en una: un gráfico por núcleo pide lo mismo muchas veces a la vez.
            let _loading = self.loading.lock().await;
            known = self.services.lock().await.get_mut(&name).map(read);
            if known.is_none() {
                let mut series = load(db, key, self.limit / 2).await?;
                let mut services = self.services.lock().await;
                // Avisos que han llegado mientras se leía.
                for (at, info) in rows(db, key, series.last, false).await? {
                    series.push(at, &info);
                }
                let mut entry = Entry { series, used: Instant::now() };
                known = Some(read(&mut entry));
                services.insert(name.clone(), entry);
                self.make_room(&mut services, &name);
            }
        }
        Ok(known.unwrap_or_default())
    }

    /// Saca servicios hasta que quepa todo. El que se acaba de usar solo sale si él solo ocupa demasiado.
    fn make_room(&self, services: &mut HashMap<(String, String), Entry>, current: &(String, String)) {
        if services.get(current).is_some_and(|e| e.series.bytes > self.limit / 4 * 3) {
            services.remove(current);
        }
        let mut total: usize = services.values().map(|e| e.series.bytes).sum();
        while total > self.limit {
            let oldest = services.iter().filter(|(name, _)| *name != current).min_by_key(|(_, e)| e.used);
            let Some(name) = oldest.map(|(name, _)| name.clone()) else { return };
            total -= services.remove(&name).map_or(0, |e| e.series.bytes);
        }
    }
}

/// Lee un servicio de lo más reciente a lo más antiguo, hasta llenar `room`.
async fn load(db: &Db, key: &Key, room: usize) -> Result<Series, sqlx::Error> {
    let mut series = Series { lists: key.id.is_empty(), ..Series::default() };
    let mut before = i64::MAX;
    loop {
        let page = rows(db, key, before, true).await?;
        let Some((oldest, _)) = page.last() else { break };
        before = *oldest;
        for (at, info) in &page {
            series.last = series.last.max(*at);
            series.insert(*at, info);
        }
        if series.bytes > room {
            break;
        }
    }
    for samples in series.fields.values_mut() {
        samples.reverse();
        samples.shrink_to_fit();
    }
    series.measure();
    Ok(series)
}

/// Una página de muestras anteriores a `at`, de nueva a antigua, o todas desde `at`, de antigua a nueva.
async fn rows(db: &Db, key: &Key, at: i64, back: bool) -> Result<Vec<(i64, Info)>, sqlx::Error> {
    // Sin identificador de servicio, es la propia máquina.
    let from = if key.id.is_empty() {
        "machine_info AS i WHERE host_id = ?1 AND ?2 = ''"
    } else {
        "service_info AS i WHERE host_id = ?1 AND service_id = ?2"
    };
    let range = if back {
        "(?3 = 9223372036854775807 OR at < strftime('%Y-%m-%dT%H:%M:%SZ', ?3, 'unixepoch'))
         ORDER BY i.at DESC LIMIT 500"
    } else {
        "at >= strftime('%Y-%m-%dT%H:%M:%SZ', ?3, 'unixepoch') ORDER BY i.at"
    };
    sqlx::query(AssertSqlSafe(format!("SELECT unixepoch(at) AS at, info FROM {from} AND {range}")))
        .bind(&key.host)
        .bind(&key.id)
        .bind(at)
        .try_map(|row: SqliteRow| {
            let info = serde_json::from_str(row.try_get("info")?);
            Ok((row.try_get("at")?, info.map_err(|err| sqlx::Error::Decode(err.into()))?))
        })
        .fetch_all(db)
        .await
}

impl Series {
    /// Añade una muestra al final. Con la misma hora, sustituye a la anterior.
    fn push(&mut self, at: i64, info: &Info) {
        if at == self.last {
            for samples in self.fields.values_mut() {
                if samples.last().is_some_and(|s| s.at == at) {
                    samples.pop();
                }
            }
        }
        self.last = at;
        self.insert(at, info);
    }

    fn insert(&mut self, at: i64, info: &Info) {
        leaves(info, self.lists, &mut String::new(), &mut |pointer, value| {
            if !self.fields.contains_key(pointer) {
                self.bytes += pointer.len() + 96;
                self.fields.insert(pointer.into(), Vec::new());
            }
            let Some(samples) = self.fields.get_mut(pointer) else { return };
            let cell = match value {
                Value::Bool(value) => Cell::Bool(*value),
                Value::Number(value) => Cell::Number(value.clone()),
                Value::String(text) => match samples.last() {
                    Some(Sample { cell: Cell::Text(same), .. }) if **same == **text => {
                        Cell::Text(same.clone())
                    }
                    _ => {
                        self.bytes += text.len() + 16;
                        Cell::Text(text.as_str().into())
                    }
                },
                _ => Cell::Null,
            };
            if samples.len() == samples.capacity() {
                // De poco en poco: al doblar, la mitad de la memoria estaría vacía.
                let more = (samples.len() / 8).max(16);
                samples.reserve_exact(more);
                self.bytes += more * size_of::<Sample>();
            }
            samples.push(Sample { at, cell });
        });
    }

    fn prune(&mut self, cutoff: i64) {
        self.fields.retain(|_, samples| {
            samples.drain(..samples.partition_point(|s| s.at < cutoff));
            !samples.is_empty()
        });
        self.measure();
    }

    fn measure(&mut self) {
        self.bytes = self
            .fields
            .iter()
            .map(|(pointer, samples)| {
                let mut previous: Option<&Arc<str>> = None;
                let mut texts = 0;
                for sample in samples {
                    if let Cell::Text(text) = &sample.cell {
                        if previous.is_none_or(|p| !Arc::ptr_eq(p, text)) {
                            texts += text.len() + 16;
                        }
                        previous = Some(text);
                    }
                }
                pointer.len() + 96 + samples.capacity() * size_of::<Sample>() + texts
            })
            .sum();
    }
}

/// Cada valor suelto con su puntero JSON. Lo que va en listas, solo con `lists`.
fn leaves(info: &Info, lists: bool, pointer: &mut String, visit: &mut impl FnMut(&str, &Value)) {
    for (key, value) in info {
        leaf(&key.replace('~', "~0").replace('/', "~1"), value, lists, pointer, visit);
    }
}

fn leaf(key: &str, value: &Value, lists: bool, pointer: &mut String, visit: &mut impl FnMut(&str, &Value)) {
    let parent = pointer.len();
    pointer.push('/');
    pointer.push_str(key);
    match value {
        Value::Object(inside) => leaves(inside, lists, pointer, visit),
        Value::Array(items) if lists => {
            for (i, item) in items.iter().enumerate() {
                leaf(&i.to_string(), item, lists, pointer, visit);
            }
        }
        Value::Array(_) => {}
        value => visit(pointer, value),
    }
    pointer.truncate(parent);
}

impl Sample {
    fn number(&self) -> Option<f64> {
        match &self.cell {
            Cell::Number(n) => n.as_f64(),
            Cell::Text(text) => amount_of(text).map(|a| a.value),
            _ => None,
        }
    }

    fn into_point(self) -> Point {
        let value = match self.cell {
            Cell::Null => Value::Null,
            Cell::Bool(value) => value.into(),
            Cell::Number(value) => value.into(),
            Cell::Text(text) => (*text).into(),
        };
        Point { at: rfc3339(self.at), value, ..Point::default() }
    }
}

/// Segundos desde 1970.
pub fn now() -> i64 {
    std::time::UNIX_EPOCH.elapsed().map_or(0, |now| now.as_secs() as i64)
}

/// `2026-12-24T10:00:00Z`
fn rfc3339(at: i64) -> String {
    let (days, secs) = (at.div_euclid(86_400), at.rem_euclid(86_400));
    // Algoritmo de Howard Hinnant: años que empiezan en marzo, para que el día bisiesto sea el último.
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", secs / 3600, secs / 60 % 60, secs % 60)
}

/// De lo que se repite deja el principio y el final. Si aún sobran puntos, de cada tramo quedan el menor y el
/// mayor, para no perder los picos; si no son cantidades, quedan los más recientes.
fn shorten(mut samples: Vec<Sample>) -> Vec<Sample> {
    let same = |a: usize, b: usize| samples[a].cell == samples[b].cell;
    let keep: Vec<_> = (0..samples.len())
        .map(|i| i == 0 || i + 1 == samples.len() || !same(i, i - 1) || !same(i, i + 1))
        .collect();
    let mut keep = keep.into_iter();
    samples.retain(|_| keep.next() == Some(true));
    if samples.len() <= MAX_POINTS {
        return samples;
    }
    let numbers: Vec<Option<f64>> = samples.iter().map(Sample::number).collect();
    if samples.iter().zip(&numbers).any(|(s, n)| s.cell != Cell::Null && n.is_none()) {
        return samples.split_off(samples.len() - MAX_POINTS);
    }
    let size = samples.len().div_ceil(MAX_POINTS / 2);
    let last = samples.len() - 1;
    let mut chosen = Vec::with_capacity(MAX_POINTS + 1);
    for start in (0..samples.len()).step_by(size) {
        let chunk = start..(start + size).min(samples.len());
        let order =
            |a: &usize, b: &usize| numbers[*a].partial_cmp(&numbers[*b]).unwrap_or(std::cmp::Ordering::Equal);
        chosen.extend(chunk.clone().min_by(order));
        chosen.extend(chunk.max_by(order));
    }
    // El último es el valor actual.
    chosen.push(last);
    chosen.sort_unstable();
    chosen.dedup();
    chosen.into_iter().map(|i| samples[i].clone()).collect()
}

/// Lo que dura cada tramo: el más corto que cabe en el ancho de un gráfico.
fn step_for(span: i64) -> u32 {
    const STEPS: [u32; 5] = [60, 300, 900, 1800, 3600];
    STEPS.into_iter().find(|step| span / i64::from(*step) <= 360).unwrap_or(3600)
}

/// La media, el menor y el mayor de cada tramo. Un tramo sin datos no sale.
fn summarize(samples: &[Sample], step: i64) -> Vec<Point> {
    samples
        .chunk_by(|a, b| a.at / step == b.at / step)
        .filter_map(|chunk| {
            let values: Vec<f64> = chunk.iter().filter_map(Sample::number).collect();
            let average = values.iter().sum::<f64>() / values.len().max(1) as f64;
            Some(Point {
                at: rfc3339(chunk[0].at / step * step),
                // Con dos decimales basta para todo lo que se mide.
                value: ((average * 100.0).round() / 100.0).into(),
                min: Some(values.iter().copied().reduce(f64::min)?),
                max: Some(values.iter().copied().reduce(f64::max)?),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::db;

    fn info(value: Value) -> Info {
        value.as_object().cloned().unwrap()
    }

    fn samples(values: impl IntoIterator<Item = Value>) -> Vec<Sample> {
        let mut series = Series::default();
        for (i, value) in values.into_iter().enumerate() {
            series.push(i as i64, &info(json!({ "x": value })));
        }
        series.fields.remove("/x").unwrap_or_default()
    }

    #[test]
    fn resume_en_tramos_iguales() {
        let sample =
            |at: i64, value: f64| Sample { at, cell: Cell::Number(Number::from_f64(value).unwrap()) };
        let points = summarize(&[sample(3600, 10.0), sample(3660, 40.0), sample(10_800, 5.0)], 3600);
        let short: Vec<_> = points.iter().map(|p| (p.at.as_str(), p.value.as_f64(), p.min, p.max)).collect();
        assert_eq!(
            short,
            [
                ("1970-01-01T01:00:00Z", Some(25.0), Some(10.0), Some(40.0)),
                ("1970-01-01T03:00:00Z", Some(5.0), Some(5.0), Some(5.0)),
            ]
        );
        assert!(summarize(&[Sample { at: 0, cell: Cell::Null }], 60).is_empty());
        assert_eq!([0, 86_400, 7 * 86_400, 14 * 86_400].map(step_for), [60, 300, 1800, 3600]);
    }

    #[test]
    fn abrevia_sin_perder_los_cambios_ni_los_picos() {
        let at = |samples: Vec<Sample>| samples.iter().map(|s| s.at).collect::<Vec<_>>();
        assert_eq!(at(shorten(samples([1, 1, 1, 2, 2, 2, 1].map(Value::from)))), [0, 2, 3, 5, 6]);
        assert!(shorten(Vec::new()).is_empty());

        let many = samples((0..20_160).map(|i| json!(if i == 1234 { 9999 } else { i % 7 })));
        let short = shorten(many.clone());
        assert!(short.len() <= MAX_POINTS + 1);
        assert!(short.iter().any(|s| s.number() == Some(9999.0)));
        assert_eq!(short.last(), many.last());
        assert!(short.is_sorted_by(|a, b| a.at < b.at));

        let texts = shorten(samples((0..1000).map(|i| json!(format!("error {i}")))));
        assert_eq!((texts.len(), texts[MAX_POINTS - 1].at), (MAX_POINTS, 999));
    }

    #[test]
    fn fechas() {
        for (at, text) in [
            (0, "1970-01-01T00:00:00Z"),
            (951_782_400, "2000-02-29T00:00:00Z"),
            (1_798_110_305, "2026-12-24T11:05:05Z"),
            (1_798_761_599, "2026-12-31T23:59:59Z"),
        ] {
            assert_eq!(rfc3339(at), text);
        }
    }

    #[test]
    fn cuenta_lo_que_ocupa() {
        let mut series = Series::default();
        for i in 0..1000 {
            series.push(i, &info(json!({"n": i, "fijo": "siempre igual", "a": {"cambia": i.to_string()}})));
        }
        let counted = series.bytes;
        series.measure();
        assert_eq!(counted, series.bytes);
        assert!(series.bytes < 1000 * (3 * 40 + 30), "{}", series.bytes);
        series.prune(900);
        assert_eq!(series.fields["/a/cambia"].len(), 100);
        series.prune(1000);
        assert!(series.fields.is_empty() && series.bytes == 0);
    }

    async fn base(services: &[&str], samples: i64) -> Db {
        let db = db::memory().await;
        sqlx::query("INSERT INTO hosts (id, name) VALUES ('orion', 'Orion')").execute(&db).await.unwrap();
        for id in services {
            sqlx::query("INSERT INTO services (host_id, id, name) VALUES ('orion', ?, 'X')")
                .bind(id)
                .execute(&db)
                .await
                .unwrap();
            for i in 0..samples {
                sqlx::query("INSERT INTO service_info VALUES ('orion', ?, strftime('%Y-%m-%dT%H:%M:%SZ', ?, 'unixepoch'), ?)")
                    .bind(id)
                    .bind(now() - (samples - i) * 60)
                    .bind(json!({ "n": i }).to_string())
                    .execute(&db)
                    .await
                    .unwrap();
            }
        }
        db
    }

    fn key(id: &str) -> Key {
        Key { host: "orion".into(), id: id.into() }
    }

    #[tokio::test]
    async fn lee_por_paginas_y_sigue_con_los_avisos() {
        let db = base(&["a"], 1200).await;
        let memory = Memory::with_limit(1 << 20);
        memory.fill(&db).await.unwrap();
        {
            let services = memory.services.lock().await;
            let samples = &services[&("orion".into(), "a".into())].series.fields["/n"];
            assert_eq!(samples.len(), 1200);
            assert!(samples.is_sorted_by(|a, b| a.at < b.at));
        }
        // Dentro del mismo minuto vale lo último.
        memory.add(&key("a"), now(), &info(json!({"n": -5}))).await;
        let at = now();
        memory.add(&key("a"), at, &info(json!({"n": -6}))).await;
        memory.add(&key("a"), at, &info(json!({"n": -7}))).await;
        let points = memory.history(&db, &key("a"), "/n").await.unwrap();
        assert_eq!(points.last().unwrap().value, -7);
        assert!(points.iter().all(|p| p.value != -6));
        assert!(memory.history(&db, &key("a"), "/nada").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn muchas_peticiones_a_la_vez_leen_una_sola_vez() {
        let db = base(&["a"], 300).await;
        let memory = Arc::new(Memory::with_limit(1 << 20));
        let mut all = tokio::task::JoinSet::new();
        for _ in 0..50 {
            let (memory, db) = (memory.clone(), db.clone());
            all.spawn(async move { memory.history(&db, &key("a"), "/n").await.unwrap().len() });
        }
        assert!(all.join_all().await.into_iter().all(|points| points == 300));
        assert_eq!(memory.services.lock().await.len(), 1);
    }

    #[tokio::test]
    async fn no_pasa_del_limite() {
        let db = base(&["a", "b", "c"], 200).await;
        let one = {
            let memory = Memory::with_limit(1 << 20);
            memory.history(&db, &key("a"), "/n").await.unwrap();
            memory.bytes().await
        };
        let memory = Memory::with_limit(one * 5 / 2);
        for id in ["a", "b", "a", "c"] {
            assert_eq!(memory.history(&db, &key(id), "/n").await.unwrap().len(), 200);
        }
        let services = memory.services.lock().await;
        let mut left: Vec<_> = services.keys().map(|(_, id)| id.as_str()).collect();
        left.sort();
        assert_eq!(left, ["a", "c"], "sale el que lleva más sin usarse");
        drop(services);
        assert!(memory.bytes().await <= memory.limit());
        // Uno que no cabe ni solo se contesta igual, aunque no se quede.
        let tiny = Memory::with_limit(one / 2);
        assert!(!tiny.history(&db, &key("a"), "/n").await.unwrap().is_empty());
        assert_eq!(tiny.bytes().await, 0);
    }
}
