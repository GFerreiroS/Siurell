//! Escucha y atiende las conexiones, con tope y plazos: sin ellos, cualquiera que llegue al puerto
//! agota la memoria o los descriptores del servidor sin haber iniciado sesión.
use std::{io, net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    Router,
    extract::{ConnectInfo, Request},
    serve::Listener,
};
use hyper::{
    body::Incoming,
    server::conn::http1,
    service::{Service, service_fn},
};
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use tokio::{
    net::{TcpListener, TcpSocket},
    sync::Semaphore,
};

/// Conexiones simultáneas en cada dirección. Las demás esperan en el kernel.
const MAX_CONNECTIONS: usize = 64;
/// Lo que puede ocupar la cabecera de una petición.
const MAX_HEADER: usize = 16 << 10;
/// Plazo para recibir la cabecera, para dejar abierta una conexión ociosa y para que el cliente
/// recoja lo que se le envía.
const TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });

/// Cada cuánto se mira si una interfaz ha aparecido o cambiado.
const DEVICE_CHECK: Duration = Duration::from_secs(5);

/// Abre `IP:PUERTO` o `IP:PUERTO%INTERFAZ`.
///
/// Linux acepta por cualquier interfaz lo que va dirigido a una IP suya. Con `%eth0` solo se atiende
/// lo que entra por ese cable.
pub fn listen(address: &str) -> io::Result<TcpListener> {
    let (address, device) = parse(address)?;
    let socket = if address.is_ipv4() { TcpSocket::new_v4() } else { TcpSocket::new_v6() }?;
    socket.set_reuseaddr(true)?;
    socket.bind_device(device.map(str::as_bytes))?;
    // Lo heredan las conexiones: corta las que tienen datos pendientes que nadie recoge.
    rustix::net::sockopt::set_tcp_user_timeout(&socket, TIMEOUT.as_millis() as u32)?;
    socket.bind(address)?;
    socket.listen(1024)
}

fn parse(address: &str) -> io::Result<(SocketAddr, Option<&str>)> {
    let (address, device) = match address.split_once('%') {
        Some((address, device)) => (address, Some(device)),
        None => (address, None),
    };
    let address =
        address.parse().map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid address"))?;
    Ok((address, device))
}

/// Atiende una dirección con interfaz, que puede aparecer tarde o volver a crearse: `tailscale0` lo hace
/// al reiniciar Tailscale, y el socket seguiría atado a la antigua.
pub async fn serve_device(address: String, app: Router) {
    let device = address.split_once('%').map_or("", |(_, device)| device).to_owned();
    let index = || std::fs::read_to_string(format!("/sys/class/net/{device}/ifindex")).ok();
    let mut warned = false;
    loop {
        let bound = index();
        match listen(&address) {
            Ok(listener) => {
                println!("listening on http://{address}");
                warned = false;
                let gone = async {
                    while index() == bound {
                        tokio::time::sleep(DEVICE_CHECK).await;
                    }
                };
                tokio::select! {
                    () = serve(listener, app.clone()) => {}
                    () = gone => {}
                }
            }
            Err(err) if !warned => {
                eprintln!("can't listen on {address}: {err}. Will keep trying.");
                warned = true;
            }
            Err(_) => {}
        }
        tokio::time::sleep(DEVICE_CHECK).await;
    }
}

/// Atiende las conexiones de una dirección. No termina nunca.
pub async fn serve(mut listener: TcpListener, app: Router) {
    let mut http = http1::Builder::new();
    http.timer(TokioTimer::new()).header_read_timeout(TIMEOUT).max_buf_size(MAX_HEADER);
    let app = TowerToHyperService::new(app);
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        let Ok(slot) = slots.clone().acquire_owned().await else { return };
        // El `accept` de axum espera un segundo si faltan descriptores y vuelve a probar.
        let (stream, peer) = Listener::accept(&mut listener).await;
        let app = app.clone();
        let service = service_fn(move |mut req: Request<Incoming>| {
            req.extensions_mut().insert(ConnectInfo(peer));
            app.call(req)
        });
        let connection = http.serve_connection(TokioIo::new(stream), service);
        tokio::spawn(async move {
            // Un error aquí es solo un cliente que se ha ido o ha agotado el plazo.
            let _ = connection.await;
            drop(slot);
        });
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use axum::routing::{get, post};
    use serde_json::Value;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpStream,
        time::{sleep, timeout},
    };

    use super::*;
    use crate::error::ApiJson;

    async fn start() -> SocketAddr {
        let listener = listen("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let app = Router::new()
            .route("/", get(async |ConnectInfo(peer): ConnectInfo<SocketAddr>| peer.to_string()))
            .route("/lenta", get(async || sleep(TIMEOUT * 3 / 2).await))
            .route("/json", post(async |_: ApiJson<Value>| ()));
        tokio::spawn(serve(listener, app));
        address
    }

    async fn send(address: SocketAddr, text: &str) -> TcpStream {
        let mut stream = TcpStream::connect(address).await.unwrap();
        stream.write_all(text.as_bytes()).await.unwrap();
        stream
    }

    /// Todo lo que llega hasta que el servidor cierra.
    async fn response(mut stream: TcpStream) -> String {
        let mut text = Vec::new();
        let _ = timeout(TIMEOUT * 5, stream.read_to_end(&mut text)).await.expect("no ha cerrado");
        String::from_utf8(text).unwrap()
    }

    #[tokio::test]
    async fn las_conexiones_a_medias_caducan_y_no_afectan_a_otra_direccion() {
        let (full, other) = (start().await, start().await);
        let mut stuck = Vec::new();
        for _ in 0..MAX_CONNECTIONS {
            stuck.push(send(full, "GET / HTTP/1.1\r\n").await);
        }
        let get = "GET / HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n";
        let started = Instant::now();
        let waiting = send(full, get).await;
        let peer = waiting.local_addr().unwrap().to_string();

        assert!(response(send(other, get).await).await.starts_with("HTTP/1.1 200"));
        assert!(started.elapsed() < TIMEOUT / 2);
        // Llega cuando caducan las que ocupan el sitio, y con la dirección del cliente.
        assert!(response(waiting).await.ends_with(&peer));
        assert!(started.elapsed() > TIMEOUT / 2);
    }

    #[tokio::test]
    async fn el_plazo_corta_un_cuerpo_a_medias_pero_no_una_respuesta_lenta() {
        let address = start().await;
        let json =
            "POST /json HTTP/1.1\r\nhost: x\r\ncontent-type: application/json\r\ncontent-length: 9\r\n\r\n{";
        assert!(response(send(address, json).await).await.starts_with("HTTP/1.1 408"));
        let slow = "GET /lenta HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n";
        assert!(response(send(address, slow).await).await.starts_with("HTTP/1.1 200"));
    }

    #[tokio::test]
    async fn una_direccion_puede_llevar_interfaz() {
        assert!(listen("127.0.0.1:0%lo").is_ok());
        assert!(listen("127.0.0.1:0%noexiste").is_err());
        assert_eq!(listen("127.0.0.1").unwrap_err().kind(), io::ErrorKind::InvalidInput);
    }
}
