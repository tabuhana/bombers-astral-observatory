use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Who is connected right now. Never saved: being connected is being online, and
/// when someone was around is nobody's business.
#[derive(Clone, Default)]
pub struct Online {
    lines: Arc<Mutex<HashMap<String, Lines>>>,
}

#[derive(Default)]
struct Lines {
    open: usize,
    /// Those of them where nobody is at the computer.
    idle: usize,
}

impl Online {
    /// They are here until what this returns is dropped.
    pub fn arrive(&self, person: &str) -> Here {
        self.lines().entry(person.to_string()).or_default().open += 1;
        Here {
            online: self.clone(),
            person: person.to_string(),
            idle: AtomicBool::new(false),
        }
    }

    pub fn has(&self, person: &str) -> bool {
        self.lines().contains_key(person)
    }

    /// Whether nobody is at any of their computers.
    pub fn is_idle(&self, person: &str) -> bool {
        let lines = self.lines();
        lines.get(person).is_some_and(|one| one.idle == one.open)
    }

    fn lines(&self) -> MutexGuard<'_, HashMap<String, Lines>> {
        self.lines.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Here {
    online: Online,
    person: String,
    idle: AtomicBool,
}

impl Here {
    /// Says whether that is new.
    pub fn idle(&self, on: bool) -> bool {
        let mut lines = self.online.lines();
        let new = self.idle.swap(on, Ordering::Relaxed) != on;
        if let Some(lines) = lines.get_mut(&self.person).filter(|_| new) {
            match on {
                true => lines.idle += 1,
                false => lines.idle -= 1,
            }
        }
        new
    }
}

impl Drop for Here {
    fn drop(&mut self) {
        let mut all = self.online.lines();
        if let Some(lines) = all.get_mut(&self.person) {
            lines.open -= 1;
            lines.idle -= usize::from(self.idle.load(Ordering::Relaxed));
            if lines.open == 0 {
                all.remove(&self.person);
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

    #[test]
    fn someone_is_idle_when_nobody_is_at_any_of_their_computers() {
        let online = Online::default();
        assert!(!online.is_idle("anju"));
        let desktop = online.arrive("anju");
        let laptop = online.arrive("anju");
        assert!(desktop.idle(true) && !desktop.idle(true));
        assert!(!online.is_idle("anju"));
        laptop.idle(true);
        assert!(online.is_idle("anju"));
        laptop.idle(false);
        drop(laptop);
        assert!(online.is_idle("anju"));
        drop(desktop);
        assert!(!online.is_idle("anju"));
    }
}
