use axum::{
    body::Body,
    http::{Request, Response},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

use super::*;
use crate::app::testing::TestApp;

const PASSWORD: &str = "contraseña larga";

async fn app_with_password() -> TestApp {
    let app = TestApp::new().await;
    set_password(&app.db, PASSWORD).await.unwrap();
    app
}

/// Petición POST con las cabeceras dadas. `peer` es la dirección de la conexión.
async fn post_from(
    app: &TestApp,
    peer: [u8; 4],
    path: &str,
    headers: &[(&str, &str)],
    body: Value,
) -> Response<Body> {
    let mut req = Request::post(format!("/api/v1{path}")).header("content-type", "application/json");
    for (name, value) in headers {
        req = req.header(*name, *value);
    }
    let mut req = req.body(Body::from(body.to_string())).unwrap();
    req.extensions_mut().insert(ConnectInfo(SocketAddr::from((peer, 40000))));
    app.router.clone().oneshot(req).await.unwrap()
}

async fn login(app: &TestApp, headers: &[(&str, &str)], password: &str) -> Response<Body> {
    post_from(app, [127, 0, 0, 1], "/login", headers, json!({ "password": password })).await
}

async fn get_session(app: &TestApp, cookie: &str) -> (Option<String>, Session) {
    let req = Request::get("/api/v1/session").header("cookie", cookie).body(Body::empty()).unwrap();
    let res = app.router.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    (set_cookie(&res), json_body(res).await)
}

fn set_cookie(res: &Response<Body>) -> Option<String> {
    Some(res.headers().get("set-cookie")?.to_str().unwrap().to_owned())
}

async fn json_body<T: serde::de::DeserializeOwned>(res: Response<Body>) -> T {
    serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap()
}

async fn count_sessions(db: &Db) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM sessions").fetch_one(db).await.unwrap()
}

#[tokio::test]
async fn sin_configurar_no_se_puede_entrar() {
    let app = TestApp::new().await;
    let (_, session) = get_session(&app, "").await;
    assert_eq!(session, Session { needs_setup: true, setup_in_web: true, ..Default::default() });
    let res = login(&app, &[], PASSWORD).await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn la_primera_contrasena_se_crea_una_vez() {
    let app = TestApp::new().await;
    let create =
        async |password: &str| app.call("POST", "/api/v1/setup", Some(json!({"password": password}))).await;
    assert_eq!(create("corta").await.0, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, session) = create(PASSWORD).await;
    assert_eq!((status, &session["authenticated"]), (StatusCode::OK, &json!(true)));
    assert!(session["csrf_token"].is_string());
    assert_eq!(create("otra contraseña").await.0, StatusCode::CONFLICT);
    assert_eq!(login(&app, &[], PASSWORD).await.status(), StatusCode::OK);
}

#[test]
fn de_que_proxy_se_fia() {
    let own = |ip: &str, list: &str| trusted(ip.parse().unwrap(), list);
    assert!(own("127.0.0.1", "") && own("::1", ""));
    assert!(own("172.18.0.5", "10.0.0.1, 172.16.0.0/12") && own("10.0.0.1", "10.0.0.1,172.16.0.0/12"));
    assert!(!own("172.32.0.1", "172.16.0.0/12") && !own("10.0.0.2", "10.0.0.1") && !own("10.0.0.2", "x/9, "));
    assert!(own("fd00::9", "fd00::/8") && !own("fe80::1", "fd00::/8") && !own("::a00:1", "10.0.0.1"));
}

#[tokio::test]
async fn entrar_y_salir() {
    let app = app_with_password().await;
    assert_eq!(get_session(&app, "").await.1, Session::default());

    let res = login(&app, &[], "otra contraseña").await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(set_cookie(&res), None);

    let res = login(&app, &[], PASSWORD).await;
    assert_eq!(res.status(), StatusCode::OK);
    let set = set_cookie(&res).unwrap();
    let (cookie, attributes) = set.split_once("; ").unwrap();
    assert_eq!(attributes, "HttpOnly; SameSite=Strict; Path=/; Max-Age=2592000");
    let session: Session = json_body(res).await;
    assert!(session.authenticated && !session.needs_setup);

    // En la base no está el token, solo su hash.
    let token = cookie.strip_prefix("dashboard_session=").unwrap();
    assert_eq!(token.len(), 43);
    let stored: String =
        sqlx::query_scalar("SELECT token_hash FROM sessions").fetch_one(&app.db).await.unwrap();
    assert_eq!(stored, sha256_hex(token));

    // La cookie puede venir acompañada de otras.
    let (renewed, current) = get_session(&app, &format!("a=1; {cookie}; b=2")).await;
    assert_eq!(current, session);
    assert_eq!(renewed, None);

    let csrf = session.csrf_token.unwrap();
    let headers = [("cookie", cookie), (CSRF_HEADER, &csrf)];
    let res = post_from(&app, [127, 0, 0, 1], "/logout", &headers, Value::Null).await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert!(set_cookie(&res).unwrap().contains("Max-Age=0"));
    assert_eq!(get_session(&app, cookie).await.1, Session::default());
}

#[tokio::test]
async fn secure_solo_con_https_a_traves_de_loopback() {
    let app = app_with_password().await;
    let https = [("x-forwarded-proto", "https")];
    let body = json!({ "password": PASSWORD });
    for (peer, headers, secure) in
        [([127, 0, 0, 1], &https[..], true), ([127, 0, 0, 1], &[], false), ([10, 55, 0, 2], &https, false)]
    {
        let res = post_from(&app, peer, "/login", headers, body.clone()).await;
        assert_eq!(set_cookie(&res).unwrap().ends_with("; Secure"), secure, "{peer:?} {headers:?}");
    }
}

#[tokio::test]
async fn login_comprueba_origin() {
    let app = app_with_password().await;
    let host = ("host", "casa.red.ts.net");
    for (origin, status) in [
        ("https://casa.red.ts.net", StatusCode::OK),
        ("https://otra.red.ts.net", StatusCode::FORBIDDEN),
        ("https://casa.red.ts.net:8443", StatusCode::FORBIDDEN),
        ("null", StatusCode::FORBIDDEN),
    ] {
        assert_eq!(login(&app, &[host, ("origin", origin)], PASSWORD).await.status(), status, "{origin}");
    }
}

#[tokio::test]
async fn modificar_exige_csrf_y_el_mismo_origen() {
    let app = TestApp::new().await;
    let (cookie, csrf) = test_session(&app.db).await;
    let cookie = ("cookie", cookie.as_str());
    let csrf = (CSRF_HEADER, csrf.as_str());
    let host = ("host", "10.55.0.1:8080");
    for (headers, status) in [
        (&[csrf][..], StatusCode::UNAUTHORIZED),
        (&[cookie], StatusCode::FORBIDDEN),
        (&[cookie, (CSRF_HEADER, "falso")], StatusCode::FORBIDDEN),
        (&[cookie, csrf, host, ("origin", "http://10.55.0.1:9090")], StatusCode::FORBIDDEN),
        (&[cookie, csrf, host, ("origin", "http://10.55.0.1:8080")], StatusCode::NO_CONTENT),
    ] {
        let res = post_from(&app, [10, 55, 0, 2], "/logout", headers, Value::Null).await;
        assert_eq!(res.status(), status, "{headers:?}");
    }
}

#[tokio::test]
async fn leer_solo_exige_la_sesion() {
    let app = TestApp::new().await;
    let (cookie, _) = test_session(&app.db).await;
    for (cookie, status) in
        [(cookie.as_str(), StatusCode::OK), ("dashboard_session=falsa", StatusCode::UNAUTHORIZED)]
    {
        let req = Request::get("/api/v1/system").header("cookie", cookie).body(Body::empty()).unwrap();
        assert_eq!(app.router.clone().oneshot(req).await.unwrap().status(), status);
    }
}

#[tokio::test]
async fn la_sesion_caduca_y_se_renueva_una_vez_al_dia() {
    let app = TestApp::new().await;
    let (cookie, _) = test_session(&app.db).await;
    let expire = async |when: &str| {
        sqlx::query("UPDATE sessions SET expires_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?)")
            .bind(when)
            .execute(&app.db)
            .await
            .unwrap();
    };

    expire("+28 days").await;
    let (set, session) = get_session(&app, &cookie).await;
    assert!(session.authenticated);
    assert!(set.unwrap().starts_with(&format!("{cookie}; ")));
    // Ya renovada: la siguiente petición no escribe.
    assert_eq!(get_session(&app, &cookie).await.0, None);

    expire("-1 seconds").await;
    assert!(!get_session(&app, &cookie).await.1.authenticated);
    // Al iniciar otra sesión se borra la caducada.
    test_session(&app.db).await;
    assert_eq!(count_sessions(&app.db).await, 1);
}

#[tokio::test]
async fn limita_los_intentos_por_cliente() {
    let app = app_with_password().await;
    // La primera IP la puede inventar el cliente; cuenta la última.
    let attacker = |n: u8| format!("1.1.1.{n}, 100.64.0.1");
    for n in 0..5 {
        let res = login(&app, &[("x-forwarded-for", &attacker(n))], "incorrecta").await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
    // Bloqueado aunque acierte.
    let res = login(&app, &[("x-forwarded-for", &attacker(9))], PASSWORD).await;
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    let wait: u64 = res.headers()["retry-after"].to_str().unwrap().parse().unwrap();
    assert!((1..=300).contains(&wait));

    // Otro cliente entra, y acertar le devuelve todos sus intentos.
    let owner = [("x-forwarded-for", "100.64.0.2")];
    for _ in 0..2 {
        for _ in 0..4 {
            assert_eq!(login(&app, &owner, "incorrecta").await.status(), StatusCode::UNAUTHORIZED);
        }
        assert_eq!(login(&app, &owner, PASSWORD).await.status(), StatusCode::OK);
    }

    // Fuera de loopback no vale la cabecera.
    let body = json!({ "password": "incorrecta" });
    for (n, status) in [(5, StatusCode::UNAUTHORIZED), (1, StatusCode::TOO_MANY_REQUESTS)] {
        for i in 0..n {
            let fake = [("x-forwarded-for", &*format!("100.64.1.{i}"))];
            let res = post_from(&app, [10, 55, 0, 2], "/login", &fake, body.clone()).await;
            assert_eq!(res.status(), status);
        }
    }
}

#[tokio::test]
async fn cambiar_la_contrasena_cierra_las_demas_sesiones() {
    let app = app_with_password().await;
    let (other, _) = test_session(&app.db).await;
    let (cookie, csrf) = test_session(&app.db).await;
    let headers = [("cookie", cookie.as_str()), (CSRF_HEADER, csrf.as_str())];
    let change = async |current: &str, new: &str| {
        let body = json!({ "current": current, "new": new });
        post_from(&app, [127, 0, 0, 1], "/password", &headers, body).await.status()
    };

    assert_eq!(change("incorrecta", "contraseña nueva").await, StatusCode::FORBIDDEN);
    assert_eq!(change(PASSWORD, "corta").await, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(count_sessions(&app.db).await, 2);

    assert_eq!(change(PASSWORD, "contraseña nueva").await, StatusCode::NO_CONTENT);
    assert!(get_session(&app, &cookie).await.1.authenticated);
    assert!(!get_session(&app, &other).await.1.authenticated);
    assert_eq!(login(&app, &[], PASSWORD).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(login(&app, &[], "contraseña nueva").await.status(), StatusCode::OK);
}

#[tokio::test]
async fn lo_que_empieza_con_la_contrasena_anterior_no_termina() {
    let app = app_with_password().await;
    let old = password_hash(&app.db).await.unwrap().unwrap();
    test_session(&app.db).await;
    let session: String =
        sqlx::query_scalar("SELECT token_hash FROM sessions").fetch_one(&app.db).await.unwrap();
    set_password(&app.db, "contraseña nueva").await.unwrap();

    // Un inicio de sesión y un cambio de contraseña que ya habían pasado la comprobación.
    assert!(create_session(&app.db, &old, &Client::local()).await.is_err());
    assert!(save_password(&app.db, "contraseña vieja", Some(&session)).await.is_err());
    assert_eq!(count_sessions(&app.db).await, 0);
    assert_eq!(login(&app, &[], "contraseña nueva").await.status(), StatusCode::OK);
}

#[tokio::test]
async fn set_password_valida_la_longitud_y_cierra_todas_las_sesiones() {
    let app = app_with_password().await;
    test_session(&app.db).await;
    // Se cuentan caracteres, no bytes.
    for bad in ["ñandúñand".into(), "ñandú".repeat(51) + "ñu", "Password2026".into()] {
        assert!(set_password(&app.db, &bad).await.is_err());
    }
    assert_eq!(count_sessions(&app.db).await, 1);
    for good in ["ñandú".repeat(2), "ñandú".repeat(51) + "s"] {
        set_password(&app.db, &good).await.unwrap();
        assert_eq!(count_sessions(&app.db).await, 0);
        assert_eq!(login(&app, &[], &good).await.status(), StatusCode::OK);
    }
}

#[tokio::test]
async fn en_dos_pasos_hace_falta_el_codigo() {
    let app = app_with_password().await;
    let (cookie, csrf) = test_session(&app.db).await;
    let headers = [("cookie", cookie.as_str()), (CSRF_HEADER, csrf.as_str())];
    let secret = two_step::new_secret().unwrap();
    let code = |ahead| two_step::current_code(&secret, ahead);
    let on = async |password: &str, code: &str| {
        let body = json!({"password": password, "secret": secret, "code": code}).to_string();
        let mut req = Request::put("/api/v1/two-step").header("content-type", "application/json");
        for (name, value) in headers {
            req = req.header(name, value);
        }
        app.router.clone().oneshot(req.body(Body::from(body)).unwrap()).await.unwrap()
    };
    assert_eq!(on("incorrecta", &code(0)).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(on(PASSWORD, "000").await.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let res = on(PASSWORD, &code(0)).await;
    assert_eq!(res.status(), StatusCode::OK);
    let recovery: RecoveryCodes = json_body(res).await;
    assert_eq!(recovery.codes.len(), 8);
    assert_eq!(on(PASSWORD, &code(1)).await.status(), StatusCode::CONFLICT);

    let enter = async |code: Option<&str>| {
        // Cada vez desde otro sitio: aquí no se prueba el límite.
        static NEXT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(1);
        let peer = [10, 0, 0, NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)];
        let res = post_from(&app, peer, "/login", &[], json!({"password": PASSWORD, "code": code})).await;
        let status = res.status();
        let body: Value = json_body(res).await;
        (status, body["error"]["code"].as_str().unwrap_or_default().to_owned())
    };
    let refused = |code: &str| (StatusCode::UNAUTHORIZED, code.to_owned());
    let entered = (StatusCode::OK, String::new());
    assert_eq!(enter(None).await, refused("code_needed"));
    assert_eq!(enter(Some("")).await, refused("code_needed"));
    // El que se usó para encenderla ya está gastado.
    assert_eq!(enter(Some(&code(0))).await, refused("invalid_code"));
    assert_eq!(enter(Some(&code(1))).await, entered);
    assert_eq!(enter(Some(&code(1))).await, refused("invalid_code"));
    // Los de recuperación, una vez cada uno y escritos de cualquier manera.
    let spare = recovery.codes[0].to_lowercase().replace('-', " ");
    assert_eq!(enter(Some(&spare)).await, entered);
    assert_eq!(enter(Some(&spare)).await, refused("invalid_code"));
    assert_eq!(two_step::codes_left(&app.db).await.unwrap(), 7);

    let off = json!({"password": PASSWORD, "code": recovery.codes[1]});
    assert_eq!(post_from(&app, [127, 0, 0, 1], "/two-step/off", &headers, off).await.status(), 204);
    assert_eq!(enter(None).await, entered);
    assert_eq!(two_step::codes_left(&app.db).await.unwrap(), 0);
}

#[tokio::test]
async fn quien_ya_ha_entrado_no_se_queda_fuera_por_otros() {
    let app = app_with_password().await;
    let res = login(&app, &[], PASSWORD).await;
    let device = res.headers().get_all("set-cookie").iter().nth(1).unwrap().to_str().unwrap();
    let device = device.split_once("; ").unwrap().0.to_owned();
    assert!(device.starts_with("siurell_device="));
    // La cookie del navegador no abre nada.
    assert!(!get_session(&app, &device).await.1.authenticated);
    let events = async || -> Vec<(String, String)> {
        sqlx::query_as("SELECT title, detail FROM events ORDER BY id").fetch_all(&app.db).await.unwrap()
    };
    assert_eq!(events().await.len(), 1);

    // Desde su misma dirección, alguien agota los intentos.
    for _ in 0..5 {
        assert_eq!(login(&app, &[], "incorrecta").await.status(), StatusCode::UNAUTHORIZED);
    }
    assert_eq!(login(&app, &[], PASSWORD).await.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(login(&app, &[("cookie", "siurell_device=falsa")], PASSWORD).await.status(), 429);
    assert_eq!(login(&app, &[("cookie", &device)], PASSWORD).await.status(), StatusCode::OK);

    // Se cuenta que alguien lo ha intentado, pero no otra entrada del mismo navegador.
    let events = events().await;
    assert_eq!(
        events.iter().map(|(title, _)| title.as_str()).collect::<Vec<_>>(),
        ["New sign-in", "Failed sign-ins"]
    );
    assert!(events[1].1.contains("127.0.0.1"));
}

#[tokio::test]
async fn se_ven_y_se_cierran_las_sesiones() {
    let app = app_with_password().await;
    let firefox = "Mozilla/5.0 (Android 16; Mobile; rv:146.0) Gecko/146.0 Firefox/146.0";
    assert_eq!(login(&app, &[("user-agent", firefox)], PASSWORD).await.status(), StatusCode::OK);
    test_session(&app.db).await;
    let (cookie, csrf) = test_session(&app.db).await;
    let call = async |method: &str, path: &str| {
        let req = Request::builder().method(method).uri(format!("/api/v1{path}"));
        let req = req.header("cookie", &cookie).header(CSRF_HEADER, &csrf).body(Body::empty()).unwrap();
        app.router.clone().oneshot(req).await.unwrap()
    };
    let list = async || json_body::<Security>(call("GET", "/security").await).await.sessions;
    let sessions = list().await;
    assert_eq!((sessions.len(), sessions.iter().filter(|s| s.current).count()), (3, 1));
    let phone = sessions.iter().find(|s| s.browser.as_deref() == Some("Firefox on Android")).unwrap();
    assert_eq!(phone.address.as_deref(), Some("127.0.0.1"));
    assert_eq!(call("DELETE", &format!("/sessions/{}", phone.id)).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(call("DELETE", &format!("/sessions/{}", phone.id)).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(list().await.len(), 2);
    assert_eq!(call("DELETE", "/sessions").await.status(), StatusCode::NO_CONTENT);
    assert!(list().await.iter().all(|s| s.current));
}

/// Un gestor de contraseñas con una clave de acceso.
struct Vault {
    key: ring::signature::EcdsaKeyPair,
    site: &'static str,
    flags: u8,
    counter: u32,
}

const SITE: &str = "casa.example.com";
const ORIGIN: &str = "https://casa.example.com";

impl Vault {
    fn new() -> Self {
        let (kind, rng) = (&ring::signature::ECDSA_P256_SHA256_ASN1_SIGNING, ring::rand::SystemRandom::new());
        let pkcs8 = ring::signature::EcdsaKeyPair::generate_pkcs8(kind, &rng).unwrap();
        let key = ring::signature::EcdsaKeyPair::from_pkcs8(kind, pkcs8.as_ref(), &rng).unwrap();
        Self { key, site: SITE, flags: 1 | 4, counter: 0 }
    }

    fn client(kind: &str, challenge: &str, origin: &str) -> String {
        json!({"type": kind, "challenge": challenge, "origin": origin, "crossOrigin": false}).to_string()
    }

    fn data(&self, flags: u8) -> Vec<u8> {
        [&Sha256::digest(self.site)[..], &[self.flags | flags], &self.counter.to_be_bytes()].concat()
    }

    fn create(&self, challenge: &str, origin: &str) -> Value {
        use ring::signature::KeyPair;
        let prefix = [
            0x30, 0x59, 0x30, 0x13, 6, 7, 0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1, 6, 8, 0x2a, 0x86, 0x48, 0xce,
            0x3d, 3, 1, 7, 3, 0x42, 0,
        ];
        let data = [&self.data(64)[..], &[0; 16], &[0, 4], b"id-1"].concat();
        json!({
            "id": encode("id-1"),
            "client_data": encode(Self::client("webauthn.create", challenge, origin)),
            "authenticator_data": encode(data),
            "public_key": encode([&prefix, self.key.public_key().as_ref()].concat()),
            "algorithm": -7,
        })
    }

    fn sign(&self, challenge: &str, origin: &str) -> Value {
        let (client, data) = (Self::client("webauthn.get", challenge, origin), self.data(0));
        let message = [&data[..], &Sha256::digest(&client)].concat();
        let signature = self.key.sign(&ring::rand::SystemRandom::new(), &message).unwrap();
        json!({
            "id": encode("id-1"),
            "client_data": encode(client),
            "authenticator_data": encode(data),
            "signature": encode(signature),
        })
    }
}

fn encode(bytes: impl AsRef<[u8]>) -> String {
    BASE64_URL_SAFE_NO_PAD.encode(bytes)
}

fn passkey_challenge() -> String {
    passkeys::challenge(Purpose::SignIn).unwrap()
}

/// Con la contraseña puesta, una sesión abierta y una clave de acceso guardada.
async fn app_with_passkey() -> (TestApp, Vault, String, String) {
    let app = app_with_password().await;
    let (cookie, csrf) = test_session(&app.db).await;
    let vault = Vault::new();
    let headers = [("cookie", &*cookie), (CSRF_HEADER, &*csrf), ("host", SITE), ("origin", ORIGIN)];
    let post = async |path, body| post_from(&app, [127, 0, 0, 1], path, &headers, body).await;
    let res = post("/passkeys/new", json!({"password": "otra cosa"})).await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let res = post("/passkeys/new", json!({"password": PASSWORD})).await;
    let start: PasskeyChallenge = json_body(res).await;
    // Un reto de entrar no vale para añadir, ni otra página.
    for new in [
        vault.create(&passkey_challenge(), ORIGIN),
        vault.create(&start.challenge, "https://otra.example.com"),
        Vault { site: "otra.example.com", ..Vault::new() }.create(&start.challenge, ORIGIN),
    ] {
        assert_eq!(post("/passkeys", new).await.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
    let res = post("/passkeys/new", json!({"password": PASSWORD})).await;
    let start: PasskeyChallenge = json_body(res).await;
    assert_eq!(post("/passkeys", vault.create(&start.challenge, ORIGIN)).await.status(), StatusCode::CREATED);
    (app, vault, cookie, csrf)
}

async fn enter(app: &TestApp, proof: Value) -> StatusCode {
    let headers = [("host", SITE), ("origin", ORIGIN)];
    post_from(app, [127, 0, 0, 1], "/login/passkey", &headers, proof).await.status()
}

#[tokio::test]
async fn se_entra_con_una_clave_de_acceso() {
    let (app, vault, ..) = app_with_passkey().await;
    // Con la verificación en dos pasos no pide nada más.
    let secret = two_step::new_secret().unwrap();
    two_step::turn_on(&app.db, &secret, &two_step::current_code(&secret, 0)).await.unwrap().unwrap();

    let proof = vault.sign(&passkey_challenge(), ORIGIN);
    assert_eq!(enter(&app, proof.clone()).await, StatusCode::OK);
    assert_eq!(enter(&app, proof).await, StatusCode::UNAUTHORIZED, "la misma firma no vale dos veces");

    let other_site = vault.sign(&passkey_challenge(), "https://otra.example.com");
    assert_eq!(enter(&app, other_site).await, StatusCode::UNAUTHORIZED);
    assert_eq!(enter(&app, Vault::new().sign(&passkey_challenge(), ORIGIN)).await, StatusCode::UNAUTHORIZED);
    let mut changed = vault.sign(&passkey_challenge(), ORIGIN);
    changed["authenticator_data"] = json!(encode(Vault { counter: 9, ..Vault::new() }.data(0)));
    assert_eq!(enter(&app, changed).await, StatusCode::UNAUTHORIZED);
    let unknown = Vault { flags: 1, ..vault };
    let without_check = unknown.sign(&passkey_challenge(), ORIGIN);
    assert_eq!(enter(&app, without_check).await, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn el_contador_de_una_clave_no_va_hacia_atras() {
    let (app, mut vault, ..) = app_with_passkey().await;
    for (counter, status) in [(5, 200), (5, 401), (4, 401), (0, 401), (6, 200)] {
        vault.counter = counter;
        assert_eq!(enter(&app, vault.sign(&passkey_challenge(), ORIGIN)).await.as_u16(), status, "{counter}");
    }
}

#[tokio::test]
async fn la_clave_de_acceso_solo_se_ofrece_en_su_dominio_y_se_puede_quitar() {
    let (app, vault, cookie, csrf) = app_with_passkey().await;
    let offered = async |host: &str| {
        let req = Request::get("/api/v1/session").header("host", host).body(Body::empty()).unwrap();
        json_body::<Session>(app.router.clone().oneshot(req).await.unwrap()).await.passkeys
    };
    assert!(offered(SITE).await && offered("casa.example.com:443").await);
    assert!(!offered("192.168.1.2:8080").await);

    let id = encode("id-1");
    let mut req = Request::delete(format!("/api/v1/passkeys/{id}"))
        .header("cookie", &cookie)
        .header(CSRF_HEADER, &csrf)
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 40000))));
    assert_eq!(app.router.clone().oneshot(req).await.unwrap().status(), StatusCode::NO_CONTENT);
    assert_eq!(enter(&app, vault.sign(&passkey_challenge(), ORIGIN)).await, StatusCode::UNAUTHORIZED);
    assert!(!offered(SITE).await);
}
