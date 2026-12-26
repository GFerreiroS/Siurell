//! Límite de intentos de contraseña, en memoria.
use std::{
    collections::{HashMap, VecDeque},
    net::IpAddr,
    sync::Mutex,
    time::{Duration, Instant},
};

const MINUTE: u64 = 60;
/// Cada cinco fallos seguidos hay que esperar más.
const PER_ROUND: u32 = 5;
const WAITS: [u64; 5] = [5 * MINUTE, 15 * MINUTE, 60 * MINUTE, 6 * 60 * MINUTE, 24 * 60 * MINUTE];
/// Sin volver a probar, los fallos se olvidan.
const FORGET: Duration = Duration::from_secs(48 * 60 * MINUTE);
/// Entre todos los que no han entrado nunca, por si prueba una red entera.
const WINDOW: Duration = Duration::from_secs(5 * MINUTE);
const MAX_STRANGERS: usize = 50;

/// Quién prueba.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Who {
    /// Un navegador que ya ha entrado antes: tiene sus propios intentos.
    Known(String),
    /// Una dirección. En IPv6, su red: cada casa tiene millones.
    Stranger(IpAddr),
}

impl Who {
    pub fn stranger(ip: IpAddr) -> Self {
        Self::Stranger(match ip {
            IpAddr::V6(ip) => {
                let [a, b, c, d, ..] = ip.segments();
                [a, b, c, d, 0, 0, 0, 0].into()
            }
            ip => ip,
        })
    }
}

struct Tries {
    count: u32,
    last: Instant,
    /// Hasta cuándo no puede probar.
    until: Instant,
}

/// Los rechazados no cuentan: insistir no alarga la espera.
#[derive(Default)]
pub struct Limiter(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    tries: HashMap<Who, Tries>,
    /// Cuándo han probado los que nunca han entrado, del más antiguo al más reciente.
    strangers: VecDeque<Instant>,
}

impl Limiter {
    /// Apunta un intento o devuelve cuánto falta para poder hacer otro. `true`: era el último antes de esperar.
    pub fn attempt(&self, who: &Who, now: Instant) -> Result<bool, Duration> {
        let Inner { tries: all, strangers } = &mut *self.0.lock().unwrap();
        all.retain(|_, tries| now.duration_since(tries.last) < FORGET || tries.until > now);
        if let Some(tries) = all.get(who).filter(|tries| tries.until > now) {
            return Err(tries.until - now);
        }
        if matches!(who, Who::Stranger(_)) {
            while strangers.front().is_some_and(|at| now.duration_since(*at) >= WINDOW) {
                strangers.pop_front();
            }
            if let Some(first) = strangers.front().filter(|_| strangers.len() >= MAX_STRANGERS) {
                return Err(WINDOW - now.duration_since(*first));
            }
            strangers.push_back(now);
        }
        let tries = all.entry(who.clone()).or_insert(Tries { count: 0, last: now, until: now });
        tries.count += 1;
        tries.last = now;
        let last = tries.count.is_multiple_of(PER_ROUND);
        if last {
            let round = (tries.count / PER_ROUND) as usize - 1;
            tries.until = now + Duration::from_secs(WAITS[round.min(WAITS.len() - 1)]);
        }
        Ok(last)
    }

    /// Olvida los intentos de quien ha acertado.
    pub fn clear(&self, who: &Who) {
        self.0.lock().unwrap().tries.remove(who);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(n: u8) -> Who {
        Who::stranger([100, 64, 0, n].into())
    }

    #[test]
    fn cada_cinco_fallos_hay_que_esperar_mas() {
        let limiter = Limiter::default();
        let mut now = Instant::now();
        for wait in WAITS.into_iter().chain([WAITS[4]]) {
            for n in 1..=PER_ROUND {
                assert_eq!(limiter.attempt(&ip(1), now), Ok(n == PER_ROUND));
            }
            assert_eq!(limiter.attempt(&ip(1), now), Err(Duration::from_secs(wait)));
            assert_eq!(limiter.attempt(&ip(2), now), Ok(false));
            limiter.clear(&ip(2));
            now += Duration::from_secs(wait);
        }
        // Dos días después de acabar la espera, se empieza de cero.
        now += FORGET;
        assert_eq!(limiter.attempt(&ip(1), now), Ok(false));
        assert_eq!(limiter.0.lock().unwrap().tries[&ip(1)].count, 1);
    }

    #[test]
    fn acertar_limpia_solo_los_intentos_de_ese_cliente() {
        let limiter = Limiter::default();
        let now = Instant::now();
        for _ in 0..PER_ROUND {
            limiter.attempt(&ip(1), now).unwrap();
            limiter.attempt(&ip(2), now).unwrap();
        }
        limiter.clear(&ip(1));
        assert_eq!(limiter.attempt(&ip(1), now), Ok(false));
        assert!(limiter.attempt(&ip(2), now).is_err());
    }

    #[test]
    fn una_red_entera_no_deja_fuera_a_quien_ya_ha_entrado() {
        let limiter = Limiter::default();
        let now = Instant::now();
        let accepted = (0..=255).filter(|n| limiter.attempt(&ip(*n), now).is_ok()).count();
        assert_eq!(accepted, MAX_STRANGERS);
        assert_eq!(limiter.attempt(&Who::Known("casa".into()), now), Ok(false));
        assert_eq!(limiter.attempt(&ip(255), now + WINDOW), Ok(false));
    }

    #[test]
    fn una_casa_con_ipv6_cuenta_como_una() {
        let who = |text: &str| Who::stranger(text.parse().unwrap());
        assert_eq!(who("2001:db8:1:2::1"), who("2001:db8:1:2:ffff::9"));
        assert_ne!(who("2001:db8:1:2::1"), who("2001:db8:1:3::1"));
    }
}
