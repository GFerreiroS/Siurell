//! Comprueba si ESTE navegador llega a cada servicio, y si este dispositivo está en la red Tailscale.
//!
//! Solo se sabe si la petición se completa, no qué respondió. Falla igual con el servicio apagado, con un
//! certificado que el navegador no acepta y con la cabecera `Cross-Origin-Resource-Policy: same-origin`.
//! El certificado propio es lo normal en casa: se reconoce porque un servidor https suele contestar también
//! (con un error) a una petición http en el mismo puerto. Basta con eso: solo interesa si contesta.
use std::{
    collections::{HashMap, HashSet, VecDeque},
    net::Ipv4Addr,
    time::Duration,
};

use futures::future::{Either, select};
use gloo_timers::future::sleep;
use leptos::{ev, prelude::*, task::spawn_local};
use siurell_shared::{Overview, Service, is_tailnet_host};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    AbortController, ReferrerPolicy, Request, RequestCache, RequestCredentials, RequestInit, RequestMode,
    RequestRedirect, Url, js_sys::Date,
};

use crate::store::{Store, use_store};

/// El cliente de Tailscale responde aquí en el propio dispositivo. Solo `/ok` sirve desde otra página: el
/// resto lleva `Cross-Origin-Resource-Policy`. En el móvil puede no responder aunque esté conectado.
const TAILSCALE_CLIENT: &str = "http://100.100.100.100/ok";
const TIMEOUT: Duration = Duration::from_secs(5);
const RETRY_DELAY: Duration = Duration::from_secs(2);
const PERIOD_MS: f64 = 60_000.0;
/// Cada cuánto se mira si toca repetir las comprobaciones.
const TICK: Duration = Duration::from_secs(5);
const MAX_PARALLEL: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// El servicio no tiene URL.
    NoUrl,
    Checking,
    Reachable,
    Unreachable,
    /// No se sabe. En https, puede estar apagado o tener un certificado sin aceptar. En los demás casos no
    /// se comprueba: el navegador no lo permite (URL http desde una página https) o está archivado.
    Unverifiable,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tailnet {
    #[default]
    Unknown,
    Connected,
    /// No se llega. No se puede saber si falta instalar Tailscale, está apagado o no hay permiso.
    Unreachable,
}

/// Se copia sin coste: solo contiene señales.
#[derive(Clone, Copy)]
pub struct Reachability {
    pub tailnet: RwSignal<Tailnet>,
    /// Hay comprobaciones en marcha.
    pub busy: RwSignal<bool>,
    store: Store,
    /// Una señal por URL: al cambiar un resultado solo se repinta ese servicio.
    results: StoredValue<HashMap<String, ArcRwSignal<Reach>>>,
    queue: StoredValue<Queue>,
    last_round: StoredValue<f64>,
}

#[derive(Default)]
struct Queue {
    waiting: VecDeque<String>,
    running: HashSet<String>,
}

impl Reachability {
    /// Crea el estado y arranca las comprobaciones periódicas de `store.overview`.
    pub fn start() -> Self {
        let reach = Self {
            tailnet: RwSignal::new(Tailnet::Unknown),
            busy: RwSignal::new(false),
            store: use_store(),
            results: StoredValue::default(),
            queue: StoredValue::default(),
            last_round: StoredValue::new(Date::now()),
        };

        // Al cargar y al cambiar una URL. Lo que ya tiene resultado espera a la siguiente ronda.
        Effect::new(move || {
            let urls = reach.store.overview.with(|o| o.as_ref().map(urls_to_check).unwrap_or_default());
            reach.results.update_value(|results| results.retain(|url, _| urls.contains(url)));
            reach
                .enqueue(urls.into_iter().filter(|url| reach.result(url).get_untracked() == Reach::Checking));
        });

        let opened_by_tailnet = is_tailnet_host(&location().hostname().unwrap_or_default());
        Effect::new(move || {
            let urls = reach.store.overview.with(|o| o.as_ref().map(tailnet_urls).unwrap_or_default());
            let results: Vec<_> = urls.iter().map(|url| reach.result(url).get()).collect();
            if let Some(tailnet) = judge_tailnet(opened_by_tailnet, &results)
                && reach.tailnet.get_untracked() != tailnet
            {
                reach.tailnet.set(tailnet);
            }
        });

        // Date y no performance.now(), que en algunos sistemas se para mientras el equipo está suspendido.
        let check_if_due = move || {
            if !document().hidden() && Date::now() - reach.last_round.get_value() >= PERIOD_MS {
                reach.check_all();
            }
        };
        let timer = set_interval_with_handle(check_if_due, TICK);
        let visible = window_event_listener(ev::visibilitychange, move |_| check_if_due());
        let online = window_event_listener(ev::online, move |_| reach.check_all());
        on_cleanup(move || {
            if let Ok(timer) = timer {
                timer.clear();
            }
            visible.remove();
            online.remove();
        });
        reach
    }

    /// Reactivo.
    pub fn of(self, service: &Service) -> Reach {
        match &service.url {
            None => Reach::NoUrl,
            Some(_) if service.archived => Reach::Unverifiable,
            Some(url) => self.result(url).get(),
        }
    }

    /// Reactivo. Una frase que explica el resultado y qué hacer.
    pub fn explain(self, service: &Service) -> String {
        explain(service, self.of(service), self.tailnet.get())
    }

    /// Comprueba ahora todos los servicios.
    pub fn check_all(self) {
        self.last_round.set_value(Date::now());
        self.enqueue(
            self.store.overview.with_untracked(|o| o.as_ref().map(urls_to_check).unwrap_or_default()),
        );
    }

    fn result(self, url: &str) -> ArcRwSignal<Reach> {
        self.results
            .try_update_value(|results| {
                results.entry(url.to_owned()).or_insert_with(|| ArcRwSignal::new(Reach::Checking)).clone()
            })
            .unwrap_or_else(|| ArcRwSignal::new(Reach::Checking))
    }

    fn enqueue(self, urls: impl IntoIterator<Item = String>) {
        self.queue.update_value(|queue| {
            for url in urls {
                if !queue.running.contains(&url) && !queue.waiting.contains(&url) {
                    queue.waiting.push_back(url);
                }
            }
        });
        self.run_queue();
    }

    /// Al desmontar desaparece la cola y no empieza ninguna más.
    fn run_queue(self) {
        while let Some(url) = self.queue.try_update_value(Queue::next).flatten() {
            spawn_local(async move {
                self.check(&url).await;
                self.queue.try_update_value(|queue| queue.running.remove(&url));
                self.run_queue();
            });
        }
        if let Some(busy) = self.queue.try_with_value(|queue| !queue.running.is_empty())
            && self.busy.try_get_untracked().is_some_and(|old| old != busy)
        {
            self.busy.set(busy);
        }
    }

    async fn check(self, url: &str) {
        // Se busca cada vez: la URL puede desaparecer del catálogo durante la comprobación.
        let result = || self.results.try_with_value(|results| results.get(url).cloned()).flatten();
        if result().is_none() {
            return;
        }
        let mut new = probe(url).await;
        if new != Reach::Reachable && result().is_some_and(|r| r.get_untracked() == Reach::Reachable) {
            sleep(RETRY_DELAY).await;
            new = probe(url).await;
        }
        if let Some(result) = result()
            && result.get_untracked() != new
        {
            result.set(new);
        }
    }
}

impl Queue {
    fn next(&mut self) -> Option<String> {
        if self.running.len() >= MAX_PARALLEL {
            return None;
        }
        let url = self.waiting.pop_front()?;
        self.running.insert(url.clone());
        Some(url)
    }
}

/// Una comprobación suelta, para el formulario.
pub async fn probe(url: &str) -> Reach {
    let Ok(target) = Url::new(url) else { return Reach::Unverifiable };
    let page_https = location().protocol().is_ok_and(|p| p == "https:");
    if is_blocked(page_https, target.protocol() == "https:", &target.hostname()) {
        return Reach::Unverifiable;
    }

    let https = target.protocol() == "https:";
    match request(url).await {
        Answer::Any => Reach::Reachable,
        Answer::Failed if https => {
            let port = Some(target.port()).filter(|port| !port.is_empty()).unwrap_or_else(|| "443".into());
            let plain = format!("http://{}:{port}/", target.hostname());
            if !page_https && request(&plain).await == Answer::Any {
                Reach::Reachable
            } else if likely_own_certificate(&target.hostname()) {
                Reach::Unverifiable
            } else {
                Reach::Unreachable
            }
        }
        Answer::Failed | Answer::Timeout => Reach::Unreachable,
    }
}

#[derive(PartialEq, Eq)]
enum Answer {
    Any,
    /// Rechazada o cortada antes del límite.
    Failed,
    Timeout,
}

async fn request(url: &str) -> Answer {
    let abort = AbortOnDrop(AbortController::new().expect("AbortController exists in every browser"));
    let init = RequestInit::new();
    init.set_mode(RequestMode::NoCors);
    init.set_credentials(RequestCredentials::Omit);
    init.set_cache(RequestCache::NoStore);
    init.set_redirect(RequestRedirect::Follow);
    init.set_referrer_policy(ReferrerPolicy::NoReferrer);
    init.set_signal(Some(&abort.0.signal()));
    let Ok(request) = Request::new_with_str_and_init(url, &init) else { return Answer::Failed };
    match select(JsFuture::from(window().fetch_with_request(&request)), sleep(TIMEOUT)).await {
        Either::Left((Ok(_), _)) => Answer::Any,
        Either::Left((Err(_), _)) => Answer::Failed,
        Either::Right(_) => Answer::Timeout,
    }
}

/// Las autoridades públicas no suelen certificar IP ni nombres de la red local.
fn likely_own_certificate(host: &str) -> bool {
    !host.contains('.') || host.ends_with(".local") || host.parse::<Ipv4Addr>().is_ok()
}

/// Corta la petición al caducar, y también al responder: el contenido no se usa y puede no acabar nunca.
struct AbortOnDrop(AbortController);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// ¿Bloquea el navegador esta petición por ser http desde una página https? El propio equipo es la excepción.
///
/// Aparte de esto, Chrome (desde la 142) y Firefox piden permiso cuando una página pública llama a la red
/// local, donde Chrome incluye 100.64.0.0/10. A este dashboard se entra por USB, wifi o Tailscale, que ya son
/// red local, y Chrome no pide nada entre direcciones locales. Si se publicara en Internet, denegar ese
/// permiso se vería como «no responde».
fn is_blocked(page_https: bool, url_https: bool, url_host: &str) -> bool {
    page_https && !url_https && !is_loopback(url_host)
}

fn is_loopback(host: &str) -> bool {
    host == "localhost"
        || host.ends_with(".localhost")
        || host == "[::1]"
        || host.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback())
}

/// Servicios que se comprueban por Tailscale.
fn tailnet_services(overview: &Overview) -> impl Iterator<Item = &Service> {
    overview.services.iter().filter(|s| s.via_tailscale && !s.archived && s.url.is_some())
}

/// Lo que indica si se llega a Tailscale. Vacío si ningún servicio lo usa.
fn tailnet_urls(overview: &Overview) -> Vec<String> {
    let mut urls: Vec<_> = tailnet_services(overview).filter_map(|s| s.url.clone()).collect();
    if !urls.is_empty() {
        urls.insert(0, TAILSCALE_CLIENT.into());
    }
    urls
}

fn urls_to_check(overview: &Overview) -> Vec<String> {
    let mut urls = tailnet_urls(overview);
    for url in overview.services.iter().filter(|s| !s.archived).filter_map(|s| s.url.as_ref()) {
        if !urls.contains(url) {
            urls.push(url.clone());
        }
    }
    urls
}

/// `None` si aún falta algún resultado para decidir.
fn judge_tailnet(opened_by_tailnet: bool, results: &[Reach]) -> Option<Tailnet> {
    if opened_by_tailnet || results.contains(&Reach::Reachable) {
        Some(Tailnet::Connected)
    } else if results.contains(&Reach::Checking) {
        None
    } else if results.contains(&Reach::Unreachable) {
        Some(Tailnet::Unreachable)
    } else {
        Some(Tailnet::Unknown)
    }
}

const UNSURE_HTTPS: &str =
    "Unknown: it may be off or use a certificate the browser doesn't accept. Open it to find out.";
const BLOCKED: &str = "The browser doesn't allow checking this address from here. Open it to find out.";

fn is_https(url: &str) -> bool {
    url.starts_with("https:")
}

/// Resultado de `probe` para el formulario.
pub fn probe_text(url: &str, reach: Reach) -> &'static str {
    match reach {
        Reach::NoUrl => "",
        Reach::Checking => "Checking whether your browser can reach it…",
        Reach::Reachable => "Your browser can reach it.",
        Reach::Unreachable => "Can't be reached from here. You can save it anyway.",
        Reach::Unverifiable if is_https(url) => UNSURE_HTTPS,
        Reach::Unverifiable => BLOCKED,
    }
}

fn explain(service: &Service, reach: Reach, tailnet: Tailnet) -> String {
    let text = match reach {
        _ if service.archived => "Not checked because it's archived.",
        Reach::NoUrl => "It has no address to open.",
        Reach::Checking => "Checking whether this device can reach it…",
        Reach::Reachable => "This device can reach the service.",
        Reach::Unreachable | Reach::Unverifiable
            if service.via_tailscale && tailnet == Tailnet::Unreachable =>
        {
            "This device can't reach your Tailscale network. Open the Tailscale app and connect it."
        }
        Reach::Unverifiable if service.url.as_deref().is_some_and(is_https) => UNSURE_HTTPS,
        Reach::Unverifiable => BLOCKED,
        Reach::Unreachable => {
            let connected = service.via_tailscale && tailnet == Tailnet::Connected;
            let what = if connected {
                "Tailscale is connected, but the service isn't responding."
            } else {
                "The service isn't responding to this device."
            };
            let https = service.url.as_deref().is_some_and(is_https);
            // Un http puede redirigir a https. El navegador no dice si ha fallado por eso.
            let certificate = if https { "use" } else { "redirect to an https address with" };
            return format!(
                "{what} It may be off, {certificate} a certificate the browser doesn't accept, or not allow this check. Open it to find out."
            );
        }
    };
    text.into()
}

pub fn use_reach() -> Reachability {
    expect_context()
}

/// Aviso «No llegas a la red Tailscale» con el enlace para abrirlo o instalarlo.
#[component]
pub fn TailnetNotice() -> impl IntoView {
    let store = use_store();
    let reach = use_reach();
    let affected =
        Memo::new(move |_| store.overview.with(|o| o.as_ref().map_or(0, |o| tailnet_services(o).count())));
    let visible = Memo::new(move |_| reach.tailnet.get() == Tailnet::Unreachable && affected.get() > 0);
    let asked = RwSignal::new(false);
    let check_again = move |_| {
        asked.set(true);
        reach.check_all();
        spawn_local(async move {
            // Un fallo puede ser instantáneo: se deja ver que se ha comprobado.
            sleep(Duration::from_millis(600)).await;
            while reach.busy.try_get_untracked() == Some(true) {
                sleep(Duration::from_millis(200)).await;
            }
            asked.try_set(false);
        });
    };

    view! {
        <div role="status">
            <Show when=move || visible.get()>
                <section class="reach-notice" aria-labelledby="reach-titulo">
                    <h2 id="reach-titulo">"This device can't reach your Tailscale network"</h2>
                    <p>
                        {move || match affected.get() {
                            1 => "1 service depends on it. ".to_string(),
                            n => format!("{n} services depend on it. "),
                        }}
                        "Open the Tailscale app and connect it, or install it if this device doesn't have it. If it's already connected, the services may be off."
                    </p>
                    <div class="reach-actions">
                        <button class="quiet" on:click=check_again>
                            {move || if asked.get() { "Checking…" } else { "Check again" }}
                        </button>
                        <a href="https://tailscale.com/download" target="_blank" rel="noopener noreferrer">
                            "Install Tailscale (opens in another tab)"
                        </a>
                    </div>
                </section>
            </Show>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(url: &str, via_tailscale: bool, archived: bool) -> Service {
        Service { url: Some(url.into()), via_tailscale, archived, ..Service::default() }
    }

    #[test]
    fn el_navegador_bloquea_http_desde_https_salvo_el_propio_equipo() {
        assert!(is_blocked(true, false, "100.111.0.5"));
        assert!(!is_blocked(true, true, "radio.dev"));
        assert!(!is_blocked(false, false, "100.111.0.5"));
        for host in ["localhost", "app.localhost", "127.0.0.1", "[::1]"] {
            assert!(!is_blocked(true, false, host), "{host}");
        }
    }

    #[test]
    fn urls_sin_repetir_ni_archivados() {
        let mut overview = Overview {
            services: vec![
                service("http://a/", false, false),
                service("http://a/", false, false),
                service("http://b/", true, true),
                Service::default(),
            ],
            ..Overview::default()
        };
        assert_eq!(urls_to_check(&overview), ["http://a/"]);
        overview.services.push(service("http://c/", true, false));
        assert_eq!(urls_to_check(&overview), [TAILSCALE_CLIENT, "http://c/", "http://a/"]);
    }

    #[test]
    fn tailnet() {
        use Reach::*;
        assert_eq!(judge_tailnet(true, &[Unreachable]), Some(Tailnet::Connected));
        assert_eq!(judge_tailnet(false, &[Unreachable, Reachable, Checking]), Some(Tailnet::Connected));
        assert_eq!(judge_tailnet(false, &[Unreachable, Checking]), None);
        assert_eq!(judge_tailnet(false, &[Unverifiable, Unreachable]), Some(Tailnet::Unreachable));
        assert_eq!(judge_tailnet(false, &[Unverifiable]), Some(Tailnet::Unknown));
        assert_eq!(judge_tailnet(false, &[]), Some(Tailnet::Unknown));
    }

    #[test]
    fn certificados_propios() {
        for host in ["100.69.0.1", "[fd7a::1]", "nas", "nas.local"] {
            assert!(likely_own_certificate(host), "{host}");
        }
        assert!(!likely_own_certificate("radio.dev"));
    }

    #[test]
    fn como_mucho_seis_a_la_vez() {
        let mut queue = Queue { waiting: (0..8).map(|n| n.to_string()).collect(), ..Queue::default() };
        assert_eq!(std::iter::from_fn(|| queue.next()).count(), MAX_PARALLEL);
        queue.running.remove("0");
        assert_eq!(queue.next().as_deref(), Some("6"));
        assert_eq!(queue.next(), None);
    }

    #[test]
    fn distingue_red_y_servicio() {
        let nas = service("http://100.64.0.1/", true, false);
        assert!(
            explain(&nas, Reach::Unreachable, Tailnet::Unreachable).contains("can't reach your Tailscale")
        );
        assert!(
            explain(&nas, Reach::Unreachable, Tailnet::Connected).contains("the service isn't responding")
        );
    }
}
