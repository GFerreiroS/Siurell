mod agent;
mod api;
mod app;
mod auth;
mod bench;
mod components;
mod db;
mod demo;
mod discord;
mod docker;
mod error;
mod github;
mod headers;
mod holidays;
mod http;
mod ics;
mod logos;
mod memory;
mod monitor;
mod net;
mod ssh;
mod system;
mod today;
mod update;
mod validate;

use std::{
    env,
    error::Error,
    fs,
    io::{self, IsTerminal, Read, Write},
    net::TcpStream,
    path::PathBuf,
    process::ExitCode,
    sync::Arc,
    time::Duration,
};

use tokio::task::JoinSet;

use app::AppState;
use docker::Docker;
use memory::Memory;
use system::Sampler;

const LISTEN: &str = "127.0.0.1:8080";

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[tokio::main(worker_threads = 2)]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<()> {
    let command = env::args().nth(1);
    match command.as_deref() {
        Some("agent") => return agent::run().await,
        Some("health") => return health(),
        _ => {}
    }
    let data_dir = env_path("SIURELL_DATA_DIR", "/var/lib/siurell");
    let db_path = data_dir.join(api::backup::DATABASE);
    if command.is_none() {
        api::backup::swap(&data_dir)?;
    }
    let db = db::open(&db_path).await?;
    match command.as_deref() {
        None => serve(db, db::open_signals(&db_path).await?, data_dir).await,
        // La contraseña llega por la entrada estándar, nunca como argumento.
        Some("set-password") => {
            if io::stdin().is_terminal() {
                eprint!("New password (it is shown as you type): ");
            }
            let mut password = String::new();
            io::stdin().read_line(&mut password)?;
            auth::set_password(&db, password.trim_end_matches(['\r', '\n']))
                .await
                .map_err(|err| err.to_string())?;
            println!("Password saved.");
            Ok(())
        }
        // Sin el móvil ni los códigos de recuperación.
        Some("two-step-off") => {
            auth::two_step_off(&db).await.map_err(|err| err.to_string())?;
            println!("Two-step sign-in is off.");
            Ok(())
        }
        Some(other) => Err(format!(
            "unknown command: {other} (usage: siurell [set-password | two-step-off | agent | health])"
        )
        .into()),
    }
}

/// ¿Contesta el dashboard que hay en marcha? Para Docker.
fn health() -> Result<()> {
    // El agente no abre ningún puerto: si no puede enviar, sigue intentándolo.
    if env::var_os("SIURELL_URL").is_some() {
        return Ok(());
    }
    let listen = env::var("SIURELL_LISTEN").unwrap_or_else(|_| LISTEN.into());
    let port =
        listen.split(',').next().and_then(|a| a.split('%').next()?.rsplit(':').next()?.trim().parse().ok());
    let mut conn = TcpStream::connect(("127.0.0.1", port.unwrap_or(8080)))?;
    conn.set_read_timeout(Some(Duration::from_secs(3)))?;
    conn.write_all(b"GET /healthz HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\n\r\n")?;
    let mut answer = String::new();
    conn.read_to_string(&mut answer)?;
    if answer.starts_with("HTTP/1.1 200") { Ok(()) } else { Err("it isn't healthy".into()) }
}

/// Cómo se llama esta máquina en el dashboard. `None`: no sale.
fn own_name(known: Option<&(String, String)>) -> Option<String> {
    match env::var("SIURELL_SELF_NAME") {
        Ok(name) => Some(name),
        Err(_) => known.map(|(name, _)| name.clone()).or_else(|| {
            // En un contenedor el nombre es un código.
            let name =
                fs::read_to_string("/proc/sys/kernel/hostname").ok().filter(|_| !docker::in_container());
            Some(name.unwrap_or_else(|| "This server".into()).trim().into())
        }),
    }
    .filter(|name| !name.is_empty())
}

async fn serve(db: db::Db, signals: db::Db, data_dir: PathBuf) -> Result<()> {
    let listen = env::var("SIURELL_LISTEN").unwrap_or_else(|_| LISTEN.into());
    let web_dir = env_path("SIURELL_WEB_DIR", "/usr/share/siurell/web");

    let sampler = Arc::new(Sampler::new(data_dir));
    let memory = Arc::new(Memory::new(sampler.status().mem_available_kib as usize * 1024));
    let state = AppState::new(db.clone(), signals, memory.clone(), sampler.clone());
    let docker = Docker::from_env();
    let known = match &docker {
        Some(docker) => docker.machine().await,
        None => None,
    };
    if let Some(name) = own_name(known.as_ref()) {
        api::machine::own_host(&db, &name).await.map_err(|err| err.to_string())?;
        tokio::spawn(api::machine::watch_own(state.clone(), name, known));
        if let Some(docker) = docker {
            tokio::spawn(api::machine::watch_docker(state.clone(), docker));
        }
    }
    tokio::spawn(monitor::run(state.clone()));
    if !demo::on() {
        tokio::spawn(github::run(state.clone()));
        tokio::spawn(today::run(state.clone()));
        tokio::spawn(holidays::run(state.clone()));
        tokio::spawn(update::run(state.clone()));
    }
    if components::appliance() {
        tokio::spawn(components::run(state.clone()));
    }
    let app = if demo::on() {
        demo::router(state, web_dir, env::temp_dir().join("siurell-visitors"))?
    } else {
        app::router(state, &web_dir)
    };
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(3600));
        if let Err(err) = memory.fill(&db).await {
            eprintln!("can't read the history: {err}");
        }
        loop {
            tick.tick().await;
            memory.prune(memory::now()).await;
            if let Err(err) = api::info::prune(&db).await {
                eprintln!("can't clean up the history: {err}");
            }
            for result in
                [api::events::prune(&db).await, api::uptime::prune(&db).await, api::found::prune(&db).await]
            {
                if let Err(err) = result {
                    eprintln!("can't clean up the activity: {err}");
                }
            }
        }
    });
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        loop {
            tick.tick().await;
            sampler.sample_cpu();
        }
    });

    let mut servers = JoinSet::new();
    for addr in listen.split(',') {
        let addr = addr.trim();
        match net::listen(addr) {
            Ok(_) if addr.contains('%') => {
                servers.spawn(net::serve_device(addr.to_owned(), app.clone()));
            }
            Ok(listener) => {
                println!("listening on http://{addr}");
                servers.spawn(net::serve(listener, app.clone()));
            }
            Err(err) if err.kind() == io::ErrorKind::InvalidInput => {
                return Err(format!("SIURELL_LISTEN: {err}: “{addr}”").into());
            }
            Err(_) if addr.contains('%') => {
                servers.spawn(net::serve_device(addr.to_owned(), app.clone()));
            }
            Err(err) => eprintln!("can't listen on {addr}: {err}"),
        }
    }
    match servers.join_next().await {
        Some(result) => Ok(result?),
        None => Err("no address available".into()),
    }
}

fn env_path(name: &str, default: &str) -> PathBuf {
    env::var_os(name).map_or_else(|| PathBuf::from(default), PathBuf::from)
}
