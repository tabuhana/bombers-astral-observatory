//! What a program in the same process says and hears, as `local::Talk` is for others.

use std::marker::PhantomData;
use std::sync::Arc;

use anyhow::Result;
use serde::de::DeserializeOwned;
use shared::{Call, CallHeard, Heard, News, Outbox, Play};

use crate::programs::Programs;
use crate::staying::Staying;

/// `S` is what it says and `H` what it hears. Dropping it closes it.
pub struct Near<S, H, K: PartialEq> {
    staying: Arc<Staying>,
    number: u32,
    hears: Arc<Outbox<K>>,
    close: fn(&Programs, u32),
    words: PhantomData<fn(S) -> H>,
}

impl<S, H: DeserializeOwned, K: PartialEq> Near<S, H, K> {
    fn new(
        staying: Arc<Staying>,
        open: impl FnOnce(&Programs) -> (u32, Arc<Outbox<K>>),
        close: fn(&Programs, u32),
    ) -> Self {
        let (number, hears) = open(&staying.programs);
        Self {
            staying,
            number,
            hears,
            close,
            words: PhantomData,
        }
    }

    /// None once it went off, or took nothing for too long. Giving up halfway loses
    /// nothing. Only one may wait here at a time.
    pub async fn hear(&self) -> Result<Option<H>> {
        let line = tokio::select! {
            line = self.hears.next() => line,
            () = self.staying.until_gone() => None,
        };
        Ok(line.map(|line| serde_json::from_str(&line)).transpose()?)
    }
}

impl<S, H, K: PartialEq> Drop for Near<S, H, K> {
    fn drop(&mut self) {
        (self.close)(&self.staying.programs, self.number);
    }
}

impl Near<(), News, ()> {
    pub(crate) fn open(staying: Arc<Staying>) -> Self {
        let open = |here: &Programs| here.screens.open();
        Self::new(staying, open, |here, number| here.screens.close(number))
    }
}

impl Near<Play, Heard, String> {
    pub(crate) fn open(staying: Arc<Staying>) -> Self {
        let open = |here: &Programs| here.talks.open();
        Self::new(staying, open, |here, number| here.talks.close(number))
    }

    pub fn say(&self, play: Play) {
        self.staying.programs.talks.asked(self.number, play);
    }
}

impl Near<Call, CallHeard, ()> {
    pub(crate) fn open(staying: Arc<Staying>) -> Self {
        let open = |here: &Programs| here.calls.open();
        Self::new(staying, open, |here, number| here.calls.close(number))
    }

    pub fn say(&self, call: Call) {
        self.staying.programs.calls.asked(self.number, call);
    }
}
