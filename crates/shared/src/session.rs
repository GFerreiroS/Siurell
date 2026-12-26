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
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginRequest {
    pub password: String,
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
