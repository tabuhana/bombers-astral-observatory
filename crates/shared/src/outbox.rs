use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

use tokio::sync::Notify;

const MOST: usize = 4 * 1024 * 1024;

/// What waits to be sent to one reader. `K` is what a newer place replaces an older by.
pub struct Outbox<K> {
    waiting: Mutex<Waiting<K>>,
    wake: Notify,
}

struct Waiting<K> {
    sure: VecDeque<String>,
    places: VecDeque<(K, String)>,
    size: usize,
    closed: bool,
}

impl<K> Default for Outbox<K> {
    fn default() -> Self {
        Self {
            waiting: Mutex::new(Waiting {
                sure: VecDeque::new(),
                places: VecDeque::new(),
                size: 0,
                closed: false,
            }),
            wake: Notify::new(),
        }
    }
}

impl<K: PartialEq> Outbox<K> {
    /// All of these arrive, in order. A reader that takes none of them is let go.
    pub fn sure(&self, text: String) {
        let mut waiting = self.waiting();
        waiting.size += text.len();
        waiting.sure.push_back(text);
        if waiting.size > MOST {
            waiting.closed = true;
        }
        drop(waiting);
        self.wake.notify_one();
    }

    /// Takes the turn of an older one that still waits.
    pub fn place(&self, key: K, text: String) {
        let mut waiting = self.waiting();
        match waiting.places.iter_mut().find(|(older, _)| *older == key) {
            Some((_, older)) => *older = text,
            None => waiting.places.push_back((key, text)),
        }
        drop(waiting);
        self.wake.notify_one();
    }

    pub fn close(&self) {
        self.waiting().closed = true;
        self.wake.notify_one();
    }

    /// None once it's closed. Only one may wait here at a time.
    pub async fn next(&self) -> Option<String> {
        loop {
            {
                let mut waiting = self.waiting();
                if waiting.closed {
                    return None;
                }
                if let Some(text) = waiting.sure.pop_front() {
                    waiting.size -= text.len();
                    return Some(text);
                }
                if let Some((_, text)) = waiting.places.pop_front() {
                    return Some(text);
                }
            }
            self.wake.notified().await;
        }
    }

    fn waiting(&self) -> MutexGuard<'_, Waiting<K>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sure_ones_all_come_and_only_the_newest_place() {
        let out = Outbox::default();
        out.place("anju", "here".to_string());
        out.sure("one".to_string());
        out.place("kafei", "there".to_string());
        out.place("anju", "further".to_string());
        out.sure("two".to_string());

        for expected in ["one", "two", "further", "there"] {
            assert_eq!(out.next().await.unwrap(), expected);
        }
        out.close();
        assert_eq!(out.next().await, None);
    }

    #[tokio::test]
    async fn a_reader_who_takes_nothing_is_let_go() {
        let out = Outbox::<u8>::default();
        for _ in 0..5 {
            out.sure("a".repeat(MOST / 4));
        }
        assert_eq!(out.next().await, None);
    }
}
