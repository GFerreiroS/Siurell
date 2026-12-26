//! `siurell agent`: envía a otro Siurell el estado de esta máquina y sus contenedores, como `agent/agent.sh`.
use std::{env, error::Error, path::PathBuf, time::Duration};

use serde::Serialize;
use siurell_shared::Latency;
use ureq::Agent;

use crate::{docker::Docker, http, system::Sampler};

const REPORT: Duration = Duration::from_secs(10);
/// Cada cuántos avisos se mira qué hay en marcha.
const LOOK: u32 = 6;

struct Dashboard {
    url: String,
    token: String,
    agent: Agent,
}

impl Dashboard {
    async fn send(&self, path: &str, body: &impl Serialize) -> Result<String, String> {
        let request = self
            .agent
            .post(format!("{}/api/v1/{path}", self.url))
            .header("authorization", format!("Bearer {}", self.token));
        let body = serde_json::to_value(body).map_err(|err| err.to_string())?;
        let work = move || {
            let mut answer = request.send_json(body).map_err(|err| err.to_string())?;
            let text = answer.body_mut().read_to_string().unwrap_or_default();
            if answer.status().is_success() { Ok(text) } else { Err(format!("{}: {text}", answer.status())) }
        };
        tokio::task::spawn_blocking(work).await.map_err(|err| err.to_string())?
    }
}

pub async fn run() -> Result<(), Box<dyn Error>> {
    let needed =
        |name: &str| env::var(name).ok().filter(|v| !v.is_empty()).ok_or(format!("{name} is missing"));
    let agent = Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .http_status_as_error(false)
        .max_redirects(0)
        .user_agent("siurell-agent")
        .build();
    let dashboard = Dashboard {
        url: needed("SIURELL_URL")?.trim_end_matches('/').into(),
        token: needed("SIURELL_TOKEN")?,
        agent: agent.into(),
    };
    let docker = Docker::from_env();
    let sampler = Sampler::new(PathBuf::from("/"));
    if let Some(docker) = &docker {
        sampler.belongs_to(docker.machine().await);
    }
    println!("sending to {}", dashboard.url);
    let mut failing = false;
    let mut turn = 0;
    let mut tick = tokio::time::interval(REPORT);
    sampler.sample_cpu();
    tick.tick().await;
    loop {
        tick.tick().await;
        sampler.sample_cpu();
        let mut result = dashboard.send("machine", &sampler.report()).await.map(drop);
        if let Some(docker) = docker.as_ref().filter(|_| turn % LOOK == 0) {
            let looked = look(&dashboard, docker).await;
            result = result.and(looked);
        }
        turn += 1;
        // Un aviso por avería, no uno cada diez segundos.
        match (&result, failing) {
            (Err(err), false) => eprintln!("can't send: {err}"),
            (Ok(()), true) => println!("the dashboard is responding again"),
            _ => {}
        }
        failing = result.is_err();
    }
}

async fn look(dashboard: &Dashboard, docker: &Docker) -> Result<(), String> {
    let report = docker.look().await.map_err(|err| format!("Docker: {err}"))?;
    let answer = dashboard.send("found", &report).await?;
    let pages =
        answer.lines().filter_map(|line| line.split_once(' ')).map(|(id, url)| (id.into(), url.into()));
    let times = time(pages.collect()).await;
    if !times.is_empty() {
        dashboard.send("latency", &times).await?;
    }
    Ok(())
}

/// Lo que tarda en responder cada página, en milisegundos.
pub async fn time(pages: Vec<(String, String)>) -> Latency {
    let mut times = Latency::new();
    for (id, url) in pages {
        let start = std::time::Instant::now();
        if http::page(url, 0).await.is_some() {
            times.insert(id, start.elapsed().as_millis() as u32);
        }
    }
    times
}
