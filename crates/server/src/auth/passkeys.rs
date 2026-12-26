//! Claves de acceso (WebAuthn): entrar con una firma que hace el móvil, el ordenador o el gestor de contraseñas.
//!
//! No se pide que el fabricante certifique el dispositivo, así que no hace falta leer CBOR: el navegador ya da la
//! clave pública en DER.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use ring::{hmac, rand::SystemRandom, signature};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use siurell_shared::{NewPasskey, Passkey, PasskeyProof};

use crate::{
    db::Db,
    error::{ApiError, ApiResult},
};

/// Lo que se tarda en desbloquear el gestor, con margen.
const LASTS: Duration = Duration::from_secs(5 * 60);
const MAX_PASSKEYS: i64 = 20;
const MAX_ID: usize = 1400;
const MAX_KEY: usize = 1100;

/// Para qué se ha dado un reto. Uno no vale para lo otro.
#[derive(Clone, Copy)]
pub enum Purpose<'a> {
    SignIn,
    /// Añadir una clave, y en qué sesión se ha comprobado la contraseña.
    Add(&'a str),
}

impl Purpose<'_> {
    fn text(self) -> String {
        match self {
            Self::SignIn => "sign-in".into(),
            Self::Add(session) => format!("add {session}"),
        }
    }
}

/// Firma los retos. Cambia al arrancar.
static KEY: LazyLock<hmac::Key> = LazyLock::new(|| {
    hmac::Key::generate(hmac::HMAC_SHA256, &SystemRandom::new()).expect("el sistema da números al azar")
});
/// Los retos ya gastados que aún no han caducado.
static SPENT: LazyLock<Mutex<HashMap<[u8; 48], u64>>> = LazyLock::new(Mutex::default);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// Lleva dentro cuándo caduca y su firma: nadie puede llenar la memoria pidiendo retos.
pub fn challenge(purpose: Purpose) -> ApiResult<String> {
    challenge_until(purpose, now() + LASTS.as_secs())
}

fn challenge_until(purpose: Purpose, until: u64) -> ApiResult<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes[8..]).map_err(ApiError::internal)?;
    bytes[..8].copy_from_slice(&until.to_be_bytes());
    let mut all = bytes.to_vec();
    all.extend_from_slice(hmac::sign(&KEY, &signed(purpose, &bytes)).as_ref());
    Ok(BASE64_URL_SAFE_NO_PAD.encode(all))
}

fn signed(purpose: Purpose, bytes: &[u8]) -> Vec<u8> {
    [bytes, purpose.text().as_bytes()].concat()
}

/// Lo gasta. `false`: caducado, usado o de otra cosa.
fn spend(purpose: Purpose, challenge: &[u8]) -> bool {
    let Ok(all) = <[u8; 48]>::try_from(challenge) else { return false };
    let (bytes, mac) = all.split_at(16);
    let until = u64::from_be_bytes(bytes[..8].try_into().unwrap_or_default());
    let now = now();
    if until <= now || hmac::verify(&KEY, &signed(purpose, bytes), mac).is_err() {
        return false;
    }
    let mut spent = SPENT.lock().unwrap();
    spent.retain(|_, until| *until > now);
    spent.insert(all, until).is_none()
}

/// Lo que el navegador ha firmado, del que se saca en qué página estaba.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientData {
    r#type: String,
    challenge: String,
    origin: String,
    #[serde(default)]
    cross_origin: bool,
}

/// Los datos del autenticador: de qué dominio es, qué ha comprobado y su contador.
struct AuthData<'a> {
    site: &'a [u8],
    flags: u8,
    counter: u32,
    rest: &'a [u8],
}

const PRESENT: u8 = 1;
/// Ha comprobado quién es: huella, cara, PIN o contraseña del gestor.
const VERIFIED: u8 = 4;
const HAS_KEY: u8 = 64;

impl<'a> AuthData<'a> {
    fn read(data: &'a [u8]) -> Option<Self> {
        let (site, rest) = data.split_at_checked(32)?;
        let (head, rest) = rest.split_at_checked(5)?;
        let counter = u32::from_be_bytes(head[1..].try_into().ok()?);
        Some(Self { site, flags: head[0], counter, rest })
    }

    fn has(&self, flags: u8) -> bool {
        self.flags & flags == flags
    }

    /// Qué gestor la guarda (AAGUID) y su identificador.
    fn credential(&self) -> Option<(&'a [u8], &'a [u8])> {
        let (maker, rest) = self.rest.split_at_checked(16)?;
        let (length, rest) = rest.split_at_checked(2)?;
        let length = usize::from(u16::from_be_bytes(length.try_into().ok()?));
        Some((maker, rest.get(..length)?))
    }
}

/// `https://casa.example.com:8443` → `casa.example.com`. El navegador solo deja hacerlo por https o en el propio equipo.
fn site_of(origin: &str) -> Option<String> {
    let url = url::Url::parse(origin).ok()?;
    let host = url.domain()?;
    (url.scheme() == "https" || host == "localhost").then(|| host.to_owned())
}

fn bytes(text: &str) -> ApiResult<Vec<u8>> {
    // Hay gestores que lo mandan con relleno.
    let bytes = BASE64_URL_SAFE_NO_PAD.decode(text.trim_end_matches('='));
    bytes.map_err(|_| ApiError::validation("The passkey isn't well formed."))
}

/// Comprueba en qué página se ha hecho y que el reto sea nuestro. Devuelve el dominio.
fn check_client(raw: &[u8], kind: &str, purpose: Purpose, origin: Option<&str>) -> Option<String> {
    let data: ClientData = serde_json::from_slice(raw).ok()?;
    let same = data.r#type == kind && !data.cross_origin && origin.is_none_or(|origin| origin == data.origin);
    let site = site_of(&data.origin).filter(|_| same)?;
    let challenge = BASE64_URL_SAFE_NO_PAD.decode(data.challenge.trim_end_matches('=')).ok()?;
    spend(purpose, &challenge).then_some(site)
}

/// Guarda una clave nueva. `origin` es la cabecera de la petición, ya comprobada. Devuelve su nombre.
pub async fn add(
    db: &Db,
    new: &NewPasskey,
    session: &str,
    origin: Option<&str>,
    browser: &str,
) -> ApiResult<String> {
    let bad = || ApiError::validation("That passkey couldn't be checked. Try again.");
    let (client, auth, key) =
        (bytes(&new.client_data)?, bytes(&new.authenticator_data)?, bytes(&new.public_key)?);
    let site = check_client(&client, "webauthn.create", Purpose::Add(session), origin).ok_or_else(bad)?;
    let auth = AuthData::read(&auth).ok_or_else(bad)?;
    let (maker, id) = auth.credential().ok_or_else(bad)?;
    if auth.site != Sha256::digest(&site).as_slice() || !auth.has(PRESENT | HAS_KEY) || id.is_empty() {
        return Err(bad());
    }
    if !auth.has(VERIFIED) {
        return Err(not_verified());
    }
    let id = BASE64_URL_SAFE_NO_PAD.encode(id);
    if id != new.id.trim_end_matches('=') || id.len() > MAX_ID || key.len() > MAX_KEY {
        return Err(bad());
    }
    if raw_key(new.algorithm, &key).is_none() {
        return Err(ApiError::validation("That passkey uses a kind of key Siurell doesn't know."));
    }
    let name = maker_name(maker).unwrap_or(browser);
    let saved = sqlx::query(
        "INSERT INTO passkeys (credential_id, public_key, algorithm, site, name, counter)
         SELECT ?, ?, ?, ?, ?, ? WHERE (SELECT count(*) FROM passkeys) < ? ON CONFLICT DO NOTHING",
    )
    .bind(&id)
    .bind(&key)
    .bind(new.algorithm)
    .bind(&site)
    .bind(name)
    .bind(auth.counter)
    .bind(MAX_PASSKEYS)
    .execute(db)
    .await?;
    if saved.rows_affected() == 0 {
        return Err(ApiError::conflict("That passkey is already here, or there are too many."));
    }
    Ok(name.into())
}

fn not_verified() -> ApiError {
    ApiError::validation(
        "The passkey has to check it's you, with a fingerprint, a PIN or your password manager's password.",
    )
}

/// Comprueba la firma de quien quiere entrar. Devuelve el nombre de la clave.
pub async fn check(db: &Db, proof: &PasskeyProof, origin: Option<&str>) -> ApiResult<String> {
    let wrong = || {
        let message = "That passkey isn't valid here. If you removed it from Siurell, delete it from your password \
                       manager too.";
        ApiError::new(axum::http::StatusCode::UNAUTHORIZED, "invalid_passkey", message)
    };
    let (client, data) = (bytes(&proof.client_data)?, bytes(&proof.authenticator_data)?);
    let site = check_client(&client, "webauthn.get", Purpose::SignIn, origin).ok_or_else(wrong)?;
    let auth = AuthData::read(&data).ok_or_else(wrong)?;
    let id = proof.id.trim_end_matches('=');
    let row: Option<(Vec<u8>, i32, String)> = sqlx::query_as(
        "SELECT public_key, algorithm, name FROM passkeys WHERE credential_id = ? AND site = ?",
    )
    .bind(id)
    .bind(&site)
    .fetch_optional(db)
    .await?;
    let (key, algorithm, name) = row.ok_or_else(wrong)?;
    let message = [&data[..], &Sha256::digest(&client)].concat();
    let valid = auth.site == Sha256::digest(&site).as_slice()
        && auth.has(PRESENT)
        && verify(algorithm, &key, &message, &bytes(&proof.signature)?);
    if !valid {
        return Err(wrong());
    }
    if !auth.has(VERIFIED) {
        return Err(not_verified());
    }
    // Los gestores que la sincronizan no cuentan: mandan siempre 0.
    let used = sqlx::query(
        "UPDATE passkeys SET counter = ?1, used_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
         WHERE credential_id = ?2 AND (counter < ?1 OR (counter = 0 AND ?1 = 0))",
    )
    .bind(auth.counter)
    .bind(id)
    .execute(db)
    .await?;
    if used.rows_affected() == 0 { Err(wrong()) } else { Ok(name) }
}

fn verify(algorithm: i32, key: &[u8], message: &[u8], sign: &[u8]) -> bool {
    let Some(raw) = raw_key(algorithm, key) else { return false };
    let how: &dyn signature::VerificationAlgorithm = match algorithm {
        ES256 => &signature::ECDSA_P256_SHA256_ASN1,
        ED25519 => &signature::ED25519,
        _ => &signature::RSA_PKCS1_2048_8192_SHA256,
    };
    signature::UnparsedPublicKey::new(how, raw).verify(message, sign).is_ok()
}

/// Los números de COSE. Con estos basta: son los que piden los navegadores a los gestores.
const ES256: i32 = -7;
const ED25519: i32 = -8;
const RS256: i32 = -257;

/// La clave sin su envoltorio DER, que es como la quiere `ring`. Solo del tipo que dice ser.
fn raw_key(algorithm: i32, der: &[u8]) -> Option<&[u8]> {
    let kind: &[u8] = match algorithm {
        // ecPublicKey, prime256v1
        ES256 => &[6, 7, 0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1, 6, 8, 0x2a, 0x86, 0x48, 0xce, 0x3d, 3, 1, 7],
        ED25519 => &[6, 3, 0x2b, 0x65, 0x70],
        // rsaEncryption, sin parámetros
        RS256 => &[6, 9, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 1, 5, 0],
        _ => return None,
    };
    let (whole, end) = der_value(0x30, der)?;
    let (found, rest) = der_value(0x30, whole)?;
    let (key, last) = der_value(3, rest)?;
    let raw = key.strip_prefix(&[0])?;
    let size = match algorithm {
        ES256 => raw.len() == 65 && raw[0] == 4,
        ED25519 => raw.len() == 32,
        _ => raw.len() >= 256,
    };
    (found == kind && end.is_empty() && last.is_empty() && size).then_some(raw)
}

/// El contenido de un elemento DER con esa etiqueta, y lo que viene detrás.
fn der_value(tag: u8, der: &[u8]) -> Option<(&[u8], &[u8])> {
    let (first, rest) = der.split_first()?;
    let (length, rest) = rest.split_first()?;
    let (length, rest) = match length {
        0..=0x7f => (usize::from(*length), rest),
        0x81 | 0x82 => {
            let (size, rest) = rest.split_at_checked(usize::from(length & 3))?;
            (size.iter().fold(0, |n, byte| n << 8 | usize::from(*byte)), rest)
        }
        _ => return None,
    };
    (*first == tag).then(|| rest.split_at_checked(length)).flatten()
}

pub async fn list(db: &Db) -> ApiResult<Vec<Passkey>> {
    type Row = (String, String, String, String, Option<String>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT credential_id, name, site, created_at, used_at FROM passkeys ORDER BY created_at, credential_id",
    )
    .fetch_all(db)
    .await?;
    let passkey = |(id, name, site, created_at, used_at)| Passkey { id, name, site, created_at, used_at };
    Ok(rows.into_iter().map(passkey).collect())
}

pub async fn remove(db: &Db, id: &str) -> ApiResult<()> {
    let sql = "DELETE FROM passkeys WHERE credential_id = ?";
    if sqlx::query(sql).bind(id).execute(db).await?.rows_affected() == 0 {
        return Err(ApiError::not_found("That passkey is already removed."));
    }
    Ok(())
}

/// Si hay alguna que valga en la dirección por la que se ha entrado.
pub async fn any_for(db: &Db, hosts: &[&str]) -> ApiResult<bool> {
    let sites = list(db).await?;
    // Sin el puerto: `localhost:8080`.
    let site = |host: &str| host.split(':').next().unwrap_or_default().to_ascii_lowercase();
    Ok(sites.iter().any(|passkey| hosts.iter().any(|host| site(host) == passkey.site)))
}

/// Dónde se guarda, según su AAGUID: https://github.com/passkeydeveloper/passkey-authenticator-aaguids
fn maker_name(id: &[u8]) -> Option<&'static str> {
    let hex: String = id.iter().map(|byte| format!("{byte:02x}")).collect();
    Some(match hex.as_str() {
        "d548826e79b4db40a3d811116f7e8349" => "Bitwarden",
        "bada5566a7aa401fbd9645619a55120d" => "1Password",
        "50726f746f6e5061737350726f746f6e" => "Proton Pass",
        "ea9b8d664d011d213ce4b6b48cb575d4" => "Google Password Manager",
        "adce000235bcc60a648b0b25f1f05503" => "Chrome on Mac",
        "fbfc3007154e4ecc8c0b6e020557d7bd" | "dd4ec289e01d41c9bb8970fa845d4bf2" => "Apple Passwords",
        "08987058cadc4b81b6e130de50dcbe96"
        | "9ddd1817af5a4672a2b93e3dd95000a9"
        | "6028b017b1d44c02b4b3afcdafc96bb2" => "Windows Hello",
        "d345266801fd4c12926c83a4204853aa" => "Microsoft Password Manager",
        "fdb141b25d84443e8a354698c205a502" => "KeePassXC",
        "eaecdef21c3156348639f1cbd9c00a08" => "KeePassDX",
        "531126d6e717415c93203d9aa6981239" => "Dashlane",
        "b84e404815dc4dd08640f4f60813c8af" => "NordPass",
        "f38095407f1449c1a8b38f813b225541" => "Enpass",
        "53414d53554e47000000000000000000" => "Samsung Pass",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn der(tag: u8, content: &[u8]) -> Vec<u8> {
        let size = content.len();
        let length = if size < 128 { vec![size as u8] } else { vec![0x82, (size >> 8) as u8, size as u8] };
        [&[tag][..], &length, content].concat()
    }

    #[test]
    fn saca_la_clave_de_su_envoltorio() {
        const RSA: &[u8] = &[6, 9, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 1, 5, 0];
        let wrap =
            |kind: &[u8], key: &[u8]| der(0x30, &[der(0x30, kind), der(3, &[&[0], key].concat())].concat());
        let rsa = wrap(RSA, &[7; 270]);
        assert_eq!(raw_key(RS256, &rsa), Some(&[7; 270][..]));
        assert_eq!(raw_key(ES256, &rsa), None);
        assert_eq!(raw_key(-999, &rsa), None);
        assert_eq!(raw_key(RS256, &wrap(RSA, &[7; 128])), None, "demasiado corta");
        let ed = wrap(&[6, 3, 0x2b, 0x65, 0x70], &[9; 32]);
        assert_eq!(raw_key(ED25519, &ed), Some(&[9; 32][..]));
        for end in 0..ed.len() {
            assert_eq!(raw_key(ED25519, &ed[..end]), None);
        }
        assert_eq!(raw_key(ED25519, &[&ed[..], &[0]].concat()), None);
    }

    #[test]
    fn un_reto_vale_una_vez_y_para_una_cosa() {
        let get = |purpose| BASE64_URL_SAFE_NO_PAD.decode(challenge(purpose).unwrap()).unwrap();
        let sign_in = get(Purpose::SignIn);
        assert!(!spend(Purpose::Add("a"), &sign_in));
        assert!(spend(Purpose::SignIn, &sign_in));
        assert!(!spend(Purpose::SignIn, &sign_in));
        let add = get(Purpose::Add("a"));
        assert!(
            !spend(Purpose::Add("b"), &add)
                && !spend(Purpose::SignIn, &add)
                && spend(Purpose::Add("a"), &add)
        );
        let old = challenge_until(Purpose::SignIn, now() - 1).unwrap();
        assert!(!spend(Purpose::SignIn, &BASE64_URL_SAFE_NO_PAD.decode(old).unwrap()));
        let mut changed = get(Purpose::SignIn);
        changed[0] = 0xff;
        assert!(!spend(Purpose::SignIn, &changed) && !spend(Purpose::SignIn, &[]));
    }

    #[test]
    fn solo_https_o_el_propio_equipo() {
        assert_eq!(site_of("https://casa.example.com:8443").as_deref(), Some("casa.example.com"));
        assert_eq!(site_of("http://localhost:8080").as_deref(), Some("localhost"));
        for origin in ["http://casa.example.com", "https://192.168.1.2", "null", ""] {
            assert_eq!(site_of(origin), None, "{origin}");
        }
    }

    #[test]
    fn reconoce_bitwarden() {
        let id = 0xd548_826e_79b4_db40_a3d8_1111_6f7e_8349_u128.to_be_bytes();
        assert_eq!(maker_name(&id), Some("Bitwarden"));
        assert_eq!(maker_name(&[0; 16]), None);
    }
}
