//! Estado de una máquina, tal como lo envía su script (`agent/agent.sh`).
use serde::{Deserialize, Serialize};

use crate::Info;

/// Segundos sin noticias para dar una máquina por perdida. El script avisa cada 10.
pub const MACHINE_TTL: i64 = 60;
pub const MAX_CORES: usize = 256;
pub const MAX_DISKS: usize = 16;

/// `POST /api/v1/machine`. Solo `cpu`, `mem_total_kib` y `mem_used_kib` son obligatorios.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MachineReport {
    /// Uso del procesador entero, de 0 a 100.
    pub cpu: f64,
    /// Lo mismo de cada núcleo.
    #[serde(default)]
    pub cores: Vec<f64>,
    pub mem_total_kib: u64,
    pub mem_used_kib: u64,
    #[serde(default)]
    pub swap_total_kib: u64,
    #[serde(default)]
    pub swap_used_kib: u64,
    #[serde(default)]
    pub disks: Vec<Disk>,
    #[serde(default)]
    pub temp_c: Option<f64>,
    /// Carga media del último minuto.
    #[serde(default)]
    pub load: Option<f64>,
    /// Bytes por segundo.
    #[serde(default)]
    pub net_rx: Option<f64>,
    #[serde(default)]
    pub net_tx: Option<f64>,
    #[serde(default)]
    pub uptime_secs: Option<u64>,
    #[serde(default)]
    pub hostname: Option<String>,
    #[serde(default)]
    pub os: Option<String>,
    #[serde(default)]
    pub cpu_model: Option<String>,
    #[serde(default)]
    pub kernel: Option<String>,
    #[serde(default)]
    pub arch: Option<String>,
    /// Datos libres, como los de un servicio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub info: Option<Info>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Disk {
    pub mount: String,
    pub total_kib: u64,
    pub used_kib: u64,
}

/// `GET /api/v1/hosts/{id}/machine`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Machine {
    pub online: bool,
    /// Segundos desde 1970 del último aviso.
    pub at: Option<i64>,
    pub report: Option<MachineReport>,
    /// Última hora, o lo posterior a `?since=`, del más antiguo al más reciente.
    pub recent: Vec<Moment>,
}

/// Lo que cambia a cada momento, para los gráficos en directo. Unidades como en `MachineReport`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Moment {
    pub at: i64,
    pub cpu: f64,
    pub cores: Vec<f64>,
    pub mem_used_kib: u64,
    pub swap_used_kib: u64,
    pub temp_c: Option<f64>,
    pub load: Option<f64>,
    pub net_rx: Option<f64>,
    pub net_tx: Option<f64>,
    /// Usado en cada disco, en el orden de `MachineReport::disks`.
    pub disks_used_kib: Vec<u64>,
}

impl Moment {
    pub fn new(at: i64, report: &MachineReport) -> Self {
        Self {
            at,
            cpu: report.cpu,
            cores: report.cores.clone(),
            mem_used_kib: report.mem_used_kib,
            swap_used_kib: report.swap_used_kib,
            temp_c: report.temp_c,
            load: report.load,
            net_rx: report.net_rx,
            net_tx: report.net_tx,
            disks_used_kib: report.disks.iter().map(|disk| disk.used_kib).collect(),
        }
    }
}

/// Resumen para las listas de máquinas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineSummary {
    pub online: bool,
    /// Por ciento.
    pub cpu: Option<u8>,
    pub memory: Option<u8>,
    /// El disco más lleno.
    #[serde(default)]
    pub disk: Option<u8>,
}
