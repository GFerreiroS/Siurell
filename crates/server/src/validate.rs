//! Validación de los datos que llegan a la API.
//!
//! Todas las funciones recortan espacios, devuelven el valor normalizado y fallan con 422
//! y un mensaje en español que nombra el campo. `field` es ese nombre en minúsculas: “name”.
use std::collections::HashSet;

use siurell_shared::{
    self as shared, CardField, ICONS, MAX_CARD, MAX_NAME, MAX_SLUG, MAX_TAG, MAX_TAGS, MAX_URL,
};
use url::Url;

use crate::error::{ApiError, ApiResult};

/// Identificador explícito o, si falta o está vacío, generado a partir del nombre.
pub fn slug(id: Option<String>, name: &str) -> ApiResult<String> {
    if let Some(id) = id.as_deref().map(str::trim).filter(|id| !id.is_empty()) {
        return checked_slug("identifier", id);
    }
    let slug = shared::slugify(name);
    if slug.is_empty() {
        return Err(ApiError::validation(
            "Can't create an identifier from the name. Write one in the “identifier” field.",
        ));
    }
    Ok(slug)
}

/// Texto obligatorio de hasta `max` caracteres, sin caracteres de control ni invisibles.
pub fn required(field: &str, value: String, max: usize) -> ApiResult<String> {
    let value = clean(field, &value)?;
    if value.is_empty() {
        return Err(ApiError::validation(format!("The “{field}” field is required.")));
    }
    check_length(field, value, max)?;
    Ok(value.to_string())
}

/// Texto opcional: vacío equivale a `None`.
pub fn optional(field: &str, value: Option<String>, max: usize) -> ApiResult<Option<String>> {
    match value {
        Some(value) if !value.trim().is_empty() => required(field, value, max).map(Some),
        _ => Ok(None),
    }
}

/// Los datos de una tarjeta, sin repetir.
pub fn card(mut fields: Vec<CardField>) -> ApiResult<Vec<CardField>> {
    if fields.len() > MAX_CARD {
        return Err(ApiError::validation(format!("A card shows up to {MAX_CARD} values.")));
    }
    let mut seen = HashSet::new();
    for field in &fields {
        // Se guarda tal cual: tiene que coincidir con lo que envía el servicio.
        if field.name.is_empty() || field.name.chars().count() > MAX_NAME {
            return Err(ApiError::validation("A value of the card has no valid name."));
        }
    }
    fields.retain(|field| seen.insert(field.name.clone()));
    Ok(fields)
}

/// URL opcional: solo http/https, con host y sin usuario ni contraseña.
///
/// Devuelve la URL tal como la entiende el navegador (host en minúsculas, espacios como `%20`…).
pub fn http_url(field: &str, value: Option<String>) -> ApiResult<Option<String>> {
    let Some(value) = optional(field, value, MAX_URL)? else { return Ok(None) };
    let invalid = |problem: &str| {
        ApiError::validation(format!("The “{field}” field {problem}. Example: https://nas.local:8080/panel"))
    };

    let rest = match value.split_once("://") {
        Some((scheme, rest)) if ["http", "https"].iter().any(|s| scheme.eq_ignore_ascii_case(s)) => rest,
        _ => return Err(invalid("must start with http:// or https://")),
    };
    // `https:///panel` se leería como si «panel» fuera el host.
    if rest.starts_with(['/', '\\']) {
        return Err(invalid("doesn't include the machine's name or IP"));
    }
    let url = Url::parse(&value).map_err(|err| match err {
        url::ParseError::EmptyHost => invalid("doesn't include the machine's name or IP"),
        url::ParseError::InvalidPort => invalid("has an invalid port: use one between 1 and 65535"),
        _ => invalid("isn't a valid web address: check the name or IP"),
    })?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid("can't include a username or password: remove everything before the @"));
    }
    if url.port() == Some(0) {
        return Err(invalid("has an invalid port: use one between 1 and 65535"));
    }

    let bare = url.path() == "/" && url.query().is_none() && url.fragment().is_none();
    let mut text = String::from(url);
    if bare && !value.ends_with('/') {
        text.pop();
    }
    // Codificar letras como la ñ alarga la URL.
    check_length(field, &text, MAX_URL)?;
    Ok(Some(text))
}

/// `propietario/repositorio`; acepta también la URL de github.com.
pub fn repository(value: Option<String>) -> ApiResult<Option<String>> {
    let Some(value) = optional("repository", value, MAX_URL)? else { return Ok(None) };
    match parse_repository(&value) {
        Some(repository) => Ok(Some(repository)),
        None => Err(ApiError::validation(
            "The “repository” field must be owner/repository or its https://github.com address.",
        )),
    }
}

fn parse_repository(value: &str) -> Option<String> {
    let (owner, name) = if value.contains("://") {
        let url = Url::parse(value).ok()?;
        let is_github = matches!(url.scheme(), "http" | "https")
            && matches!(url.host_str(), Some("github.com" | "www.github.com"))
            && url.port().is_none();
        if !is_github {
            return None;
        }
        // Lo que sigue al repositorio (/tree/main, /releases…) sobra.
        let mut segments = url.path_segments()?;
        (segments.next()?.to_string(), segments.next()?.to_string())
    } else {
        let (owner, name) = value.split_once('/')?;
        (owner.to_string(), name.to_string())
    };
    let name = name.strip_suffix(".git").unwrap_or(&name);

    let valid_owner = (1..=39).contains(&owner.len())
        && owner.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && !owner.starts_with('-')
        && !owner.ends_with('-')
        && !owner.contains("--");
    let valid_name = (1..=100).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && !matches!(name, "." | "..");
    (valid_owner && valid_name).then(|| format!("{owner}/{name}"))
}

/// Icono: un nombre del catálogo.
pub fn icon(value: Option<String>) -> ApiResult<Option<String>> {
    match value.as_deref().map(str::trim) {
        None | Some("") => Ok(None),
        Some(icon) if ICONS.contains(&icon) => Ok(Some(icon.into())),
        Some(icon) => {
            Err(ApiError::validation(format!("In the “icon” field, “{icon}” isn't in the catalog.")))
        }
    }
}

/// Etiquetas: recortadas, en minúsculas, sin vacías ni repetidas, conservando el orden.
pub fn tags(tags: Vec<String>) -> ApiResult<Vec<String>> {
    let mut result = Vec::new();
    for tag in tags {
        let tag = clean("tags", &tag)?.to_lowercase();
        if tag.is_empty() || result.contains(&tag) {
            continue;
        }
        // La web las escribe en un solo campo, separadas por comas.
        if tag.contains(',') {
            return Err(ApiError::validation(format!(
                "In the “tags” field, tags can't contain a comma. Split “{tag}” into several."
            )));
        }
        if tag.chars().count() > MAX_TAG {
            return Err(ApiError::validation(format!(
                "In the “tags” field, each one accepts up to {MAX_TAG} characters. Shorten “{tag}”."
            )));
        }
        result.push(tag);
    }
    if result.len() > MAX_TAGS {
        return Err(ApiError::validation(format!(
            "The “tags” field accepts up to {MAX_TAGS} and there are {}. Remove some.",
            result.len()
        )));
    }
    Ok(result)
}

fn checked_slug(field: &str, value: &str) -> ApiResult<String> {
    if shared::is_valid_slug(value) {
        Ok(value.to_string())
    } else {
        Err(ApiError::validation(format!(
            "The “{field}” field only accepts a-z, 0-9, hyphen and underscore (up to {MAX_SLUG})."
        )))
    }
}

fn check_length(field: &str, value: &str, max: usize) -> ApiResult<()> {
    let length = value.chars().count();
    if length > max {
        return Err(ApiError::validation(format!(
            "The “{field}” field accepts up to {max} characters and has {length}. Shorten it."
        )));
    }
    Ok(())
}

/// Recorta los espacios y rechaza saltos de línea, caracteres de control e invisibles.
fn clean<'a>(field: &str, value: &'a str) -> ApiResult<&'a str> {
    let value = value.trim();
    if value.contains(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) {
        return Err(ApiError::validation(format!(
            "The “{field}” field doesn't accept line breaks, tabs or control characters. Write it on a single line."
        )));
    }
    let mut previous = ' ';
    let invisible = value.chars().any(|c| {
        let after = std::mem::replace(&mut previous, c);
        // U+FE0F da color a emojis como ☁️; suelto o tras una letra no se ve.
        is_invisible(c) || (c == '\u{FE0F}' && (after.is_whitespace() || after.is_alphabetic()))
    });
    if invisible {
        return Err(ApiError::validation(format!(
            "The “{field}” field contains invisible characters. Clear it and type it by hand instead of pasting."
        )));
    }
    Ok(value)
}

/// Caracteres que no se ven o que cambian el sentido de la escritura: permiten que dos nombres
/// distintos parezcan iguales o que uno se lea al revés.
fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}'
        | '\u{180B}'..='\u{180F}'
        | '\u{200B}'..='\u{200F}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}'
        | '\u{2800}' | '\u{3164}'
        | '\u{FE00}'..='\u{FE0E}'
        | '\u{FEFF}' | '\u{FFA0}'
        | '\u{FFF0}'..='\u{FFFB}'
        | '\u{1BCA0}'..='\u{1BCA3}'
        | '\u{1D173}'..='\u{1D17A}'
        | '\u{E0000}'..='\u{E0FFF}')
}

#[cfg(test)]
mod tests {
    use axum::{http::StatusCode, response::IntoResponse};
    use siurell_shared::MAX_NAME;

    use super::*;

    fn some(value: &str) -> Option<String> {
        Some(value.into())
    }

    fn url(value: &str) -> ApiResult<Option<String>> {
        http_url("address", some(value))
    }

    fn list(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| v.to_string()).collect()
    }

    #[test]
    fn identificadores() {
        assert_eq!(slug(some(" nas_1 "), "Otro").unwrap(), "nas_1");
        assert_eq!(slug(None, "Mi Ñas").unwrap(), "mi-nas");
        assert_eq!(slug(some("  "), "Mi Ñas").unwrap(), "mi-nas");
        for id in ["Nas", "a b", "../x", "ñ", &"a".repeat(MAX_SLUG + 1)] {
            assert!(slug(some(id), "Nas").is_err(), "{id}");
        }
        assert!(slug(None, "日本").is_err());
    }

    #[test]
    fn textos() {
        assert_eq!(required("name", " Cámara 1\n".into(), MAX_NAME).unwrap(), "Cámara 1");
        // El límite cuenta caracteres, no bytes.
        assert!(required("name", "ñ".repeat(MAX_NAME), MAX_NAME).is_ok());
        assert!(required("name", "ñ".repeat(MAX_NAME + 1), MAX_NAME).is_err());
        assert!(required("name", " \t\u{a0}".into(), MAX_NAME).is_err());
        assert_eq!(optional("alias", None, 5).unwrap(), None);
        assert_eq!(optional("alias", some("  "), 5).unwrap(), None);
        assert_eq!(optional("alias", some(" x "), 5).unwrap(), some("x"));
        assert!(optional("alias", some("seis66"), 5).is_err());
    }

    #[test]
    fn los_errores_son_422_y_nombran_el_campo() {
        let err = required("name", String::new(), MAX_NAME).unwrap_err();
        assert!(err.to_string().contains("“name”"));
        assert_eq!(err.into_response().status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(url("ftp://x").unwrap_err().to_string().contains("“address”"));
    }

    #[test]
    fn rechaza_caracteres_que_no_se_ven() {
        for c in [
            '\0',
            '\n',
            '\r',
            '\t',
            '\u{7f}',
            '\u{85}',
            '\u{ad}',
            '\u{61c}',
            '\u{200b}',
            '\u{200d}',
            '\u{200e}',
            '\u{200f}',
            '\u{2028}',
            '\u{202a}',
            '\u{202e}',
            '\u{2060}',
            '\u{2066}',
            '\u{2069}',
            '\u{3164}',
            '\u{fe0f}',
            '\u{feff}',
            '\u{e0041}',
        ] {
            let text = format!("Mi{c}NAS");
            assert!(required("name", text.clone(), MAX_NAME).is_err(), "{c:?}");
            assert!(tags(vec![text.clone()]).is_err(), "{c:?}");
            assert!(url(&format!("https://x/{text}")).is_err(), "{c:?}");
        }
        for text in ["\u{200b}", "\u{feff}NAS", "NAS\u{202e}", "\u{fe0f}"] {
            assert!(required("name", text.into(), MAX_NAME).is_err(), "{text:?}");
            assert!(optional("alias", some(text), MAX_NAME).is_err(), "{text:?}");
        }
        for text in ["☁\u{fe0f} Nube", "Vídeos 🎬", "Año «nuevo» — 日本", "עברית"] {
            assert_eq!(required("name", text.into(), MAX_NAME).unwrap(), text);
        }
    }

    #[test]
    fn urls_validas() {
        for (input, expected) in [
            (" https://x ", "https://x"),
            ("https://x/", "https://x/"),
            ("HTTPS://NAS.Local", "https://nas.local"),
            ("http://10.55.0.1:8080", "http://10.55.0.1:8080"),
            ("http://nas:65535/a/?q=1#z", "http://nas:65535/a/?q=1#z"),
            ("https://x?q=1", "https://x/?q=1"),
            ("http://[fd7a:115c:a1e0::1]:3000/panel", "http://[fd7a:115c:a1e0::1]:3000/panel"),
            ("https://x/año nuevo", "https://x/a%C3%B1o%20nuevo"),
            ("https://x/perfil/@ana", "https://x/perfil/@ana"),
            // Una «а» cirílica se delata al guardarse en punycode.
            ("https://\u{430}pple.com", "https://xn--pple-43d.com"),
        ] {
            assert_eq!(url(input).unwrap().as_deref(), Some(expected), "{input}");
        }
        assert_eq!(url("  ").unwrap(), None);
        assert_eq!(http_url("address", None).unwrap(), None);
    }

    #[test]
    fn urls_rechazadas() {
        for input in [
            "javascript:alert(1)",
            "JavaScript://x/%0aalert(1)",
            "java\nscript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "file:///etc/passwd",
            "ftp://x",
            "//x",
            "/panel",
            "nas.local",
            "nas:8080",
            "https:x",
            "https://",
            "https:///panel",
            "https://\\panel",
            "https://:8080",
            "https://?q=1",
            "https://ana@x",
            "https://ana:clave@x",
            "https://:clave@x",
            "https://github.com:clave@x",
            "http://x:0",
            "http://x:65536",
            "http://x:puerto",
            "http://mi nas",
            "http://[::1",
            "http://[zz::1]",
            "http://999.1.1.1",
        ] {
            assert!(url(input).is_err(), "{input}");
        }
    }

    #[test]
    fn longitud_de_urls() {
        let base = "https://x/";
        let fits = format!("{base}{}", "a".repeat(MAX_URL - base.len()));
        assert_eq!(url(&fits).unwrap(), some(&fits));
        assert!(url(&format!("{fits}a")).is_err());
        assert!(url(&format!("{base}{}", "ñ".repeat(MAX_URL / 2))).is_err());
    }

    #[test]
    fn repositorios() {
        for input in [
            " Ana-1/mi_repo.rs ",
            "Ana-1/mi_repo.rs.git",
            "https://github.com/Ana-1/mi_repo.rs",
            "https://github.com/Ana-1/mi_repo.rs/",
            "https://github.com/Ana-1/mi_repo.rs.git",
            "http://www.GitHub.com/Ana-1/mi_repo.rs/tree/main/src?x=1#L3",
        ] {
            assert_eq!(repository(some(input)).unwrap(), some("Ana-1/mi_repo.rs"), "{input}");
        }
        assert_eq!(repository(some("  ")).unwrap(), None);
        assert!(repository(some(&format!("{}/{}", "a".repeat(39), "b".repeat(100)))).is_ok());
        for input in [
            "repo",
            "/repo",
            "ana/",
            "ana/a/b",
            "ana/..",
            "ana/.git",
            "ana/re po",
            "ana/año",
            "ana_b/repo",
            "-ana/repo",
            "ana-/repo",
            "a--b/repo",
            "ana/repo?x",
            &format!("{}/b", "a".repeat(40)),
            &format!("a/{}", "b".repeat(101)),
            "https://github.com/ana",
            "https://github.com//ana/repo",
            "https://gitlab.com/ana/repo",
            "https://github.com.evil.example/ana/repo",
            "https://github.com@evil.example/ana/repo",
            "https://github.com:8443/ana/repo",
            "javascript://github.com/ana/repo",
            "git@github.com:ana/repo.git",
        ] {
            assert!(repository(some(input)).is_err(), "{input}");
        }
    }

    #[test]
    fn iconos() {
        assert_eq!(icon(some(" hard-drive ")).unwrap(), some("hard-drive"));
        assert_eq!(icon(some("")).unwrap(), None);
        assert_eq!(icon(None).unwrap(), None);
        for input in ["../x", "Server", "synology", "https://x/i.svg"] {
            assert!(icon(some(input)).is_err(), "{input}");
        }
    }

    #[test]
    fn etiquetas() {
        assert_eq!(
            tags(list(&[" Red ", "", "CÁMARA", "red", "  ", "casa"])).unwrap(),
            ["red", "cámara", "casa"]
        );
        let mut many: Vec<String> = (0..MAX_TAGS).map(|i| i.to_string()).collect();
        // Las repetidas no cuentan para el máximo.
        many.push("0".into());
        assert_eq!(tags(many.clone()).unwrap().len(), MAX_TAGS);
        many.push("otra".into());
        assert!(tags(many).is_err());
        assert!(tags(list(&["foo, bar"])).is_err());
        assert!(tags(vec!["ñ".repeat(MAX_TAG)]).is_ok());
        assert!(tags(vec!["ñ".repeat(MAX_TAG + 1)]).is_err());
    }
}
