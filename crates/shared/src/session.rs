//! Sesión del administrador.
use serde::{Deserialize, Serialize};

/// Cabecera que llevan todas las peticiones que modifican algo con sesión web.
pub const CSRF_HEADER: &str = "x-csrf-token";

/// `GET /api/v1/session` y respuesta de `POST /api/v1/login`. Siempre 200.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub authenticated: bool,
    /// Todavía no hay contraseña.
    pub needs_setup: bool,
    /// Se puede crear desde la web. Si no, por consola.
    #[serde(default)]
    pub setup_in_web: bool,
    /// Solo con sesión iniciada.
    pub csrf_token: Option<String>,
    /// Se puede entrar con una clave de acceso en la dirección por la que se pregunta.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub passkeys: bool,
    /// Una copia de prueba, que se borra al irse.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub demo: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginRequest {
    pub password: String,
    /// Con la verificación en dos pasos: el de la app del móvil o uno de recuperación. Sin él se contesta
    /// `code_needed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// `POST /api/v1/setup`: la primera contraseña. Solo vale mientras no haya ninguna.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setup {
    pub password: String,
}

/// `POST /api/v1/password`. Cierra las demás sesiones.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PasswordChange {
    pub current: String,
    pub new: String,
}

/// `GET /api/v1/security`: cómo se entra y desde dónde.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Security {
    pub two_step: bool,
    /// Códigos de recuperación sin gastar.
    pub codes_left: u32,
    #[serde(default)]
    pub passkeys: Vec<Passkey>,
    pub sessions: Vec<OpenSession>,
}

/// Un navegador en el que se ha entrado.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenSession {
    pub id: String,
    /// La que hace la petición.
    pub current: bool,
    /// Lo último que se sabe. `None` en las abiertas antes de la 0.2.
    pub address: Option<String>,
    /// «Firefox on Android».
    pub browser: Option<String>,
    pub created_at: String,
    pub seen_at: Option<String>,
}

/// Una clave de acceso guardada en un gestor de contraseñas, un móvil o un ordenador.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Passkey {
    pub id: String,
    /// Dónde se guarda («Bitwarden»), o el navegador con el que se creó.
    pub name: String,
    /// El dominio en el que vale.
    pub site: String,
    pub created_at: String,
    pub used_at: Option<String>,
}

/// `POST /api/v1/passkeys/new`: para añadir una hace falta la contraseña.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PasskeyStart {
    pub password: String,
}

/// Lo que hay que darle al navegador. Los bytes van siempre en base64url. Caduca a los cinco minutos y vale una vez.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasskeyChallenge {
    pub challenge: String,
    /// Al añadir, las que ya hay: un gestor no guarda dos.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub known: Vec<String>,
}

/// `POST /api/v1/passkeys`: lo que contesta `navigator.credentials.create`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewPasskey {
    pub id: String,
    pub client_data: String,
    pub authenticator_data: String,
    /// En DER, de `getPublicKey()`.
    pub public_key: String,
    /// El número de COSE.
    pub algorithm: i32,
}

/// `POST /api/v1/login/passkey`: lo que contesta `navigator.credentials.get`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PasskeyProof {
    pub id: String,
    pub client_data: String,
    pub authenticator_data: String,
    pub signature: String,
}

/// `GET /api/v1/two-step`: un secreto nuevo, que no se guarda hasta que se confirma.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwoStepSecret {
    pub secret: String,
}

/// `PUT /api/v1/two-step`
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TwoStepOn {
    pub password: String,
    pub secret: String,
    /// El que enseña la app: demuestra que se ha guardado bien.
    pub code: String,
}

/// Solo se enseñan una vez.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryCodes {
    pub codes: Vec<String>,
}

/// `POST /api/v1/two-step/off`
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TwoStepOff {
    pub password: String,
    pub code: String,
}

/// «Firefox on Android», a partir de la cabecera `User-Agent`.
pub fn browser_name(agent: &str) -> String {
    let find = |names: &[(&str, &'static str)]| {
        names.iter().find(|(mark, _)| agent.contains(mark)).map(|(_, name)| *name)
    };
    // El orden importa: casi todos dicen ser también Chrome y Safari.
    let browser = find(&[
        ("Edg", "Edge"),
        ("OPR/", "Opera"),
        ("SamsungBrowser", "Samsung Internet"),
        ("Firefox", "Firefox"),
        ("FxiOS", "Firefox"),
        ("Chrome", "Chrome"),
        ("CriOS", "Chrome"),
        ("Safari", "Safari"),
        ("curl", "curl"),
    ]);
    let system = find(&[
        ("iPhone", "iPhone"),
        ("iPad", "iPad"),
        ("Android", "Android"),
        ("Windows", "Windows"),
        ("Mac OS X", "Mac"),
        ("CrOS", "ChromeOS"),
        ("Linux", "Linux"),
    ]);
    match (browser, system) {
        (Some(browser), Some(system)) => format!("{browser} on {system}"),
        (Some(name), None) | (None, Some(name)) => name.into(),
        (None, None) => "Unknown browser".into(),
    }
}

/// De las primeras que prueba cualquiera, aunque sean largas.
pub fn easy_password(password: &str) -> bool {
    const WORDS: &[&str] = &[
        "password",
        "passwort",
        "contraseña",
        "contrasena",
        "motdepasse",
        "admin",
        "administrator",
        "root",
        "siurell",
        "dashboard",
        "homelab",
        "server",
        "welcome",
        "letmein",
        "changeme",
        "iloveyou",
        "qwerty",
        "qwertyuiop",
        "asdfghjkl",
        "zxcvbnm",
        "abc",
        "abcdefghij",
        "test",
        "secret",
        "default",
        "raspberry",
        "football",
        "princess",
        "sunshine",
        "superman",
        "batman",
        "dragon",
        "monkey",
        "master",
        "trustno",
    ];
    let lower = password.to_lowercase();
    // «P4ssword!2026» es «password».
    let word: String = lower
        .trim_matches(|c: char| !c.is_alphabetic())
        .chars()
        .map(|c| match c {
            '0' => 'o',
            '1' => 'i',
            '3' => 'e',
            '4' | '@' => 'a',
            '5' | '$' => 's',
            c => c,
        })
        .filter(|c| c.is_alphabetic())
        .collect();
    let chars: Vec<char> = lower.chars().collect();
    let distinct = chars.iter().collect::<std::collections::BTreeSet<_>>().len();
    // «1234567890», «abcdefghij»: cada una es la siguiente de la anterior.
    let steps = chars.windows(2).filter(|w| (w[1] as i64 - w[0] as i64).abs() <= 1).count();
    distinct < 5
        || steps + 2 >= chars.len()
        || WORDS.iter().any(|known| word == *known || word == known.repeat(2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrasenas_demasiado_faciles() {
        for easy in [
            "1234567890",
            "0987654321",
            "Password123",
            "P4ssw0rd!2026",
            "aaaaaaaaaa",
            "1212121212",
            "admin12345",
            "siurell2026",
            "qwertyuiop",
            "123456789012",
            "adminadmin",
        ] {
            assert!(easy_password(easy), "{easy}");
        }
        for good in
            ["demo-password", "contraseña larga", "correcto caballo", "x7#kQ2!mPz9", "Ensaimada con nata"]
        {
            assert!(!easy_password(good), "{good}");
        }
    }

    #[test]
    fn nombres_de_navegadores() {
        let chrome = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36";
        assert_eq!(browser_name(chrome), "Chrome on Linux");
        assert_eq!(
            browser_name("Mozilla/5.0 (Android 16; Mobile; rv:146.0) Gecko/146.0 Firefox/146.0"),
            "Firefox on Android"
        );
        assert_eq!(browser_name(""), "Unknown browser");
    }
}
