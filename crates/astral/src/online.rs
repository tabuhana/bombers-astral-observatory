use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Who is connected right now. Never saved: being connected is being online, and
/// when someone was around is nobody's business.
#[derive(Clone, Default)]
pub struct Online {
    lines: Arc<Mutex<HashMap<String, usize>>>,
}

impl Online {
    /// They are here until what this returns is dropped.
    pub fn arrive(&self, person: &str) -> Here {
        *self.lines().entry(person.to_string()).or_default() += 1;
        Here {
            online: self.clone(),
            person: person.to_string(),
        }
    }

    pub fn has(&self, person: &str) -> bool {
        self.lines().contains_key(person)
    }

    fn lines(&self) -> MutexGuard<'_, HashMap<String, usize>> {
        self.lines.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Here {
    online: Online,
    person: String,
}

impl Drop for Here {
    fn drop(&mut self) {
        let mut lines = self.online.lines();
        if let Some(open) = lines.get_mut(&self.person) {
            *open -= 1;
            if *open == 0 {
                lines.remove(&self.person);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn someone_is_here_until_their_last_computer_goes() {
        let online = Online::default();
        let desktop = online.arrive("anju");
        let laptop = online.arrive("anju");

        assert!(online.has("anju") && !online.has("kafei"));
        drop(desktop);
        assert!(online.has("anju"));
        drop(laptop);
        assert!(!online.has("anju"));
    }
}
