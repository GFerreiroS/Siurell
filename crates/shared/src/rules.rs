//! Reglas comunes: el servidor las exige y la web las usa para avisar antes.

pub const MAX_SLUG: usize = 64;
pub const MAX_NAME: usize = 100;
pub const MAX_TEXT: usize = 500;
pub const MAX_URL: usize = 2048;
pub const MAX_TAGS: usize = 20;
pub const MAX_TAG: usize = 40;
pub const MAX_NETWORK: usize = 40;
pub const MIN_PASSWORD: usize = 10;
pub const MAX_PASSWORD: usize = 256;

/// 1–64 caracteres: a–z, 0–9, guion y guion bajo.
pub fn is_valid_slug(slug: &str) -> bool {
    (1..=MAX_SLUG).contains(&slug.len())
        && slug.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// Minúsculas y sin acentos.
pub fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            other => other,
        })
        .collect()
}

/// «Radio Store ñ» → `radio-store-n`. Vacío si no queda nada utilizable.
pub fn slugify(text: &str) -> String {
    let mut slug = String::new();
    for c in fold(text).chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
        if slug.len() == MAX_SLUG {
            break;
        }
    }
    slug.trim_end_matches('-').to_string()
}

/// Etiquetas escritas separadas por comas: en minúsculas, sin vacías ni repetidas.
pub fn split_tags(text: &str) -> Vec<String> {
    let mut tags = Vec::new();
    for tag in text.split(',').map(|t| t.trim().to_lowercase()) {
        if !tag.is_empty() && !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    tags
}

/// `propietario/repositorio`, escrito así o como dirección de github.com. `None` si no es válido.
pub fn parse_repository(text: &str) -> Option<String> {
    let text = text.trim();
    let (scheme, rest) = text.split_once("://").map_or((None, text), |(scheme, rest)| (Some(scheme), rest));
    if scheme.is_some_and(|s| !["http", "https"].iter().any(|web| s.eq_ignore_ascii_case(web))) {
        return None;
    }
    let (first, path) = rest.split_once('/')?;
    let (owner, name) = if ["github.com", "www.github.com"].iter().any(|h| first.eq_ignore_ascii_case(h)) {
        // Lo que sigue al repositorio (/tree/main, ?tab=…) sobra.
        let mut parts = path.split(['?', '#']).next()?.split('/');
        (parts.next()?, parts.next()?)
    } else if scheme.is_none() {
        (first, path)
    } else {
        return None;
    };
    let name = name.strip_suffix(".git").unwrap_or(name);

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

pub const TAILSCALE: &str = "Tailscale";
pub const NETBIRD: &str = "NetBird";
/// Las redes que se ofrecen. Vale cualquier otro nombre: es solo una etiqueta.
pub const NETWORKS: [&str; 5] = [TAILSCALE, "WireGuard", NETBIRD, "ZeroTier", "OpenVPN"];

/// ¿El nombre o IP pertenece a Tailscale? (`*.ts.net`, 100.64.0.0/10, fd7a:115c:a1e0::/48)
pub fn is_tailnet_host(host: &str) -> bool {
    let host = host.trim_matches(['[', ']']).trim_end_matches('.').to_ascii_lowercase();
    if host.ends_with(".ts.net") || host.starts_with("fd7a:115c:a1e0:") {
        return true;
    }
    host.parse::<std::net::Ipv4Addr>()
        .is_ok_and(|ip| ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slugify("Radio Store"), "radio-store");
        assert_eq!(slugify("  ¡Año   Ñandú! "), "ano-nandu");
        assert_eq!(slugify("日本"), "");
        assert!(slugify(&"a ".repeat(100)).len() <= MAX_SLUG);
        assert!(is_valid_slug("a_b-9") && !is_valid_slug("A") && !is_valid_slug(""));
    }

    #[test]
    fn minusculas_sin_acentos() {
        assert_eq!(fold("PELÍCULAS de Ñu, Çà y 日本"), "peliculas de nu, ca y 日本");
    }

    #[test]
    fn etiquetas() {
        assert_eq!(split_tags(" Web, Copia Diaria,,web "), ["web", "copia diaria"]);
        assert!(split_tags(" , ").is_empty());
    }

    #[test]
    fn repositorios() {
        for text in [
            " Ana-1/mi_repo.rs ",
            "Ana-1/mi_repo.rs.git",
            "github.com/Ana-1/mi_repo.rs/issues?q=1",
            "https://github.com/Ana-1/mi_repo.rs/",
            "https://github.com/Ana-1/mi_repo.rs.git",
            "HTTP://www.GitHub.com/Ana-1/mi_repo.rs/tree/main/src?x=1#L3",
        ] {
            assert_eq!(parse_repository(text).as_deref(), Some("Ana-1/mi_repo.rs"), "{text}");
        }
        assert!(parse_repository(&format!("{}/{}", "a".repeat(39), "b".repeat(100))).is_some());
        for text in [
            "",
            "repo",
            "/repo",
            "ana/",
            "ana/a/b",
            "ana/..",
            "ana/.git",
            "ana/re po",
            "ana/año",
            "ana/repo?x",
            "ana_b/repo",
            "-ana/repo",
            "ana-/repo",
            "a--b/repo",
            &format!("{}/b", "a".repeat(40)),
            &format!("a/{}", "b".repeat(101)),
            "http://nas/gitea",
            "https://gitlab.com/ana",
            "https://gitlab.com/ana/repo",
            "https://github.com/ana",
            "https://github.com/ana?x/repo",
            "https://github.com//ana/repo",
            "https://github.com.evil.example/ana/repo",
            "https://github.com@evil.example/ana/repo",
            "https://github.com:8443/ana/repo",
            "javascript://github.com/ana/repo",
            "git@github.com:ana/repo.git",
        ] {
            assert_eq!(parse_repository(text), None, "{text}");
        }
    }

    #[test]
    fn tailnet() {
        for host in ["nas.tail1.ts.net", "100.64.0.1", "100.127.255.255", "[fd7a:115c:a1e0::1]"] {
            assert!(is_tailnet_host(host), "{host}");
        }
        for host in ["100.128.0.1", "100.63.0.1", "ts.net.example.com", "radio.dev", "10.0.0.1"] {
            assert!(!is_tailnet_host(host), "{host}");
        }
    }
}
