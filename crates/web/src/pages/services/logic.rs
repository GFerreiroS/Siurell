//! Búsqueda, orden y textos de la portada, sin navegador de por medio.
use std::collections::HashSet;

use siurell_shared::{Host, Service, Status, fold};

/// Un servicio se identifica por su máquina y su id.
pub type Key = (String, String);

pub fn key(service: &Service) -> Key {
    (service.host_id.clone(), service.id.clone())
}

/// Palabras de una búsqueda, listas para `matches`.
pub fn words(query: &str) -> Vec<String> {
    query.split_whitespace().map(fold).collect()
}

/// Cómo se escribe una etiqueta en el buscador: «Copia diaria» es `#copia-diaria`.
pub fn tag_word(tag: &str) -> String {
    format!("#{}", words(tag).join("-"))
}

/// Añade la etiqueta a la búsqueda, o la quita si ya estaba.
pub fn toggle_tag(query: &str, tag: &str) -> String {
    let word = tag_word(tag);
    let mut kept: Vec<_> = query.split_whitespace().filter(|w| fold(w) != word).collect();
    if kept.len() == query.split_whitespace().count() {
        kept.push(&word);
    }
    kept.join(" ")
}

/// Tienen que aparecer todas las palabras. Las que empiezan por `#` solo buscan en las etiquetas, tanto las
/// del servicio como las de su máquina, y en la red.
pub fn matches(service: &Service, host: Option<&Host>, words: &[String]) -> bool {
    if words.is_empty() {
        return true;
    }
    let tags = || service.tags.iter().chain(&service.network).chain(host.iter().flat_map(|h| &h.tags));
    let mut text = [
        service.title(),
        &service.name,
        host.map_or(&service.host_id, |h| &h.name),
        host.and_then(|h| h.address.as_deref()).unwrap_or_default(),
        // Entera, casi todo coincidiría con «http» o «com».
        &service.url.as_deref().map(short_address).unwrap_or_default(),
        service.description.as_deref().unwrap_or_default(),
        service.repository.as_deref().unwrap_or_default(),
    ]
    .join("\n");
    for tag in tags() {
        text.push('\n');
        text.push_str(tag);
    }
    let text = fold(&text);
    words.iter().all(|word| {
        if word.starts_with('#') {
            tags().any(|tag| tag_word(tag).starts_with(word.as_str()))
        } else {
            text.contains(word.as_str())
        }
    })
}

/// Parecido del nombre con lo buscado: 0 es igual, 1 empieza así, 2 lo contiene y 3 coincide en otra cosa.
pub fn rank(service: &Service, query: &[String]) -> u8 {
    let query: Vec<_> = query.iter().filter(|word| !word.starts_with('#')).map(String::as_str).collect();
    let phrase = query.join(" ");
    let rank = |name: &str| match words(name).join(" ") {
        name if name == phrase => 0,
        name if name.starts_with(&phrase) => 1,
        name if query.iter().all(|word| name.contains(word)) => 2,
        _ => 3,
    };
    rank(service.title()).min(rank(&service.name))
}

/// Donde va un servicio si la persona no dice otra cosa. Los que no tienen web no se abren al pulsar: van
/// aparte para que se note.
pub fn default_section(service: &Service) -> &'static str {
    if service.url.is_some() { "Apps" } else { "Background" }
}

/// Reparte los servicios, ya ordenados, en secciones con título. Van en el orden que haya elegido la persona;
/// las demás, al final.
pub fn sections(services: Vec<&Service>) -> Vec<(String, Vec<&Service>)> {
    let mut sections: Vec<(String, Vec<&Service>)> = Vec::new();
    for service in services {
        let title = service.section.as_deref().unwrap_or(default_section(service));
        match sections.iter_mut().find(|(known, _)| known == title) {
            Some((_, services)) => services.push(service),
            None => sections.push((title.to_string(), vec![service])),
        }
    }
    sections.sort_by_key(|(title, services)| {
        let place = services.iter().map(|s| s.sort_order).filter(|place| *place != 0).min();
        (place.is_none(), place, title == "Background")
    });
    sections
}

/// Al buscar (`query`), por parecido del nombre. Si no, primero los que no responden. A igualdad, los
/// favoritos y luego el orden de la API.
/// Con `keep`, los que ya estaban a la vista no se mueven y los nuevos van al final.
pub fn arrange<'a>(
    services: impl Iterator<Item = &'a Service>,
    query: &[String],
    unreachable: &HashSet<Key>,
    keep: Option<&[Key]>,
) -> Vec<Key> {
    let mut sorted: Vec<_> = services.map(|s| (key(s), s)).collect();
    // Si la persona los ha ordenado, no se le mueve nada.
    let arranged = query.is_empty() && sorted.iter().any(|(_, s)| s.sort_order != 0);
    sorted.sort_by_cached_key(|(key, s)| {
        if arranged {
            return (0, false, false);
        }
        let silent = s.status == Status::Offline || s.status == Status::Stale && s.url.is_none();
        let down = silent && !s.maintenance || unreachable.contains(key);
        (rank(s, query), query.is_empty() && !down, !s.favorite)
    });
    let mut keys: Vec<Key> = sorted.into_iter().map(|(key, _)| key).collect();
    if let Some(keep) = keep {
        keys.sort_by_key(|key| keep.iter().position(|k| k == key).unwrap_or(usize::MAX));
    }
    keys
}

/// `http://nas:8096/web?x=1` se enseña como `nas:8096`. De un nombre de Tailscale basta la máquina:
/// entero no cabe en el móvil y se pierde el puerto.
pub fn short_address(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let address = authority.rsplit_once('@').map_or(authority, |(_, address)| address);
    let (host, port) = address.rsplit_once(':').unwrap_or((address, ""));
    match host.strip_suffix(".ts.net").and_then(|name| name.split('.').next()) {
        Some(machine) if port.is_empty() => machine.to_string(),
        Some(machine) => format!("{machine}:{port}"),
        None => address.to_string(),
    }
}

pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(id: &str) -> Service {
        Service { host_id: "nas".into(), id: id.into(), name: id.into(), ..Default::default() }
    }

    fn ids(keys: &[Key]) -> Vec<&str> {
        keys.iter().map(|(_, id)| id.as_str()).collect()
    }

    #[test]
    fn busca_en_todos_los_campos_sin_acentos() {
        let host =
            Host { name: "Máquina Ñu".into(), address: Some("100.64.0.9".into()), ..Default::default() };
        let service = Service {
            alias: Some("Películas".into()),
            description: Some("Vídeo en casa".into()),
            repository: Some("jellyfin/jellyfin-web".into()),
            url: Some("https://cine.example.com:8096/web/".into()),
            tags: vec!["Ocio".into()],
            ..service("Jellyfin")
        };
        let found = |query| matches(&service, Some(&host), &words(query));
        for query in [
            "",
            "peliculas",
            "JELLY",
            "maquina nu",
            "video",
            "jellyfin-web",
            "ocio",
            "PELÍ casa ocio",
            "8096",
            "cine.example",
            "100.64",
        ] {
            assert!(found(query), "{query}");
        }
        assert!(!found("peliculas trabajo"));
        assert!(!found("https"));
        // Una palabra no puede empezar en un campo y acabar en otro.
        assert!(!found("jellyfinmaquina"));
    }

    #[test]
    fn busca_por_etiqueta() {
        let service = Service { tags: vec!["Copia diaria".into(), "web".into()], ..service("produccion") };
        let host = Host { tags: vec!["Sótano".into()], ..Default::default() };
        let found = |query| matches(&service, Some(&host), &words(query));
        assert!(found("#web") && found("#copia-diaria #web") && found("#cop"));
        assert!(found("sotano") && found("#sotano #web"));
        assert!(!found("#produccion"));
    }

    #[test]
    fn pulsar_una_etiqueta_la_pone_y_la_quita() {
        assert_eq!(toggle_tag("", "Copia diaria"), "#copia-diaria");
        assert_eq!(toggle_tag("nas ", "web"), "nas #web");
        assert_eq!(toggle_tag("nas #web foto", "web"), "nas foto");
    }

    #[test]
    fn ordena_y_respeta_lo_que_ya_se_ve() {
        let services = [
            service("a"),
            Service { favorite: true, ..service("b") },
            service("c"),
            Service { status: Status::Offline, ..service("d") },
            service("e"),
            Service { status: Status::Offline, maintenance: true, ..service("m") },
        ];
        let unreachable = HashSet::from([key(&services[2])]);
        let sorted = arrange(services.iter(), &[], &unreachable, None);
        assert_eq!(ids(&sorted), ["c", "d", "b", "a", "e", "m"]);

        // «b» ha desaparecido y «f» es nuevo: el resto se queda donde estaba.
        let later = [service("f"), service("a"), service("c"), service("d"), service("e")];
        let kept = arrange(later.iter(), &[], &HashSet::new(), Some(&sorted));
        assert_eq!(ids(&kept), ["c", "d", "a", "e", "f"]);
    }

    #[test]
    fn el_orden_de_la_persona_manda() {
        let web = |id, sort_order| Service { url: Some("http://x/".into()), sort_order, ..service(id) };
        let services = [
            Service { section: Some("Juegos".into()), ..web("a", 2) },
            Service { sort_order: 1, ..service("fondo") },
            Service { favorite: true, status: Status::Offline, ..web("nuevo", 0) },
        ];
        let sorted = arrange(services.iter(), &[], &HashSet::new(), None);
        assert_eq!(ids(&sorted), ["a", "fondo", "nuevo"]);
        let titles = |services: Vec<&Service>| -> Vec<_> {
            sections(services).into_iter().map(|(title, s)| (title, s.len())).collect()
        };
        let expected = [("Background", 1), ("Juegos", 1), ("Apps", 1)].map(|(t, n)| (t.to_string(), n));
        assert_eq!(titles(services.iter().collect()), expected);
        // Sin ordenar, los de fondo van detrás.
        let (fondo, app) = (service("b"), web("a", 0));
        assert_eq!(titles(vec![&fondo, &app])[0].0, "Apps");
    }

    #[test]
    fn al_buscar_manda_el_nombre() {
        let services = [
            service("Jellyfin"),
            Service { favorite: true, ..service("Copia de Git") },
            service("Gitea backup"),
            service("Git"),
            Service { alias: Some("Código".into()), ..service("Git  casa") },
        ];
        let unreachable = HashSet::from([key(&services[0]), key(&services[2])]);
        let sorted = |query| arrange(services.iter(), &words(query), &unreachable, None);
        assert_eq!(
            ids(&sorted("GIT #web")),
            ["Git", "Gitea backup", "Git  casa", "Copia de Git", "Jellyfin"]
        );
        assert_eq!(ids(&sorted("codigo"))[0], "Git  casa");
        assert_eq!(ids(&sorted("casa git"))[0], "Git  casa");
        // Solo con etiquetas, ninguno se parece más que otro.
        assert_eq!(ids(&sorted("#web"))[..2], ["Copia de Git", "Jellyfin"]);
    }

    #[test]
    fn abrevia_direcciones() {
        for (url, short) in [
            ("https://radio.dev", "radio.dev"),
            ("http://100.111.0.5:8096/web/?a=b@c", "100.111.0.5:8096"),
            ("https://yo:clave@nas.tail1.ts.net:8443#x", "nas:8443"),
            ("https://nas.tail1.ts.net/", "nas"),
            ("http://[fd7a:115c:a1e0::1]:3000/", "[fd7a:115c:a1e0::1]:3000"),
        ] {
            assert_eq!(short_address(url), short);
        }
    }
}
