//! Contrato de la API (v1) compartido entre el servidor y la web.
mod activity;
mod apps;
mod calendar;
mod catalog;
mod components;
mod endpoints;
mod found;
mod github;
mod holidays;
mod icons;
mod info;
mod layout;
mod look;
mod machine;
mod register;
mod rules;
mod session;
mod ssh;
mod system;
pub mod theme;
mod today;
mod update;

pub use activity::*;
pub use apps::*;
pub use calendar::*;
pub use catalog::*;
pub use components::*;
pub use endpoints::{Access, ENDPOINTS, Endpoint};
pub use found::*;
pub use github::*;
pub use holidays::*;
pub use icons::*;
pub use info::*;
pub use layout::*;
pub use look::*;
pub use machine::*;
pub use register::*;
pub use rules::*;
pub use session::*;
pub use ssh::*;
pub use system::*;
pub use theme::{OwnTheme, ThemeFile};
pub use today::*;
pub use update::*;

use serde::{Deserialize, Serialize};

/// La imagen de Docker, para las órdenes que se copian.
pub const IMAGE: &str = "ghcr.io/gferreiros/siurell";

/// Cuerpo de todos los errores: `{"error":{"code":"...","message":"..."}}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: ErrorDetail,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorDetail {
    /// Identificador estable: `invalid_payload`, `conflict`, `not_found`…
    pub code: String,
    /// Texto en español que se puede enseñar tal cual.
    pub message: String,
}
