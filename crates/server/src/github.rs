//! Lee de GitHub, sin clave, los repositorios públicos que se siguen.
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use siurell_shared::{EventKind, Info, Link, Repository};

use crate::{
    api::repositories,
    app::AppState,
    error::ApiResult,
    http::{self, Failure},
    monitor::kind_name,
};

const API: &str = "https://api.github.com";
/// Sin clave GitHub admite 60 peticiones por hora; se deja sitio para añadir repositorios.
const REQUESTS_PER_HOUR: u64 = 40;
/// Repositorio, versiones, cambios propuestos y compilaciones.
const REQUESTS_EACH: u64 = 4;
const MIN_MINUTES: u64 = 15;
/// Versiones por página y páginas que se leen.
const PER_PAGE: usize = 100;
const MAX_PAGES: usize = 3;

/// Lo que se guarda de un repositorio.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Data {
    pub description: Option<String>,
    pub info: Info,
    pub release: Option<Link>,
    /// Cuándo salió `release`.
    pub released_at: Option<String>,
    pub failing: Vec<Link>,
}

pub async fn run(state: AppState) {
    // La red del servidor tarda un poco en estar lista.
    tokio::time::sleep(Duration::from_secs(45)).await;
    loop {
        let repositories = match repositories::list(&state.db).await {
            Ok(list) => list,
            Err(err) => {
                eprintln!("can't read the repositories: {err}");
                Vec::new()
            }
        };
        for repository in &repositories {
            if let Err(err) = sync(&state, repository).await {
                eprintln!("can't update {}: {err}", repository.full_name);
            }
        }
        tokio::time::sleep(Duration::from_secs(60 * minutes(repositories.len()))).await;
    }
}

/// Cada cuánto se puede preguntar sin pasarse del límite.
fn minutes(repositories: usize) -> u64 {
    (repositories as u64 * REQUESTS_EACH * 60).div_ceil(REQUESTS_PER_HOUR).max(MIN_MINUTES)
}

async fn sync(state: &AppState, old: &Repository) -> ApiResult<()> {
    match fetch(&old.full_name).await {
        Ok((_, new)) => repositories::save(&state.signals, &old.full_name, &new).await,
        Err(err) => repositories::fail(&state.signals, &old.full_name, &explain(&err)).await,
    }
}

pub fn explain(err: &Failure) -> String {
    match err.status {
        Some(404) => "GitHub doesn't find that repository. It may be private or have another name.".into(),
        Some(403 | 429) => "GitHub's hourly limit has been reached. It will be tried again later.".into(),
        Some(status) => format!("GitHub answered with error {status}."),
        None => "GitHub can't be reached from the server.".into(),
    }
}

/// Todo lo de un repositorio, y su nombre tal como lo escribe GitHub.
pub async fn fetch(full_name: &str) -> Result<(String, Data), Failure> {
    let base = format!("{API}/repos/{full_name}");
    let repository = http::call(base.clone(), None).await?;
    let mut releases = Vec::new();
    for page in 1..=MAX_PAGES {
        let url = format!("{base}/releases?per_page={PER_PAGE}&page={page}");
        let list = http::call(url, None).await?.as_array().cloned().unwrap_or_default();
        let more = list.len() == PER_PAGE;
        releases.extend(list);
        if !more {
            break;
        }
    }
    let pulls = http::call(format!("{base}/pulls?state=open&per_page=100"), None).await?;
    let branch = text(&repository, "default_branch").unwrap_or_else(|| "main".into());
    let branch: String = url::form_urlencoded::byte_serialize(branch.as_bytes()).collect();
    let runs = match http::call(format!("{base}/actions/runs?branch={branch}&per_page=50"), None).await {
        // Un repositorio puede tener las compilaciones quitadas.
        Err(Failure { status: Some(404), .. }) => Value::Null,
        other => other?,
    };
    let name = text(&repository, "full_name").unwrap_or_else(|| full_name.into());
    Ok((name, summarize(&repository, &releases, &pulls, &runs)))
}

fn text(value: &Value, field: &str) -> Option<String> {
    value[field].as_str().filter(|text| !text.is_empty()).map(Into::into)
}

fn summarize(repository: &Value, releases: &[Value], pulls: &Value, runs: &Value) -> Data {
    let releases: Vec<_> = releases.iter().filter(|r| r["draft"] != true).collect();
    let assets = releases.iter().filter_map(|r| r["assets"].as_array()).flatten();
    let downloads: u64 = assets.filter_map(|a| a["download_count"].as_u64()).sum();
    let pulls = pulls.as_array().map_or(0, Vec::len) as u64;
    // GitHub cuenta los cambios propuestos como incidencias.
    let issues = repository["open_issues_count"].as_u64().unwrap_or(0).saturating_sub(pulls);

    // Vienen de la más reciente a la más antigua: cuenta la última vez que acabó cada una.
    let mut builds: Vec<(&Value, &Value)> = Vec::new();
    for run in runs["workflow_runs"].as_array().into_iter().flatten() {
        // Las «dynamic» son de GitHub (Dependabot), no del repositorio.
        let ended = matches!(
            run["conclusion"].as_str(),
            Some("success" | "failure" | "timed_out" | "startup_failure")
        );
        if ended && run["event"] != "dynamic" && !builds.iter().any(|(id, _)| **id == run["workflow_id"]) {
            builds.push((&run["workflow_id"], run));
        }
    }
    let failing: Vec<Link> = builds
        .iter()
        .filter(|(_, run)| run["conclusion"] != "success")
        .filter_map(|(_, run)| Some(Link { name: text(run, "name")?, url: web(run)? }))
        .collect();

    let latest = releases.iter().max_by_key(|r| r["published_at"].as_str().unwrap_or_default());
    let release = latest.and_then(|r| Some(Link { name: text(r, "tag_name")?, url: web(r)? }));
    let released_at = latest.and_then(|r| text(r, "published_at"));

    let mut info = Info::new();
    if !releases.is_empty() {
        info.insert("Downloads".into(), json!(downloads));
    }
    if let Some(release) = &release {
        info.insert("Latest release".into(), json!(release.name));
        info.insert("Released".into(), json!(released_at));
    }
    if !builds.is_empty() {
        info.insert("Builds".into(), json!(if failing.is_empty() { "Passing" } else { "Failing" }));
    }
    info.insert("Issues".into(), json!(issues));
    info.insert("Pull requests".into(), json!(pulls));
    info.insert("Stars".into(), json!(repository["stargazers_count"].as_u64().unwrap_or(0)));
    info.insert("Forks".into(), json!(repository["forks_count"].as_u64().unwrap_or(0)));
    info.insert("Last push".into(), repository["pushed_at"].clone());
    Data { description: text(repository, "description"), info, release, released_at, failing }
}

/// La página de algo en GitHub. Lo demás no se enlaza.
fn web(value: &Value) -> Option<String> {
    text(value, "html_url").filter(|url| url.starts_with("https://github.com/"))
}

/// Lo que hay que apuntar en la actividad al pasar de `old` a `new`.
#[derive(Debug, PartialEq, Eq)]
pub struct News {
    pub kind: String,
    pub detail: String,
    pub url: Option<String>,
}

pub fn news(old: &Data, new: &Data) -> Option<News> {
    let release = new.release.as_ref()?;
    // Borrar la última hace que salga una anterior: esa no es nueva.
    let newer = new.released_at > old.released_at;
    (newer && old.release.as_ref() != Some(release)).then(|| News {
        kind: kind_name(EventKind::Release),
        detail: format!("released {}", release.name),
        url: Some(release.url.clone()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, at: &str, downloads: &[u64]) -> Value {
        let assets: Vec<_> = downloads.iter().map(|n| json!({"download_count": n})).collect();
        json!({"tag_name": tag, "published_at": at, "assets": assets, "draft": false,
            "html_url": format!("https://github.com/a/b/releases/tag/{tag}")})
    }

    fn run(workflow: u64, event: &str, conclusion: Option<&str>) -> Value {
        json!({"workflow_id": workflow, "name": format!("w{workflow}"), "event": event,
            "conclusion": conclusion, "html_url": "https://github.com/a/b/actions/runs/1"})
    }

    #[test]
    fn resume_un_repositorio() {
        let repository = json!({"open_issues_count": 13, "stargazers_count": 1, "forks_count": 0,
            "description": null, "pushed_at": "2026-12-21T02:37:33Z"});
        let mut draft = release("v3", "2027-01-01T00:00:00Z", &[100]);
        draft["draft"] = json!(true);
        let releases = [
            draft,
            release("v2", "2026-12-19T00:00:00Z", &[6, 3]),
            release("v1", "2026-12-06T00:00:00Z", &[1]),
        ];
        let runs = json!({"workflow_runs": [
            run(1, "push", None), run(1, "push", Some("success")), run(1, "push", Some("failure")),
            run(2, "schedule", Some("failure")), run(3, "dynamic", Some("failure")),
        ]});
        let data = summarize(&repository, &releases, &json!([{}, {}]), &runs);
        assert_eq!(
            json!(data.info),
            json!({"Downloads": 10, "Latest release": "v2", "Released": "2026-12-19T00:00:00Z", "Builds": "Failing",
                "Issues": 11, "Pull requests": 2, "Stars": 1, "Forks": 0, "Last push": "2026-12-21T02:37:33Z"})
        );
        assert_eq!(data.failing.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["w2"]);

        let bare = summarize(&repository, &[], &json!([]), &Value::Null);
        assert!(
            bare.release.is_none()
                && !bare.info.contains_key("Downloads")
                && !bare.info.contains_key("Builds")
        );
    }

    #[test]
    fn solo_avisa_de_versiones_nuevas() {
        let with = |tag: &str, at: &str| Data {
            release: Some(Link { name: tag.into(), url: "u".into() }),
            released_at: Some(at.into()),
            ..Default::default()
        };
        let (v1, v2) = (with("v1", "2026-01-01"), with("v2", "2026-02-01"));
        assert_eq!(news(&v1, &v2).unwrap().detail, "released v2");
        assert_eq!(news(&Data::default(), &v1).unwrap().detail, "released v1", "la primera también cuenta");
        assert!(
            news(&v2, &v2).is_none() && news(&v2, &v1).is_none() && news(&v1, &Data::default()).is_none()
        );
    }

    #[test]
    fn respeta_el_limite_de_github() {
        assert_eq!((minutes(0), minutes(2), minutes(10)), (15, 15, 60));
    }
}
