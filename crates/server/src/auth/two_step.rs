//! Segundo paso al entrar: un código de una app de móvil (TOTP, RFC 6238) o uno de recuperación.
use std::time::{SystemTime, UNIX_EPOCH};

use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use subtle::ConstantTimeEq;

use super::sha256_hex;
use crate::{
    db::Db,
    error::{ApiError, ApiResult},
};

const SECRET_BYTES: usize = 20;
const PERIOD: u64 = 30;
const RECOVERY_CODES: usize = 8;
const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// En base32, como lo piden las apps.
pub fn new_secret() -> ApiResult<String> {
    random_base32::<SECRET_BYTES>()
}

fn random_base32<const N: usize>() -> ApiResult<String> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(ApiError::internal)?;
    Ok(encode(&bytes))
}

/// Los bytes van de cinco en cinco: nunca hace falta relleno.
fn encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(5) {
        let word = chunk.iter().fold(0u64, |word, byte| word << 8 | u64::from(*byte));
        for i in (0..8).rev() {
            out.push(ALPHABET[(word >> (5 * i) & 31) as usize].into());
        }
    }
    out
}

fn decode(text: &str) -> Option<Vec<u8>> {
    if text.len() != SECRET_BYTES / 5 * 8 {
        return None;
    }
    let mut out = Vec::new();
    for chunk in text.as_bytes().chunks(8) {
        let mut word = 0u64;
        for c in chunk {
            word = word << 5 | ALPHABET.iter().position(|a| a == c)? as u64;
        }
        out.extend_from_slice(&word.to_be_bytes()[3..]);
    }
    Some(out)
}

fn code_at(secret: &[u8], step: u64) -> String {
    let mut mac = Hmac::<Sha1>::new_from_slice(secret).expect("HMAC acepta cualquier longitud");
    mac.update(&step.to_be_bytes());
    let hash = mac.finalize().into_bytes();
    let at = usize::from(hash[19] & 15);
    let number = u32::from_be_bytes([hash[at] & 127, hash[at + 1], hash[at + 2], hash[at + 3]]);
    format!("{:06}", number % 1_000_000)
}

fn step_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() / PERIOD
}

/// El periodo al que corresponde el código: el actual, el anterior o el siguiente, por si un reloj va algo mal.
fn matching(secret: &str, code: &str, now: u64) -> Option<u64> {
    let secret = decode(secret)?;
    (now.saturating_sub(1)..=now + 1)
        .rfind(|step| bool::from(code_at(&secret, *step).as_bytes().ct_eq(code.as_bytes())))
}

/// Como se escribe: con espacios, guiones o minúsculas.
fn clean(code: &str) -> String {
    code.chars().filter(char::is_ascii_alphanumeric).take(64).collect::<String>().to_ascii_uppercase()
}

pub async fn active(db: &Db) -> ApiResult<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE totp_secret IS NOT NULL)")
        .fetch_one(db)
        .await?)
}

pub async fn codes_left(db: &Db) -> ApiResult<u32> {
    Ok(sqlx::query_scalar("SELECT count(*) FROM recovery_codes").fetch_one(db).await?)
}

/// Gasta el código. `false`: no vale, o ya se había usado.
pub async fn spend(db: &Db, code: &str) -> ApiResult<bool> {
    let code = clean(code);
    let secret: Option<String> =
        sqlx::query_scalar("SELECT totp_secret FROM users WHERE id = 1").fetch_optional(db).await?.flatten();
    let Some(secret) = secret else { return Ok(false) };
    let spent = match matching(&secret, &code, step_now()) {
        Some(step) => {
            sqlx::query(
                "UPDATE users SET totp_step = ?1 WHERE id = 1 AND totp_step < ?1 AND totp_secret = ?2",
            )
            .bind(step as i64)
            .bind(&secret)
            .execute(db)
            .await?
        }
        None => {
            sqlx::query("DELETE FROM recovery_codes WHERE code_hash = ?")
                .bind(sha256_hex(&code))
                .execute(db)
                .await?
        }
    };
    Ok(spent.rows_affected() == 1)
}

/// La enciende si el código sale de ese secreto. Devuelve los códigos de recuperación, que no se vuelven a ver.
pub async fn turn_on(db: &Db, secret: &str, code: &str) -> ApiResult<Option<Vec<String>>> {
    let Some(step) = matching(secret, &clean(code), step_now()) else { return Ok(None) };
    let codes = (0..RECOVERY_CODES).map(|_| random_base32::<10>()).collect::<ApiResult<Vec<_>>>()?;
    let mut tx = db.begin().await?;
    let sql = "UPDATE users SET totp_secret = ?, totp_step = ? WHERE id = 1 AND totp_secret IS NULL";
    if sqlx::query(sql).bind(secret).bind(step as i64).execute(&mut *tx).await?.rows_affected() == 0 {
        return Err(ApiError::conflict("Two-step sign-in is already on."));
    }
    sqlx::query("DELETE FROM recovery_codes").execute(&mut *tx).await?;
    for code in &codes {
        sqlx::query("INSERT INTO recovery_codes (code_hash) VALUES (?)")
            .bind(sha256_hex(code))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    let grouped = |code: &String| [&code[..4], &code[4..8], &code[8..12], &code[12..]].join("-");
    Ok(Some(codes.iter().map(grouped).collect()))
}

/// `siurell two-step-off`, y desde la web con la contraseña y un código.
pub async fn turn_off(db: &Db) -> ApiResult<()> {
    let mut tx = db.begin().await?;
    sqlx::query("UPDATE users SET totp_secret = NULL, totp_step = 0").execute(&mut *tx).await?;
    sqlx::query("DELETE FROM recovery_codes").execute(&mut *tx).await?;
    Ok(tx.commit().await?)
}

/// El código que toca ahora, para las pruebas.
#[cfg(test)]
pub fn current_code(secret: &str, ahead: u64) -> String {
    code_at(&decode(secret).unwrap(), step_now() + ahead)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los ejemplos del RFC 6238, con las seis últimas cifras.
    #[test]
    fn codigos_del_rfc() {
        let secret = b"12345678901234567890";
        for (time, code) in [(59, "287082"), (1_111_111_109, "081804"), (20_000_000_000, "353130")] {
            assert_eq!(code_at(secret, time / PERIOD), code);
        }
        let text = encode(secret);
        assert_eq!(text, "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
        assert_eq!(decode(&text).unwrap(), secret);
        assert_eq!(decode("corto"), None);
        assert_eq!(decode(&text.to_lowercase()), None);
    }

    #[test]
    fn admite_un_reloj_algo_desviado() {
        let secret = new_secret().unwrap();
        let code = |step| code_at(&decode(&secret).unwrap(), step);
        for step in [99, 100, 101] {
            assert_eq!(matching(&secret, &code(step), 100), Some(step));
        }
        assert_eq!(matching(&secret, "", 100), None);
        assert_eq!(matching("malo", "000000", 100), None);
    }
}
