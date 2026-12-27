//! Pregunta a GitHub una vez al día si ha salido una versión de Siurell. Solo avisa: no descarga ni instala nada.
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use siurell_shared::{EventKind, Update, newer};

use crate::{
    api::{events::setting, preferences},
    app::AppState,
    db::Db,
    error::ApiResult,
    http::{self, Failure},
    memory::now,
    monitor::kind_name,
};

const URL: &str = "https://api.github.com/repos/GFerreiroS/Siurell/releases/latest";
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Clave en `settings`.
const KEY: &str = "update";
const REFRESH: i64 = 24 * 3600;
/// Si algo ha fallado.
const RETRY: i64 = 3600;
/// Entre dos preguntas hechas a mano.
const PAUSE: i64 = 60;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    checked_at: i64,
    latest: Option<Release>,
    failed: bool,
    /// De esta ya se ha avisado.
    told: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Release {
    version: String,
    url: String,
}

pub async fn run(state: AppState) {
    // La red tarda un poco en estar lista.
    tokio::time::sleep(Duration::from_secs(90)).await;
    loop {
        if let Err(err) = daily(&state).await {
            eprintln!("can't look for a new version of Siurell: {err}");
        }
        tokio::time::sleep(Duration::from_secs(RETRY as u64)).await;
    }
}

async fn daily(state: &AppState) -> ApiResult<()> {
    if preferences::load(&state.db).await?.no_updates {
        return Ok(());
    }
    let saved = saved(&state.db).await?;
    let wait = if saved.failed { RETRY } else { REFRESH };
    // Si el reloj iba adelantado, no se espera a que lo alcance.
    if (0..wait).contains(&(now() - saved.checked_at)) { Ok(()) } else { check(state).await }
}

async fn saved(db: &Db) -> ApiResult<Saved> {
    Ok(setting(db, KEY).await?.and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default())
}

pub async fn show(db: &Db) -> ApiResult<Update> {
    let Saved { checked_at, latest, failed, .. } = saved(db).await?;
    let (latest, url) = latest.map(|release| (release.version, release.url)).unzip();
    Ok(Update {
        version: VERSION.into(),
        latest,
        url,
        checked_at: (checked_at > 0).then_some(checked_at),
        failed,
    })
}

/// Lo pide la persona. Si se acaba de preguntar, vale lo que contestó.
pub async fn ask(state: &AppState) -> ApiResult<Update> {
    if !(0..PAUSE).contains(&(now() - saved(&state.db).await?.checked_at)) {
        check(state).await?;
    }
    show(&state.db).await
}

async fn check(state: &AppState) -> ApiResult<()> {
    let found = match http::call(URL.into(), None).await {
        Ok(answer) => read(&answer).ok_or(()).map(Some),
        // Aún no hay ninguna publicada.
        Err(Failure { status: Some(404), .. }) => Ok(None),
        Err(_) => Err(()),
    };
    save(&state.db, found).await
}

/// `None` si no es una versión.
fn read(release: &Value) -> Option<Release> {
    let version = release["tag_name"].as_str()?.trim_start_matches('v');
    let number =
        version.split('.').count() == 3 && version.split('.').all(|part| part.parse::<u32>().is_ok());
    let url = release["html_url"].as_str().filter(|url| url.starts_with("https://github.com/"))?;
    number.then(|| Release { version: version.into(), url: url.into() })
}

async fn save(db: &Db, found: Result<Option<Release>, ()>) -> ApiResult<()> {
    let mut saved = saved(db).await?;
    saved.checked_at = now();
    saved.failed = found.is_err();
    if let Ok(latest) = found {
        saved.latest = latest;
    }
    let news = saved
        .latest
        .clone()
        .filter(|latest| newer(&latest.version, VERSION) && saved.told.as_ref() != Some(&latest.version));
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    if let Some(Release { version, url }) = news {
        sqlx::query(
            "INSERT INTO events (kind, subject, title, detail, url, started_at, ended_at)
             VALUES (?1, 'siurell', 'Siurell', ?2, ?3, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))",
        )
        .bind(kind_name(EventKind::Release))
        .bind(format!("{version} is available. You have {VERSION}"))
        .bind(url)
        .execute(&mut *tx)
        .await?;
        saved.told = Some(version);
    }
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
    )
    .bind(KEY)
    .bind(json!(saved).to_string())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::testing::TestApp;

    fn release(tag: &str) -> Value {
        json!({"tag_name": tag, "html_url": format!("https://github.com/GFerreiroS/Siurell/releases/tag/{tag}")})
    }

    #[test]
    fn solo_entiende_versiones() {
        assert_eq!(read(&release("v1.20.3")).unwrap().version, "1.20.3");
        for bad in ["", "v1.2", "v1.2.3-rc1", "latest", "v1.2.3.4"] {
            assert_eq!(read(&release(bad)), None, "{bad}");
        }
        assert_eq!(read(&json!({"tag_name": "v9.0.0", "html_url": "javascript:alert(1)"})), None);
        assert_eq!(read(&Value::Null), None);
    }

    #[tokio::test]
    async fn avisa_una_vez_de_cada_version() {
        let app = TestApp::new().await;
        let events = async || -> Vec<String> {
            let sql = "SELECT detail FROM events WHERE subject = 'siurell' ORDER BY id";
            sqlx::query_scalar(sql).fetch_all(&app.state.db).await.unwrap()
        };
        let save = async |found| save(&app.state.db, found).await.unwrap();

        assert_eq!(show(&app.state.db).await.unwrap().checked_at, None);
        save(Ok(None)).await;
        save(Ok(read(&release(&format!("v{VERSION}"))))).await;
        assert!(events().await.is_empty(), "la instalada no es nueva");
        assert_eq!(show(&app.state.db).await.unwrap().available(), None);

        save(Ok(read(&release("v900.0.0")))).await;
        save(Err(())).await;
        save(Ok(read(&release("v900.0.0")))).await;
        assert_eq!(events().await, [format!("900.0.0 is available. You have {VERSION}")]);
        save(Err(())).await;
        let update = show(&app.state.db).await.unwrap();
        assert_eq!((update.available(), update.failed), (Some("900.0.0"), true), "un fallo no la olvida");

        save(Ok(read(&release("v900.1.0")))).await;
        assert_eq!(events().await.len(), 2);
    }
}
