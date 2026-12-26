//! Conectar una máquina por SSH: Siurell entra una vez, mira, instala su script y se olvida de cómo ha entrado.
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::Proposal;

/// Una contraseña o una clave. No se guarda ni sale en ningún registro.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.0.is_empty() { "-" } else { "…" })
    }
}

/// Cómo se entra. Va en cada petición: el servidor no recuerda nada entre una y otra.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SshAccess {
    pub address: String,
    pub port: Option<u16>,
    pub user: String,
    /// La huella que la persona ha dado por buena. Con otra no se envía ninguna contraseña.
    pub fingerprint: String,
    pub password: Secret,
    /// Clave privada, en texto.
    pub key: Secret,
    pub passphrase: Secret,
    /// La de `sudo`, si no es la misma.
    pub sudo: Secret,
}

/// `POST /api/v1/ssh/hello`: quién contesta y qué pide.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshHello {
    /// `SHA256:…`, como la enseña `ssh-keygen -l`.
    pub fingerprint: String,
    /// `ssh-ed25519`…
    pub kind: String,
    /// Deja entrar sin contraseña, como Tailscale SSH.
    pub open: bool,
    pub password: bool,
    pub key: bool,
}

/// `POST /api/v1/ssh/look`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SshAsk {
    pub access: SshAccess,
    /// La dirección de Siurell, vista desde esa máquina.
    pub dashboard: String,
    /// La máquina del dashboard, si ya está.
    #[serde(default)]
    pub host_id: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SshRoot {
    /// Se entra como root, o con `sudo` funciona.
    Yes,
    /// `sudo` pide una contraseña que no se ha dado.
    Password,
    #[default]
    No,
}

/// Lo que se ha visto. Aún no se ha instalado nada.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshLook {
    pub name: String,
    pub system: String,
    pub root: SshRoot,
    pub systemd: bool,
    pub docker: bool,
    /// Ya lleva el script.
    pub installed: bool,
    /// Llega a la dirección del dashboard.
    pub reaches: bool,
    /// Programas que le faltan.
    pub missing: Vec<String>,
    /// La que ya hay en el dashboard con esa dirección.
    pub host_id: Option<String>,
    pub services: Vec<Proposal>,
}

/// `POST /api/v1/ssh/install`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SshInstall {
    pub access: SshAccess,
    pub dashboard: String,
    #[serde(default)]
    pub host_id: Option<String>,
    /// Cómo se llamará, si es nueva.
    #[serde(default)]
    pub name: String,
    /// Lo que se añade al dashboard: `docker/jellyfin`…
    #[serde(default)]
    pub add: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshDone {
    pub host_id: String,
    pub added: usize,
    /// Lo que ha dicho el instalador, tal cual.
    pub log: String,
}

/// `POST /api/v1/ssh/remove`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SshRemove {
    pub access: SshAccess,
    /// La máquina del dashboard: deja de esperarse su estado.
    #[serde(default)]
    pub host_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshRemoved {
    pub log: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_secretos_no_se_ensenan() {
        let access = SshAccess { password: Secret("hunter2".into()), ..SshAccess::default() };
        assert!(!format!("{access:?}").contains("hunter2"));
    }
}
