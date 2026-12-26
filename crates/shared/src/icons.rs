//! Catálogo de iconos que puede llevar un servicio. Los dibujos están en la web.

/// Nombre y etiqueta en español, agrupados por tema: es el orden del selector.
const CATALOG: [(&str, &str); 55] = [
    ("server", "Server"),
    ("database", "Database"),
    ("hard-drive", "Disk"),
    ("container", "Container"),
    ("box", "Package"),
    ("cloud", "Cloud"),
    ("globe", "Web"),
    ("network", "Network"),
    ("router", "Router"),
    ("wifi", "Wi-Fi"),
    ("cpu", "Processor"),
    ("monitor", "Display"),
    ("activity", "Activity"),
    ("chart", "Chart"),
    ("thermometer", "Thermometer"),
    ("bell", "Alerts"),
    ("shield", "Shield"),
    ("lock", "Lock"),
    ("key", "Key"),
    ("zap", "Power"),
    ("git-branch", "Git"),
    ("code", "Code"),
    ("terminal", "Terminal"),
    ("bug", "Bugs"),
    ("wrench", "Tool"),
    ("bot", "Robot"),
    ("folder", "Folder"),
    ("file-text", "Document"),
    ("archive", "Archive"),
    ("download", "Downloads"),
    ("upload", "Uploads"),
    ("link", "Link"),
    ("bookmark", "Bookmark"),
    ("book", "Book"),
    ("rss", "News"),
    ("film", "Movies"),
    ("tv", "TV"),
    ("music", "Music"),
    ("headphones", "Headphones"),
    ("image", "Images"),
    ("camera", "Camera"),
    ("gamepad", "Games"),
    ("mail", "Mail"),
    ("message-circle", "Messages"),
    ("users", "People"),
    ("calendar", "Calendar"),
    ("clock", "Clock"),
    ("map", "Map"),
    ("shopping-bag", "Shop"),
    ("credit-card", "Payments"),
    ("home", "Casa"),
    ("lightbulb", "Light bulb"),
    ("printer", "Printer"),
    ("utensils", "Kitchen"),
    ("heart", "Heart"),
];

/// Tamaño máximo de la imagen de un servicio.
pub const MAX_IMAGE: usize = 256 << 10;

/// Nombres válidos para el icono de un servicio.
pub const ICONS: &[&str] = &{
    let mut names = [""; CATALOG.len()];
    let mut i = 0;
    while i < names.len() {
        names[i] = CATALOG[i].0;
        i += 1;
    }
    names
};

/// Etiqueta en español. Un nombre que no está en el catálogo cuenta como «Sin icono».
pub fn icon_label(name: &str) -> &'static str {
    CATALOG.iter().find(|(known, _)| *known == name).map_or("No icon", |(_, label)| label)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn catalogo_completo_y_sin_repetidos() {
        assert_eq!(ICONS.iter().collect::<HashSet<_>>().len(), ICONS.len());
        let labels: HashSet<_> = ICONS.iter().map(|name| icon_label(name)).collect();
        assert_eq!(labels.len(), ICONS.len());
        assert!(!labels.contains("") && !labels.contains("No icon"));
        assert!(ICONS.iter().all(|name| crate::is_valid_slug(name)));
        assert_eq!(icon_label("no-existe"), "No icon");
    }
}
