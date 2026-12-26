//! Cabeceras de seguridad y de caché de todas las respuestas.
use std::{fs, path::Path};

use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::Response,
};
use base64::{Engine, prelude::BASE64_STANDARD};
use sha2::{Digest, Sha256};

/// Los hashes de la CSP se calculan aquí, una sola vez. Si `index.html` cambia después, hay que
/// reiniciar el servicio (`scripts/deploy.sh` ya lo hace): si no, el navegador bloquea el script
/// de arranque, la página queda en blanco y el motivo solo se ve en su consola.
pub fn apply(router: Router, web_dir: &Path) -> Router {
    let index = web_dir.join("index.html");
    let html = fs::read_to_string(&index).unwrap_or_else(|err| {
        eprintln!("can't read {}: {err}", index.display());
        String::new()
    });
    router.layer(middleware::from_fn_with_state(security_headers(&html), add_headers))
}

/// No se envía Cross-Origin-Opener-Policy: por `http://` en una IP (el cable USB) el navegador la
/// ignora y deja un error en la consola. Tampoco X-Frame-Options, que `frame-ancestors` sustituye.
fn security_headers(html: &str) -> HeaderMap {
    let csp = HeaderValue::try_from(content_security_policy(html)).expect("the CSP is ASCII");
    HeaderMap::from_iter([
        (header::CONTENT_SECURITY_POLICY, csp),
        (header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
        // Los servicios que se abren desde la web no reciben su dirección.
        (header::REFERRER_POLICY, HeaderValue::from_static("same-origin")),
        (
            HeaderName::from_static("permissions-policy"),
            HeaderValue::from_static("camera=(), microphone=(), geolocation=(), payment=(), usb=()"),
        ),
    ])
}

/// - `script-src`: Trunk arranca la web con un script en línea, que se autoriza por su hash.
/// - `style-src`: sin `'unsafe-inline'`. La web usa hojas de estilo y clases. `style:width=…` de
///   Leptos funciona porque pasa por el CSSOM; un atributo `style="…"` se bloquea.
/// - `img-src`: `data:` es para el icono vacío de la página.
/// - `connect-src`: el navegador comprueba con `fetch` si llega a la URL de cada servicio.
/// - `form-action`: los formularios se envían con `fetch`. Si uno se enviara sin querer por su
///   cuenta, la contraseña acabaría en la URL.
fn content_security_policy(html: &str) -> String {
    let hashes: String = inline_scripts(html)
        .map(|script| format!(" 'sha256-{}'", BASE64_STANDARD.encode(Sha256::digest(script))))
        .collect();
    format!(
        "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'{hashes}; style-src 'self'; \
         img-src 'self' data:; font-src 'self'; connect-src 'self' http: https:; manifest-src 'self'; \
         base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    )
}

/// Contenido exacto de cada `<script>` sin `src`. Basta para el HTML que genera Trunk.
fn inline_scripts(html: &str) -> impl Iterator<Item = &str> {
    html.split("<script").skip(1).filter_map(|rest| {
        let (attributes, rest) = rest.split_once('>')?;
        let (script, _) = rest.split_once("</script>")?;
        (!attributes.contains("src=")).then_some(script)
    })
}

async fn add_headers(State(security): State<HeaderMap>, req: Request, next: Next) -> Response {
    let path = req.uri().path();
    let api = path.starts_with("/api/");
    let asset = [".js", ".wasm", ".css"].iter().any(|ext| path.ends_with(ext));
    let mut res = next.run(req).await;
    let cache = if api {
        "no-store"
    } else if asset {
        asset_cache(&res)
    } else {
        "no-cache"
    };
    // La imagen de un servicio trae las suyas.
    for (name, value) in security {
        res.headers_mut().entry(name.expect("una por nombre")).or_insert(value);
    }
    res.headers_mut().entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static(cache));
    res
}

/// Trunk pone un hash en el nombre de JS, WASM y CSS: se pueden guardar siempre. Pero si el
/// archivo no existe se sirve `index.html` con un 200, y eso no debe quedarse guardado como si
/// fuera el archivo.
fn asset_cache(res: &Response) -> &'static str {
    let ok = res.status().is_success() || res.status() == StatusCode::NOT_MODIFIED;
    let html =
        res.headers().get(header::CONTENT_TYPE).is_some_and(|t| t.as_bytes().starts_with(b"text/html"));
    if ok && !html { "public, max-age=31536000, immutable" } else { "no-store" }
}

#[cfg(test)]
mod tests {
    use std::{env, process, sync::Arc};

    use axum::body::Body;
    use tower::ServiceExt;

    use super::*;
    use crate::{
        app::{self, AppState},
        db,
        system::Sampler,
    };

    const IMMUTABLE: &str = "public, max-age=31536000, immutable";

    async fn get(
        router: &Router,
        path: &str,
        extra: &[(HeaderName, HeaderValue)],
    ) -> (StatusCode, HeaderMap) {
        let mut req = Request::builder().uri(path).body(Body::empty()).unwrap();
        req.headers_mut().extend(extra.iter().cloned());
        let res = router.clone().oneshot(req).await.unwrap();
        (res.status(), res.headers().clone())
    }

    #[test]
    fn la_csp_lleva_el_hash_de_los_scripts_en_linea() {
        let csp = content_security_policy(
            "<script type=\"module\">\nhola\n</script><script src=\"/a.js\"></script><script>abc</script>",
        );
        // printf '\nhola\n' | openssl dgst -sha256 -binary | base64, y lo mismo con «abc».
        assert!(
            csp.contains(
                "script-src 'self' 'wasm-unsafe-eval' \
                 'sha256-rEkviNKalBQdUMPOGRhi+QyGJale+gyXNTbShmubFnw=' \
                 'sha256-ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=';"
            ),
            "{csp}"
        );
    }

    #[tokio::test]
    async fn cada_respuesta_lleva_su_cache_y_las_cabeceras_de_seguridad() {
        let dir = env::temp_dir().join(format!("dashboard-headers-{}", process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("index.html"), "<script>abc</script>").unwrap();
        fs::write(dir.join("web-0123.js"), "export {}").unwrap();
        let db = db::memory().await;
        let memory = Arc::new(crate::memory::Memory::new(0));
        let state = AppState::new(db.clone(), db, memory, Arc::new(Sampler::new("/".into())));
        let router = app::router(state, &dir);

        for (path, status, cache) in [
            ("/", 200, "no-cache"),
            ("/index.html", 200, "no-cache"),
            ("/hosts", 200, "no-cache"),
            ("/web-0123.js", 200, IMMUTABLE),
            ("/web-viejo.js", 200, "no-store"),
            ("/healthz", 200, "no-cache"),
            ("/api/v1/overview", 401, "no-store"),
            ("/api/v1/nada.js", 404, "no-store"),
        ] {
            let (code, headers) = get(&router, path, &[]).await;
            assert_eq!(code, status, "{path}");
            assert_eq!(headers[header::CACHE_CONTROL], cache, "{path}");
            assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff", "{path}");
            assert_eq!(headers[header::REFERRER_POLICY], "same-origin", "{path}");
            assert!(headers.contains_key("permissions-policy"), "{path}");
            let csp = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
            assert!(csp.contains("'sha256-ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0='"), "{path}");
        }

        // Un 304 no debe quitarle al archivo guardado su caché permanente.
        let etag = get(&router, "/web-0123.js", &[]).await.1[header::ETAG].clone();
        let (code, headers) = get(&router, "/web-0123.js", &[(header::IF_NONE_MATCH, etag)]).await;
        assert_eq!(
            (code, &headers[header::CACHE_CONTROL]),
            (StatusCode::NOT_MODIFIED, &IMMUTABLE.parse().unwrap())
        );

        fs::remove_dir_all(&dir).unwrap();
    }
}
