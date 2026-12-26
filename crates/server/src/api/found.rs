//! Lo que las máquinas encuentran en marcha, para añadirlo sin escribir nada, y lo que tardan en responder.
use std::{
    collections::{HashMap, HashSet},
    mem::take as take_string,
    net::IpAddr,
};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header},
    routing::{get, post, put},
};
use serde_json::json;
use siurell_shared::{
    FOUND_TTL, Found, FoundAdd, FoundIgnore, FoundKind, FoundReport, HISTORY_DAYS, History, Latency,
    MAX_FOUND, MAX_NAME, MAX_SECTION, MAX_TEXT, Point, Proposal, Service, app_of_image, slugify,
};
use tokio::sync::Mutex;
use url::Url;

use super::{
    hosts,
    import::same_page,
    machine,
    services::{self, Key},
};
use crate::{
    app::AppState,
    auth::{Admin, Client, Machine},
    db::Db,
    error::{ApiError, ApiJson, ApiResult},
    logos,
    memory::now,
    validate,
};

const MAX_REPORT: usize = 64 << 10;
/// Cada punto del gráfico es la media de estos segundos.
const STEP: i64 = 300;

/// Lo último de cada máquina. En la RAM: llega entero cada minuto.
#[derive(Default)]
pub struct Seen(Mutex<HashMap<String, Report>>);

struct Report {
    at: i64,
    /// Desde dónde ha llegado.
    from: Option<IpAddr>,
    found: Vec<Found>,
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/found", get(index).post(report).layer(DefaultBodyLimit::max(MAX_REPORT)))
        .route("/found/add", post(add))
        .route("/found/ignored", put(ignore))
        .route("/latency", post(measure))
        .route("/services/{host}/{id}/latency", get(history))
}

fn key(found: &Found) -> String {
    let kind = match found.kind {
        FoundKind::Docker => "docker",
        FoundKind::System => "system",
    };
    format!("{kind}/{}", found.name)
}

/// Responde con lo que la máquina tiene que medir: una línea «id dirección» por servicio con web.
async fn report(
    machine: Machine,
    client: Client,
    State(state): State<AppState>,
    ApiJson(new): ApiJson<FoundReport>,
) -> ApiResult<String> {
    let pages = take(&state, machine.host_id, Some(client.ip), new).await?;
    Ok(pages.into_iter().map(|(id, url)| format!("{id} {url}\n")).collect())
}

/// Anota lo que hay en marcha en una máquina. Devuelve qué direcciones hay que medir.
pub async fn take(
    state: &AppState,
    host: String,
    from: Option<IpAddr>,
    mut new: FoundReport,
) -> ApiResult<Vec<(String, String)>> {
    if new.services.len() > MAX_FOUND {
        return Err(ApiError::validation(format!("Up to {MAX_FOUND} services.")));
    }
    for found in &mut new.services {
        found.name = found.name.chars().take(MAX_NAME).collect();
        found.about = found.about.chars().take(MAX_NAME).collect();
        let labels = &mut found.labels;
        for label in [&mut labels.name, &mut labels.icon, &mut labels.group, &mut labels.description] {
            *label = label.trim().chars().take(MAX_TEXT).collect();
        }
        // Lo que no sea una dirección no se propone.
        labels.href =
            validate::http_url("href", Some(take_string(&mut labels.href)).filter(|url| !url.is_empty()))
                .ok()
                .flatten()
                .unwrap_or_default();
    }
    let mut tx = state.signals.begin_with("BEGIN IMMEDIATE").await?;
    let linked: Vec<(String, String)> =
        sqlx::query_as("SELECT id, found FROM services WHERE host_id = ? AND found IS NOT NULL")
            .bind(&host)
            .fetch_all(&mut *tx)
            .await?;
    let running: HashMap<String, bool> = new.services.iter().map(|f| (key(f), f.unhealthy)).collect();
    for (id, link) in linked {
        let looked = new.checked.iter().any(|kind| match kind {
            FoundKind::Docker => link.starts_with("docker/"),
            FoundKind::System => link.starts_with("system/"),
        });
        if !looked {
            continue;
        }
        let status = match running.get(&link) {
            Some(false) => "online",
            Some(true) => "degraded",
            None => "offline",
        };
        sqlx::query(
            "UPDATE services SET status = ?, last_seen = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             WHERE host_id = ? AND id = ?",
        )
        .bind(status)
        .bind(&host)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    }
    let pages: Vec<(String, String)> = sqlx::query_as(
        "SELECT s.id, s.url FROM services s
         LEFT JOIN service_preferences p ON p.host_id = s.host_id AND p.service_id = s.id
         WHERE s.host_id = ? AND s.url IS NOT NULL AND coalesce(p.archived, 0) = 0 ORDER BY s.id",
    )
    .bind(&host)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    state.seen.0.lock().await.insert(host, Report { at: now(), from, found: new.services });
    Ok(pages.into_iter().filter(|(_, url)| !url.contains(char::is_whitespace)).collect())
}

async fn index(
    _: Admin,
    headers: HeaderMap,
    State(state): State<AppState>,
) -> ApiResult<Json<Vec<Proposal>>> {
    Ok(Json(proposals(&state, &headers).await?.into_iter().map(|(proposal, _)| proposal).collect()))
}

/// Por dónde ha entrado la persona: a la máquina del dashboard se llega por ahí.
fn entered(headers: &HeaderMap) -> Option<String> {
    let host = headers.get(header::HOST)?.to_str().ok()?;
    Some(Url::parse(&format!("http://{host}")).ok()?.host_str()?.to_string())
}

/// Lo que está en marcha y no está en el dashboard.
async fn proposals(state: &AppState, headers: &HeaderMap) -> ApiResult<Vec<(Proposal, Found)>> {
    let services = services::list(&state.db).await?;
    let hosts = hosts::list(&state.db).await?;
    let mine = machine::own(&state.db).await?;
    let links: HashSet<(String, String)> =
        sqlx::query_as("SELECT host_id, found FROM services WHERE found IS NOT NULL")
            .fetch_all(&state.db)
            .await?
            .into_iter()
            .collect();
    let ignored: HashSet<(String, String)> = sqlx::query_as("SELECT host_id, key FROM found_ignored")
        .fetch_all(&state.db)
        .await?
        .into_iter()
        .collect();
    let seen = state.seen.0.lock().await;
    let mut list = Vec::new();
    for host in &hosts {
        let Some(Report { at, from, found }) = seen.get(&host.id) else { continue };
        if now() - at > i64::from(FOUND_TTL) {
            continue;
        }
        let own: Vec<_> = services.iter().filter(|s| s.host_id == host.id).collect();
        let address =
            address(host.address.as_deref(), &own).or_else(|| match mine.as_ref() == Some(&host.id) {
                true => entered(headers),
                false => from.map(|ip| if ip.is_ipv6() { format!("[{ip}]") } else { ip.to_string() }),
            });
        for found in found {
            let link = (host.id.clone(), key(found));
            if links.contains(&link) || own.iter().any(|service| same(service, found)) {
                continue;
            }
            let ignored = ignored.contains(&link);
            list.push((propose(link.0, found, address.as_deref(), ignored), found.clone()));
        }
    }
    // Lo que tiene página es lo que más interesa.
    list.sort_by_key(|(p, _)| (p.url.is_none(), p.host_id.clone(), p.name.to_lowercase()));
    Ok(list)
}

fn propose(host_id: String, found: &Found, address: Option<&str>, ignored: bool) -> Proposal {
    let app = app_of_image(&found.about);
    let labels = &found.labels;
    let some = |text: &String| Some(text.clone()).filter(|text| !text.is_empty());
    let door = found.scheme.as_ref().zip(found.port).zip(address);
    let door = door.map(|((scheme, port), address)| format!("{scheme}://{address}:{port}/"));
    Proposal {
        ignored,
        host_id,
        key: key(found),
        kind: found.kind,
        name: found.name.clone(),
        about: found.about.clone(),
        title: some(&labels.name)
            .or_else(|| app.map(|app| app.name.into()))
            .unwrap_or_else(|| pretty(&found.name)),
        icon: some(&labels.icon).or_else(|| app.map(|app| app.icon.into())),
        url: some(&labels.href).or(door),
    }
}

/// Lo que hay en una máquina que aún no envía nada, sin lo que ya está en el dashboard.
pub async fn preview(
    db: &Db,
    host: Option<&str>,
    address: &str,
    found: Vec<Found>,
) -> ApiResult<Vec<Proposal>> {
    let mut services = services::list(db).await?;
    services.retain(|service| Some(service.host_id.as_str()) == host);
    let address = if address.contains(':') { format!("[{address}]") } else { address.into() };
    let fresh = found.iter().take(MAX_FOUND).filter(|found| !services.iter().any(|s| same(s, found)));
    let mut list: Vec<_> =
        fresh.map(|found| propose(host.unwrap_or_default().into(), found, Some(&address), false)).collect();
    list.sort_by_key(|p| (p.url.is_none(), p.name.to_lowercase()));
    Ok(list)
}

impl Seen {
    pub async fn forget(&self, host: &str) {
        self.0.lock().await.remove(host);
    }
}

/// ¿Ha dicho ya esta máquina qué tiene en marcha?
pub async fn reported(state: &AppState, host: &str, since: i64) -> bool {
    state.seen.0.lock().await.get(host).is_some_and(|report| report.at >= since)
}

/// Cómo se llega a la máquina: su dirección o, si no la tiene, la que usan sus otros servicios.
fn address(own: Option<&str>, services: &[&Service]) -> Option<String> {
    let valid = |text: &str| Url::parse(&format!("http://{text}:1/")).ok()?.host_str().map(String::from);
    let own = own.filter(|text| !text.contains([' ', '/', '@', ':']) && text.contains('.')).and_then(valid);
    own.or_else(|| {
        let mut count: HashMap<String, usize> = HashMap::new();
        for url in services.iter().filter_map(|s| Url::parse(s.url.as_deref()?).ok()) {
            // Con un dominio delante no se sabe si los demás puertos están abiertos.
            if let (Some(host), Some(_)) = (url.host_str(), url.port()) {
                *count.entry(host.into()).or_default() += 1;
            }
        }
        count.into_iter().max_by_key(|(host, uses)| (*uses, host.clone())).map(|(host, _)| host)
    })
}

/// Cómo llama su máquina a este servicio, para no proponer lo que se acaba de borrar.
pub async fn seen_as(state: &AppState, service: &Service) -> Vec<String> {
    let seen = state.seen.0.lock().await;
    let found = seen.get(&service.host_id).into_iter().flat_map(|report| &report.found);
    // Detrás del 80 o del 443 suele haber un proxy, que es otra cosa.
    let shared = |f: &Found| matches!(f.port, Some(80 | 443)) && !same_name(service, f);
    found.filter(|f| same(service, f) && !shared(f)).map(key).collect()
}

/// ¿Es un servicio que ya está? Por su puerto o por su nombre.
fn same(service: &Service, found: &Found) -> bool {
    let port = service.url.as_deref().and_then(|url| Url::parse(url).ok()?.port_or_known_default());
    (found.port.is_some() && port == found.port)
        || same_page(service.url.as_deref(), Some(&found.labels.href))
        || same_name(service, found)
}

fn same_name(service: &Service, found: &Found) -> bool {
    let name = slugify(&found.name);
    name == service.id
        || name == slugify(&service.name)
        || service.alias.as_deref().is_some_and(|alias| slugify(alias) == name)
}

async fn add(
    _: Admin,
    headers: HeaderMap,
    State(state): State<AppState>,
    ApiJson(chosen): ApiJson<FoundAdd>,
) -> ApiResult<(StatusCode, Json<Service>)> {
    Ok((StatusCode::CREATED, Json(add_found(&state, &headers, chosen).await?)))
}

pub async fn add_found(state: &AppState, headers: &HeaderMap, chosen: FoundAdd) -> ApiResult<Service> {
    let found = proposals(state, headers)
        .await?
        .into_iter()
        .find(|(p, _)| p.host_id == chosen.host_id && p.key == chosen.key)
        .ok_or_else(|| ApiError::not_found("It isn't running anymore, or it's already in the dashboard."))?;
    let (proposal, found) = found;
    let name: String = proposal.title.chars().take(MAX_NAME).collect();
    let labels = found.labels;
    let about = match labels.description.is_empty() {
        true => app_of_image(&found.about).map_or(proposal.about, |app| app.about.into()),
        false => labels.description,
    };
    let id = validate::slug(Some(slugify(&proposal.name)), &name)?;
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "INSERT INTO services (host_id, id, name, url, description, found, ttl_seconds, status, last_seen)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))",
    )
    .bind(&proposal.host_id)
    .bind(&id)
    .bind(name)
    .bind(validate::http_url("URL", proposal.url)?)
    .bind(validate::optional("description", Some(about), MAX_TEXT)?)
    .bind(&proposal.key)
    .bind(FOUND_TTL)
    .bind(if found.unhealthy { "degraded" } else { "online" })
    .execute(&mut *tx)
    .await
    .map_err(|err| match crate::db::is_unique_violation(&err) {
        true => ApiError::conflict("That machine already has a service with that name."),
        false => err.into(),
    })?;
    tx.commit().await?;
    let group: String = labels.group.chars().take(MAX_SECTION).collect();
    services::put_in_section(&state.db, &proposal.host_id, &id, &group).await?;
    let mut conn = state.db.acquire().await?;
    let service = services::find(&mut conn, &proposal.host_id, &id).await?;
    logos::dress(state, Key { host: proposal.host_id, id }, proposal.icon.into_iter().collect());
    Ok(service)
}

/// «immich_server» → «Immich server».
fn pretty(name: &str) -> String {
    let words = name.replace(['_', '-', '@'], " ");
    let mut chars = words.trim().chars();
    let first = chars.next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default();
    first + chars.as_str()
}

async fn ignore(
    _: Admin,
    State(state): State<AppState>,
    ApiJson(chosen): ApiJson<FoundIgnore>,
) -> ApiResult<StatusCode> {
    let sql = if chosen.ignored {
        "INSERT INTO found_ignored (host_id, key) SELECT id, ?2 FROM hosts WHERE id = ?1 ON CONFLICT DO NOTHING"
    } else {
        "DELETE FROM found_ignored WHERE host_id = ?1 AND key = ?2"
    };
    if chosen.key.len() > 2 * MAX_NAME * 4 {
        return Err(ApiError::validation("That name is too long."));
    }
    sqlx::query(sql).bind(chosen.host_id).bind(chosen.key).execute(&state.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn measure(
    machine: Machine,
    State(state): State<AppState>,
    ApiJson(times): ApiJson<Latency>,
) -> ApiResult<StatusCode> {
    save_times(&state, &machine.host_id, times).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn save_times(state: &AppState, host: &str, times: Latency) -> ApiResult<()> {
    let mut tx = state.signals.begin_with("BEGIN IMMEDIATE").await?;
    for (id, ms) in times {
        // Si se ha borrado mientras se medía, no pasa nada.
        sqlx::query(
            "INSERT INTO latency (host_id, service_id, at, ms)
             SELECT host_id, id, unixepoch() / 60 * 60, ? FROM services WHERE host_id = ? AND id = ?
             ON CONFLICT DO UPDATE SET ms = excluded.ms",
        )
        .bind(ms)
        .bind(host)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn history(_: Admin, key: Key, State(state): State<AppState>) -> ApiResult<Json<History>> {
    let mut conn = state.db.acquire().await?;
    services::find(&mut conn, &key.host, &key.id).await?;
    let points: Vec<(String, i64)> = sqlx::query_as(
        "SELECT strftime('%Y-%m-%dT%H:%M:%SZ', at / ?1 * ?1, 'unixepoch'), CAST(round(avg(ms)) AS INTEGER)
         FROM latency WHERE host_id = ?2 AND service_id = ?3 GROUP BY at / ?1 ORDER BY at / ?1",
    )
    .bind(STEP)
    .bind(&key.host)
    .bind(&key.id)
    .fetch_all(&mut *conn)
    .await?;
    let points =
        points.into_iter().map(|(at, ms)| Point { at, value: json!(format!("{ms} ms")), ..Point::default() });
    Ok(Json(History { field: "/latency".into(), step: None, points: points.collect() }))
}

/// Lo que tarda ahora cada servicio: la media de los últimos minutos.
pub async fn latest(db: &Db) -> Result<HashMap<(String, String), u32>, sqlx::Error> {
    let rows: Vec<(String, String, u32)> = sqlx::query_as(
        "SELECT s.host_id, s.id, CAST(round(avg(l.ms)) AS INTEGER) FROM services s
         JOIN latency l ON l.host_id = s.host_id AND l.service_id = s.id AND l.at > unixepoch() - ?
         GROUP BY s.host_id, s.id",
    )
    .bind(STEP)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|(host, id, ms)| ((host, id), ms)).collect())
}

pub async fn prune(db: &Db) -> Result<(), sqlx::Error> {
    let sql = "DELETE FROM latency WHERE at < unixepoch() - ? * 86400";
    sqlx::query(sql).bind(HISTORY_DAYS).execute(db).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::{app::testing::TestApp, auth::sha256_hex};

    async fn app() -> TestApp {
        let app = TestApp::admin().await;
        for sql in [
            "INSERT INTO hosts (id, name, address) VALUES ('orion', 'Orion', '100.64.0.2'), ('vega', 'Vega', 'en casa')",
            "INSERT INTO services (host_id, id, name, url) VALUES
                ('orion', 'nubes', 'Cloudreve', 'http://100.64.0.2:5212/'), ('orion', 'bot', 'Bot', NULL)",
        ] {
            sqlx::query(sql).execute(&app.db).await.unwrap();
        }
        sqlx::query("INSERT INTO tokens (host_id, token_hash) VALUES ('orion', ?)")
            .bind(sha256_hex("clave"))
            .execute(&app.db)
            .await
            .unwrap();
        app
    }

    fn all() -> Value {
        json!({"checked": ["docker", "system"], "services": [
            {"kind": "docker", "name": "jelly_fin", "about": "jellyfin:10", "scheme": "http", "port": 8096},
            {"kind": "docker", "name": "nube", "about": "cloudreve", "scheme": "http", "port": 5212},
            {"kind": "system", "name": "bot", "about": "Mi bot"},
            {"kind": "system", "name": "minero", "about": "Mina"},
        ]})
    }

    async fn status(app: &TestApp, id: &str) -> Value {
        app.call("GET", &format!("/api/v1/services/orion/{id}"), None).await.1["status"].clone()
    }

    #[tokio::test]
    async fn propone_lo_que_falta_y_lo_vigila() {
        let app = app().await;
        let send = async |body| app.with_token("clave", "/api/v1/found", body).await;
        assert_eq!(send(all()).await, StatusCode::OK);
        // «nube» está por su puerto y «bot» por su nombre.
        let list = app.call("GET", "/api/v1/found", None).await.1;
        let names: Vec<_> = list.as_array().unwrap().iter().map(|p| p["name"].clone()).collect();
        assert_eq!(names, ["jelly_fin", "minero"]);
        assert_eq!(list[0]["url"], "http://100.64.0.2:8096/");
        assert_eq!(list[1]["url"], Value::Null);

        let chosen = json!({"host_id": "orion", "key": "docker/jelly_fin"});
        let (code, added) = app.call("POST", "/api/v1/found/add", Some(chosen.clone())).await;
        assert_eq!(
            (code, &added["name"], &added["status"]),
            (StatusCode::CREATED, &json!("Jellyfin"), &json!("online"))
        );
        assert_eq!(app.call("POST", "/api/v1/found/add", Some(chosen)).await.0, StatusCode::NOT_FOUND);
        let ignored = json!({"host_id": "orion", "key": "system/minero", "ignored": true});
        assert_eq!(app.call("PUT", "/api/v1/found/ignored", Some(ignored)).await.0, StatusCode::NO_CONTENT);
        let list = app.call("GET", "/api/v1/found", None).await.1;
        assert_eq!((list.as_array().unwrap().len(), &list[0]["ignored"]), (1, &json!(true)));

        // Si Docker no contesta no se sabe nada; si contesta y no está, se ha parado.
        let id = added["id"].as_str().unwrap();
        send(json!({"checked": ["system"], "services": []})).await;
        assert_eq!(status(&app, id).await, "online");
        send(json!({"checked": ["docker"], "services": []})).await;
        assert_eq!(status(&app, id).await, "offline");
        let mut sick = all();
        sick["services"][0]["unhealthy"] = json!(true);
        send(sick).await;
        assert_eq!(status(&app, id).await, "degraded");
        // Los demás no se tocan.
        assert_eq!(status(&app, "nubes").await, "unknown");
    }

    #[tokio::test]
    async fn guarda_lo_que_tardan() {
        let app = app().await;
        let sent = app.with_token("clave", "/api/v1/latency", json!({"nubes": 23, "nadie": 5})).await;
        assert_eq!(sent, StatusCode::NO_CONTENT);
        let (_, body) = app.call("GET", "/api/v1/services/orion/nubes/latency", None).await;
        assert_eq!(body["points"][0]["value"], "23 ms");
        assert_eq!(latest(&app.db).await.unwrap(), [(("orion".into(), "nubes".into()), 23)].into());
        let uptime = app.call("GET", "/api/v1/uptime", None).await.1;
        assert_eq!(
            (&uptime[0]["id"], &uptime[0]["latency"], &uptime[0]["day"]),
            (&json!("nubes"), &json!(23), &Value::Null)
        );
    }

    #[test]
    fn como_se_llega_a_la_maquina() {
        let with = |url: &str| Service { url: Some(url.into()), ..Default::default() };
        let services = [
            with("https://100.64.0.9:8080/"),
            with("https://nube.example.com/"),
            with("http://100.64.0.9:3000"),
        ];
        let services: Vec<_> = services.iter().collect();
        assert_eq!(address(Some("orion.tail1.ts.net"), &[]).as_deref(), Some("orion.tail1.ts.net"));
        for own in [None, Some("en casa"), Some("http://x.y/"), Some("sótano")] {
            assert_eq!(address(own, &services).as_deref(), Some("100.64.0.9"), "{own:?}");
        }
        assert_eq!(address(None, &services[1..2]), None);
        assert_eq!(pretty("immich_server"), "Immich server");
    }
}
