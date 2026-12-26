//! Estado del servidor y benchmark.
use serde::{Deserialize, Serialize};

/// Estado del servidor para la página de prueba.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SystemStatus {
    pub hostname: String,
    pub kernel: String,
    pub arch: String,
    pub version: String,
    pub uptime_secs: u64,
    pub cpu_percent: f32,
    /// Lo mismo de cada núcleo.
    #[serde(default)]
    pub cpu_cores: Vec<f64>,
    pub load_1m: f32,
    pub cores: u32,
    pub temp_c: Option<f32>,
    pub mem_total_kib: u64,
    pub mem_available_kib: u64,
    pub app_rss_kib: u64,
    /// Lo que ocupan en la RAM los datos de los servicios, y hasta dónde pueden llegar.
    #[serde(default)]
    pub cache_kib: u64,
    #[serde(default)]
    pub cache_limit_kib: u64,
    /// El propio servidor, como máquina: ahí está su historial.
    #[serde(default)]
    pub host_id: Option<String>,
    pub data_total_bytes: u64,
    pub data_free_bytes: u64,
    pub interfaces: Vec<Interface>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Interface {
    pub name: String,
    pub up: bool,
}

/// Pruebas que ejecuta el servidor. Las de red las mide el navegador.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BenchTest {
    Cpu,
    Memory,
    Disk,
}

/// Resultados de una prueba; solo se rellenan los campos que le tocan.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BenchResult {
    pub sha256_one_core_mib_s: Option<f64>,
    pub sha256_all_cores_mib_s: Option<f64>,
    pub cpu_mhz: Option<u32>,
    pub temp_c: Option<f32>,
    pub memory_copy_mib_s: Option<f64>,
    pub disk_write_mib_s: Option<f64>,
    pub disk_read_mib_s: Option<f64>,
}

/// Tamaño de la descarga con la que el navegador mide la conexión.
pub const PAYLOAD_BYTES: usize = 16 << 20;
