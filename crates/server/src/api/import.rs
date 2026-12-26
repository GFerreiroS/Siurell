//! Añade muchos servicios de una vez: una lista de direcciones o la configuración de Homepage, Dashy o Homer.
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    routing::post,
};
use siurell_shared::{
    Draft, Import, ImportDone, ImportText, Looked, Lookup, MAX_DRAFTS, MAX_IMPORT, MAX_NAME, MAX_SECTION,
    MAX_TEXT, app_of_title, slugify,
};
use tokio::task::JoinSet;
use url::Url;
use yaml_rust2::{Yaml, YamlLoader, yaml::Hash};

use super::{hosts, services};
use crate::{
    app::AppState,
    auth::Admin,
    error::{ApiError, ApiJson, ApiResult},
    logos, validate,
};

pub fn routes() -> Router<AppState> {
    let big = || DefaultBodyLimit::max(2 * MAX_IMPORT);
    Router::new()
        .route("/lookup", post(lookup))
        .route("/import/read", post(read).layer(big()))
        .route("/import", post(import).layer(big()))
}

async fn lookup(_: Admin, ApiJson(asked): ApiJson<Lookup>) -> ApiResult<Json<Looked>> {
    let url = validate::http_url("URL", Some(asked.url))?;
    Ok(Json(match url {
        Some(url) => logos::look(url).await,
        None => Looked::default(),
    }))
}

async fn read(_: Admin, ApiJson(ImportText { text }): ApiJson<ImportText>) -> ApiResult<Json<Vec<Draft>>> {
    let mut drafts = drafts(&text).map_err(ApiError::validation)?;
    drafts.truncate(MAX_DRAFTS);
    // Las que no llevan nombre: el que diga su página o, si no contesta, el de la máquina.
    let mut asked = JoinSet::new();
    for (i, draft) in drafts.iter().enumerate().filter(|(_, draft)| draft.name.is_empty()) {
        let url = draft.url.clone();
        asked.spawn(async move { (i, logos::look(url).await) });
    }
    while let Some(answer) = asked.join_next().await {
        let Ok((i, looked)) = answer else { continue };
        let draft = &mut drafts[i];
        draft.name = looked.name.or_else(|| place(&draft.url)).unwrap_or_default();
        draft.description = looked.description.unwrap_or_default();
    }
    Ok(Json(drafts))
}

fn place(url: &str) -> Option<String> {
    Some(Url::parse(url).ok()?.host_str()?.to_lowercase())
}

/// Las direcciones, una por línea y con su nombre si lo lleva, o el YAML de otro dashboard.
fn drafts(text: &str) -> Result<Vec<Draft>, String> {
    let lines = text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#'));
    let plain: Option<Vec<Draft>> = lines.map(line).collect();
    if let Some(plain) = plain {
        return Ok(plain);
    }
    let parsed = YamlLoader::load_from_str(text)
        .map_err(|err| format!("That isn't a list of addresses or a valid YAML file: {err}"))?;
    let mut found = Vec::new();
    for document in &parsed {
        match document {
            // Homepage: grupos con servicios, y grupos dentro de grupos.
            Yaml::Array(groups) => groups.iter().for_each(|group| homepage(group, "", 0, &mut found)),
            Yaml::Hash(all) => sections(all, &mut found),
            _ => {}
        }
    }
    if found.is_empty() {
        return Err("No addresses found in that text.".into());
    }
    Ok(found)
}

/// `http://nas:8096`, `Jellyfin http://nas:8096` o `http://nas:8096 Jellyfin`.
fn line(line: &str) -> Option<Draft> {
    let web = |word: &&str| word.starts_with("http://") || word.starts_with("https://");
    let line = line.trim_start_matches(['-', '*', '•']).trim();
    let words: Vec<&str> = line.split_whitespace().collect();
    // En YAML la dirección va detrás de `href:`.
    if words.iter().filter(|w| web(w)).count() != 1
        || words[0].starts_with("href")
        || words[0].ends_with("url:")
    {
        return None;
    }
    let url = words.iter().find(|w| web(w))?.to_string();
    let name: Vec<&str> = words.into_iter().filter(|w| !web(w)).collect();
    let name = name.join(" ").trim_matches([':', '-', '=', ',', ' ']).to_string();
    Some(Draft { name, url, ..Draft::default() })
}

fn text(map: &Hash, name: &str) -> String {
    match map.get(&Yaml::String(name.into())) {
        Some(Yaml::String(text)) => text.trim().into(),
        Some(Yaml::Integer(number)) => number.to_string(),
        _ => String::new(),
    }
}

fn homepage(entry: &Yaml, group: &str, depth: u8, found: &mut Vec<Draft>) {
    let Yaml::Hash(entry) = entry else { return };
    for (name, inside) in entry {
        let name = name.as_str().unwrap_or_default();
        match inside {
            Yaml::Array(inside) if depth < 5 => {
                inside.iter().for_each(|entry| homepage(entry, name, depth + 1, found));
            }
            Yaml::Hash(service) => found.push(Draft {
                name: name.into(),
                url: text(service, "href"),
                description: text(service, "description"),
                icon: text(service, "icon"),
                group: group.into(),
            }),
            _ => {}
        }
    }
}

/// Dashy: `sections`, `items`, `title`. Homer: `services`, `items`, `name`.
fn sections(all: &Hash, found: &mut Vec<Draft>) {
    let list = |map: &Hash, name: &str| {
        map.get(&Yaml::String(name.into())).and_then(Yaml::as_vec).cloned().unwrap_or_default()
    };
    let either = |map: &Hash, a: &str, b: &str| {
        let first = text(map, a);
        if first.is_empty() { text(map, b) } else { first }
    };
    for section in list(all, "sections").iter().chain(&list(all, "services")) {
        let Yaml::Hash(section) = section else { continue };
        for item in list(section, "items") {
            let Yaml::Hash(item) = item else { continue };
            // `hl-jellyfin` en Dashy es un logo de la misma colección; `fas fa-film`, un dibujo.
            let icon = either(&item, "icon", "logo");
            found.push(Draft {
                name: either(&item, "title", "name"),
                url: text(&item, "url"),
                description: either(&item, "description", "subtitle"),
                icon: icon.strip_prefix("hl-").unwrap_or(&icon).into(),
                group: text(section, "name"),
            });
        }
    }
}

async fn import(
    _: Admin,
    State(state): State<AppState>,
    ApiJson(import): ApiJson<Import>,
) -> ApiResult<Json<ImportDone>> {
    if import.services.len() > MAX_DRAFTS {
        return Err(ApiError::validation(format!("Up to {MAX_DRAFTS} services at a time.")));
    }
    let hosts = hosts::list(&state.db).await?;
    if !hosts.iter().any(|host| host.id == import.host_id) {
        return Err(ApiError::validation("Choose the machine where they run."));
    }
    let existing = services::list(&state.db).await?;
    let mut added = 0;
    let total = import.services.len();
    for draft in import.services {
        let Ok(url) = validate::http_url("URL", Some(draft.url.clone()).filter(|url| !url.is_empty())) else {
            continue;
        };
        if url.is_some() && existing.iter().any(|s| same_page(s.url.as_deref(), url.as_deref())) {
            continue;
        }
        let at = url.as_deref().and_then(place);
        let known =
            hosts.iter().find(|host| at.is_some() && host.address.as_deref().map(str::to_lowercase) == at);
        let host = known.map_or(&import.host_id, |host| &host.id);
        let mut name = draft.name.trim().to_string();
        if name.is_empty() {
            let Some(at) = &at else { continue };
            name = at.clone();
        }
        name = name.chars().take(MAX_NAME).collect();
        let about = match draft.description.trim() {
            "" => app_of_title(&name).map(|app| app.about.to_string()),
            text => Some(text.chars().take(MAX_TEXT).collect()),
        };
        // Dos iguales en la misma máquina: el segundo lleva un número.
        let base = Some(slugify(&name)).filter(|id| !id.is_empty()).unwrap_or_else(|| "service".into());
        let base: String = base.chars().take(60).collect();
        for n in 1..=9 {
            let id = if n == 1 { base.clone() } else { format!("{base}-{n}") };
            let sql = "INSERT INTO services (host_id, id, name, url, description) VALUES (?, ?, ?, ?, ?)
                ON CONFLICT DO NOTHING";
            let done = sqlx::query(sql).bind(host).bind(&id).bind(&name).bind(&url).bind(&about);
            if done.execute(&state.db).await?.rows_affected() == 0 {
                continue;
            }
            let group: String = draft.group.trim().chars().take(MAX_SECTION).collect();
            services::put_in_section(&state.db, host, &id, &group).await?;
            let hints = Some(draft.icon).filter(|icon| !icon.is_empty());
            logos::dress(&state, services::Key { host: host.clone(), id }, hints.into_iter().collect());
            added += 1;
            break;
        }
    }
    Ok(Json(ImportDone { added, skipped: total - added }))
}

pub fn same_page(a: Option<&str>, b: Option<&str>) -> bool {
    let clean = |url: &str| url.trim_end_matches('/').to_lowercase();
    a.zip(b).is_some_and(|(a, b)| clean(a) == clean(b))
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use serde_json::json;

    use super::*;
    use crate::app::testing::TestApp;

    fn names(text: &str) -> Vec<(String, String, String)> {
        drafts(text).unwrap().into_iter().map(|d| (d.name, d.url, d.group)).collect()
    }

    #[test]
    fn lee_lo_de_otros() {
        let own = |a: &str, b: &str, c: &str| (a.to_string(), b.to_string(), c.to_string());
        let list = "# lo mío\nhttp://nas:8096\n- Fotos de casa: https://nas:2283/\n\nhttp://nas:1  Tres\n";
        let expected = [
            own("", "http://nas:8096", ""),
            own("Fotos de casa", "https://nas:2283/", ""),
            own("Tres", "http://nas:1", ""),
        ];
        assert_eq!(names(list), expected);

        let homepage = "---\n- Ocio:\n    - Cine:\n        href: http://nas:8096\n        icon: jellyfin.png\n        \
            widget:\n          type: jellyfin\n    - Más:\n        - Radio:\n            href: http://nas:4533\n";
        assert_eq!(
            names(homepage),
            [own("Cine", "http://nas:8096", "Ocio"), own("Radio", "http://nas:4533", "Más")]
        );
        assert_eq!(drafts(homepage).unwrap()[0].icon, "jellyfin.png");

        let dashy = "pageInfo:\n  title: x\nsections:\n- name: Casa\n  items:\n  - title: Cine\n    url: http://nas:8096\n    icon: hl-jellyfin\n";
        assert_eq!(names(dashy), [own("Cine", "http://nas:8096", "Casa")]);
        assert_eq!(drafts(dashy).unwrap()[0].icon, "jellyfin");
        let homer = "title: x\nservices:\n  - name: Casa\n    items:\n      - name: Cine\n        subtitle: Pelis\n        url: http://nas:8096\n";
        assert_eq!(drafts(homer).unwrap()[0].description, "Pelis");

        for bad in ["hola", "a: [", "- 1\n- 2", "x: y"] {
            assert!(drafts(bad).is_err(), "{bad}");
        }
    }

    #[tokio::test]
    async fn los_anade_en_su_maquina() {
        let app = TestApp::admin().await;
        for sql in [
            "INSERT INTO settings (key, value) VALUES ('preferences', '{\"no_logos\": true}')",
            "INSERT INTO hosts (id, name, address) VALUES ('nas', 'NAS', '100.64.0.2'), ('casa', 'Casa', NULL)",
            "INSERT INTO services (host_id, id, name, url) VALUES ('nas', 'nubes', 'Nubes', 'http://100.64.0.2:5212/')",
        ] {
            sqlx::query(sql).execute(&app.db).await.unwrap();
        }
        let new = |name: &str, url: &str| json!({"name": name, "url": url, "group": "Ocio"});
        let body = json!({"host_id": "casa", "services": [
            new("Nubes", "http://100.64.0.2:5212"), new("Jellyfin", "http://100.64.0.2:8096"),
            new("Jellyfin", "http://otra:8096"), new("Jellyfin", "http://otra2:8096"), new("x", "ftp://x")]});
        let (status, done) = app.call("POST", "/api/v1/import", Some(body)).await;
        assert_eq!((status, done), (StatusCode::OK, json!({"added": 3, "skipped": 2})));
        let (_, all) = app.call("GET", "/api/v1/services", None).await;
        let all: Vec<_> = all.as_array().unwrap().iter().filter(|s| s["name"] == "Jellyfin").collect();
        let mut places: Vec<_> = all.iter().map(|s| format!("{}/{}", s["host_id"], s["id"])).collect();
        places.sort();
        assert_eq!(places, [r#""casa"/"jellyfin""#, r#""casa"/"jellyfin-2""#, r#""nas"/"jellyfin""#]);
        assert_eq!(
            (&all[0]["section"], &all[0]["description"]),
            (&json!("Ocio"), &json!("Movies and TV shows"))
        );
        let nowhere = json!({"host_id": "luna", "services": []});
        let (status, _) = app.call("POST", "/api/v1/import", Some(nowhere)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
}
