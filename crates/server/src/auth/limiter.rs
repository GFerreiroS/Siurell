//! Límite de intentos de contraseña, en memoria.
use std::{
    collections::VecDeque,
    net::IpAddr,
    sync::Mutex,
    time::{Duration, Instant},
};

const WINDOW: Duration = Duration::from_secs(5 * 60);
const MAX_PER_CLIENT: usize = 5;
const MAX_TOTAL: usize = 50;

/// Intentos de los últimos cinco minutos, del más antiguo al más reciente. Nunca guarda más de
/// `MAX_TOTAL`. Los rechazados no cuentan: insistir no alarga la espera.
#[derive(Default)]
pub struct Limiter(Mutex<VecDeque<(Instant, IpAddr)>>);

impl Limiter {
    /// Apunta un intento o devuelve cuánto falta para poder hacer otro.
    pub fn attempt(&self, client: IpAddr, now: Instant) -> Result<(), Duration> {
        let mut attempts = self.0.lock().unwrap();
        while attempts.front().is_some_and(|(at, _)| now.duration_since(*at) >= WINDOW) {
            attempts.pop_front();
        }
        let mut own = attempts.iter().filter(|(_, ip)| *ip == client);
        // Lo que falta para que caduque el intento más antiguo de los que ocupan el cupo.
        let blocked_by = if own.clone().count() >= MAX_PER_CLIENT {
            own.next()
        } else if attempts.len() >= MAX_TOTAL {
            attempts.front()
        } else {
            None
        };
        if let Some((at, _)) = blocked_by {
            return Err(WINDOW - now.duration_since(*at));
        }
        attempts.push_back((now, client));
        Ok(())
    }

    /// Olvida los intentos de un cliente que ha acertado.
    pub fn clear(&self, client: IpAddr) {
        self.0.lock().unwrap().retain(|(_, ip)| *ip != client);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(n: u8) -> IpAddr {
        [100, 64, 0, n].into()
    }

    #[test]
    fn bloquea_a_un_cliente_y_lo_libera_con_el_tiempo() {
        let limiter = Limiter::default();
        let start = Instant::now();
        for _ in 0..MAX_PER_CLIENT {
            assert_eq!(limiter.attempt(ip(1), start), Ok(()));
        }
        let later = start + Duration::from_secs(60);
        assert_eq!(limiter.attempt(ip(1), later), Err(WINDOW - Duration::from_secs(60)));
        assert_eq!(limiter.attempt(ip(2), later), Ok(()));
        // Haber insistido no alarga el bloqueo.
        assert_eq!(limiter.attempt(ip(1), start + WINDOW), Ok(()));
    }

    #[test]
    fn acertar_limpia_solo_los_intentos_de_ese_cliente() {
        let limiter = Limiter::default();
        let now = Instant::now();
        for _ in 0..MAX_PER_CLIENT {
            limiter.attempt(ip(1), now).unwrap();
            limiter.attempt(ip(2), now).unwrap();
        }
        limiter.clear(ip(1));
        assert_eq!(limiter.attempt(ip(1), now), Ok(()));
        assert_eq!(limiter.attempt(ip(2), now), Err(WINDOW));
    }

    #[test]
    fn el_tope_global_acota_la_memoria_y_tambien_caduca() {
        let limiter = Limiter::default();
        let now = Instant::now();
        let accepted = (0..=255).filter(|n| limiter.attempt(ip(*n), now).is_ok()).count();
        assert_eq!(accepted, MAX_TOTAL);
        assert_eq!(limiter.0.lock().unwrap().len(), MAX_TOTAL);
        assert_eq!(limiter.attempt(ip(255), now + WINDOW), Ok(()));
    }
}
