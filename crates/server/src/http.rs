//! Peticiones que hace el dashboard: GitHub, Discord, el tiempo, los logos y las páginas de los servicios.
use std::{io::Read, sync::LazyLock, time::Duration};

use serde_json::Value;
use ureq::{Agent, ResponseExt, tls::TlsConfig};

// En la demo cualquiera escribe direcciones: desde ella no se pregunta a nadie.
use crate::demo;

/// Una lista de versiones con sus notas puede ser larga.
const MAX_RESPONSE: u64 = 8 << 20;

/// Sin la dirección: la de Discord es secreta y no puede acabar en el log ni en la web.
#[derive(Debug, PartialEq, Eq)]
pub struct Failure {
    /// `None` si no ha respondido.
    pub status: Option<u16>,
    /// Segundos que pide esperar.
    pub retry_after: Option<u64>,
}

static AGENT: LazyLock<Agent> = LazyLock::new(|| {
    Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .http_status_as_error(false)
        // Un repositorio renombrado redirige dentro de la misma API.
        .max_redirects(2)
        .user_agent("siurell")
        .build()
        .into()
});

/// Para lo que hay en casa: certificados propios y respuestas rápidas.
static LOCAL: LazyLock<Agent> = LazyLock::new(|| {
    Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .http_status_as_error(false)
        .max_redirects(5)
        .tls_config(TlsConfig::builder().disable_verification(true).build())
        .user_agent("siurell")
        .build()
        .into()
});

/// Lo que contesta la página de un servicio.
pub struct Page {
    pub status: u16,
    /// Después de seguir las redirecciones.
    pub url: String,
    pub body: Vec<u8>,
}

/// El principio de una página, conteste lo que conteste. `None` si no hay nadie.
pub async fn page(url: String, max: u64) -> Option<Page> {
    if demo::on() {
        return None;
    }
    let work = move || {
        let mut response = LOCAL.get(&url).call().ok()?;
        let (status, url) = (response.status().as_u16(), response.get_uri().to_string());
        let mut body = Vec::new();
        // Si se corta a medias, vale lo que haya llegado.
        let _ = response.body_mut().as_reader().take(max).read_to_end(&mut body);
        Some(Page { status, url, body })
    };
    tokio::task::spawn_blocking(work).await.ok()?
}

/// Un archivo de internet que no pasa de `max`.
pub async fn file(url: String, max: u64) -> Option<Vec<u8>> {
    if demo::on() {
        return None;
    }
    let work = move || {
        let mut response = AGENT.get(&url).call().ok().filter(|response| response.status() == 200)?;
        response.body_mut().with_config().limit(max).read_to_vec().ok()
    };
    tokio::task::spawn_blocking(work).await.ok()?
}

/// `post` lleva un cuerpo JSON; sin él, es un GET.
pub async fn call(url: String, post: Option<Value>) -> Result<Value, Failure> {
    let text = request(url, "application/json", post).await?;
    if text.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&text).map_err(|_| Failure { status: Some(200), retry_after: None })
}

/// Un texto cualquiera.
pub async fn text(url: String) -> Result<String, Failure> {
    request(url, "*/*", None).await
}

/// Algún archivo del Govern está en Windows-1252. Coincide con los primeros caracteres de Unicode, menos unos
/// pocos: de esos solo importa el apóstrofo.
fn decode(body: Vec<u8>) -> String {
    String::from_utf8(body).unwrap_or_else(|err| {
        let letters = err.as_bytes().iter().map(|byte| if *byte == 0x92 { '’' } else { char::from(*byte) });
        letters.collect()
    })
}

async fn request(url: String, accept: &'static str, post: Option<Value>) -> Result<String, Failure> {
    if demo::on() {
        return Err(Failure { status: None, retry_after: None });
    }
    let result = tokio::task::spawn_blocking(move || {
        let sent = match post {
            Some(body) => AGENT.post(&url).config().max_redirects(0).build().send_json(body),
            None => AGENT.get(&url).header("accept", accept).call(),
        };
        let mut response = sent.map_err(|_| Failure { status: None, retry_after: None })?;
        let status = response.status().as_u16();
        let failed = |retry_after| Failure { status: Some(status), retry_after };
        if !(200..300).contains(&status) {
            let seconds = response.headers().get("retry-after").and_then(|v| v.to_str().ok());
            return Err(failed(seconds.and_then(|s| s.parse::<f64>().ok()).map(|s| s.ceil() as u64)));
        }
        let body = response.body_mut().with_config().limit(MAX_RESPONSE).read_to_vec();
        body.map(decode).map_err(|_| failed(None))
    });
    result.await.unwrap_or(Err(Failure { status: None, retry_after: None }))
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };

    use serde_json::json;

    use super::*;

    /// Contesta una vez con `answer` y devuelve su dirección.
    fn server(answer: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/x", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let _ = conn.read(&mut [0; 4096]);
            conn.write_all(answer.as_bytes()).unwrap();
        });
        url
    }

    #[tokio::test]
    async fn respuestas() {
        let post = || Some(json!({"content": "hola"}));
        let ok = server("HTTP/1.1 200 OK\r\ncontent-length: 7\r\n\r\n{\"a\":1}");
        assert_eq!(call(ok, None).await, Ok(json!({"a": 1})));
        let empty = server("HTTP/1.1 204 No Content\r\n\r\n");
        assert_eq!(call(empty, post()).await, Ok(Value::Null));
        let busy = server("HTTP/1.1 429 X\r\nretry-after: 1.2\r\ncontent-length: 0\r\n\r\n");
        assert_eq!(call(busy, post()).await, Err(Failure { status: Some(429), retry_after: Some(2) }));
        // Lo que va a Discord no se manda a otro sitio.
        let moved = server("HTTP/1.1 302 X\r\nlocation: http://127.0.0.1:1/\r\ncontent-length: 0\r\n\r\n");
        assert!(call(moved, post()).await.is_err());
        let nobody = call("http://127.0.0.1:1/".into(), None).await;
        assert_eq!(nobody, Err(Failure { status: None, retry_after: None }));
    }
}
