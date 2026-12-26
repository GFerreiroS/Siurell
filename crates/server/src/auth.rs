//! Sesión del administrador único: contraseña, cookie, CSRF y límite de intentos.
mod limiter;
#[cfg(test)]
mod tests;

use std::{
    env,
    net::{IpAddr, SocketAddr},
    sync::{Arc, LazyLock},
    time::Instant,
};

use argon2::{
    Algorithm, Argon2, Params, PasswordHash, PasswordHasher, PasswordVerifier, Version,
    password_hash::{self, SaltString},
};
use axum::{
    Extension, Json, Router,
    extract::{ConnectInfo, FromRequestParts, State},
    http::{HeaderMap, Method, StatusCode, header, request::Parts},
    response::{self, IntoResponse},
    routing::{get, post},
};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use siurell_shared::{CSRF_HEADER, LoginRequest, MAX_PASSWORD, MIN_PASSWORD, PasswordChange, Session, Setup};
use subtle::ConstantTimeEq;
use tokio::{sync::Semaphore, task};

use crate::{
    app::AppState,
    db::Db,
    error::{ApiError, ApiJson, ApiResult},
};
use limiter::Limiter;

const COOKIE: &str = "dashboard_session";
/// 30 días, igual que en las consultas que guardan `expires_at`.
const COOKIE_MAX_AGE: u32 = 30 * 24 * 60 * 60;
/// Las pruebas comprueban el flujo, no el coste de Argon2.
const ARGON2_KIB: u32 = if cfg!(test) { 64 } else { 19 * 1024 };

/// Extractor: exige sesión iniciada. En métodos que modifican (todo menos GET y HEAD)
/// exige además la cabecera CSRF y que `Origin`, si viene, coincida con `Host`.
#[derive(Debug)]
pub struct Admin;

impl FromRequestParts<AppState> for Admin {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        ActiveSession::from_request_parts(parts, state).await.map(|_| Self)
    }
}

/// `GET /session`, `POST /setup`, `POST /login`, `POST /logout`, `POST /password`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/session", get(session))
        .route("/setup", post(setup))
        .route("/login", post(login))
        .route("/logout", post(logout))
        .route("/password", post(change_password))
        .layer(Extension(Arc::new(Limiter::default())))
}

/// Guarda la contraseña del administrador y cierra todas las sesiones.
/// La usa `dashboard set-password`.
pub async fn set_password(db: &Db, password: &str) -> Result<(), ApiError> {
    save_password(db, password, None).await
}

/// Solo para pruebas: crea una sesión y devuelve (valor de la cabecera Cookie, token CSRF).
#[cfg(test)]
pub async fn test_session(db: &Db) -> (String, String) {
    sqlx::query("INSERT INTO users (id, password_hash) VALUES (1, 'prueba') ON CONFLICT DO NOTHING")
        .execute(db)
        .await
        .unwrap();
    let hash = password_hash(db).await.unwrap().unwrap();
    let (token, csrf) = create_session(db, &hash).await.unwrap();
    (format!("{COOKIE}={token}"), csrf)
}

async fn session(
    State(state): State<AppState>,
    client: Client,
    headers: HeaderMap,
) -> ApiResult<impl IntoResponse> {
    let active = find_session(&state.db, &headers).await?;
    // Se renueva aquí, y no en cada petición, porque hay que reenviar también la cookie.
    // La web pide la sesión cada vez que se abre.
    let mut cookie = None;
    if let Some(active) = active.as_ref().filter(|s| s.renew) {
        sqlx::query(
            "UPDATE sessions SET expires_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '+30 days')
             WHERE token_hash = ?",
        )
        .bind(&active.token_hash)
        .execute(&state.db)
        .await?;
        cookie = Some(client.cookie(&active.token, COOKIE_MAX_AGE));
    }
    let needs_setup = password_hash(&state.db).await?.is_none();
    let session = Session {
        authenticated: active.is_some(),
        needs_setup,
        setup_in_web: needs_setup && setup_in_web(),
        csrf_token: active.map(|s| s.csrf_token),
    };
    Ok((cookie, Json(session)))
}

/// `SIURELL_SETUP=console`: la primera contraseña solo se crea con `siurell set-password`.
fn setup_in_web() -> bool {
    env::var("SIURELL_SETUP").as_deref() != Ok("console")
}

/// La primera contraseña. La crea quien llega antes: después ya no se puede.
async fn setup(
    State(state): State<AppState>,
    client: Client,
    headers: HeaderMap,
    ApiJson(body): ApiJson<Setup>,
) -> response::Result<impl IntoResponse> {
    check_origin(&headers)?;
    let taken = || ApiError::conflict("There is already a password. Sign in with it.");
    if !setup_in_web() {
        return Err(ApiError::forbidden("Here the password is created with “siurell set-password”.").into());
    }
    if password_hash(&state.db).await?.is_some() {
        return Err(taken().into());
    }
    check_length(&body.password)?;
    let hash = hash_password(body.password).await?;
    let sql = "INSERT INTO users (id, password_hash) VALUES (1, ?) ON CONFLICT DO NOTHING";
    let saved = sqlx::query(sql).bind(&hash).execute(&state.db).await.map_err(ApiError::from)?;
    if saved.rows_affected() == 0 {
        return Err(taken().into());
    }
    let (token, csrf) = create_session(&state.db, &hash).await?;
    let session = Session { authenticated: true, csrf_token: Some(csrf), ..Session::default() };
    Ok((client.cookie(&token, COOKIE_MAX_AGE), Json(session)))
}

async fn login(
    State(state): State<AppState>,
    Extension(limiter): Extension<Arc<Limiter>>,
    client: Client,
    headers: HeaderMap,
    ApiJson(body): ApiJson<LoginRequest>,
) -> response::Result<impl IntoResponse> {
    check_origin(&headers)?;
    let Some(hash) = password_hash(&state.db).await? else {
        return Err(ApiError::conflict("There is no password yet. Create it first.").into());
    };
    check_password(&limiter, &client, body.password, &hash, wrong_password).await?;
    let (token, csrf) = create_session(&state.db, &hash).await?;
    let session = Session { authenticated: true, csrf_token: Some(csrf), ..Session::default() };
    Ok((client.cookie(&token, COOKIE_MAX_AGE), Json(session)))
}

async fn logout(
    active: ActiveSession,
    State(state): State<AppState>,
    client: Client,
) -> ApiResult<impl IntoResponse> {
    sqlx::query("DELETE FROM sessions WHERE token_hash = ?")
        .bind(&active.token_hash)
        .execute(&state.db)
        .await?;
    Ok((StatusCode::NO_CONTENT, client.cookie("", 0)))
}

async fn change_password(
    active: ActiveSession,
    State(state): State<AppState>,
    Extension(limiter): Extension<Arc<Limiter>>,
    client: Client,
    ApiJson(body): ApiJson<PasswordChange>,
) -> response::Result<StatusCode> {
    check_length(&body.new)?;
    let hash = password_hash(&state.db).await?.ok_or_else(ApiError::unauthorized)?;
    check_password(&limiter, &client, body.current, &hash, || {
        ApiError::forbidden("The current password isn't right.")
    })
    .await?;
    save_password(&state.db, &body.new, Some(&active.token_hash)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Quién hace la petición. Solo se hace caso a las cabeceras `X-Forwarded-*` si llega de la propia máquina o
/// de `SIURELL_TRUSTED_PROXIES`: si no, las podría inventar cualquiera.
pub struct Client {
    pub ip: IpAddr,
    https: bool,
}

/// Direcciones o redes (`172.16.0.0/12`) separadas por comas.
fn trusted(ip: IpAddr, list: &str) -> bool {
    let bits = |ip: IpAddr| match ip {
        IpAddr::V4(ip) => (u32::from(ip) as u128) << 96,
        IpAddr::V6(ip) => ip.into(),
    };
    ip.is_loopback()
        || list.split(',').any(|network| {
            let (address, size) = network.trim().split_once('/').unwrap_or((network.trim(), "128"));
            let (Ok(address), Ok(size)) = (address.parse::<IpAddr>(), size.parse::<u32>()) else {
                return false;
            };
            let mask = u128::MAX.checked_shl(128u32.saturating_sub(size)).unwrap_or(0);
            address.is_ipv4() == ip.is_ipv4() && bits(address) & mask == bits(ip) & mask
        })
}

impl Client {
    fn cookie(&self, token: &str, max_age: u32) -> [(header::HeaderName, String); 1] {
        let secure = if self.https { "; Secure" } else { "" };
        let cookie =
            format!("{COOKIE}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age}{secure}");
        [(header::SET_COOKIE, cookie)]
    }
}

impl FromRequestParts<AppState> for Client {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let ConnectInfo(peer) =
            ConnectInfo::<SocketAddr>::from_request_parts(parts, state).await.map_err(ApiError::internal)?;
        let ip = peer.ip().to_canonical();
        static PROXIES: LazyLock<String> =
            LazyLock::new(|| env::var("SIURELL_TRUSTED_PROXIES").unwrap_or_default());
        if !trusted(ip, &PROXIES) {
            return Ok(Self { ip, https: false });
        }
        // La última IP es la que añade el proxy; las anteriores las manda el cliente.
        let forwarded = parts
            .headers
            .get_all("x-forwarded-for")
            .iter()
            .next_back()
            .and_then(|value| value.to_str().ok()?.rsplit(',').next()?.trim().parse().ok());
        let https = parts.headers.get("x-forwarded-proto").is_some_and(|proto| proto == "https");
        Ok(Self { ip: forwarded.unwrap_or(ip), https })
    }
}

#[derive(Debug)]
struct ActiveSession {
    token: String,
    token_hash: String,
    csrf_token: String,
    /// Lleva más de un día sin renovarse.
    renew: bool,
}

impl FromRequestParts<AppState> for ActiveSession {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let session = find_session(&state.db, &parts.headers).await?.ok_or_else(ApiError::unauthorized)?;
        if !matches!(parts.method, Method::GET | Method::HEAD) {
            check_origin(&parts.headers)?;
            let csrf = parts.headers.get(CSRF_HEADER).map_or(&[][..], |value| value.as_bytes());
            if !bool::from(csrf.ct_eq(session.csrf_token.as_bytes())) {
                return Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    "invalid_csrf",
                    "The CSRF token is missing or isn't valid. Reload the page.",
                ));
            }
        }
        Ok(session)
    }
}

/// Extractor: exige la clave de una máquina en `Authorization: Bearer …`.
#[derive(Debug)]
pub struct Machine {
    pub host_id: String,
}

impl FromRequestParts<AppState> for Machine {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok()?.strip_prefix("Bearer "))
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .ok_or_else(|| invalid_token("The “Authorization: Bearer KEY” header is missing."))?;
        let hash = sha256_hex(token);
        let host_id = sqlx::query_scalar("SELECT host_id FROM tokens WHERE token_hash = ?")
            .bind(&hash)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(|| invalid_token("The key isn't valid or has been revoked."))?;
        // Como mucho una vez por hora: cada escritura gasta la SD.
        sqlx::query(
            "UPDATE tokens SET last_used_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             WHERE token_hash = ? AND COALESCE(unixepoch(last_used_at), 0) < unixepoch() - 3600",
        )
        .bind(&hash)
        .execute(&state.db)
        .await?;
        Ok(Self { host_id })
    }
}

fn invalid_token(message: &str) -> ApiError {
    ApiError::new(StatusCode::UNAUTHORIZED, "invalid_token", message)
}

/// Sesión sin caducar que corresponde a la cookie, si la hay.
async fn find_session(db: &Db, headers: &HeaderMap) -> ApiResult<Option<ActiveSession>> {
    let Some(token) = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|cookie| cookie.trim().strip_prefix(COOKIE)?.strip_prefix('='))
    else {
        return Ok(None);
    };
    let token_hash = sha256_hex(token);
    let row: Option<(String, bool)> = sqlx::query_as(
        "SELECT csrf_token, expires_at < strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '+29 days')
         FROM sessions
         WHERE token_hash = ? AND expires_at > strftime('%Y-%m-%dT%H:%M:%SZ', 'now')",
    )
    .bind(&token_hash)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(csrf_token, renew)| ActiveSession { token: token.into(), token_hash, csrf_token, renew }))
}

fn wrong_password() -> ApiError {
    ApiError::new(StatusCode::UNAUTHORIZED, "invalid_password", "Wrong password.")
}

/// Crea una sesión, borra las caducadas y devuelve (token, token CSRF). `hash` es el de la contraseña
/// con la que se ha entrado: si ha cambiado mientras se comprobaba, falla.
async fn create_session(db: &Db, hash: &str) -> ApiResult<(String, String)> {
    let (token, csrf) = (random_token()?, random_token()?);
    let mut tx = db.begin().await?;
    sqlx::query("DELETE FROM sessions WHERE expires_at <= strftime('%Y-%m-%dT%H:%M:%SZ', 'now')")
        .execute(&mut *tx)
        .await?;
    let created = sqlx::query(
        "INSERT INTO sessions (token_hash, csrf_token, expires_at)
         SELECT ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '+30 days')
         FROM users WHERE id = 1 AND password_hash = ?",
    )
    .bind(sha256_hex(&token))
    .bind(&csrf)
    .bind(hash)
    .execute(&mut *tx)
    .await?;
    if created.rows_affected() == 0 {
        return Err(wrong_password());
    }
    tx.commit().await?;
    Ok((token, csrf))
}

/// El navegador manda en `Origin` el host y el puerto igual que en `Host`. No se compara el
/// esquema: detrás de Serve es https, pero aquí la petición llega por http.
fn check_origin(headers: &HeaderMap) -> ApiResult<()> {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return Ok(());
    };
    let origin = origin.to_str().ok().and_then(|origin| Some(origin.split_once("://")?.1));
    // Un proxy puede cambiar `Host`. Otra página no puede inventarse `X-Forwarded-Host`: no es una cabecera
    // que el navegador deje mandar sin permiso.
    let mut hosts =
        [header::HOST.as_str(), "x-forwarded-host"].into_iter().filter_map(|name| headers.get(name));
    match origin {
        Some(origin) if hosts.any(|host| origin.as_bytes().eq_ignore_ascii_case(host.as_bytes())) => Ok(()),
        _ => Err(ApiError::forbidden("The request comes from another website.")),
    }
}

/// Comprueba la contraseña contando el intento; si no es correcta devuelve `wrong`.
async fn check_password(
    limiter: &Limiter,
    client: &Client,
    password: String,
    hash: &str,
    wrong: impl FnOnce() -> ApiError,
) -> response::Result<()> {
    // Se cuenta antes de calcular: así no se cuelan muchos intentos simultáneos.
    limiter.attempt(client.ip, Instant::now()).map_err(|wait| {
        let secs = wait.as_secs() + 1;
        let message = format!("Too many tries. Try again in {secs} seconds.");
        ([(header::RETRY_AFTER, secs.to_string())], ApiError::too_many_requests(message))
    })?;
    let hash = hash.to_owned();
    let correct = argon2_task(move |argon2| {
        match argon2.verify_password(password.as_bytes(), &PasswordHash::new(&hash)?) {
            Err(password_hash::Error::Password) => Ok(false),
            result => result.map(|()| true),
        }
    })
    .await?;
    if !correct {
        return Err(wrong().into());
    }
    limiter.clear(client.ip);
    Ok(())
}

async fn password_hash(db: &Db) -> ApiResult<Option<String>> {
    Ok(sqlx::query_scalar("SELECT password_hash FROM users WHERE id = 1").fetch_optional(db).await?)
}

fn check_length(password: &str) -> ApiResult<()> {
    if (MIN_PASSWORD..=MAX_PASSWORD).contains(&password.chars().count()) {
        return Ok(());
    }
    Err(ApiError::validation(format!(
        "The password needs between {MIN_PASSWORD} and {MAX_PASSWORD} characters."
    )))
}

async fn hash_password(password: String) -> ApiResult<String> {
    let mut salt = [0; 16];
    getrandom::fill(&mut salt).map_err(ApiError::internal)?;
    argon2_task(move |argon2| {
        Ok(argon2.hash_password(password.as_bytes(), &SaltString::encode_b64(&salt)?)?.to_string())
    })
    .await
}

/// Guarda la contraseña y cierra todas las sesiones, menos la indicada en `keep`. Si esa ya no
/// existe, falla: otro cambio de contraseña la ha cerrado mientras tanto.
async fn save_password(db: &Db, password: &str, keep: Option<&str>) -> ApiResult<()> {
    check_length(password)?;
    let hash = hash_password(password.to_owned()).await?;

    let mut tx = db.begin().await?;
    let saved = sqlx::query(
        "INSERT INTO users (id, password_hash)
         SELECT 1, ?1 WHERE ?2 IS NULL OR EXISTS (SELECT 1 FROM sessions WHERE token_hash = ?2)
         ON CONFLICT (id) DO UPDATE SET password_hash = excluded.password_hash,
                                        updated_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')",
    )
    .bind(hash)
    .bind(keep)
    .execute(&mut *tx)
    .await?;
    if saved.rows_affected() == 0 {
        return Err(ApiError::unauthorized());
    }
    // Con NULL, `IS NOT` es cierto para todas las filas.
    sqlx::query("DELETE FROM sessions WHERE token_hash IS NOT ?").bind(keep).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

/// Ejecuta un cálculo de Argon2id fuera del runtime. Solo uno a la vez: cada uno ocupa 19 MiB.
async fn argon2_task<T: Send + 'static>(
    work: impl FnOnce(Argon2) -> password_hash::Result<T> + Send + 'static,
) -> ApiResult<T> {
    static ONE: Semaphore = Semaphore::const_new(1);
    let permit = ONE.acquire().await.map_err(ApiError::internal)?;
    task::spawn_blocking(move || {
        // El permiso va con el cálculo, que sigue aunque el cliente corte la petición.
        let _permit = permit;
        let params = Params::new(ARGON2_KIB, 2, 1, None)?;
        work(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(ApiError::internal)
}

pub fn random_token() -> ApiResult<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(ApiError::internal)?;
    Ok(BASE64_URL_SAFE_NO_PAD.encode(bytes))
}

pub fn sha256_hex(token: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(token))
}
