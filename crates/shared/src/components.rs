//! Con qué está hecho Siurell y lo que lleva la imagen en la que va: qué versión tiene y cuál es la última.
use serde::{Deserialize, Serialize};

/// `GET /api/v1/components`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Components {
    /// Cuándo se preguntó por las últimas versiones, en segundos desde 1970.
    pub checked_at: Option<i64>,
    /// Se está preguntando ahora.
    pub checking: bool,
    pub components: Vec<Component>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ComponentGroup {
    /// Va en la imagen del sistema.
    System,
    /// Con lo que está hecho el programa del dashboard.
    Dashboard,
    /// Una librería del programa.
    Library,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Component {
    pub id: String,
    pub name: String,
    pub about: String,
    pub group: ComponentGroup,
    pub version: String,
    /// `None` si aún no se sabe.
    pub latest: Option<String>,
    /// La última dentro de la serie instalada, si se siguen varias a la vez, como en el kernel.
    pub series: Option<String>,
    pub url: Option<String>,
    /// Falló la última pregunta: `latest` es de antes.
    pub failed: bool,
}

/// Cómo está un componente.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Freshness {
    Unknown,
    Current,
    /// Al día en su serie, pero hay otra más nueva.
    NewSeries,
    Outdated,
}

impl Component {
    pub fn freshness(&self) -> Freshness {
        let Some(latest) = &self.latest else { return Freshness::Unknown };
        if !newer(latest, &self.version) {
            return Freshness::Current;
        }
        match &self.series {
            Some(series) if !newer(series, &self.version) => Freshness::NewSeries,
            _ => Freshness::Outdated,
        }
    }
}

/// Los números de una versión, en orden: vale para `2.12.2`, `2026.08-1` y `20260816+nmu1`.
pub fn version_key(version: &str) -> Vec<u64> {
    version.split(|c: char| !c.is_ascii_digit()).filter_map(|part| part.parse().ok()).collect()
}

/// ¿Es `a` más nueva que `b`?
pub fn newer(a: &str, b: &str) -> bool {
    version_key(a) > version_key(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compara_versiones() {
        for (new, old) in [
            ("2.12.2", "2.12"),
            ("1.106.7", "1.104.2"),
            ("2.10", "2.9"),
            ("20261130", "20260816+nmu1"),
            ("2026.08-2", "2026.08-1"),
        ] {
            assert!(newer(new, old) && !newer(old, new), "{new} {old}");
        }
        assert!(!newer("1.38.0", "1.38.0"));
    }

    #[test]
    fn estado_de_un_componente() {
        let of = |version: &str, latest: Option<&str>, series: Option<&str>| {
            Component {
                id: "linux".into(),
                name: String::new(),
                about: String::new(),
                group: ComponentGroup::System,
                version: version.into(),
                latest: latest.map(Into::into),
                series: series.map(Into::into),
                url: None,
                failed: false,
            }
            .freshness()
        };
        assert_eq!(of("7.3.11", None, None), Freshness::Unknown);
        assert_eq!(of("7.3.11", Some("7.3.11"), Some("7.3.11")), Freshness::Current);
        assert_eq!(of("7.3.11", Some("7.4"), Some("7.3.11")), Freshness::NewSeries);
        assert_eq!(of("7.3.11", Some("7.4"), Some("7.3.12")), Freshness::Outdated);
        assert_eq!(of("7.3.11", Some("7.4"), None), Freshness::Outdated);
    }
}
