//! El tema escondido: un pueblo de Mallorca y su siurell, un silbato de barro. En Ajustes se teclea `ICKKCK`.
//! Lo que dice va en mallorquín, con artículo salado, aunque el resto de la web esté en inglés.
use std::cell::RefCell;

use leptos::prelude::*;
use siurell_shared::{MachineSummary, Theme};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{AudioContext, HtmlInputElement};

use crate::{
    look::{Look, mallorqui, use_look},
    pages::calendar::{month_and_day, today},
    store::{Store, use_store},
};

const CODE: &str = "ICKKCK";

pub const WEEKDAYS: [&str; 7] =
    ["Dilluns", "Dimarts", "Dimecres", "Dijous", "Divendres", "Dissabte", "Diumenge"];
pub const SHORT_WEEKDAYS: [&str; 7] = ["Dl.", "Dt.", "Dc.", "Dj.", "Dv.", "Ds.", "Dg."];
pub const MONTHS: [&str; 12] = [
    "Gener", "Febrer", "Març", "Abril", "Maig", "Juny", "Juliol", "Agost", "Setembre", "Octubre", "Novembre",
    "Desembre",
];

/// Lo que dice cuando se le pulsa.
const SAYINGS: [&str; 20] = [
    "Uep! Com anam?",
    "Idò.",
    "Poc a poc i bona lletra.",
    "Ja ho farem demà.",
    "Un pa amb oli i ho tornam a mirar.",
    "Sa padrina ho hauria arreglat amb una granera.",
    "Has provat d'apagar-ho i tornar-ho a encendre?",
    "Es núvol és s'ordinador d'un altre.",
    "Quan bufa tramuntana, es ping puja.",
    "Ensaïmada, llisa. Sa resta és per turistes.",
    "Què has tocat?",
    "Jo no he estat.",
    "No és lent, és mallorquí.",
    "Això va més ple que es bus de Sa Calobra.",
    "M'han fet a Marratxí i no em queix.",
    "Un siurell que no xiula és un test.",
    "Mallorca no es ven. Es servidor, tampoc.",
    "Fes còpies, que després tot són plors.",
    "Ja basta de fer feina per avui.",
    "Si funciona, no ho toquis.",
];

/// Las fotos con guasa: el archivo y lo que pone.
const MEMES: [(&str, &str); 8] = [
    ("servidor", "Es servidor, fent feina"),
    ("copia", "Esperant que acabi sa còpia"),
    ("tallafocs", "Tallafocs activat"),
    ("ram", "16 GB de RAM mallorquina"),
    ("router", "Qui ha tocat es router?"),
    ("fibra", "Sa fibra que arriba a Sóller"),
    ("nuvol", "Es núvol mallorquí"),
    ("divendres", "Divendres? Ja ho farem dilluns"),
];

/// Una palabra en los dos idiomas de la casa.
pub fn say(english: &'static str, here: &'static str) -> &'static str {
    if mallorqui() { here } else { english }
}

/// Las secciones, por su nombre de pueblo. Las actividades son en el lavadero, que es donde se sabe todo.
pub fn menu(path: &str) -> Option<&'static str> {
    mallorqui().then_some(match path {
        "/" => "Ca nostra",
        "/services" => "Es mercat",
        "/hosts" => "Ses bísties",
        "/activity" => "Es safareig",
        "/settings" => "Ses eines",
        _ => return None,
    })
}

/// «Dissabte, 26 de desembre».
pub fn date(weekday: &str, number: i64, month: &str) -> String {
    let month = month.to_lowercase();
    let of = if month.starts_with(['a', 'o']) { "d'" } else { "de " };
    format!("{weekday}, {number} {of}{month}")
}

/// La hora como se dice, de cinco en cinco minutos, y qué toca hacer.
pub fn hour(hours: u32, minutes: u32) -> String {
    const HOURS: [&str; 12] =
        ["dotze", "una", "dues", "tres", "quatre", "cinc", "sis", "set", "vuit", "nou", "deu", "onze"];
    let step = (minutes + 2) / 5;
    // Pasada la media, lo que falta para la siguiente.
    let at = (hours + u32::from(step > 6)) % 12;
    let rest = match step {
        0 | 12 => "",
        1 => " i cinc",
        2 => " i deu",
        3 => " i quart",
        4 => " i vint",
        5 => " i vint-i-cinc",
        6 => " i mitja",
        7 => " manco vint-i-cinc",
        8 => " manco vint",
        9 => " manco quart",
        10 => " manco deu",
        _ => " manco cinc",
    };
    let is = if at == 1 { "És la" } else { "Són les" };
    let time_to = match hours {
        0..6 => "hora de dormir",
        6..9 => "hora de fer es cafè",
        9..11 => "hora de berenar",
        11..13 => "hora de fer feina, diuen",
        13..15 => "hora de dinar",
        15..17 => "hora de sa becada",
        17..20 => "hora de seure a sa fresca",
        20..22 => "hora de sopar",
        _ => "hora d'anar a jeure",
    };
    format!("{is} {}{rest}, {time_to}", HOURS[at as usize])
}

/// El cielo y lo que se nota, a partir de las palabras en inglés.
pub fn weather(words: &str, feels: f64, degrees: &str) -> String {
    let sky = match words {
        "Sunny" => "Fa sol",
        "Clear" => "Serè",
        "Mostly sunny" | "Mostly clear" => "Quatre niguls",
        "Partly cloudy" => "Mig ennigulat",
        "Cloudy" => "Ennigulat",
        "Fog" => "Boira",
        "Drizzle" => "Brusqueja",
        "Rain" => "Plou",
        "Showers" => "Ruixats",
        "Snow" => "Neva! Tothom a sa Serra",
        "Thunderstorm" => "Trons i llamps",
        _ => "Qui ho sap",
    };
    let body = match feels {
        t if t >= 32.0 => "fa una calorada",
        t if t >= 26.0 => "fa calor",
        t if t >= 17.0 => "s'hi està bé",
        t if t >= 9.0 => "fa fresca",
        _ => "fa un fred que pela",
    };
    format!("{sky}, {body} ({degrees})")
}

/// Cómo lleva el día una máquina.
pub fn mood(machine: MachineSummary) -> &'static str {
    let over = |value: Option<u8>, limit| value.is_some_and(|value| value >= limit);
    match machine {
        m if !m.online => "Ha anat a sa platja",
        m if over(m.cpu, 90) => "Treu fum",
        m if over(m.disk, 90) => "Plena com un ou",
        m if over(m.memory, 90) => "No hi cap ni una oliva",
        m if over(m.cpu, 60) => "Fa feina de valent",
        m if over(m.cpu, 25) => "Va fent",
        _ => "Fa sa becada",
    }
}

/// Lo que se celebra un día.
fn feast(month: i64, day: i64) -> Option<&'static str> {
    Some(match (month, day) {
        (1, 1) => "Bon any nou! I sa còpia, feta?",
        (1, 5) => "Avui vénen es Reis. Porta't bé.",
        (1, 16) => "Avui vespre, foguerons. Visca Sant Antoni!",
        (1, 17) => "Sant Antoni! Avui es beneeixen ses bísties, i ses màquines també.",
        (1, 20) => "Sant Sebastià! Torrada a sa plaça.",
        (3, 1) => "Dia de ses Illes Balears. Avui no es fa feina.",
        (6, 24) => "Sant Joan! Avui, banyada.",
        (8, 14) => "Avui, Es Much a Sineu. Vesteix-te de rosa.",
        (8, 15) => "Mare de Déu d'Agost. Tothom a sa platja.",
        (9, 12) => "Diada de Mallorca!",
        (10, 20) => "Avui vespre, ses Verges. Hi ha bunyols!",
        (11, 1) => "Tots Sants. Hi ha panellets?",
        (12, 24) => "Avui vespre, sa Sibil·la, i xocolata amb ensaïmada.",
        (12, 25) => "Molts d'anys i bones festes!",
        (12, 26) => "Segona festa de Nadal. Encara queden escaldums.",
        (12, 31) => "Festa de l'Estendard, i avui vespre, raïm.",
        _ => return None,
    })
}

/// Lo primero que dice: qué falla, qué se celebra o cualquier cosa.
fn news(problems: &[String]) -> Option<String> {
    Some(match problems {
        [] => return None,
        [one] => format!("{one} no xiula. Jo no he estat."),
        [one, two] => format!("{one} i {two} no xiulen."),
        [one, rest @ ..] => format!("{one} i {} més no xiulen. Quin desastre.", rest.len()),
    })
}

fn any(of: usize) -> usize {
    (js_sys::Math::random() * of as f64) as usize % of
}

/// Una foto con guasa. Se pulsa y sale la siguiente.
#[component]
pub fn Meme() -> impl IntoView {
    let at = RwSignal::new(any(MEMES.len()));
    let source = move || format!("/app/siurell/meme-{}.webp", MEMES[at.get()].0);
    view! {
        <button class="bare meme" title="Un altre" lang="ca" on:click=move |_| at.update(|at| *at = (*at + 1) % MEMES.len())>
            <img src=source alt=move || MEMES[at.get()].1 draggable="false" />
        </button>
    }
}

/// La figura, en el sitio del saludo. Se pulsa, silba y dice algo.
#[component]
pub fn Figure() -> impl IntoView {
    let (store, look) = (use_store(), use_look());
    let any = || any(SAYINGS.len());
    let said = RwSignal::new(None::<usize>);
    let first = any();
    let problems = Memo::new(move |_| {
        store
            .overview
            .with(|o| o.iter().flat_map(|o| &o.problems).map(|event| event.title.clone()).collect::<Vec<_>>())
    });
    let words = move || match said.get() {
        Some(at) => SAYINGS[at].to_string(),
        None => problems.with(|problems| news(problems)).unwrap_or_else(|| {
            let (month, day) = month_and_day(today());
            feast(month, day).unwrap_or(SAYINGS[first]).into()
        }),
    };
    let hop = NodeRef::<leptos::html::Img>::new();
    let press = move |_| {
        whistle();
        // Nunca lo mismo dos veces seguidas.
        let next = any();
        said.update(|said| *said = Some(if *said == Some(next) { (next + 1) % SAYINGS.len() } else { next }));
        if let Some(image) = hop.get_untracked() {
            // Al medir entre medias, la animación empieza otra vez.
            drop(image.class_list().remove_1("hop"));
            let _ = image.client_width();
            drop(image.class_list().add_1("hop"));
        }
    };
    let source = move || if look.dark() { "/app/siurell/dimoni.webp" } else { "/app/siurell/siurell.webp" };
    view! {
        <div class="figure">
            // «Apagar-ho» no se parte por el guion.
            <p class="bubble" lang="ca" aria-live="polite">{move || words().replace('-', "-\u{2060}")}</p>
            <button class="bare" title="Xiula" aria-label="Xiula" on:click=press>
                <img node_ref=hop src=source alt="" draggable="false" />
            </button>
        </div>
    }
}

/// Espera el código en Ajustes: con el teclado o, en un teléfono, escrito en cualquier campo.
pub fn listen(store: Store, look: Look) {
    let typed = StoredValue::new(String::new());
    let here = || window().location().pathname().is_ok_and(|path| path.starts_with("/settings"));
    let keys = window_event_listener(leptos::ev::keydown, move |ev| {
        let key = ev.key();
        if !here() || ev.ctrl_key() || ev.alt_key() || ev.meta_key() || field(ev.target()).is_some() {
            return;
        }
        // «Shift» y las demás no son letras.
        if key.chars().count() != 1 {
            return;
        }
        let done = typed.try_update_value(|typed| {
            typed.push_str(&key);
            let done = ends_with_code(typed).is_some();
            if done || typed.len() > 200 {
                typed.clear();
            }
            done
        });
        if done == Some(true) {
            unlock(store, look);
        }
    });
    let writes = window_event_listener(leptos::ev::input, move |ev| {
        let Some(input) = field(ev.target()).filter(|input| here() && input.type_() != "password") else {
            return;
        };
        let value = input.value();
        if let Some(before) = ends_with_code(&value) {
            // El campo se queda como estaba.
            input.set_value(before);
            if let Ok(event) = web_sys::Event::new("input") {
                drop(input.dispatch_event(&event));
            }
            unlock(store, look);
        }
    });
    on_cleanup(move || {
        keys.remove();
        writes.remove();
    });
}

fn field(target: Option<web_sys::EventTarget>) -> Option<HtmlInputElement> {
    target.and_then(|target| target.dyn_into().ok())
}

/// Lo que hay delante del código, si el texto acaba con él.
fn ends_with_code(text: &str) -> Option<&str> {
    let start = text.len().checked_sub(CODE.len())?;
    text.get(start..).filter(|end| end.eq_ignore_ascii_case(CODE)).map(|_| &text[..start])
}

fn unlock(store: Store, look: Look) {
    whistle();
    let before = look.untracked(|look| (look.theme, look.own));
    look.change(|look| {
        look.siurell = true;
        (look.theme, look.own) = (Theme::Siurell, None);
    });
    if before.0 == Theme::Siurell {
        return store.notify("Uep! Un altre pic?");
    }
    store.notify_undo("Uep! You found the siurell. From now on it's with the other themes", {
        std::sync::Arc::new(move || look.change(|look| (look.theme, look.own) = before))
    });
}

thread_local! {
    static AUDIO: RefCell<Option<AudioContext>> = const { RefCell::new(None) };
}

/// «Fiu-fiuuu». Solo después de pulsar algo: si no, el navegador no deja.
fn whistle() {
    let play = |audio: &AudioContext| -> Result<(), JsValue> {
        drop(audio.resume()?);
        let start = audio.current_time() + 0.02;
        let (tone, volume) = (audio.create_oscillator()?, audio.create_gain()?);
        // Un silbato de barro: agudo, y nunca del todo afinado.
        let (pitch, gain) = (tone.frequency(), volume.gain());
        gain.set_value_at_time(0.0, start)?;
        for (at, lasts, from, to) in [(0.0, 0.13, 1750.0, 2250.0), (0.2, 0.34, 1950.0, 2650.0)] {
            pitch.set_value_at_time(from, start + at)?;
            pitch.exponential_ramp_to_value_at_time(to, start + at + lasts * 0.6)?;
            pitch.linear_ramp_to_value_at_time(to * 0.93, start + at + lasts)?;
            gain.linear_ramp_to_value_at_time(0.07, start + at + 0.03)?;
            gain.linear_ramp_to_value_at_time(0.0, start + at + lasts)?;
        }
        tone.connect_with_audio_node(&volume)?.connect_with_audio_node(&audio.destination())?;
        tone.start_with_when(start)?;
        tone.stop_with_when(start + 0.6)
    };
    AUDIO.with_borrow_mut(|audio| {
        if audio.is_none() {
            *audio = AudioContext::new().ok();
        }
        // Sin sonido, el siurell habla igual.
        if let Some(audio) = audio {
            drop(play(audio));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_codigo() {
        assert_eq!(ends_with_code("ICKKCK"), Some(""));
        assert_eq!(ends_with_code("Casa ickkck"), Some("Casa "));
        assert_eq!(
            (ends_with_code("ICKKC"), ends_with_code("ICKKCKK"), ends_with_code("ñickkc")),
            (None, None, None)
        );
    }

    #[test]
    fn la_hora_como_se_dice() {
        assert_eq!(hour(19, 30), "Són les set i mitja, hora de seure a sa fresca");
        assert_eq!(hour(12, 45), "És la una manco quart, hora de fer feina, diuen");
        assert_eq!(hour(23, 58), "Són les dotze, hora d'anar a jeure");
        assert_eq!(hour(1, 1), "És la una, hora de dormir");
    }

    #[test]
    fn la_fecha() {
        assert_eq!(date("Dissabte", 26, "Desembre"), "Dissabte, 26 de desembre");
        assert_eq!(date("Dilluns", 3, "Agost"), "Dilluns, 3 d'agost");
    }

    #[test]
    fn lo_que_falla() {
        let titles =
            |n: usize| ["Grafana", "Gitea", "Immich"][..n].iter().map(|t| t.to_string()).collect::<Vec<_>>();
        assert_eq!(news(&titles(0)), None);
        assert_eq!(news(&titles(1)).unwrap(), "Grafana no xiula. Jo no he estat.");
        assert_eq!(news(&titles(3)).unwrap(), "Grafana i 2 més no xiulen. Quin desastre.");
    }
}
