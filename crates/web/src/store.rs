//! Estado global de la web.
use std::{collections::HashMap, sync::Arc, time::Duration};

use gloo_timers::future::sleep;
use leptos::{prelude::*, task::spawn_local};
use serde::de::DeserializeOwned;
use siurell_shared::{Overview, Session};

use crate::api::ApiErr;

/// No es un `Callback`: ese se va con la pieza que lo crea, que aquí ya no está.
pub type Undo = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct Toast {
    id: u32,
    pub text: String,
    pub error: bool,
    /// Con esto lleva un botón para volver atrás.
    pub undo: Option<Undo>,
}

/// Se copia sin coste: solo contiene señales.
#[derive(Clone, Copy)]
pub struct Store {
    /// `None` mientras se pregunta al servidor.
    pub session: RwSignal<Option<Session>>,
    /// `None` hasta la primera carga. Se conserva si después falla una recarga.
    pub overview: RwSignal<Option<Overview>>,
    /// Error de la última carga de `overview`.
    pub load_error: RwSignal<Option<String>>,
    pub toast: RwSignal<Option<Toast>>,
    /// Servicio (máquina, id) cuya ficha tiene que abrir la página de servicios.
    pub sheet: RwSignal<Option<(String, String)>>,
    /// Aumenta al empezar y al terminar cada petición que cambia algo.
    changes: StoredValue<u32>,
    /// Lo último que contestó cada ruta: al volver a una página se ve al momento, y luego se pone al día.
    answers: StoredValue<HashMap<String, String>>,
    toasts: StoredValue<u32>,
    /// Ha salido con el botón: que no se le pida entrar otra vez al momento.
    left: StoredValue<bool>,
}

impl Store {
    pub fn new() -> Self {
        Self {
            session: RwSignal::new(None),
            overview: RwSignal::new(None),
            load_error: RwSignal::new(None),
            toast: RwSignal::new(None),
            sheet: RwSignal::new(None),
            changes: StoredValue::new(0),
            answers: StoredValue::new(HashMap::new()),
            toasts: StoredValue::new(0),
            left: StoredValue::new(false),
        }
    }

    /// Vuelve a pedir máquinas y servicios. Llamar después de cada cambio.
    pub async fn refresh(self) {
        loop {
            let changes = self.changes.get_value();
            let result = self.get::<Overview>("/overview").await;
            // Algo ha cambiado por el camino: esta respuesta puede ser anterior y borraría lo guardado.
            if result.is_ok() && self.changes.get_value() != changes {
                continue;
            }
            return match result {
                Ok(new) => {
                    self.load_error.set(None);
                    // Sin cambios no se repinta la lista.
                    if self.overview.with_untracked(|old| old.as_ref() != Some(&new)) {
                        self.overview.set(Some(new));
                    }
                }
                Err(err) => self.load_error.set(Some(err.message)),
            };
        }
    }

    /// Otra vez dentro de un momento: el logo de un servicio nuevo tarda un poco en llegar.
    pub fn refresh_later(self) {
        spawn_local(async move {
            for wait in [3, 5] {
                sleep(Duration::from_secs(wait)).await;
                self.refresh().await;
            }
        });
    }

    /// Cómo se llama la máquina en la que funciona el dashboard.
    pub fn own_name(self) -> String {
        self.overview.with(|o| {
            let own =
                o.as_ref().and_then(|o| o.hosts.iter().find(|host| Some(&host.id) == o.own_host.as_ref()));
            own.map_or_else(|| "This server".into(), |host| host.name.clone())
        })
    }

    /// La sesión ya no vale, porque la persona ha salido o porque ha caducado.
    pub fn signed_out(self, on_purpose: bool) {
        self.left.set_value(on_purpose);
        self.session.set(Some(Session::default()));
        // El servidor dice si se puede volver a entrar con una clave de acceso.
        spawn_local(async move {
            if let Ok(session) = self.get::<Session>("/session").await
                && !self.signed_in()
            {
                self.session.set(Some(session));
            }
        });
    }

    pub fn signed_in(self) -> bool {
        self.session.with_untracked(|s| s.as_ref().is_some_and(|s| s.authenticated))
    }

    pub fn left_on_purpose(self) -> bool {
        self.left.get_value()
    }

    /// Una demo pública: no enseña la máquina en la que funciona.
    pub fn demo(self) -> bool {
        self.session.with(|s| s.as_ref().is_some_and(|s| s.demo))
    }

    /// Funciona dentro de una imagen propia: se sabe qué lleva.
    pub fn appliance(self) -> bool {
        self.overview.with(|o| o.as_ref().is_some_and(|o| o.appliance))
    }

    /// Las que llevan parámetros no se repiten iguales, salvo un mes del calendario y el principio del directo
    /// de una máquina.
    pub fn remember(self, path: &str, text: &str) {
        let again = !path.contains('?') || path.starts_with("/calendar?") || path.ends_with("?since=0");
        // Estas dos ya están en sus señales.
        if again && path != "/overview" && path != "/session" {
            self.answers.update_value(|answers| drop(answers.insert(path.into(), text.into())));
        }
    }

    /// Lo último que contestó una ruta, si ya se le ha preguntado.
    pub fn last<T: DeserializeOwned>(self, path: &str) -> Option<T> {
        self.answers.with_value(|answers| serde_json::from_str(answers.get(path)?).ok())
    }

    /// Cuenta que se ha abierto un servicio. Si no se puede, da igual.
    pub fn opened(self, host: &str, id: &str) {
        let path = format!("/services/{host}/{id}/open");
        spawn_local(async move { drop(self.post::<()>(&path, &()).await) });
    }

    pub fn count_change(self) {
        self.changes.update_value(|n| *n = n.wrapping_add(1));
    }

    /// Aviso breve: «Servicio guardado».
    pub fn notify(self, text: impl Into<String>) {
        self.show(text.into(), false, None, 4);
    }

    /// Para lo que cuesta más leer.
    pub fn notify_long(self, text: impl Into<String>) {
        self.show(text.into(), false, None, 12);
    }

    /// Igual, con un botón para deshacerlo.
    pub fn notify_undo(self, text: impl Into<String>, undo: Undo) {
        self.show(text.into(), false, Some(undo), 8);
    }

    pub fn notify_error(self, err: &ApiErr) {
        self.show(err.message.clone(), true, None, 8);
    }

    pub fn notify_text_error(self, text: String) {
        self.show(text, true, None, 8);
    }

    fn show(self, text: String, error: bool, undo: Option<Undo>, secs: u64) {
        self.toasts.update_value(|n| *n += 1);
        let id = self.toasts.get_value();
        self.toast.set(Some(Toast { id, text, error, undo }));
        spawn_local(async move {
            sleep(Duration::from_secs(secs)).await;
            // Puede haber salido otro mientras tanto.
            if self.toast.with_untracked(|toast| toast.as_ref().is_some_and(|toast| toast.id == id)) {
                self.toast.set(None);
            }
        });
    }
}

pub fn use_store() -> Store {
    expect_context()
}
