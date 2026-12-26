//! Lectura del estado del servidor desde /proc y /sys.
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Instant,
};

use siurell_shared::{Disk, Interface, MachineReport, SystemStatus};

/// La línea del procesador entero y luego una por núcleo: (ocupado, total).
#[derive(Default)]
struct Cpu {
    counters: Vec<(u64, u64)>,
    percent: Vec<f64>,
}

/// Cuándo se leyeron, y los bytes recibidos y enviados desde el arranque.
type Traffic = (Instant, u64, u64);

pub struct Sampler {
    cpu: Mutex<Cpu>,
    traffic: Mutex<Option<Traffic>>,
    /// Nombre y sistema de la máquina, si se sabe por Docker.
    known: Mutex<Option<(String, String)>>,
    data_dir: PathBuf,
}

impl Sampler {
    pub fn new(data_dir: PathBuf) -> Self {
        Self { cpu: Mutex::default(), traffic: Mutex::default(), known: Mutex::default(), data_dir }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// Dentro de un contenedor no se ve de qué máquina es.
    pub fn belongs_to(&self, known: Option<(String, String)>) {
        *self.known.lock().unwrap() = known;
    }

    /// Calcula el uso de CPU desde la muestra anterior.
    pub fn sample_cpu(&self) {
        let counters = parse_cpu(&read("/proc/stat"));
        let mut cpu = self.cpu.lock().unwrap();
        if cpu.counters.len() == counters.len() {
            cpu.percent = std::iter::zip(&cpu.counters, &counters)
                .map(|(old, new)| {
                    let elapsed = new.1.saturating_sub(old.1).max(1) as f64;
                    (new.0.saturating_sub(old.0) as f64 * 1000.0 / elapsed).round() / 10.0
                })
                .collect();
        }
        cpu.counters = counters;
    }

    /// Lo mismo que envía `agent/agent.sh`. La red es la media desde la llamada anterior.
    pub fn report(&self) -> MachineReport {
        let status = self.status();
        let meminfo = read("/proc/meminfo");
        let swap_total_kib = field_kib(&meminfo, "SwapTotal:");
        let disks = [Path::new("/"), &self.data_dir].map(|path| {
            let s = rustix::fs::statvfs(path).ok()?;
            Some((
                s.f_fsid,
                Disk {
                    mount: if path == Path::new("/") { "/".into() } else { "/data".into() },
                    total_kib: s.f_blocks * s.f_frsize / 1024,
                    used_kib: s.f_blocks.saturating_sub(s.f_bavail) * s.f_frsize / 1024,
                },
            ))
        });
        let mut disks: Vec<_> = disks.into_iter().flatten().collect();
        // En un contenedor, `/` y los datos suelen estar en el mismo disco aunque no lo parezca.
        disks.dedup_by(|(b, two), (a, one)| {
            a == b || (two.total_kib, two.used_kib) == (one.total_kib, one.used_kib)
        });
        let (net_rx, net_tx) = self.traffic().unzip();
        let text = |text: String| {
            Some(text.trim_matches(['\0', '\n', ' ', '"']).to_string()).filter(|t| !t.is_empty())
        };
        let (hostname, os) = self.known.lock().unwrap().clone().unzip();
        MachineReport {
            cpu: self.cpu.lock().unwrap().percent.first().copied().unwrap_or_default(),
            cores: status.cpu_cores,
            mem_total_kib: status.mem_total_kib,
            mem_used_kib: status.mem_total_kib.saturating_sub(status.mem_available_kib),
            swap_total_kib,
            swap_used_kib: swap_total_kib.saturating_sub(field_kib(&meminfo, "SwapFree:")),
            disks: disks.into_iter().map(|(_, disk)| disk).collect(),
            temp_c: status.temp_c.map(|t| (f64::from(t) * 10.0).round() / 10.0),
            load: read("/proc/loadavg").split(' ').next().and_then(|n| n.parse().ok()),
            net_rx,
            net_tx,
            uptime_secs: Some(status.uptime_secs),
            hostname: hostname.or_else(|| text(status.hostname)),
            os: os.or_else(|| {
                read("/etc/os-release").lines().find_map(|l| text(l.strip_prefix("PRETTY_NAME=")?.into()))
            }),
            cpu_model: text(read("/proc/device-tree/model")).or_else(|| {
                let model = |l: &str| text(l.strip_prefix("model name")?.split_once(':')?.1.into());
                read("/proc/cpuinfo").lines().find_map(model)
            }),
            kernel: text(status.kernel),
            arch: text(status.arch),
            info: None,
        }
    }

    /// Bytes por segundo de las tarjetas de red de verdad.
    fn traffic(&self) -> Option<(f64, f64)> {
        let (mut rx, mut tx, mut any) = (0, 0, false);
        for card in fs::read_dir("/sys/class/net").ok()?.flatten().map(|e| e.path()) {
            if card.join("device").exists() {
                any = true;
                let bytes = |name| {
                    fs::read_to_string(card.join("statistics").join(name)).ok()?.trim().parse::<u64>().ok()
                };
                rx += bytes("rx_bytes").unwrap_or(0);
                tx += bytes("tx_bytes").unwrap_or(0);
            }
        }
        if !any {
            return None;
        }
        let now = Instant::now();
        let (before, old_rx, old_tx) = self.traffic.lock().unwrap().replace((now, rx, tx))?;
        let secs = (now - before).as_secs_f64().max(1.0);
        // Al quitar una tarjeta la suma baja: esa vez no se sabe.
        Some((
            (rx.checked_sub(old_rx)? as f64 / secs).round(),
            (tx.checked_sub(old_tx)? as f64 / secs).round(),
        ))
    }

    pub fn status(&self) -> SystemStatus {
        let meminfo = read("/proc/meminfo");
        let percent = self.cpu.lock().unwrap().percent.clone();
        let (data_total_bytes, data_free_bytes) = rustix::fs::statvfs(&self.data_dir)
            .map(|s| (s.f_blocks * s.f_frsize, s.f_bavail * s.f_frsize))
            .unwrap_or_default();
        SystemStatus {
            hostname: read("/proc/sys/kernel/hostname").trim().into(),
            kernel: read("/proc/sys/kernel/osrelease").trim().into(),
            arch: std::env::consts::ARCH.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            uptime_secs: first_number(&read("/proc/uptime")) as u64,
            cpu_percent: percent.first().copied().unwrap_or_default() as f32,
            cpu_cores: percent.get(1..).unwrap_or_default().to_vec(),
            load_1m: first_number(&read("/proc/loadavg")),
            cores: std::thread::available_parallelism().map_or(1, |n| n.get() as u32),
            temp_c: temperature(),
            mem_total_kib: field_kib(&meminfo, "MemTotal:"),
            mem_available_kib: field_kib(&meminfo, "MemAvailable:"),
            app_rss_kib: field_kib(&read("/proc/self/status"), "VmRSS:"),
            cache_kib: 0,
            cache_limit_kib: 0,
            host_id: None,
            data_total_bytes,
            data_free_bytes,
            interfaces: interfaces(),
        }
    }
}

pub fn temperature() -> Option<f32> {
    // Primero el sensor del procesador; si no, la zona térmica más caliente.
    let hottest = |files: &mut dyn Iterator<Item = PathBuf>| {
        let degrees = files.filter_map(|file| fs::read_to_string(file).ok()?.trim().parse::<f32>().ok());
        degrees.filter(|milli| (1.0..150_000.0).contains(milli)).reduce(f32::max).map(|milli| milli / 1000.0)
    };
    let inside = |dir: &str| fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path());
    let own = ["coretemp", "k10temp", "zenpower", "cpu_thermal", "cpu-thermal"];
    let mut sensors = inside("/sys/class/hwmon")
        .filter(|sensor| fs::read_to_string(sensor.join("name")).is_ok_and(|name| own.contains(&name.trim())))
        .flat_map(|sensor| (1..=16).map(move |n| sensor.join(format!("temp{n}_input"))));
    hottest(&mut sensors).or_else(|| hottest(&mut inside("/sys/class/thermal").map(|zone| zone.join("temp"))))
}

pub fn cpu_mhz() -> Option<u32> {
    let khz: u32 = read("/sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq").trim().parse().ok()?;
    Some(khz / 1000)
}

fn read(path: &str) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

/// Sin las que crea Docker para cada contenedor.
fn interfaces() -> Vec<Interface> {
    let cards = fs::read_dir("/sys/class/net").into_iter().flatten().flatten();
    let names = cards.filter_map(|card| card.file_name().into_string().ok());
    let mut names: Vec<_> = names
        .filter(|name| !["lo", "docker", "veth", "br-", "virbr"].iter().any(|own| name.starts_with(own)))
        .collect();
    names.sort();
    let up = |name: &str| read(&format!("/sys/class/net/{name}/carrier")).trim() == "1";
    names.into_iter().map(|name| Interface { up: up(&name), name }).collect()
}

fn first_number(text: &str) -> f32 {
    text.split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0.0)
}

fn field_kib(text: &str, key: &str) -> u64 {
    text.lines()
        .find_map(|line| line.strip_prefix(key))
        .and_then(|rest| rest.split_whitespace().next()?.parse().ok())
        .unwrap_or(0)
}

/// (ocupado, total) de cada línea `cpu` de /proc/stat. La primera es la suma.
fn parse_cpu(stat: &str) -> Vec<(u64, u64)> {
    let line = |line: &str| {
        let mut words = line.split_whitespace();
        words.next().filter(|name| name.starts_with("cpu"))?;
        // guest ya está incluido en user
        let fields: Vec<u64> = words.take(8).filter_map(|n| n.parse().ok()).collect();
        let idle = fields.get(3)? + fields.get(4)?;
        let total: u64 = fields.iter().sum();
        Some((total - idle, total))
    };
    stat.lines().map_while(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_suma_idle_e_iowait_como_libre() {
        let stat = "cpu  10 0 20 60 10 0 0 0 5 0\ncpu0 1 1 1 1 1\nintr 5\n";
        assert_eq!(parse_cpu(stat), [(30, 100), (3, 5)]);
        assert!(parse_cpu("").is_empty());
    }

    #[test]
    fn lee_campos_de_meminfo() {
        let text = "MemTotal:  503000 kB\nMemAvailable: 400000 kB\n";
        assert_eq!(field_kib(text, "MemAvailable:"), 400_000);
        assert_eq!(field_kib(text, "Nada:"), 0);
    }
}
