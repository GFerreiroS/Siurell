//! Una conexión SSH de usar y tirar. Con qué se entra solo está en la memoria mientras dura.
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use russh::{
    ChannelMsg, Disconnect, Error, MethodKind, MethodSet,
    client::{self, AuthResult, Handle, KeyboardInteractiveAuthResponse as Asked},
    keys::{HashAlg, PrivateKeyWithHashAlg, decode_secret_key},
};
use siurell_shared::{SshAccess, SshHello};
use tokio::{net::TcpStream, time::timeout};

const CONNECT: Duration = Duration::from_secs(10);
const LOGIN: Duration = Duration::from_secs(20);
const MAX_OUTPUT: usize = 1 << 20;

/// El texto se enseña tal cual.
pub type Result<T> = std::result::Result<T, String>;

/// Lo que ha contestado una orden.
pub struct Output {
    pub code: Option<u32>,
    pub out: String,
    pub err: String,
}

impl Output {
    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }
}

pub struct Session {
    handle: Handle<Server>,
}

/// La huella y el tipo de la clave del servidor.
type Identity = (String, String);

struct Server {
    /// Vacía: se acepta cualquiera, para enseñarla. Entonces no se envía ningún secreto.
    expected: String,
    seen: Arc<Mutex<Option<Identity>>>,
}

impl client::Handler for Server {
    type Error = Error;

    async fn check_server_key(
        &mut self,
        key: &russh::keys::PublicKeyOrCertificate,
    ) -> std::result::Result<bool, Error> {
        let key = key.public_key();
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        let same = self.expected.is_empty() || self.expected == fingerprint;
        *self.seen.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((fingerprint, key.algorithm().to_string()));
        Ok(same)
    }
}

async fn connect(access: &SshAccess) -> Result<(Session, Identity)> {
    let host = access.address.trim_matches(['[', ']']);
    let port = access.port.unwrap_or(22);
    let stream = match timeout(CONNECT, TcpStream::connect((host, port))).await {
        Ok(Ok(stream)) => stream,
        Ok(Err(err)) => return Err(format!("Siurell can't reach {host} on port {port}: {err}.")),
        Err(_) => return Err(format!("{host} doesn't answer on port {port}.")),
    };
    let seen = Arc::default();
    let server = Server { expected: access.fingerprint.clone(), seen: Arc::clone(&seen) };
    let mut config = client::Config::default();
    config.inactivity_timeout = Some(Duration::from_secs(120));
    let handle = match timeout(CONNECT, client::connect_stream(Arc::new(config), stream, server)).await {
        Ok(Ok(handle)) => handle,
        Ok(Err(Error::UnknownKey)) => {
            return Err("The fingerprint isn't the one you accepted, so nothing was sent. If you didn't reinstall that \
                machine, something may be in between."
                .into());
        }
        Ok(Err(err)) => {
            return Err(format!("What answers on {host}:{port} doesn't get along over SSH: {err}."));
        }
        Err(_) => return Err(format!("What answers on {host}:{port} doesn't speak SSH.")),
    };
    let identity = seen.lock().unwrap_or_else(|e| e.into_inner()).take();
    Ok((Session { handle }, identity.ok_or("The machine didn't say who it is.")?))
}

/// Pregunta quién es y cómo se entra, sin enviar ningún secreto.
pub async fn hello(access: &SshAccess) -> Result<SshHello> {
    let anyone = SshAccess { fingerprint: String::new(), ..access.clone() };
    let (mut session, (fingerprint, kind)) = connect(&anyone).await?;
    let answer = timed(session.handle.authenticate_none(&access.user)).await?;
    let (open, methods) = match answer {
        AuthResult::Success => (true, MethodSet::empty()),
        AuthResult::Failure { remaining_methods, .. } => (false, remaining_methods),
    };
    session.close().await;
    Ok(SshHello {
        fingerprint,
        kind,
        open,
        password: methods.contains(&MethodKind::Password)
            || methods.contains(&MethodKind::KeyboardInteractive),
        key: methods.contains(&MethodKind::PublicKey),
    })
}

/// Entra. Solo si es la máquina cuya huella se ha dado por buena.
pub async fn enter(access: &SshAccess) -> Result<Session> {
    if access.fingerprint.is_empty() {
        return Err("Accept the fingerprint of the machine first.".into());
    }
    let (mut session, _) = connect(access).await?;
    let user = &access.user;
    let handle = &mut session.handle;
    let mut answer = if !access.key.0.is_empty() {
        let phrase = Some(access.passphrase.0.as_str()).filter(|phrase| !phrase.is_empty());
        let key = decode_secret_key(&access.key.0, phrase).map_err(|_| match phrase {
            None => "That isn't a private key, or it has a passphrase.",
            Some(_) => "That isn't a private key, or the passphrase isn't right.",
        })?;
        let hash = timed(handle.best_supported_rsa_hash()).await?.flatten();
        timed(handle.authenticate_publickey(user, PrivateKeyWithHashAlg::new(Arc::new(key), hash))).await?
    } else if !access.password.0.is_empty() {
        timed(handle.authenticate_password(user, &access.password.0)).await?
    } else {
        timed(handle.authenticate_none(user)).await?
    };
    // Muchos servidores piden la contraseña como si fuera una pregunta.
    if let AuthResult::Failure { remaining_methods, partial_success: false } = &answer
        && access.key.0.is_empty()
        && !access.password.0.is_empty()
        && remaining_methods.contains(&MethodKind::KeyboardInteractive)
    {
        answer = questions(handle, user, &access.password.0).await?;
    }
    match answer {
        AuthResult::Success => Ok(session),
        AuthResult::Failure { partial_success: true, .. } => {
            Err("That machine also asks for a second step. Use the command instead.".into())
        }
        AuthResult::Failure { .. } => Err(format!("The machine doesn't let {user} in with that.")),
    }
}

async fn questions(handle: &mut Handle<Server>, user: &str, password: &str) -> Result<AuthResult> {
    let mut asked = timed(handle.authenticate_keyboard_interactive_start(user, None)).await?;
    let mut answered = false;
    loop {
        asked = match asked {
            Asked::Success => return Ok(AuthResult::Success),
            Asked::Failure { remaining_methods, partial_success } => {
                return Ok(AuthResult::Failure { remaining_methods, partial_success });
            }
            // Una segunda pregunta es otra cosa: un código, o que la contraseña no vale.
            Asked::InfoRequest { prompts, .. } if prompts.len() > 1 || (answered && !prompts.is_empty()) => {
                return Ok(AuthResult::Failure {
                    remaining_methods: MethodSet::empty(),
                    partial_success: false,
                });
            }
            Asked::InfoRequest { prompts, .. } => {
                answered |= !prompts.is_empty();
                let answers = prompts.iter().map(|_| password.to_string()).collect();
                timed(handle.authenticate_keyboard_interactive_respond(answers)).await?
            }
        };
    }
}

async fn timed<T>(work: impl Future<Output = std::result::Result<T, Error>>) -> Result<T> {
    match timeout(LOGIN, work).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(err)) => Err(format!("The SSH connection broke: {err}.")),
        Err(_) => Err("The machine takes too long to answer.".into()),
    }
}

impl Session {
    /// Ejecuta una orden con esto en su entrada.
    pub async fn run(&self, command: &str, input: String, limit: Duration) -> Result<Output> {
        let work = async {
            let mut channel = self.handle.channel_open_session().await?;
            channel.exec(true, command).await?;
            // Si la orden acaba sin leerlo todo, lo que importa es lo que haya dicho.
            let _ = channel.data_bytes(input.into_bytes()).await;
            let _ = channel.eof().await;
            let (mut out, mut err, mut code) = (Vec::new(), Vec::new(), None);
            while let Some(msg) = channel.wait().await {
                let (into, data) = match msg {
                    ChannelMsg::Data { data } => (&mut out, data),
                    ChannelMsg::ExtendedData { data, .. } => (&mut err, data),
                    ChannelMsg::ExitStatus { exit_status } => {
                        code = Some(exit_status);
                        continue;
                    }
                    _ => continue,
                };
                let room = MAX_OUTPUT - into.len();
                into.extend_from_slice(&data[..data.len().min(room)]);
            }
            let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
            Ok::<_, Error>(Output { code, out: text(out), err: text(err) })
        };
        match timeout(limit, work).await {
            Ok(Ok(output)) => Ok(output),
            Ok(Err(err)) => Err(format!("The SSH connection broke: {err}.")),
            Err(_) => Err("The machine is taking too long.".into()),
        }
    }

    pub async fn close(self) {
        let bye = self.handle.disconnect(Disconnect::ByApplication, "", "en");
        let _ = timeout(Duration::from_secs(2), bye).await;
    }
}
