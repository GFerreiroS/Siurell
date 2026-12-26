//! Pruebas de rendimiento cortas y acotadas. Bloquean: usar spawn_blocking.
use std::{
    fs::{self, File},
    hint::black_box,
    io::{self, Read, Write},
    path::Path,
    thread,
    time::{Duration, Instant},
};

use rustix::fs::{Advice, fadvise};
use sha2::{Digest, Sha256};
use siurell_shared::{BenchResult, BenchTest};

use crate::system;

const MIB: usize = 1 << 20;
const CPU_TIME: Duration = Duration::from_secs(3);
const MEMORY_TIME: Duration = Duration::from_secs(2);
const DISK_MIB: usize = 64;

pub fn run(test: BenchTest, data_dir: &Path) -> io::Result<BenchResult> {
    Ok(match test {
        BenchTest::Cpu => cpu(CPU_TIME),
        BenchTest::Memory => memory(MEMORY_TIME),
        BenchTest::Disk => disk(&data_dir.join("benchmark.tmp"), DISK_MIB)?,
    })
}

fn cpu(time: Duration) -> BenchResult {
    let one = sha256_mib_s(time);
    let cores = thread::available_parallelism().map_or(1, |n| n.get());
    let (all, mhz) = thread::scope(|scope| {
        let workers: Vec<_> = (0..cores).map(|_| scope.spawn(|| sha256_mib_s(time))).collect();
        // Frecuencia real con todos los núcleos ocupados
        thread::sleep(time / 2);
        let mhz = system::cpu_mhz();
        (workers.into_iter().map(|w| w.join().unwrap_or(0.0)).sum(), mhz)
    });
    BenchResult {
        sha256_one_core_mib_s: Some(one),
        sha256_all_cores_mib_s: Some(all),
        cpu_mhz: mhz,
        temp_c: system::temperature(),
        ..Default::default()
    }
}

fn sha256_mib_s(time: Duration) -> f64 {
    let block = vec![0xA5u8; 64 << 10];
    repeat(time, block.len(), || {
        black_box(Sha256::digest(black_box(&block)));
    })
}

fn memory(time: Duration) -> BenchResult {
    // Mucho mayor que la caché L2 (512 KiB)
    let src = vec![0x5Au8; 16 * MIB];
    let mut dst = vec![0u8; 16 * MIB];
    let speed = repeat(time, src.len(), || {
        dst.copy_from_slice(black_box(&src));
        black_box(&mut dst);
    });
    BenchResult { memory_copy_mib_s: Some(speed), ..Default::default() }
}

/// Repite `work` durante `time` y devuelve MiB/s.
fn repeat(time: Duration, bytes: usize, mut work: impl FnMut()) -> f64 {
    let start = Instant::now();
    let mut done = 0usize;
    while start.elapsed() < time {
        work();
        done += 1;
    }
    mib_s(done as f64 * bytes as f64, start.elapsed())
}

fn mib_s(bytes: f64, elapsed: Duration) -> f64 {
    bytes / MIB as f64 / elapsed.as_secs_f64()
}

fn disk(path: &Path, mib: usize) -> io::Result<BenchResult> {
    let result = disk_inner(path, mib);
    let _ = fs::remove_file(path);
    let (write, read) = result?;
    Ok(BenchResult { disk_write_mib_s: Some(write), disk_read_mib_s: Some(read), ..Default::default() })
}

fn disk_inner(path: &Path, mib: usize) -> io::Result<(f64, f64)> {
    // Datos poco regulares, por si la tarjeta comprime
    let mut seed = 0x9E37_79B9u32;
    let mut block: Vec<u8> = (0..MIB)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as u8
        })
        .collect();

    let start = Instant::now();
    let mut file = File::create(path)?;
    for _ in 0..mib {
        file.write_all(&block)?;
    }
    file.sync_all()?;
    let write = mib_s((mib * MIB) as f64, start.elapsed());

    // Vaciar la caché de este archivo: si no, se mediría la RAM
    let mut file = File::open(path)?;
    fadvise(&file, 0, None, Advice::DontNeed)?;
    let start = Instant::now();
    for _ in 0..mib {
        file.read_exact(&mut block)?;
        black_box(&block);
    }
    Ok((write, mib_s((mib * MIB) as f64, start.elapsed())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_y_memoria_dan_velocidad() {
        let short = Duration::from_millis(30);
        let result = cpu(short);
        assert!(result.sha256_one_core_mib_s.unwrap() > 0.0);
        assert!(result.sha256_all_cores_mib_s.unwrap() > 0.0);
        assert!(memory(short).memory_copy_mib_s.unwrap() > 0.0);
    }

    #[test]
    fn disco_borra_el_archivo_temporal() {
        let path = std::env::temp_dir().join(format!("dashboard-bench-{}", std::process::id()));
        assert!(disk(&path, 2).unwrap().disk_read_mib_s.unwrap() > 0.0);
        assert!(!path.exists());
    }
}
