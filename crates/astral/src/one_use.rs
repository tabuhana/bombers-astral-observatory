use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Result;
use shared::new_secret;

/// Things handed out under a code that works once, and not for long. Kept in
/// memory: a restart only means signing in again.
pub struct OneUse<T> {
    kept: Mutex<HashMap<String, (Instant, T)>>,
    lasts: Duration,
}

impl<T> OneUse<T> {
    pub fn new(lasts: Duration) -> Self {
        Self {
            kept: Mutex::default(),
            lasts,
        }
    }

    pub fn keep(&self, thing: T) -> Result<String> {
        let code = new_secret()?;
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.retain(|_, (since, _)| since.elapsed() < self.lasts);
        kept.insert(code.clone(), (Instant::now(), thing));
        Ok(code)
    }

    pub fn take(&self, code: &str) -> Option<T> {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let (since, thing) = kept.remove(code)?;
        (since.elapsed() < self.lasts).then_some(thing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_works_once() {
        let codes = OneUse::new(Duration::from_secs(60));
        let code = codes.keep("anju").unwrap();

        assert_eq!(codes.take("guess"), None);
        assert_eq!(codes.take(&code), Some("anju"));
        assert_eq!(codes.take(&code), None);
    }

    #[test]
    fn a_code_runs_out() {
        let codes = OneUse::new(Duration::ZERO);
        let code = codes.keep("anju").unwrap();

        assert_eq!(codes.take(&code), None);
    }
}
