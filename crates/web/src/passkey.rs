//! Claves de acceso: lo que hay que hablar con el navegador, que se lo pregunta al gestor de contraseñas.
use std::net::Ipv4Addr;

use js_sys::{Array, Function, JsString, Object, Reflect, Uint8Array};
use leptos::prelude::*;
use siurell_shared::{NewPasskey, PasskeyChallenge, PasskeyProof};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{AbortSignal, CredentialCreationOptions, CredentialRequestOptions, DomException};

/// Solo con https y un nombre: en una dirección IP el navegador no las deja usar.
pub fn supported() -> bool {
    let host = location().hostname().unwrap_or_default();
    let named = host.parse::<Ipv4Addr>().is_err() && !host.starts_with('[');
    let known = Reflect::has(&window(), &"PublicKeyCredential".into()).unwrap_or(false);
    window().is_secure_context() && named && known
}

/// Crea una. Tiene que venir de un clic.
pub async fn create(start: &PasskeyChallenge) -> Result<NewPasskey, String> {
    let kind = |algorithm: i32| object(&[("type", "public-key".into()), ("alg", algorithm.into())]);
    // Siempre el mismo: al volver a instalar Siurell, la clave nueva sustituye a la vieja en el gestor.
    let user = object(&[
        ("id", Uint8Array::from(&b"siurell"[..]).into()),
        ("name", "admin".into()),
        ("displayName", "Siurell".into()),
    ]);
    let choice = object(&[
        ("residentKey", "required".into()),
        ("requireResidentKey", true.into()),
        ("userVerification", "required".into()),
    ]);
    let options = object(&[
        ("challenge", bytes(&start.challenge)?),
        ("rp", object(&[("name", "Siurell".into())])),
        ("user", user),
        ("pubKeyCredParams", [-7, -8, -257].map(kind).iter().collect::<Array>().into()),
        ("authenticatorSelection", choice),
        ("excludeCredentials", start.known.iter().map(|id| known(id)).collect::<Result<Array, _>>()?.into()),
        ("attestation", "none".into()),
    ]);
    let options = object(&[("publicKey", options)]).unchecked_into::<CredentialCreationOptions>();
    let made = window().navigator().credentials().create_with_options(&options);
    let made = JsFuture::from(made.map_err(|err| explain(&err))?).await.map_err(|err| explain(&err))?;
    let answer = field(&made, "response")?;
    let old = || "This browser is too old to add passkeys.".to_string();
    Ok(NewPasskey {
        id: text(&field(&made, "rawId")?)?,
        client_data: text(&field(&answer, "clientDataJSON")?)?,
        authenticator_data: text(&call(&answer, "getAuthenticatorData").ok_or_else(old)?)?,
        public_key: text(&call(&answer, "getPublicKey").ok_or_else(old)?)?,
        algorithm: call(&answer, "getPublicKeyAlgorithm").and_then(|n| n.as_f64()).ok_or_else(old)? as i32,
    })
}

/// Firma con la que elija la persona. `stop` retira la pregunta.
pub async fn sign(start: &PasskeyChallenge, stop: &AbortSignal) -> Result<PasskeyProof, String> {
    let options = object(&[("challenge", bytes(&start.challenge)?), ("userVerification", "required".into())]);
    let options = object(&[("publicKey", options), ("signal", stop.into())]);
    let options = options.unchecked_into::<CredentialRequestOptions>();
    let found = window().navigator().credentials().get_with_options(&options);
    let found = JsFuture::from(found.map_err(|err| explain(&err))?).await.map_err(|err| explain(&err))?;
    let answer = field(&found, "response")?;
    Ok(PasskeyProof {
        id: text(&field(&found, "rawId")?)?,
        client_data: text(&field(&answer, "clientDataJSON")?)?,
        authenticator_data: text(&field(&answer, "authenticatorData")?)?,
        signature: text(&field(&answer, "signature")?)?,
    })
}

fn explain(err: &JsValue) -> String {
    let name = err.dyn_ref::<DomException>().map(DomException::name);
    let name = name.or_else(|| Reflect::get(err, &"name".into()).ok()?.as_string()).unwrap_or_default();
    match name.as_str() {
        "InvalidStateError" => "There's already a passkey for Siurell there.",
        "NotAllowedError" | "AbortError" => "It was cancelled, or there is no passkey for this address.",
        "SecurityError" => "The browser doesn't allow passkeys at this address.",
        _ => "The browser couldn't use a passkey. Try again.",
    }
    .into()
}

fn object(fields: &[(&str, JsValue)]) -> JsValue {
    let object = Object::new();
    for (name, value) in fields {
        drop(Reflect::set(&object, &(*name).into(), value));
    }
    object.into()
}

fn known(id: &str) -> Result<JsValue, String> {
    Ok(object(&[("type", "public-key".into()), ("id", bytes(id)?)]))
}

fn field(object: &JsValue, name: &str) -> Result<JsValue, String> {
    let value =
        Reflect::get(object, &name.into()).ok().filter(|value| !value.is_undefined() && !value.is_null());
    value.ok_or_else(|| "The browser didn't return a passkey. Try again.".into())
}

fn call(object: &JsValue, method: &str) -> Option<JsValue> {
    let method = Reflect::get(object, &method.into()).ok()?.dyn_into::<Function>().ok()?;
    method.call0(object).ok().filter(|value| !value.is_undefined() && !value.is_null())
}

/// De base64url a bytes.
fn bytes(text: &str) -> Result<JsValue, String> {
    let plain = text.replace('-', "+").replace('_', "/");
    let decoded = window().atob(&plain).map_err(|_| "The server sent something unexpected.".to_string())?;
    // `atob` da un carácter por byte.
    let bytes: Vec<u8> = JsString::from(decoded).iter().map(|unit| unit as u8).collect();
    Ok(Uint8Array::from(&bytes[..]).into())
}

/// De un `ArrayBuffer`, o un trozo de uno, a base64url.
fn text(buffer: &JsValue) -> Result<String, String> {
    let binary: String = Uint8Array::new(buffer).to_vec().into_iter().map(char::from).collect();
    let text =
        window().btoa(&binary).map_err(|_| "The browser returned something unexpected.".to_string())?;
    Ok(text.replace('+', "-").replace('/', "_").trim_end_matches('=').into())
}
