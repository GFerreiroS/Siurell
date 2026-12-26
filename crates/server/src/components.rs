//! Con qué está hecho Siurell y, si va dentro de una imagen que dice lo que lleva, qué hay en ella. De cada cosa,
//! cuál es la última versión según quien la publica.
use std::{collections::BTreeMap, env, fs, sync::LazyLock, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use siurell_shared::{Component, ComponentGroup, Components, newer, version_key};

use crate::{
    api::events::setting,
    app::AppState,
    db::Db,
    error::ApiResult,
    http::{self, Failure},
    memory::now,
};

/// Clave en `settings`.
const LATEST: &str = "components_latest";
const REFRESH: i64 = 12 * 3600;
/// Si algo ha fallado.
const RETRY: i64 = 3600;
/// Entre una pregunta y la siguiente, para no molestar.
const PAUSE: Duration = Duration::from_millis(150);
const ANITYA: &str = "https://release-monitoring.org/api/project";

/// Quién sabe cuál es la última versión.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Source {
    /// release-monitoring.org: el número del proyecto, o `distribución/paquete`.
    Project(String),
    Page(Page),
    #[serde(skip)]
    Crate,
}

/// Una página con todas las versiones, cada una entre `before` y `after`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    url: String,
    before: String,
    after: String,
    /// Se siguen varias series a la vez: `7.3.11` está al día aunque haya una `7.4`.
    #[serde(default)]
    series: bool,
    /// Lo que se abre al pulsar el nombre.
    link: Option<String>,
}

/// Algo de la imagen, como lo dice su lista. Está explicado en `docs/install.md`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Listed {
    id: String,
    name: Option<String>,
    #[serde(default)]
    about: String,
    version: String,
    latest: Option<Source>,
}

/// Lo que se averiguó de un componente.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Latest {
    version: String,
    #[serde(default)]
    series: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    failed: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Saved {
    checked_at: i64,
    latest: BTreeMap<String, Latest>,
}

pub async fn run(state: AppState) {
    // La red tarda un poco en estar lista.
    tokio::time::sleep(Duration::from_secs(60)).await;
    loop {
        let wait = match saved(&state.db).await {
            Ok(saved) => due(&saved) - now(),
            Err(err) => {
                eprintln!("can't read the latest versions: {err}");
                RETRY
            }
        };
        if wait <= 0 {
            if let Ok(_busy) = state.versions.clone().try_acquire_owned()
                && let Err(err) = check(&state).await
            {
                eprintln!("can't save the latest versions: {err}");
            }
            tokio::time::sleep(Duration::from_secs(60)).await;
        } else {
            // Se vuelve a mirar cada hora por si se ha preguntado a mano o ha cambiado el reloj.
            tokio::time::sleep(Duration::from_secs(wait.min(3600) as u64)).await;
        }
    }
}

fn due(saved: &Saved) -> i64 {
    let failed = saved.latest.values().any(|latest| latest.failed);
    saved.checked_at + if failed { RETRY } else { REFRESH }
}

async fn saved(db: &Db) -> ApiResult<Saved> {
    Ok(setting(db, LATEST).await?.and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default())
}

pub async fn list(state: &AppState) -> ApiResult<Components> {
    let saved = saved(&state.db).await?;
    let components = installed(&state.db).await?.into_iter().map(|(mut component, _)| {
        if let Some(latest) = saved.latest.get(&component.id) {
            component.latest = (!latest.version.is_empty()).then(|| latest.version.clone());
            component.series = latest.series.clone();
            component.url = latest.url.clone();
            component.failed = latest.failed;
        }
        component
    });
    Ok(Components {
        checked_at: (saved.checked_at > 0).then_some(saved.checked_at),
        checking: state.versions.available_permits() == 0,
        components: components.collect(),
    })
}

/// Pregunta por todo, de uno en uno. Lo que falle se queda como estaba.
pub async fn check(state: &AppState) -> ApiResult<()> {
    let mut old = saved(&state.db).await?.latest;
    let mut latest = BTreeMap::new();
    for (component, source) in installed(&state.db).await? {
        let Some(source) = source else { continue };
        let new = match ask(source, &component.id, &component.version).await {
            Ok(new) => new,
            Err(err) => {
                eprintln!("can't find the latest version of {}: {err:?}", component.name);
                Latest { failed: true, ..old.remove(&component.id).unwrap_or_default() }
            }
        };
        latest.insert(component.id, new);
        tokio::time::sleep(PAUSE).await;
    }
    let json = serde_json::to_string(&Saved { checked_at: now(), latest }).unwrap_or_default();
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
    )
    .bind(LATEST)
    .bind(json)
    .execute(&state.db)
    .await?;
    Ok(())
}

/// `SIURELL_COMPONENTS`: la lista de lo que lleva la imagen en la que va Siurell, si es una que se sabe qué lleva.
fn image_list() -> Option<String> {
    let path = env::var("SIURELL_COMPONENTS");
    fs::read_to_string(path.as_deref().unwrap_or("/usr/share/siurell/components.json")).ok()
}

pub fn appliance() -> bool {
    static KNOWN: LazyLock<bool> = LazyLock::new(|| image_list().is_some());
    *KNOWN
}

fn read_list(text: &str) -> Vec<Listed> {
    serde_json::from_str(text).unwrap_or_else(|err| {
        eprintln!("SIURELL_COMPONENTS can't be read: {err}");
        Vec::new()
    })
}

/// Con quién sabe la última versión de cada uno, si se sabe.
async fn installed(db: &Db) -> ApiResult<Vec<(Component, Option<Source>)>> {
    let mut list = Vec::new();
    for listed in image_list().map(|text| read_list(&text)).unwrap_or_default() {
        let Listed { id, name, about, mut version, latest } = listed;
        // El kernel dice él mismo cuál es: `7.3.11-casa`.
        if id == "linux"
            && let Ok(release) = fs::read_to_string("/proc/sys/kernel/osrelease")
            && let Some(running) = release.trim().split('-').next()
        {
            version = running.into();
        }
        let name = name.unwrap_or_else(|| id.clone());
        list.push((Component { id, name, about, ..blank(ComponentGroup::System, version) }, latest));
    }
    let sqlite: String = sqlx::query_scalar("SELECT sqlite_version()").fetch_one(db).await?;
    for (id, name, about, version, project) in [
        ("rust", "Rust", "Compiler", env!("RUST_VERSION").into(), "7635"),
        ("sqlite", "SQLite", "Database", sqlite, "4877"),
    ] {
        let (id, name, about) = (id.into(), name.into(), about.into());
        let entry = Component { id, name, about, ..blank(ComponentGroup::Dashboard, version) };
        list.push((entry, Some(Source::Project(project.into()))));
    }
    for library in env!("LIBRARIES").split(',') {
        let Some((name, version)) = library.split_once(' ') else { continue };
        let library = blank(ComponentGroup::Library, version.into());
        let entry = Component { id: format!("crate/{name}"), name: name.into(), ..library };
        list.push((entry, Some(Source::Crate)));
    }
    Ok(list)
}

fn blank(group: ComponentGroup, version: String) -> Component {
    Component {
        id: String::new(),
        name: String::new(),
        about: String::new(),
        group,
        version,
        latest: None,
        series: None,
        url: None,
        failed: false,
    }
}

async fn ask(source: Source, id: &str, version: &str) -> Result<Latest, Failure> {
    let found = match source {
        Source::Project(project) => anitya(&http::call(format!("{ANITYA}/{project}"), None).await?),
        Source::Page(page) => {
            let text = http::text(page.url.clone()).await?;
            page.newest(&text, version)
        }
        Source::Crate => {
            let name = id.trim_start_matches("crate/");
            let index = http::text(format!("https://index.crates.io/{}", index_path(name))).await?;
            library(&index, name)
        }
    };
    // Ha contestado, pero no lo que se esperaba.
    found.ok_or(Failure { status: Some(200), retry_after: None })
}

fn newest<'a>(versions: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut best: Option<&str> = None;
    for version in versions {
        if best.is_none_or(|best| newer(version, best)) {
            best = Some(version);
        }
    }
    best.map(Into::into)
}

/// `7.3.11` y `7.3.12` son de la misma serie, y `2026.11` y `2026.11.1` también.
fn same_series(a: &str, b: &str) -> bool {
    version_key(a).iter().take(2).eq(version_key(b).iter().take(2))
}

impl Page {
    fn newest(&self, text: &str, version: &str) -> Option<Latest> {
        let versions = text.split(&self.before).skip(1).filter_map(|rest| rest.split(&self.after).next());
        // Ni las de prueba, como `7.5-rc1`, ni lo que se haya colado.
        let versions: Vec<_> = versions
            .filter(|v| {
                v.starts_with(|c: char| c.is_ascii_digit())
                    && v.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-'))
            })
            .collect();
        let series = versions.iter().copied().filter(|new| self.series && same_series(new, version));
        Some(Latest {
            version: newest(versions.iter().copied())?,
            // Una serie abandonada deja de salir.
            series: newest(series),
            url: self.link.clone(),
            failed: false,
        })
    }
}

fn anitya(project: &Value) -> Option<Latest> {
    // La primera estable; `version` puede ser una de prueba.
    let version = project["stable_versions"][0].as_str().or(project["version"].as_str())?;
    let url = project["homepage"].as_str().filter(|url| url.starts_with("https://"));
    Some(Latest { version: version.into(), url: url.map(Into::into), ..Default::default() })
}

/// Una línea JSON por versión publicada.
fn library(index: &str, name: &str) -> Option<Latest> {
    #[derive(Deserialize)]
    struct Release {
        vers: String,
        yanked: bool,
    }
    let releases = index.lines().filter_map(|line| serde_json::from_str::<Release>(line).ok());
    // Lo que va tras el `+` es de otro proyecto: `0.1.2+spec-1.1.0`.
    let releases = releases.filter(|r| !r.yanked && !r.vers.contains('-'));
    let versions: Vec<_> =
        releases.map(|r| r.vers.split('+').next().unwrap_or_default().to_owned()).collect();
    Some(Latest {
        version: newest(versions.iter().map(String::as_str))?,
        url: Some(format!("https://crates.io/crates/{name}")),
        ..Default::default()
    })
}

/// Dónde está una librería en el índice de crates.io.
fn index_path(name: &str) -> String {
    let name = name.to_lowercase();
    match name.len() {
        1 | 2 => format!("{}/{name}", name.len()),
        3 => format!("3/{}/{name}", &name[..1]),
        _ => format!("{}/{}/{name}", &name[..2], &name[2..4]),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn una_pagina_con_todas_las_versiones() {
        let list = r#"[{"id": "linux", "name": "Linux", "about": "Kernel", "version": "7.3.11", "latest": {"page":
            {"url": "https://example.com", "before": "\"version\": \"", "after": "\"", "series": true}}},
            {"id": "algo", "version": "1"}]"#;
        let list = read_list(list);
        assert_eq!((list.len(), &list[1].latest), (2, &None));
        let Some(Source::Page(page)) = &list[0].latest else { panic!("{list:?}") };
        let text = r#""version": "7.5-rc1", "version": "7.4", "version": "7.3.12", "version": "6.18.71""#;
        let new = page.newest(text, "7.3.11").unwrap();
        assert_eq!((new.version.as_str(), new.series.as_deref()), ("7.4", Some("7.3.12")));
        assert_eq!(page.newest(text, "7.2.9").unwrap().series, None);
        assert_eq!(page.newest("<html>", "7.3.11"), None);

        // Los enlaces a las sumas también llevan la versión.
        let page = Page { before: "stable-".into(), after: ".tar.".into(), series: false, ..page.clone() };
        let text = "stable-2025.08-1.tar.xz stable-2026.08-1.sha256 stable-2026.08-1.tar.xz";
        assert_eq!(page.newest(text, "1").unwrap().version, "2026.08-1");
        assert!(read_list("{}").is_empty());
    }

    #[test]
    fn paquetes_y_librerias() {
        let project =
            json!({"version": "2.0-rc1", "stable_versions": ["1.9", "1.8"], "homepage": "javascript:x"});
        assert_eq!(anitya(&project), Some(Latest { version: "1.9".into(), ..Default::default() }));
        assert_eq!(anitya(&json!({"error": "no"})), None);

        let index = "{\"vers\":\"0.9.0\",\"yanked\":false}\n{\"vers\":\"0.10.1+x\",\"yanked\":false}\n\
            {\"vers\":\"0.11.0\",\"yanked\":true}\n{\"vers\":\"1.0.0-alpha\",\"yanked\":false}\n";
        assert_eq!(library(index, "axum").unwrap().version, "0.10.1");
        for (name, path) in [("url", "3/u/url"), ("axum", "ax/um/axum"), ("js-sys", "js/-s/js-sys")] {
            assert_eq!(index_path(name), path);
        }
    }

    #[test]
    fn se_sabe_con_que_esta_hecho() {
        assert!(env!("RUST_VERSION").starts_with("1."));
        let libraries: Vec<_> = env!("LIBRARIES").split(',').collect();
        assert!(libraries.iter().any(|l| l.starts_with("axum 0.")), "{libraries:?}");
        assert!(libraries.iter().all(|l| l.split(' ').count() == 2 && !l.starts_with("dashboard")));
    }
}
