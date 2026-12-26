//! Comprueba si ESTE navegador llega a cada servicio. Cómo se llegue (una VPN, la red de casa) no es cosa suya.
//!
//! Solo se sabe si la petición se completa, no qué respondió. Falla igual con el servicio apagado, con un
//! certificado que el navegador no acepta y con la cabecera `Cross-Origin-Resource-Policy: same-origin`.
//! El certificado propio es lo normal en casa: se reconoce porque un servidor https suele contestar también
//! (con un error) a una petición http en el mismo puerto. Basta con eso: solo interesa si contesta.
use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    net::Ipv4Addr,
    time::Duration,
};

use futures::future::{Either, select};
use gloo_timers::future::sleep;
use leptos::{ev, prelude::*, task::spawn_local};
use siurell_shared::{Overview, Service};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    AbortController, ReferrerPolicy, Request, RequestCache, RequestCredentials, RequestInit, RequestMode,
    RequestRedirect, Url,
    js_sys::{Date, Reflect},
};

use crate::store::{Store, use_store};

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
    /// No se sabe. En https, puede estar apagado o tener un certificado propio. En los demás casos, el navegador no
    /// deja comprobarlo (URL http desde una página https) o está archivado.
    Unverifiable,
}

/// Se copia sin coste: solo contiene señales.
#[derive(Clone, Copy)]
pub struct Reachability {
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
        explain(service, self.of(service))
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
    let (https, host) = (target.protocol() == "https:", target.hostname());
    if location().protocol().is_ok_and(|p| p == "https:") && (https || !is_loopback(&host)) {
        return probe_from_https(url, &target).await;
    }
    match request(url, false).await {
        Answer::Any => Reach::Reachable,
        Answer::Failed if https => {
            if request(&without_tls(&target), false).await == Answer::Any {
                Reach::Reachable
            } else if likely_own_certificate(&host) {
                Reach::Unverifiable
            } else {
                Reach::Unreachable
            }
        }
        Answer::Failed | Answer::Timeout => Reach::Unreachable,
    }
}

/// Con el dashboard en https se pregunta primero sin cifrar, que solo Chrome deja y solo a la red local. A un
/// certificado propio no se le pregunta nunca: si la persona lo había aceptado, Chrome deja de confiar en la página
/// entera y la enseña como «No es seguro».
async fn probe_from_https(url: &str, target: &Url) -> Reach {
    thread_local! {
        /// Ya ha contestado alguien: el navegador deja preguntar, así que un fallo es un fallo.
        static ALLOWED: Cell<bool> = const { Cell::new(false) };
    }
    let (https, host) = (target.protocol() == "https:", target.hostname());
    let plain = if https { without_tls(target) } else { url.into() };
    if request(&plain, true).await == Answer::Any {
        ALLOWED.set(true);
        return Reach::Reachable;
    }
    if https && !likely_own_certificate(&host) {
        return if request(url, false).await == Answer::Any { Reach::Reachable } else { Reach::Unreachable };
    }
    if !https && is_local(&host) && ALLOWED.get() { Reach::Unreachable } else { Reach::Unverifiable }
}

/// La misma dirección y puerto, sin cifrar.
fn without_tls(target: &Url) -> String {
    let port = Some(target.port()).filter(|port| !port.is_empty()).unwrap_or_else(|| "443".into());
    format!("http://{}:{port}/", target.hostname())
}

#[derive(PartialEq, Eq)]
enum Answer {
    Any,
    /// Rechazada o cortada antes del límite.
    Failed,
    Timeout,
}

/// `local`: avisa al navegador de que es de la red local. Chrome lo deja entonces desde una página https, si la
/// persona da permiso. Los demás no lo entienden y la cortan.
async fn request(url: &str, local: bool) -> Answer {
    let abort = AbortOnDrop(AbortController::new().expect("AbortController exists in every browser"));
    let init = RequestInit::new();
    init.set_mode(RequestMode::NoCors);
    init.set_credentials(RequestCredentials::Omit);
    init.set_cache(RequestCache::NoStore);
    init.set_redirect(RequestRedirect::Follow);
    init.set_referrer_policy(ReferrerPolicy::NoReferrer);
    init.set_signal(Some(&abort.0.signal()));
    if local {
        drop(Reflect::set(&init, &"targetAddressSpace".into(), &"local".into()));
    }
    let Ok(request) = Request::new_with_str_and_init(url, &init) else { return Answer::Failed };
    match select(JsFuture::from(window().fetch_with_request(&request)), sleep(TIMEOUT)).await {
        Either::Left((Ok(_), _)) => Answer::Any,
        Either::Left((Err(_), _)) => Answer::Failed,
        Either::Right(_) => Answer::Timeout,
    }
}

/// Las autoridades públicas no suelen certificar IP ni nombres de la red local.
fn likely_own_certificate(host: &str) -> bool {
    is_local(host) || host.parse::<Ipv4Addr>().is_ok()
}

/// Chrome también cuenta como local 100.64.0.0/10, la de Tailscale.
fn is_local(host: &str) -> bool {
    !host.contains('.')
        || host.ends_with(".local")
        || host.parse::<Ipv4Addr>().is_ok_and(|ip| {
            let [a, b, ..] = ip.octets();
            ip.is_private() || ip.is_loopback() || ip.is_link_local() || (a == 100 && b & 0xc0 == 64)
        })
}

/// Corta la petición al caducar, y también al responder: el contenido no se usa y puede no acabar nunca.
struct AbortOnDrop(AbortController);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn is_loopback(host: &str) -> bool {
    host == "localhost"
        || host.ends_with(".localhost")
        || host == "[::1]"
        || host.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback())
}

/// Redes en las que no contesta nada, con cuántos servicios tienen. Con uno solo no se sabe si es la red.
fn silent_networks<'a>(services: impl Iterator<Item = (&'a str, Reach)>) -> Vec<(String, usize)> {
    let mut networks: BTreeMap<&str, (bool, usize)> = BTreeMap::new();
    for (network, reach) in services {
        let (alive, lost) = networks.entry(network).or_default();
        *alive |= matches!(reach, Reach::Reachable | Reach::Checking);
        *lost += usize::from(reach == Reach::Unreachable);
    }
    let silent = networks.into_iter().filter(|(_, (alive, lost))| !alive && *lost > 1);
    silent.map(|(name, (_, lost))| (name.to_string(), lost)).collect()
}

fn urls_to_check(overview: &Overview) -> Vec<String> {
    let mut urls = Vec::new();
    for url in overview.services.iter().filter(|s| !s.archived).filter_map(|s| s.url.as_ref()) {
        if !urls.contains(url) {
            urls.push(url.clone());
        }
    }
    urls
}

const UNSURE_HTTPS: &str =
    "Unknown: it may be off or use a certificate the browser doesn't accept. Open it to find out.";
const BLOCKED: &str = "The browser doesn't allow checking this address from here. If it asks for access to your local network, allow it.";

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

fn explain(service: &Service, reach: Reach) -> String {
    let text = match reach {
        _ if service.archived => "Not checked because it's archived.",
        Reach::NoUrl => "It has no address to open.",
        Reach::Checking => "Checking whether this device can reach it…",
        Reach::Reachable => "This device can reach the service.",
        Reach::Unverifiable if service.url.as_deref().is_some_and(is_https) => UNSURE_HTTPS,
        Reach::Unverifiable => BLOCKED,
        Reach::Unreachable => {
            let https = service.url.as_deref().is_some_and(is_https);
            // Un http puede redirigir a https. El navegador no dice si ha fallado por eso.
            let certificate = if https { "use" } else { "redirect to an https address with" };
            let network = service.network.as_deref().map_or(String::new(), |network| {
                format!(" It goes through {network}: check that this device is connected to it.")
            });
            return format!(
                "The service isn't responding to this device.{network} It may be off, {certificate} a certificate the browser doesn't accept, or not allow this check. Open it to find out."
            );
        }
    };
    text.into()
}

pub fn use_reach() -> Reachability {
    expect_context()
}

/// Aviso de que no contesta nada de una red. Casi siempre es que este dispositivo no está conectado a ella.
#[component]
pub fn NetworkNotice() -> impl IntoView {
    let store = use_store();
    let reach = use_reach();
    let silent = Memo::new(move |_| {
        store.overview.with(|o| {
            let services = o.iter().flat_map(|o| &o.services).filter(|s| !s.archived && s.url.is_some());
            silent_networks(services.filter_map(|s| Some((s.network.as_deref()?, reach.of(s)))))
        })
    });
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
            <For each=move || silent.get() key=Clone::clone let:((name, lost))>
                <section class="reach-notice">
                    <h2>{format!("Nothing on {name} is responding")}</h2>
                    <p>{format!("Check that this device is connected to {name}. If it is, its {lost} services may be off.")}</p>
                    <div class="reach-actions">
                        <button class="quiet" on:click=check_again>
                            {move || if asked.get() { "Checking…" } else { "Check again" }}
                        </button>
                    </div>
                </section>
            </For>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(url: &str, archived: bool) -> Service {
        Service { url: Some(url.into()), archived, ..Service::default() }
    }

    #[test]
    fn que_es_de_la_red_local() {
        for host in
            ["orion", "nas.local", "192.168.1.10", "10.0.0.2", "100.111.0.5", "[fd00::1]", "localhost"]
        {
            assert!(is_local(host) && likely_own_certificate(host), "{host}");
        }
        for host in ["radio.dev", "orion.tail1234.ts.net", "203.0.113.7", "100.128.0.1"] {
            assert!(!is_local(host), "{host}");
        }
        assert!(likely_own_certificate("203.0.113.7") && !likely_own_certificate("radio.dev"));
    }

    #[test]
    fn urls_sin_repetir_ni_archivados() {
        let mut overview = Overview {
            services: vec![
                service("http://a/", false),
                service("http://a/", false),
                service("http://b/", true),
                Service::default(),
            ],
            ..Overview::default()
        };
        assert_eq!(urls_to_check(&overview), ["http://a/"]);
        overview.services.push(service("http://c/", false));
        assert_eq!(urls_to_check(&overview), ["http://a/", "http://c/"]);
    }

    #[test]
    fn una_red_no_contesta() {
        use Reach::*;
        let silent = |list: &[(&'static str, Reach)]| silent_networks(list.iter().copied());
        let both = [("Casa", Unreachable), ("WireGuard", Unreachable), ("WireGuard", Unreachable)];
        assert_eq!(silent(&both), [("WireGuard".to_string(), 2)]);
        for other in [Reachable, Checking] {
            assert_eq!(silent(&[both[1], both[2], ("WireGuard", other)]), []);
        }
        assert_eq!(silent(&[both[1], both[2], ("WireGuard", Unverifiable)]).len(), 1);
        assert_eq!(silent(&[]), []);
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
    fn dice_por_que_red_va() {
        let mut nas = service("http://10.8.0.2/", false);
        assert!(!explain(&nas, Reach::Unreachable).contains("connected"));
        nas.network = Some("WireGuard".into());
        assert!(explain(&nas, Reach::Unreachable).contains("It goes through WireGuard"));
        assert!(!explain(&nas, Reach::Reachable).contains("WireGuard"));
    }
}
