//! Información libre: cada servicio envía los datos que quiere y el dashboard los enseña según su forma.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Campos en el orden en que los envía el servicio.
pub type Info = Map<String, Value>;

/// Tamaño máximo de `info`, en bytes de JSON.
pub const MAX_INFO: usize = 8 << 10;
/// Días que se guarda el historial.
pub const HISTORY_DAYS: u32 = 14;

/// `GET /api/v1/services/{host}/{id}/history?field=/campo`: un dato, del más antiguo al más reciente.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct History {
    /// Puntero JSON (RFC 6901): `/disco`, `/destino/libre`.
    pub field: String,
    /// Segundos que resume cada punto, si se ha pedido con `days`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u32>,
    pub points: Vec<Point>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub at: String,
    /// Nunca es una lista ni un objeto. Con `step`, la media.
    pub value: Value,
    /// Con `step`, lo más bajo y lo más alto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

/// Cantidad leída de un número o de un texto como `73%`, `48,2 GB` o `412 / 931 GB`.
#[derive(Clone, Debug, PartialEq)]
pub struct Amount {
    pub value: f64,
    /// El total, si lo dice. De un porcentaje es 100.
    pub max: Option<f64>,
    pub unit: String,
}

pub fn amount(value: &Value) -> Option<Amount> {
    match value {
        Value::Number(n) => Some(Amount { value: n.as_f64()?, max: None, unit: String::new() }),
        Value::String(text) => amount_of(text),
        _ => None,
    }
}

/// `amount` de un texto.
pub fn amount_of(text: &str) -> Option<Amount> {
    let (first, rest) = split_number(text.trim())?;
    if let Some(total) = rest.trim_start().strip_prefix('/')
        && let Some((max, unit)) = split_number(total.trim_start())
    {
        // `24/12` puede ser una fecha. Con espacios es un objetivo superado: `30002 / 30000`.
        let spaced = rest.starts_with(' ') && total.starts_with(' ');
        let part = max > 0.0 && first >= 0.0 && (spaced || first <= max);
        return (part && is_unit(unit)).then(|| Amount {
            value: first,
            max: Some(max),
            unit: unit.trim().into(),
        });
    }
    let unit = rest.trim();
    is_unit(rest).then(|| Amount {
        value: first,
        max: (unit == "%" && (0.0..=100.0).contains(&first)).then_some(100.0),
        unit: unit.into(),
    })
}

/// Corta: una frase que empieza por un número no es una cantidad.
fn is_unit(text: &str) -> bool {
    let text = text.trim();
    text.chars().count() <= 12
        && !text.contains(|c: char| c.is_ascii_digit() || matches!(c, ':' | '-' | '.' | ',' | '#'))
}

/// Separa el número del principio. Admite la coma y el punto como decimales o como miles.
fn split_number(text: &str) -> Option<(f64, &str)> {
    let end = text
        .char_indices()
        .find(|&(i, c)| !(c.is_ascii_digit() || matches!(c, '.' | ',') || i == 0 && c == '-'))
        .map_or(text.len(), |(i, _)| i);
    let (number, rest) = text.split_at(end);
    let decimal = match (number.rfind('.'), number.rfind(',')) {
        (Some(dot), Some(comma)) => Some(dot.max(comma)),
        (dot, comma) => dot.or(comma).filter(|_| number.matches(['.', ',']).count() == 1),
    };
    let (whole, fraction) = decimal.map_or((number, ""), |i| (&number[..i], &number[i + 1..]));
    // Lo que queda son miles, de tres en tres. Así una IP o una versión no parecen un número.
    let mut groups = whole.trim_start_matches('-').split(['.', ',']);
    if groups.next()?.is_empty()
        || groups.any(|group| group.len() != 3)
        || decimal.is_some() && fraction.is_empty()
    {
        return None;
    }
    let digits: String = whole.chars().filter(|c| !matches!(c, '.' | ',')).collect();
    Some((format!("{digits}.{fraction}0").parse().ok()?, rest))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn read(value: Value) -> Option<(f64, Option<f64>, String)> {
        amount(&value).map(|a| (a.value, a.max, a.unit))
    }

    #[test]
    fn lee_cantidades() {
        for (value, number, max, unit) in [
            (json!(3), 3.0, None, ""),
            (json!(-0.5), -0.5, None, ""),
            (json!("73%"), 73.0, Some(100.0), "%"),
            (json!("61,5 %"), 61.5, Some(100.0), "%"),
            (json!("140%"), 140.0, None, "%"),
            (json!("412 / 931 GB"), 412.0, Some(931.0), "GB"),
            (json!("3/5"), 3.0, Some(5.0), ""),
            (json!("30002 / 30000"), 30_002.0, Some(30_000.0), ""),
            (json!("48,2 GB"), 48.2, None, "GB"),
            (json!("1.284.000 filas"), 1_284_000.0, None, "filas"),
            (json!("1.284,5 €"), 1284.5, None, "€"),
            (json!("-4 °C"), -4.0, None, "°C"),
        ] {
            assert_eq!(read(value.clone()), Some((number, max, unit.into())), "{value}");
        }
    }

    #[test]
    fn lo_demas_es_texto() {
        for text in [
            "",
            "-",
            ".",
            "5.",
            "Token caducado",
            "192.168.1.40",
            "1.2.3",
            "v2",
            "10:30",
            "24/12",
            "2026-12-24",
            "2026-12-24T10:00:00Z",
            "3 errores al leer la cola",
            "14.2.1-beta",
        ] {
            assert_eq!(read(json!(text)), None, "{text}");
        }
        assert_eq!(read(json!(true)), None);
        assert_eq!(read(json!(null)), None);
    }
}
