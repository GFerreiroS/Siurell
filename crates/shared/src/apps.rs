//! Programas conocidos: su nombre, su logo y el puerto de su página, según la imagen de Docker o el título.
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct App {
    /// El final de la imagen, sin la versión: `jellyfin` o `vaultwarden/server`.
    image: &'static str,
    pub name: &'static str,
    /// Su nombre en Dashboard Icons.
    pub icon: &'static str,
    /// El de su página dentro del contenedor. `None`: no tiene página.
    pub port: Option<u16>,
    pub about: &'static str,
}

static APPS: LazyLock<Vec<App>> = LazyLock::new(|| {
    let lines = include_str!("apps.txt").lines().filter(|line| !line.starts_with('#'));
    lines
        .filter_map(|line| {
            let mut parts = line.split('|');
            let mut next = || parts.next();
            Some(App {
                image: next()?,
                name: next()?,
                icon: next()?,
                port: next()?.parse().ok(),
                about: next()?,
            })
        })
        .collect()
});

/// `lscr.io/linuxserver/sonarr:latest` → Sonarr.
pub fn app_of_image(image: &str) -> Option<&'static App> {
    let image = image.split('@').next().unwrap_or(image);
    // Los dos puntos también separan el puerto de un registro: `nas:5000/sonarr`.
    let path = image.rsplit_once(':').filter(|(_, tag)| !tag.contains('/')).map_or(image, |(path, _)| path);
    let path = path.to_lowercase();
    let ends =
        |known: &str| path == known || path.strip_suffix(known).is_some_and(|rest| rest.ends_with('/'));
    // Gana la que dice de quién es.
    APPS.iter().filter(|app| ends(app.image)).max_by_key(|app| app.image.len())
}

/// `Sign in - Portainer` → Portainer. El nombre tiene que estar entero.
pub fn app_of_title(title: &str) -> Option<&'static App> {
    let words = |text: &str| {
        let letters = text.chars().map(|c| if c.is_alphanumeric() || c == '.' { c } else { ' ' });
        let text = letters.collect::<String>().to_lowercase();
        format!(" {} ", text.split_whitespace().collect::<Vec<_>>().join(" "))
    };
    let title = words(title);
    // «Ghost», «Outline» o «Memos» son también palabras normales: solo valen si no hay nada más.
    let found = |app: &&App| {
        let name = words(app.name);
        title == name || (title.contains(&name) && !["ghost", "outline", "memos"].contains(&name.trim()))
    };
    APPS.iter().filter(found).max_by_key(|app| app.name.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn por_la_imagen() {
        for (image, name) in [
            ("lscr.io/linuxserver/sonarr:latest", "Sonarr"),
            ("vaultwarden/server", "Vaultwarden"),
            ("ghcr.io/home-assistant/home-assistant:stable", "Home Assistant"),
            ("nas:5000/jellyfin", "Jellyfin"),
            ("ghcr.io/immich-app/immich-server:v2@sha256:0123", "Immich"),
            ("postgres:17", "PostgreSQL"),
        ] {
            assert_eq!(app_of_image(image).map(|app| app.name), Some(name), "{image}");
        }
        for image in ["server", "me/server:1", "mysonarr", ""] {
            assert_eq!(app_of_image(image), None, "{image}");
        }
        assert_eq!(app_of_image("redis").unwrap().port, None);
    }

    #[test]
    fn por_el_titulo() {
        for (title, name) in [
            ("Jellyfin", "Jellyfin"),
            ("Sign in - Portainer", "Portainer"),
            ("Pi-hole nas", "Pi-hole"),
            ("Proxmox VE - Proxmox Virtual Environment", "Proxmox VE"),
            ("Ghost", "Ghost"),
        ] {
            assert_eq!(app_of_title(title).map(|app| app.name), Some(name), "{title}");
        }
        assert_eq!(app_of_title("Plexus"), None);
        assert_eq!(app_of_title("The ghost of Christmas"), None);
    }

    #[test]
    fn la_lista_esta_bien() {
        assert!(APPS.len() > 150);
        assert_eq!(APPS.len(), include_str!("apps.txt").lines().filter(|l| !l.starts_with('#')).count());
        for app in APPS.iter() {
            assert!(crate::is_valid_slug(app.icon), "{app:?}");
            assert!(app.image == app.image.to_lowercase() && !app.about.is_empty(), "{app:?}");
        }
    }
}
