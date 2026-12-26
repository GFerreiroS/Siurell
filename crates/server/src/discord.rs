//! Avisos por Discord: un mensaje con todo lo nuevo, y se reintenta si no llega.
use serde_json::json;
use siurell_shared::EventKind;
use sqlx::{Row, SqliteConnection};
use url::Url;

use crate::{
    api::events::{from_row, setting},
    db::Db,
    error::ApiResult,
    http::{self, Failure},
};

/// Claves en `settings`.
pub const WEBHOOK: &str = "discord_webhook";
pub const ERROR: &str = "discord_error";
/// Lista en JSON de lo que no se cuenta.
pub const MUTED: &str = "discord_muted";
/// Líneas de un mensaje. Discord admite 2000 caracteres.
const MAX_LINES: i64 = 10;
const MAX_LINE: usize = 190;

/// Solo a Discord: así el servidor no sirve para llegar a otros sitios.
pub fn is_webhook(text: &str) -> bool {
    let Ok(url) = Url::parse(text) else { return false };
    let path: Vec<_> = url.path().split('/').skip(1).collect();
    url.scheme() == "https"
        && matches!(
            url.host_str(),
            Some("discord.com" | "discordapp.com" | "ptb.discord.com" | "canary.discord.com")
        )
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && matches!(path.as_slice(), ["api", "webhooks", id, token]
            if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) && !token.is_empty())
}

pub async fn send(webhook: String, text: String) -> Result<(), Failure> {
    // Sin menciones: el nombre de un servicio podría llevar un @everyone.
    let body = json!({"content": text, "allowed_mentions": {"parse": []}});
    http::call(format!("{webhook}?wait=true"), Some(body)).await.map(drop)
}

pub fn explain(err: &Failure) -> String {
    match err.status {
        Some(401 | 404) => "Discord doesn't recognize that webhook. It may have been deleted.".into(),
        Some(429) => "Discord asks to slow down. It will be tried again later.".into(),
        Some(status) => format!("Discord answered with error {status}."),
        None => "Discord can't be reached from the server.".into(),
    }
}

/// Apunta cómo ha ido, para enseñarlo en Ajustes.
pub async fn note(db: &Db, result: &Result<(), Failure>) -> ApiResult<()> {
    match result {
        Ok(()) => sqlx::query("DELETE FROM settings WHERE key = ?").bind(ERROR).execute(db).await?,
        Err(err) => {
            let sql = "INSERT INTO settings (key, value) VALUES (?, ?)
                       ON CONFLICT (key) DO UPDATE SET value = excluded.value";
            sqlx::query(sql).bind(ERROR).bind(explain(err)).execute(db).await?
        }
    };
    Ok(())
}

/// Da por contado todo lo que hay, también el final de lo que sigue abierto.
pub async fn skip_all(conn: &mut SqliteConnection) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE events SET told_start = 1, told_end = 1 WHERE told_start = 0 OR told_end = 0")
        .execute(conn)
        .await?;
    Ok(())
}

/// Envía lo que falta por contar. Devuelve los segundos que hay que esperar si ha fallado.
pub async fn tell(db: &Db) -> ApiResult<Option<u64>> {
    let Some(webhook) = setting(db, WEBHOOK).await? else {
        skip_all(&mut *db.acquire().await?).await?;
        return Ok(None);
    };
    if let Some(muted) = setting(db, MUTED).await? {
        // Se da por contado: si se vuelve a activar, no llega de golpe.
        sqlx::query(
            "UPDATE events SET told_start = 1, told_end = 1
             WHERE (told_start = 0 OR told_end = 0) AND kind IN (SELECT value FROM json_each(?))",
        )
        .bind(muted)
        .execute(db)
        .await?;
    }
    let rows = sqlx::query(
        "SELECT e.*, h.name AS host_name, unixepoch(started_at) AS start,
            unixepoch(ended_at) - unixepoch(started_at) AS lasted
         FROM events e LEFT JOIN hosts h ON h.id = e.host_id
         WHERE told_start = 0 OR (told_end = 0 AND ended_at IS NOT NULL)
         ORDER BY e.id LIMIT ?",
    )
    .bind(MAX_LINES)
    .fetch_all(db)
    .await?;
    if rows.is_empty() {
        return Ok(None);
    }
    let (mut lines, mut told) = (Vec::new(), Vec::new());
    for row in rows {
        let (told_start, start) = (row.try_get("told_start")?, row.try_get("start")?);
        let (host, lasted) = (row.try_get::<Option<String>, _>("host_name")?, row.try_get("lasted")?);
        let event = from_row(row)?;
        told.push((event.id, event.ended_at.is_some()));
        lines.push(line(
            event.kind,
            &event.title,
            host.as_deref(),
            &event.detail,
            event.url.as_deref(),
            told_start,
            start,
            lasted,
        ));
    }
    let result = send(webhook, lines.join("\n")).await;
    note(db, &result).await?;
    if let Err(err) = result {
        return Ok(Some(err.retry_after.unwrap_or(0)));
    }
    for (id, ended) in told {
        // Si ha acabado mientras se enviaba, el final se cuenta en el siguiente.
        sqlx::query("UPDATE events SET told_start = 1, told_end = max(told_end, ?) WHERE id = ?")
            .bind(ended)
            .bind(id)
            .execute(db)
            .await?;
    }
    Ok(None)
}

#[expect(clippy::too_many_arguments, reason = "es solo dar formato a una fila")]
fn line(
    kind: EventKind,
    title: &str,
    host: Option<&str>,
    detail: &str,
    url: Option<&str>,
    told_start: bool,
    start: i64,
    lasted: Option<i64>,
) -> String {
    let title = format!("**{}**", escape(title));
    let place = match host {
        Some(host) if kind != EventKind::Machine => format!(" on {}", escape(host)),
        _ => String::new(),
    };
    let detail = escape(detail);
    // Entre <> no saca una vista previa.
    let link = url.map(|url| format!(" <{url}>")).unwrap_or_default();
    let text = match lasted {
        _ if kind == EventKind::Login => format!("🔑 {title}: {detail}, <t:{start}:R>"),
        _ if kind == EventKind::Release => format!("📦 {title}: {detail}"),
        None => format!("🔴 {title}{place}: {detail}, <t:{start}:R>"),
        Some(lasted) if told_start => format!("🟢 {title}{place} is back to normal after {}", span(lasted)),
        Some(lasted) => format!("🟢 {title}{place}: {detail} for {}, now back to normal", span(lasted)),
    };
    let text = text.chars().take(MAX_LINE).collect::<String>();
    if text.len() + link.len() <= 2 * MAX_LINE { text + &link } else { text }
}

/// Que un nombre no cambie el formato del mensaje.
fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if matches!(c, '*' | '_' | '~' | '`' | '|' | '>' | '<' | '[' | ']' | '\\' | '#') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn span(secs: i64) -> String {
    match secs / 60 {
        0 => "less than a minute".into(),
        m @ 1..60 => format!("{m} min"),
        m if m < 48 * 60 => format!("{} h {} min", m / 60, m % 60),
        m => format!("{} days", m / 1440),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_webhooks_de_discord() {
        assert!(is_webhook("https://discord.com/api/webhooks/123/aB-c_d"));
        for bad in [
            "https://discord.com/api/webhooks/123",
            "https://discord.com/api/webhooks/abc/x",
            "https://discord.com:8443/api/webhooks/1/x",
            "https://discord.com.malo.example/api/webhooks/1/x",
            "https://a@discord.com/api/webhooks/1/x",
            "https://discord.com/api/webhooks/1/x?y=1",
            "https://discord.com/api/webhooks/1/x/../../../users",
        ] {
            assert!(!is_webhook(bad), "{bad}");
        }
    }

    #[test]
    fn mensajes() {
        let line = |told, lasted| {
            line(EventKind::Service, "Mine_craft", Some("Orion"), "No signal", None, told, 1000, lasted)
        };
        assert_eq!(line(false, None), "🔴 **Mine\\_craft** on Orion: No signal, <t:1000:R>");
        assert_eq!(line(true, Some(125)), "🟢 **Mine\\_craft** on Orion is back to normal after 2 min");
        assert_eq!(
            line(false, Some(3 * 3600)),
            "🟢 **Mine\\_craft** on Orion: No signal for 3 h 0 min, now back to normal"
        );
        // Diez líneas caben siempre en un mensaje.
        let long = "ñ".repeat(500);
        let text = super::line(EventKind::Build, &long, None, &long, Some(&long), false, 1, None);
        assert!(text.chars().count() * 10 <= 1990, "{}", text.chars().count());
    }

    #[tokio::test]
    async fn sin_webhook_no_se_acumulan() {
        let db = crate::db::memory().await;
        sqlx::query(
            "INSERT INTO events (kind, title, detail, started_at) VALUES ('build', 'a/b', 'x', '2026-01-01T00:00:00Z')",
        )
        .execute(&db)
        .await
        .unwrap();
        assert_eq!(tell(&db).await.unwrap(), None);
        let left = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM events WHERE told_end = 0");
        assert_eq!(left.fetch_one(&db).await.unwrap(), 0);
    }
}
