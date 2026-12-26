//! Sesión del administrador único: contraseña, cookie, CSRF y límite de intentos.
mod limiter;
mod passkeys;
#[cfg(test)]
mod tests;
mod two_step;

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
    extract::{ConnectInfo, FromRequestParts, Path, State},
    http::{HeaderMap, Method, StatusCode, header, request::Parts},
    response::{self, AppendHeaders, IntoResponse},
    routing::{delete, get, post},
};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use siurell_shared::{
    CSRF_HEADER, LoginRequest, MAX_PASSWORD, MIN_PASSWORD, NewPasskey, OpenSession, PasskeyChallenge,
    PasskeyProof, PasskeyStart, PasswordChange, RecoveryCodes, Security, Session, Setup, TwoStepOff,
    TwoStepOn, TwoStepSecret, browser_name, easy_password,
};
use subtle::ConstantTimeEq;
use tokio::{sync::Semaphore, task};

use crate::{
    app::AppState,
    db::Db,
    demo,
    error::{ApiError, ApiJson, ApiResult},
};
use limiter::{Limiter, Who};
use passkeys::Purpose;
pub use two_step::turn_off as two_step_off;

const COOKIE: &str = "dashboard_session";
/// 30 días, igual que en las consultas que guardan `expires_at`.
const COOKIE_MAX_AGE: u32 = 30 * 24 * 60 * 60;
/// Reconoce un navegador en el que ya se ha entrado. No da acceso a nada.
const DEVICE: &str = "siurell_device";
const DEVICE_MAX_AGE: u32 = 365 * 24 * 60 * 60;
/// Lo que se enseña de una sesión para poder cerrarla: el principio de su hash.
const SESSION_ID: usize = 16;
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

/// La sesión, la contraseña y la verificación en dos pasos.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/session", get(session))
        .route("/setup", post(setup))
        .route("/login", post(login))
        .route("/login/passkey", get(passkey_challenge).post(passkey_login))
        .route("/logout", post(logout))
        .route("/password", post(change_password))
        .route("/security", get(security))
        .route("/sessions", delete(close_others))
        .route("/sessions/{id}", delete(close_session))
        .route("/passkeys/new", post(new_passkey))
        .route("/passkeys", post(add_passkey))
        .route("/passkeys/{id}", delete(remove_passkey))
        .route("/two-step", get(two_step_secret).put(two_step_on))
        .route("/two-step/off", post(two_step_disable))
        .layer(Extension(Arc::new(Limiter::default())))
}

/// Guarda la contraseña del administrador y cierra todas las sesiones.
/// La usa `dashboard set-password`.
pub async fn set_password(db: &Db, password: &str) -> Result<(), ApiError> {
    save_password(db, password, None).await
}

/// Un visitante de la demo, sin contraseña. Devuelve su sesión, la cabecera `Cookie` que la lleva y la `Set-Cookie`.
pub async fn enter_demo(db: &Db, client: &Client) -> ApiResult<(String, (String, String))> {
    sqlx::query("DELETE FROM sessions").execute(db).await?;
    let hash = password_hash(db).await?.ok_or_else(|| ApiError::internal("the demo has no password"))?;
    let (token, _) = create_session(db, &hash, client).await?;
    let (_, set) = client.cookie(COOKIE, &token, COOKIE_MAX_AGE);
    let cookie = format!("{COOKIE}={token}");
    Ok((token, (cookie, set)))
}

/// El valor de la cookie de sesión, sin comprobar.
pub fn session_token(headers: &HeaderMap) -> Option<&str> {
    cookie(headers, COOKIE)
}

/// Solo para pruebas: crea una sesión y devuelve (valor de la cabecera Cookie, token CSRF).
#[cfg(test)]
pub async fn test_session(db: &Db) -> (String, String) {
    sqlx::query("INSERT INTO users (id, password_hash) VALUES (1, 'prueba') ON CONFLICT DO NOTHING")
        .execute(db)
        .await
        .unwrap();
    let hash = password_hash(db).await.unwrap().unwrap();
    let (token, csrf) = create_session(db, &hash, &Client::local()).await.unwrap();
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
        cookie = Some([client.cookie(COOKIE, &active.token, COOKIE_MAX_AGE)]);
    }
    if let Some(active) = active.as_ref() {
        // Como mucho una vez por hora: cada escritura gasta la SD.
        sqlx::query(
            "UPDATE sessions SET seen_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), address = ?2, agent = ?3
             WHERE token_hash = ?1 AND COALESCE(unixepoch(seen_at), 0) < unixepoch() - 3600",
        )
        .bind(&active.token_hash)
        .bind(client.ip.to_string())
        .bind(&client.agent)
        .execute(&state.db)
        .await?;
    }
    let needs_setup = password_hash(&state.db).await?.is_none();
    let session = Session {
        authenticated: active.is_some(),
        needs_setup,
        setup_in_web: needs_setup && setup_in_web(),
        csrf_token: active.map(|s| s.csrf_token),
        passkeys: !demo::on() && passkeys::any_for(&state.db, &hosts(&headers).collect::<Vec<_>>()).await?,
        demo: demo::on(),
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
    check_new(&body.password)?;
    let hash = hash_password(body.password).await?;
    let sql = "INSERT INTO users (id, password_hash) VALUES (1, ?) ON CONFLICT DO NOTHING";
    let saved = sqlx::query(sql).bind(&hash).execute(&state.db).await.map_err(ApiError::from)?;
    if saved.rows_affected() == 0 {
        return Err(taken().into());
    }
    let (token, csrf) = create_session(&state.db, &hash, &client).await?;
    let device = remember_device(&state.db, &client).await?;
    let session = Session { authenticated: true, csrf_token: Some(csrf), ..Session::default() };
    Ok((AppendHeaders([client.cookie(COOKIE, &token, COOKIE_MAX_AGE), device]), Json(session)))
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
    let who = check_password(&state.db, &limiter, &client, body.password, &hash, wrong_password).await?;
    if two_step::active(&state.db).await? {
        // El intento ya está contado: los códigos tampoco se pueden probar sin parar.
        let code = body.code.filter(|code| !code.trim().is_empty()).ok_or_else(|| {
            ApiError::new(StatusCode::UNAUTHORIZED, "code_needed", "Write the code of your app too.")
        })?;
        if !two_step::spend(&state.db, &code).await? {
            return Err(wrong_code(StatusCode::UNAUTHORIZED).into());
        }
    }
    limiter.clear(&who);
    Ok(enter(&state.db, &hash, &client, &who, "").await?)
}

/// Todo lo que se ha pedido es correcto: abre la sesión y avisa si es la primera vez en ese navegador.
async fn enter(
    db: &Db,
    hash: &str,
    client: &Client,
    who: &Who,
    how: &str,
) -> ApiResult<impl IntoResponse + use<>> {
    let (token, csrf) = create_session(db, hash, client).await?;
    if matches!(who, Who::Stranger(_)) {
        let from = format!("{}, from {}{how}", browser_name(&client.agent), client.ip);
        tell(db, "", "New sign-in", &from).await?;
    }
    let device = remember_device(db, client).await?;
    let session = Session { authenticated: true, csrf_token: Some(csrf), ..Session::default() };
    Ok((AppendHeaders([client.cookie(COOKIE, &token, COOKIE_MAX_AGE), device]), Json(session)))
}

async fn passkey_challenge() -> ApiResult<Json<PasskeyChallenge>> {
    Ok(Json(PasskeyChallenge { challenge: passkeys::challenge(Purpose::SignIn)?, known: Vec::new() }))
}

/// Sin contraseña ni código: la clave ya comprueba el dispositivo y a la persona. No cuenta intentos porque una firma
/// no se puede adivinar; así también se entra mientras alguien los está gastando.
async fn passkey_login(
    State(state): State<AppState>,
    client: Client,
    headers: HeaderMap,
    ApiJson(body): ApiJson<PasskeyProof>,
) -> response::Result<impl IntoResponse> {
    check_origin(&headers)?;
    let hash = password_hash(&state.db).await?.ok_or_else(ApiError::unauthorized)?;
    let name = passkeys::check(&state.db, &body, origin(&headers)).await?;
    let who = who(&state.db, &client).await?;
    Ok(enter(&state.db, &hash, &client, &who, &format!(", with the passkey in {name}")).await?)
}

/// Pide la contraseña: quien se encuentre el navegador abierto no puede dejarse una entrada.
async fn new_passkey(
    active: ActiveSession,
    State(state): State<AppState>,
    Extension(limiter): Extension<Arc<Limiter>>,
    client: Client,
    ApiJson(body): ApiJson<PasskeyStart>,
) -> response::Result<Json<PasskeyChallenge>> {
    let who = check_current(&state.db, &limiter, &client, body.password).await?;
    limiter.clear(&who);
    let known = passkeys::list(&state.db).await?.into_iter().map(|passkey| passkey.id).collect();
    Ok(Json(PasskeyChallenge { challenge: passkeys::challenge(Purpose::Add(&active.token_hash))?, known }))
}

async fn add_passkey(
    active: ActiveSession,
    State(state): State<AppState>,
    client: Client,
    headers: HeaderMap,
    ApiJson(body): ApiJson<NewPasskey>,
) -> ApiResult<StatusCode> {
    let browser = browser_name(&client.agent);
    let name = passkeys::add(&state.db, &body, &active.token_hash, origin(&headers), &browser).await?;
    tell(&state.db, "", "Passkey added", &format!("In {name}, from {}", client.ip)).await?;
    Ok(StatusCode::CREATED)
}

async fn remove_passkey(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    passkeys::remove(&state.db, &id).await?;
    Ok(StatusCode::NO_CONTENT)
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
    Ok((StatusCode::NO_CONTENT, [client.cookie(COOKIE, "", 0)]))
}

async fn security(active: ActiveSession, State(state): State<AppState>) -> ApiResult<Json<Security>> {
    type Row = (String, Option<String>, Option<String>, String, Option<String>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT token_hash, address, agent, created_at, seen_at FROM sessions
         WHERE expires_at > strftime('%Y-%m-%dT%H:%M:%SZ', 'now') ORDER BY COALESCE(seen_at, created_at) DESC",
    )
    .fetch_all(&state.db)
    .await?;
    let sessions = rows.into_iter().map(|(hash, address, agent, created_at, seen_at)| OpenSession {
        current: hash == active.token_hash,
        id: hash[..SESSION_ID].into(),
        address,
        browser: agent.map(|agent| browser_name(&agent)),
        created_at,
        seen_at,
    });
    Ok(Json(Security {
        two_step: two_step::active(&state.db).await?,
        codes_left: two_step::codes_left(&state.db).await?,
        passkeys: passkeys::list(&state.db).await?,
        sessions: sessions.collect(),
    }))
}

async fn close_session(
    _: Admin,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let sql = "DELETE FROM sessions WHERE substr(token_hash, 1, ?) = ?";
    let closed = sqlx::query(sql).bind(SESSION_ID as i64).bind(id).execute(&state.db).await?;
    if closed.rows_affected() == 0 {
        return Err(ApiError::not_found("That browser is already signed out."));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn close_others(active: ActiveSession, State(state): State<AppState>) -> ApiResult<StatusCode> {
    let sql = "DELETE FROM sessions WHERE token_hash <> ?";
    sqlx::query(sql).bind(&active.token_hash).execute(&state.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn two_step_secret(_: Admin) -> ApiResult<Json<TwoStepSecret>> {
    Ok(Json(TwoStepSecret { secret: two_step::new_secret()? }))
}

/// Pide la contraseña: quien se encuentre el navegador abierto no puede dejar fuera a la persona.
async fn two_step_on(
    _: Admin,
    State(state): State<AppState>,
    Extension(limiter): Extension<Arc<Limiter>>,
    client: Client,
    ApiJson(body): ApiJson<TwoStepOn>,
) -> response::Result<Json<RecoveryCodes>> {
    let who = check_current(&state.db, &limiter, &client, body.password).await?;
    let codes = two_step::turn_on(&state.db, &body.secret, &body.code).await?;
    let codes = codes.ok_or_else(|| wrong_code(StatusCode::UNPROCESSABLE_ENTITY))?;
    limiter.clear(&who);
    Ok(Json(RecoveryCodes { codes }))
}

async fn two_step_disable(
    _: Admin,
    State(state): State<AppState>,
    Extension(limiter): Extension<Arc<Limiter>>,
    client: Client,
    ApiJson(body): ApiJson<TwoStepOff>,
) -> response::Result<StatusCode> {
    let who = check_current(&state.db, &limiter, &client, body.password).await?;
    if two_step::active(&state.db).await? && !two_step::spend(&state.db, &body.code).await? {
        return Err(wrong_code(StatusCode::UNPROCESSABLE_ENTITY).into());
    }
    limiter.clear(&who);
    two_step::turn_off(&state.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn wrong_code(status: StatusCode) -> ApiError {
    let message = "That code isn't right, or it was already used. If it keeps failing, check that your phone and the \
                   server have the right time.";
    ApiError::new(status, "invalid_code", message)
}

async fn change_password(
    active: ActiveSession,
    State(state): State<AppState>,
    Extension(limiter): Extension<Arc<Limiter>>,
    client: Client,
    ApiJson(body): ApiJson<PasswordChange>,
) -> response::Result<StatusCode> {
    check_new(&body.new)?;
    let who = check_current(&state.db, &limiter, &client, body.current).await?;
    limiter.clear(&who);
    save_password(&state.db, &body.new, Some(&active.token_hash)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Quién hace la petición. Solo se hace caso a las cabeceras `X-Forwarded-*` si llega de la propia máquina o
/// de `SIURELL_TRUSTED_PROXIES`: si no, las podría inventar cualquiera.
pub struct Client {
    pub ip: IpAddr,
    https: bool,
    agent: String,
    /// La cookie `DEVICE`, sin comprobar.
    device: Option<String>,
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
    fn cookie(&self, name: &str, token: &str, max_age: u32) -> (header::HeaderName, String) {
        let secure = if self.https { "; Secure" } else { "" };
        let cookie = format!("{name}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age}{secure}");
        (header::SET_COOKIE, cookie)
    }

    #[cfg(test)]
    fn local() -> Self {
        Self { ip: [127, 0, 0, 1].into(), https: false, agent: String::new(), device: None }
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
        let agent = parts.headers.get(header::USER_AGENT).and_then(|value| value.to_str().ok());
        let agent = agent.unwrap_or_default().chars().take(300).collect();
        let device = cookie(&parts.headers, DEVICE).map(String::from);
        if !trusted(ip, &PROXIES) {
            return Ok(Self { ip, https: false, agent, device });
        }
        // La última IP es la que añade el proxy; las anteriores las manda el cliente.
        let forwarded = parts
            .headers
            .get_all("x-forwarded-for")
            .iter()
            .next_back()
            .and_then(|value| value.to_str().ok()?.rsplit(',').next()?.trim().parse().ok());
        let https = parts.headers.get("x-forwarded-proto").is_some_and(|proto| proto == "https");
        Ok(Self { ip: forwarded.unwrap_or(ip), https, agent, device })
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

fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|cookie| cookie.trim().strip_prefix(name)?.strip_prefix('='))
}

/// Sesión sin caducar que corresponde a la cookie, si la hay.
async fn find_session(db: &Db, headers: &HeaderMap) -> ApiResult<Option<ActiveSession>> {
    let Some(token) = cookie(headers, COOKIE) else { return Ok(None) };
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
async fn create_session(db: &Db, hash: &str, client: &Client) -> ApiResult<(String, String)> {
    let (token, csrf) = (random_token()?, random_token()?);
    let mut tx = db.begin().await?;
    sqlx::query("DELETE FROM sessions WHERE expires_at <= strftime('%Y-%m-%dT%H:%M:%SZ', 'now')")
        .execute(&mut *tx)
        .await?;
    let created = sqlx::query(
        "INSERT INTO sessions (token_hash, csrf_token, address, agent, seen_at, expires_at)
         SELECT ?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '+30 days')
         FROM users WHERE id = 1 AND password_hash = ?",
    )
    .bind(sha256_hex(&token))
    .bind(&csrf)
    .bind(client.ip.to_string())
    .bind(&client.agent)
    .bind(hash)
    .execute(&mut *tx)
    .await?;
    if created.rows_affected() == 0 {
        return Err(wrong_password());
    }
    tx.commit().await?;
    Ok((token, csrf))
}

fn origin(headers: &HeaderMap) -> Option<&str> {
    headers.get(header::ORIGIN)?.to_str().ok()
}

/// Los nombres por los que se ha llegado. Un proxy puede cambiar `Host`. Otra página no puede inventarse
/// `X-Forwarded-Host`: no es una cabecera que el navegador deje mandar sin permiso.
fn hosts(headers: &HeaderMap) -> impl Iterator<Item = &str> {
    let names = [header::HOST.as_str(), "x-forwarded-host"];
    names.into_iter().filter_map(|name| headers.get(name)?.to_str().ok())
}

/// El navegador manda en `Origin` el host y el puerto igual que en `Host`. No se compara el
/// esquema: detrás de Serve es https, pero aquí la petición llega por http.
fn check_origin(headers: &HeaderMap) -> ApiResult<()> {
    if !headers.contains_key(header::ORIGIN) {
        return Ok(());
    }
    match origin(headers).and_then(|origin| Some(origin.split_once("://")?.1)) {
        Some(origin) if hosts(headers).any(|host| origin.eq_ignore_ascii_case(host)) => Ok(()),
        _ => Err(ApiError::forbidden("The request comes from another website.")),
    }
}

/// Quien prueba. Un navegador que ya ha entrado no comparte intentos con nadie.
async fn who(db: &Db, client: &Client) -> ApiResult<Who> {
    if let Some(device) = client.device.as_ref().map(sha256_hex) {
        let sql = "SELECT EXISTS (SELECT 1 FROM devices WHERE token_hash = ?)";
        if sqlx::query_scalar(sql).bind(&device).fetch_one(db).await? {
            return Ok(Who::Known(device));
        }
    }
    Ok(Who::stranger(client.ip))
}

/// Devuelve la cookie que lo reconocerá la próxima vez: la que ya tenía, o una nueva.
async fn remember_device(db: &Db, client: &Client) -> ApiResult<(header::HeaderName, String)> {
    let token = match who(db, client).await? {
        Who::Known(_) => client.device.clone().unwrap_or_default(),
        Who::Stranger(_) => random_token()?,
    };
    sqlx::query("DELETE FROM devices WHERE seen_at < strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-1 year')")
        .execute(db)
        .await?;
    sqlx::query(
        "INSERT INTO devices (token_hash) VALUES (?)
         ON CONFLICT DO UPDATE SET seen_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')",
    )
    .bind(sha256_hex(&token))
    .execute(db)
    .await?;
    Ok(client.cookie(DEVICE, &token, DEVICE_MAX_AGE))
}

/// Sale en la actividad y, si está puesto, por Discord.
async fn tell(db: &Db, subject: &str, title: &str, detail: &str) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO events (kind, subject, title, detail, started_at, ended_at)
         SELECT 'login', ?1, ?2, ?3, now, now FROM (SELECT strftime('%Y-%m-%dT%H:%M:%SZ', 'now') AS now)",
    )
    .bind(subject)
    .bind(title)
    .bind(detail)
    .execute(db)
    .await?;
    Ok(())
}

/// Una vez por hora como mucho: quien ataca no llena la actividad ni gasta la SD.
async fn tell_blocked(db: &Db, client: &Client) -> ApiResult<()> {
    let recent = "SELECT EXISTS (SELECT 1 FROM events WHERE kind = 'login' AND subject = 'blocked'
                  AND started_at > strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-1 hour'))";
    if sqlx::query_scalar(recent).fetch_one(db).await? {
        return Ok(());
    }
    let detail = format!("Someone keeps trying to get in, from {}. They have to wait now", client.ip);
    tell(db, "blocked", "Failed sign-ins", &detail).await
}

/// La contraseña actual, para cambiar cómo se entra.
async fn check_current(
    db: &Db,
    limiter: &Limiter,
    client: &Client,
    password: String,
) -> response::Result<Who> {
    let hash = password_hash(db).await?.ok_or_else(ApiError::unauthorized)?;
    let wrong = || ApiError::forbidden("The current password isn't right.");
    check_password(db, limiter, client, password, &hash, wrong).await
}

/// Comprueba la contraseña contando el intento; si no es correcta devuelve `wrong`. Quien llama los perdona
/// cuando todo lo demás también es correcto.
async fn check_password(
    db: &Db,
    limiter: &Limiter,
    client: &Client,
    password: String,
    hash: &str,
    wrong: impl FnOnce() -> ApiError,
) -> response::Result<Who> {
    let who = who(db, client).await?;
    // Se cuenta antes de calcular: así no se cuelan muchos intentos simultáneos.
    let last = limiter.attempt(&who, Instant::now()).map_err(|wait| {
        let secs = wait.as_secs() + 1;
        let left = match secs {
            ..=90 => format!("{secs} seconds"),
            91..=5400 => format!("{} minutes", secs.div_ceil(60)),
            _ => format!("{} hours", secs.div_ceil(3600)),
        };
        let message = format!("Too many tries. Try again in {left}.");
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
        if last {
            tell_blocked(db, client).await?;
        }
        return Err(wrong().into());
    }
    Ok(who)
}

async fn password_hash(db: &Db) -> ApiResult<Option<String>> {
    Ok(sqlx::query_scalar("SELECT password_hash FROM users WHERE id = 1").fetch_optional(db).await?)
}

fn check_new(password: &str) -> ApiResult<()> {
    if !(MIN_PASSWORD..=MAX_PASSWORD).contains(&password.chars().count()) {
        return Err(ApiError::validation(format!(
            "The password needs between {MIN_PASSWORD} and {MAX_PASSWORD} characters."
        )));
    }
    if easy_password(password) {
        return Err(ApiError::validation(
            "That password is one of the first anyone would try. Choose another.",
        ));
    }
    Ok(())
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
    check_new(password)?;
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
