//! Apunta con qué se compila el programa: el compilador y las librerías que usa directamente.
use std::{collections::BTreeSet, env, fs, process::Command};

const LOCK: &str = "../../Cargo.lock";

fn main() {
    println!("cargo::rerun-if-changed={LOCK}");
    println!("cargo::rerun-if-changed=build.rs");
    let rustc = Command::new(env::var("RUSTC").unwrap()).arg("--version").output().unwrap();
    let rustc = String::from_utf8(rustc.stdout).unwrap();
    println!("cargo::rustc-env=RUST_VERSION={}", rustc.split(' ').nth(1).unwrap());

    let lock = fs::read_to_string(LOCK).unwrap();
    let packages: Vec<_> = lock.split("[[package]]").skip(1).collect();
    let field = |package: &str, name: &str| {
        let line = package.lines().find_map(|line| line.strip_prefix(&format!("{name} = \"")));
        line.map(|value| value.trim_end_matches('"').to_owned())
    };
    let mut direct = BTreeSet::new();
    for package in &packages {
        if field(package, "name").is_some_and(|name| name.starts_with("siurell-")) {
            let lines = package.lines().filter_map(|line| line.strip_prefix(" \""));
            direct.extend(lines.map(|line| line.trim_end_matches("\",").to_owned()));
        }
    }
    // Cargo.lock solo pone la versión («base64 0.22.1») si hay varias.
    let list: Vec<_> = direct
        .iter()
        .filter(|name| !name.starts_with("siurell-"))
        .map(|entry| match entry.split_once(' ') {
            Some((name, version)) => format!("{name} {}", version.split(' ').next().unwrap()),
            None => {
                let is_it = |p: &&&str| field(p, "name").as_deref() == Some(entry);
                format!("{entry} {}", field(packages.iter().find(is_it).unwrap(), "version").unwrap())
            }
        })
        .collect();
    println!("cargo::rustc-env=LIBRARIES={}", list.join(","));
}
