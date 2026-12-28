//! The codes that sign a phone in without Discord: shown on a computer, scanned by the
//! phone, and good only once the computer was told which two digits the phone shows.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Result;
use shared::{Device, FromAstral, LetIn, fingerprint, new_digits, new_secret};
use tokio::sync::Notify;
use tokio::time::timeout;

use crate::store::now;

/// Kept in memory: a restart only means showing another one.
pub struct Codes {
    lasts: Duration,
    /// By the fingerprint of what's scanned.
    all: Mutex<HashMap<String, Code>>,
    changed: Notify,
}

struct Code {
    person: String,
    /// The computer that shows it.
    by: String,
    /// In seconds since 1970.
    until: i64,
    step: Step,
}

enum Step {
    Shown,
    Taken(Taken),
    Fits(Taken),
    No(Taken),
}

struct Taken {
    /// What the computer is told to call it.
    asking: String,
    device: Device,
    digits: String,
    /// The fingerprint of what only this browser has.
    begun: String,
}

/// For the phone that took one.
pub struct Took {
    pub begun: String,
    pub digits: String,
    pub until: i64,
    pub person: String,
    pub by: String,
}

pub enum Turn {
    Waits,
    In { person: String, device: Device },
    No,
    Over,
}

impl Codes {
    pub fn new(lasts: Duration) -> Self {
        Self {
            lasts,
            all: Mutex::default(),
            changed: Notify::new(),
        }
    }

    /// The one before it ends.
    pub fn make(&self, person: String, by: String) -> Result<(String, i64)> {
        let secret = new_secret()?;
        let until = now()? + self.lasts.as_secs() as i64;
        self.hide(&by);
        let code = Code {
            person,
            by,
            until,
            step: Step::Shown,
        };
        self.all().insert(fingerprint(&secret), code);
        Ok((secret, until))
    }

    pub fn hide(&self, by: &str) {
        self.all().retain(|_, code| code.by != by);
        self.changed.notify_waiters();
    }

    /// Whose it is. Uses nothing up.
    pub fn whose(&self, secret: &str) -> Option<String> {
        let all = self.all();
        let code = all.get(&fingerprint(secret))?;
        matches!(code.step, Step::Shown).then(|| code.person.clone())
    }

    pub fn take(&self, secret: &str, device: Device) -> Result<Option<Took>> {
        let (begun, digits, asking) = (new_secret()?, new_digits()?, new_secret()?);
        let mut all = self.all();
        let code = all.get_mut(&fingerprint(secret));
        let Some(code) = code.filter(|code| matches!(code.step, Step::Shown)) else {
            return Ok(None);
        };
        code.step = Step::Taken(Taken {
            asking,
            device,
            digits: digits.clone(),
            begun: fingerprint(&begun),
        });
        Ok(Some(Took {
            begun,
            digits,
            until: code.until,
            person: code.person.clone(),
            by: code.by.clone(),
        }))
    }

    /// What the computer that shows the code has to ask, while a phone waits for it.
    pub fn asking(&self, by: &str) -> Option<FromAstral> {
        let all = self.all();
        all.values().find_map(|code| match &code.step {
            Step::Taken(taken) if code.by == by => Some(FromAstral::Phone {
                asking: taken.asking.clone(),
                device: taken.device.clone(),
                until: code.until,
            }),
            _ => None,
        })
    }

    pub fn answer(&self, by: &str, asking: &str, digits: Option<&str>) -> LetIn {
        let mut all = self.all();
        let code = all.values_mut().find(|code| {
            code.by == by && matches!(&code.step, Step::Taken(taken) if taken.asking == asking)
        });
        let Some(code) = code else {
            return LetIn::Over;
        };
        let Step::Taken(taken) = std::mem::replace(&mut code.step, Step::Shown) else {
            return LetIn::Over;
        };
        let fits = digits == Some(taken.digits.as_str());
        code.step = match fits {
            true => Step::Fits(taken),
            false => Step::No(taken),
        };
        drop(all);
        self.changed.notify_waiters();
        match fits {
            true => LetIn::SignedIn,
            false => LetIn::No,
        }
    }

    /// For the phone, as soon as there's something to say. An answer is only given once.
    pub async fn wait(&self, begun: &str, longest: Duration) -> Turn {
        let begun = fingerprint(begun);
        let answered = async {
            loop {
                let mut changed = std::pin::pin!(self.changed.notified());
                changed.as_mut().enable();
                match self.turn(&begun) {
                    Turn::Waits => changed.await,
                    turn => return turn,
                }
            }
        };
        timeout(longest, answered).await.unwrap_or(Turn::Waits)
    }

    fn turn(&self, begun: &str) -> Turn {
        let mut all = self.all();
        let theirs = all.iter().find(|(_, code)| match &code.step {
            Step::Shown => false,
            Step::Taken(taken) | Step::Fits(taken) | Step::No(taken) => taken.begun == begun,
        });
        let Some((secret, code)) = theirs else {
            return Turn::Over;
        };
        if matches!(code.step, Step::Taken(_)) {
            return Turn::Waits;
        }
        let secret = secret.clone();
        match all.remove(&secret) {
            Some(Code {
                person,
                step: Step::Fits(Taken { device, .. }),
                ..
            }) => Turn::In { person, device },
            _ => Turn::No,
        }
    }

    /// Without those that ran out.
    fn all(&self) -> MutexGuard<'_, HashMap<String, Code>> {
        let mut all = self.all.lock().unwrap_or_else(PoisonError::into_inner);
        let now = now().unwrap_or(i64::MAX);
        all.retain(|_, code| code.until > now);
        all
    }
}

#[cfg(test)]
mod tests {
    use shared::Kind;

    use super::*;

    const SOON: Duration = Duration::from_millis(20);

    fn codes() -> Codes {
        Codes::new(Duration::from_secs(60))
    }

    fn phone() -> Device {
        Device::new("iPhone", Kind::Phone)
    }

    fn asking(codes: &Codes) -> String {
        match codes.asking("inn") {
            Some(FromAstral::Phone { asking, .. }) => asking,
            other => panic!("{other:?}"),
        }
    }

    fn take(codes: &Codes) -> Took {
        let (secret, _) = codes.make("anju".into(), "inn".into()).unwrap();
        assert_eq!(codes.whose(&secret).as_deref(), Some("anju"));
        let took = codes.take(&secret, phone()).unwrap().unwrap();
        assert!(codes.whose(&secret).is_none());
        assert!(codes.take(&secret, phone()).unwrap().is_none());
        took
    }

    #[tokio::test]
    async fn the_right_digits_let_one_phone_in_once() {
        let codes = codes();
        let took = take(&codes);
        assert!(matches!(codes.wait(&took.begun, SOON).await, Turn::Waits));
        assert!(matches!(codes.wait("guess", SOON).await, Turn::Over));

        let asking = asking(&codes);
        assert_eq!(
            codes.answer("kitchen", &asking, Some(&took.digits)),
            LetIn::Over
        );
        assert_eq!(
            codes.answer("inn", &asking, Some(&took.digits)),
            LetIn::SignedIn
        );
        assert_eq!(
            codes.answer("inn", &asking, Some(&took.digits)),
            LetIn::Over
        );
        let Turn::In { person, device } = codes.wait(&took.begun, SOON).await else {
            panic!("not let in");
        };
        assert_eq!((person.as_str(), device), ("anju", phone()));
        assert!(matches!(codes.wait(&took.begun, SOON).await, Turn::Over));
    }

    #[tokio::test]
    async fn wrong_digits_end_it() {
        for digits in [Some("no"), None] {
            let codes = codes();
            let took = take(&codes);
            let asking = asking(&codes);
            assert_eq!(codes.answer("inn", &asking, digits), LetIn::No);
            assert_eq!(
                codes.answer("inn", &asking, Some(&took.digits)),
                LetIn::Over
            );
            assert!(matches!(codes.wait(&took.begun, SOON).await, Turn::No));
        }
    }

    #[tokio::test]
    async fn a_phone_that_waits_hears_it_at_once() {
        let codes = codes();
        let took = take(&codes);
        let asking = asking(&codes);
        let long = Duration::from_secs(20);
        let (turn, _) = tokio::join!(codes.wait(&took.begun, long), async {
            tokio::time::sleep(SOON).await;
            codes.answer("inn", &asking, Some(&took.digits))
        });
        assert!(matches!(turn, Turn::In { .. }));
    }

    #[tokio::test]
    async fn a_new_one_hiding_it_and_time_all_end_a_code() {
        let codes = codes();
        let (first, _) = codes.make("anju".into(), "inn".into()).unwrap();
        let took = take(&codes);
        assert!(codes.whose(&first).is_none());
        codes.hide("inn");
        assert!(matches!(codes.wait(&took.begun, SOON).await, Turn::Over));

        let codes = Codes::new(Duration::ZERO);
        let (secret, _) = codes.make("anju".into(), "inn".into()).unwrap();
        assert!(codes.whose(&secret).is_none());
    }
}
