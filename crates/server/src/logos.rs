//! Averigua cómo se llama lo que hay en una dirección y le pone su logo.
use siurell_shared::{Looked, MAX_IMAGE, app_of_title, slugify};
use url::Url;

use crate::{
    api::{
        icons::{self, Image},
        preferences,
        services::{self, Key},
    },
    app::AppState,
    error::ApiResult,
    http,
};

/// Logos de programas para dashboards caseros: https://github.com/homarr-labs/dashboard-icons
const ICONS: &str = "https://cdn.jsdelivr.net/gh/homarr-labs/dashboard-icons";
/// Lo que se lee de una página: el título y los iconos van al principio.
const MAX_PAGE: u64 = 256 << 10;

/// Le pone el logo a un servicio nuevo, sin hacer esperar a nadie. `hints`: lo que se sepa de su logo.
pub fn dress(state: &AppState, key: Key, hints: Vec<String>) {
    // Las pruebas no salen a internet.
    if cfg!(test) {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        if let Err(err) = try_dress(&state, &key, hints).await {
            eprintln!("can't save the logo of {}/{}: {err}", key.host, key.id);
        }
    });
}

async fn try_dress(state: &AppState, key: &Key, hints: Vec<String>) -> ApiResult<()> {
    if preferences::load(&state.db).await?.no_logos {
        return Ok(());
    }
    let mut conn = state.db.acquire().await?;
    let service = services::find(&mut conn, &key.host, &key.id).await?;
    drop(conn);
    if service.image.is_some() || service.icon.is_some() {
        return Ok(());
    }
    let mut names: Vec<String> = Vec::new();
    for hint in &hints {
        if hint.starts_with("http://") || hint.starts_with("https://") {
            if let Some(image) = picture(http::page(hint.clone(), MAX_IMAGE as u64).await) {
                return icons::save(state, key, image, false).await.map(drop);
            }
        } else {
            // `sonarr.png` en la configuración de otros.
            names.push(hint.trim_end_matches(".png").trim_end_matches(".svg").to_lowercase());
        }
    }
    names.extend(app_of_title(&service.name).map(|app| app.icon.to_string()));
    names.push(slugify(&service.name));
    names.dedup();
    for name in names.iter().filter(|name| siurell_shared::is_valid_slug(name)) {
        if let Some(image) = known(name).await {
            return icons::save(state, key, image, false).await.map(drop);
        }
    }
    if let Some(url) = service.url
        && let Some(image) = own(url).await
    {
        icons::save(state, key, image, false).await?;
    }
    Ok(())
}

/// El de la colección.
async fn known(name: &str) -> Option<Image> {
    for kind in ["svg", "png"] {
        let url = format!("{ICONS}/{kind}/{name}.{kind}");
        if let Some(data) = http::file(url, MAX_IMAGE as u64).await {
            return Image::new(data);
        }
    }
    None
}

/// El que enseña la propia página en la pestaña del navegador.
async fn own(url: String) -> Option<Image> {
    let page = http::page(url, MAX_PAGE).await?;
    let base = Url::parse(&page.url).ok()?;
    let html = String::from_utf8_lossy(&page.body);
    let mut places: Vec<_> = icon_links(&html).into_iter().filter_map(|href| base.join(&href).ok()).collect();
    places.extend(base.join("/favicon.ico"));
    for place in places.into_iter().filter(|url| matches!(url.scheme(), "http" | "https")).take(4) {
        if let Some(image) = picture(http::page(place.into(), MAX_IMAGE as u64 + 1).await) {
            return Some(image);
        }
    }
    None
}

fn picture(page: Option<http::Page>) -> Option<Image> {
    let page = page.filter(|page| page.status == 200 && page.body.len() <= MAX_IMAGE)?;
    Image::new(page.body)
}

/// Qué hay en una dirección, según su título.
pub async fn look(url: String) -> Looked {
    let Some(page) = http::page(url, MAX_PAGE).await else { return Looked::default() };
    let html = String::from_utf8_lossy(&page.body);
    let title = title(&html).unwrap_or_default();
    match app_of_title(&title) {
        Some(app) => Looked { name: Some(app.name.into()), description: Some(app.about.into()) },
        None => Looked { name: short_title(&title), description: None },
    }
}

fn title(html: &str) -> Option<String> {
    let start = find(html, "<title", 0)?;
    let start = start + html[start..].find('>')? + 1;
    let end = find(html, "</title", start)?;
    Some(plain(&html[start..end]))
}

/// «Log in · Nubes» → «Nubes».
fn short_title(title: &str) -> Option<String> {
    let mut parts = vec![title];
    for mark in [" | ", " - ", " – ", " — ", " · ", " :: "] {
        parts = parts.into_iter().flat_map(|part| part.split(mark)).collect();
    }
    let boring = |part: &str| {
        let part = part.to_lowercase();
        let words = ["login", "log in", "sign in", "home", "welcome", "index", "dashboard", "loading"];
        words.iter().any(|word| part == *word || part.strip_prefix(word).is_some_and(|r| r.starts_with('.')))
            || part.starts_with("index of")
            || ["301", "302", "400", "401", "403", "404", "500", "502", "503"]
                .iter()
                .any(|c| part.starts_with(c))
    };
    let mut parts = parts.into_iter().map(str::trim).filter(|part| !part.is_empty() && !boring(part));
    parts.next().map(|part| part.chars().take(60).collect())
}

/// Las direcciones de los iconos de la página, el mejor primero.
fn icon_links(html: &str) -> Vec<String> {
    let mut links = Vec::new();
    let mut at = 0;
    while let Some(start) = find(html, "<link", at) {
        let Some(end) = html[start..].find('>').map(|end| start + end) else { break };
        at = end;
        let tag = &html[start..end];
        let rel = attribute(tag, "rel").unwrap_or_default().to_lowercase();
        let Some(href) =
            attribute(tag, "href").filter(|_| rel.split_whitespace().any(|r| r.ends_with("icon")))
        else {
            continue;
        };
        let size = attribute(tag, "sizes").and_then(|sizes| sizes.split('x').next()?.parse().ok());
        // Un dibujo vale a cualquier tamaño; el de Apple suele ser el grande.
        let score = match (href.split('?').next().unwrap_or("").ends_with(".svg"), size) {
            (true, _) => 1000,
            (_, Some(size)) => u32::min(size, 512),
            _ if rel.contains("apple") => 180,
            _ => 16,
        };
        links.push((score, href));
    }
    links.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    links.into_iter().map(|(_, href)| href).collect()
}

/// Busca `what`, que va en minúsculas, desde `from`. Una página enorme no lo hace lento.
fn find(html: &str, what: &str, from: usize) -> Option<usize> {
    let (html, what) = (html.as_bytes(), what.as_bytes());
    let found = html.get(from..)?.windows(what.len()).position(|part| part.eq_ignore_ascii_case(what))?;
    Some(from + found)
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let mut at = 0;
    loop {
        let start = find(tag, name, at)?;
        at = start + name.len();
        let rest = tag[at..].trim_start();
        if !tag[..start].ends_with(|c: char| c.is_whitespace()) || !rest.starts_with('=') {
            continue;
        }
        let value = rest[1..].trim_start();
        let value = match value.chars().next()? {
            quote @ ('"' | '\'') => value[1..].split(quote).next()?,
            _ => value.split(|c: char| c.is_whitespace()).next()?,
        };
        return Some(plain(value));
    }
}

/// Sin entidades ni espacios de más.
fn plain(text: &str) -> String {
    let mut text = text.to_string();
    for (code, letter) in
        [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&middot;", "·"), ("&amp;", "&")]
    {
        text = text.replace(code, letter);
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titulos() {
        let page = "<html><head><META charset=x><Title data-x>\n Log in &middot; Mis  nubes </TITLE>";
        assert_eq!(title(page).as_deref(), Some("Log in · Mis nubes"));
        for (title, name) in [
            ("Log in · Mis nubes", Some("Mis nubes")),
            ("Mis nubes | Home", Some("Mis nubes")),
            ("Login", None),
            ("Loading...", None),
            ("404 Not Found", None),
            ("", None),
        ] {
            assert_eq!(short_title(title).as_deref(), name, "{title}");
        }
        assert_eq!(super::title("<title>sin acabar"), None);
    }

    #[test]
    fn iconos() {
        let page = r#"<link rel="stylesheet" href="a.css"><link rel="shortcut icon" href=/f.ico>
            <LINK href='t.png?a=1&amp;b=2' rel="apple-touch-icon"><link data-href="no" rel=icon sizes="32x32" href="32.png">
            <link rel="icon" type="image/svg+xml" href="logo.svg">é<link rel="mask-icon"><link rel="icon""#;
        assert_eq!(icon_links(page), ["logo.svg", "t.png?a=1&b=2", "32.png", "/f.ico"]);
    }
}
