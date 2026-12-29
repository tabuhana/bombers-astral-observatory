//! Today's server with made-up people, and people who are signed in to Astral.
#![allow(dead_code, reason = "each program of tests uses its own part")]

use std::fs;

use crate::fake::{Fake, reach, seal};
use astral::old::{
    Came, Copy, Numbers, Old, OldMessage, OldPair, OldPerson, OldPicture, OldRead, State, bring,
};
use astral::{Person, Store};
use futures_util::{SinkExt, StreamExt};
use reqwest::Client;
use reqwest_websocket::{Message as Line, Upgrade, WebSocket};
use shared::{
    CONNECT, Change, Changed, Device, Do, FRIENDS, Friends, FromAstral, Kind, LookUp, Message,
    Mine, Near, PROFILE, Status, ToAstral, Told,
};
use tempfile::TempDir;

/// Today's server. `messages` is everything there ever was, and a run gets what is new.
pub struct There {
    pub people: Vec<OldPerson>,
    pub pairs: Vec<OldPair>,
    pub reads: Vec<OldRead>,
    pub messages: Vec<OldMessage>,
    pub number: i64,
    pub folder: TempDir,
}

pub const DAY: i64 = 1_790_000_000_000;

impl There {
    /// Anju, Kafei and Cremia, who are all friends.
    pub fn new() -> Self {
        let mut there = Self {
            people: Vec::new(),
            pairs: Vec::new(),
            reads: Vec::new(),
            messages: Vec::new(),
            number: 0,
            folder: tempfile::tempdir().unwrap(),
        };
        for (at, name) in ["anju", "kafei", "cremia"].into_iter().enumerate() {
            there.joins(name, at + 1);
        }
        for (one, other) in [("anju", "kafei"), ("anju", "cremia"), ("cremia", "kafei")] {
            there.are(one, other, State::Accepted, one);
        }
        there
    }

    pub fn joins(&mut self, name: &str, number: usize) {
        self.people.push(OldPerson {
            id: name.to_string(),
            discord: Some(format!("{name}'s Discord")),
            name: name.to_string(),
            code: format!("0000-0000-0000-000{number}"),
            joined: 5,
            ..Default::default()
        });
    }

    pub fn person(&mut self, name: &str) -> &mut OldPerson {
        self.people.iter_mut().find(|one| one.id == name).unwrap()
    }

    pub fn are(&mut self, one: &str, other: &str, state: State, by: &str) {
        self.are_nothing(one, other);
        self.pairs.push(OldPair {
            one: one.to_string(),
            other: other.to_string(),
            state,
            by: by.to_string(),
            since: 7,
        });
    }

    pub fn are_nothing(&mut self, one: &str, other: &str) {
        self.pairs
            .retain(|pair| (&*pair.one, &*pair.other) != (one, other));
    }

    pub fn write(&mut self, from: &str, to: &str, words: &str) -> String {
        let id = format!("m{:03}", self.messages.len());
        self.messages.push(OldMessage {
            id: id.clone(),
            from: from.to_string(),
            to: to.to_string(),
            at: DAY + self.messages.len() as i64 * 1000,
            words: words.to_string(),
            ..Default::default()
        });
        self.change(&id, |_| {});
        id
    }

    pub fn change(&mut self, id: &str, change: impl FnOnce(&mut OldMessage)) {
        self.number += 1;
        let message = self.messages.iter_mut().find(|one| one.id == id).unwrap();
        change(message);
        message.number = self.number;
    }

    pub fn edits(&mut self, id: &str, words: &str) {
        let at = self.number;
        self.change(id, |message| {
            message.words = words.to_string();
            message.edited = Some(DAY + at);
        });
    }

    pub fn deletes(&mut self, id: &str) {
        self.change(id, |message| {
            message.deleted = true;
            message.words.clear();
        });
    }

    pub fn reads(&mut self, person: &str, friend: &str, id: &str) {
        self.reads
            .retain(|one| (&*one.person, &*one.friend) != (person, friend));
        self.reads.push(OldRead {
            person: person.to_string(),
            friend: friend.to_string(),
            at: 0,
            id: Some(id.to_string()),
        });
    }

    pub fn puts(&self, kind: &str, id: &str, name: &str, picture: &[u8]) {
        let folder = self.folder.path().join(kind).join(id);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(name), picture).unwrap();
    }

    /// What it says of everything after this number, in the order it was changed.
    pub fn says(&self, after: i64) -> Old {
        let mut messages = self.messages.clone();
        messages.retain(|message| message.number > after);
        messages.sort_by_key(|message| message.number);
        Old {
            people: self.people.clone(),
            pairs: self.pairs.clone(),
            reads: self.reads.clone(),
            messages,
            invites: 0,
            upto: self.number,
            counter: self.number,
        }
    }

    pub async fn run(&self, fake: &Fake) -> (Numbers, Vec<Came>) {
        self.tries(fake).await.unwrap()
    }

    pub async fn tries(&self, fake: &Fake) -> anyhow::Result<(Numbers, Vec<Came>)> {
        let after = fake.store.old_before().await.unwrap().upto;
        let old = self.says(after);
        self.brings(fake, &fake.store, old, true).await
    }

    pub async fn brings(
        &self,
        fake: &Fake,
        store: &Store,
        old: Old,
        really: bool,
    ) -> anyhow::Result<(Numbers, Vec<Came>)> {
        let went = self.quietly(fake, store, old, really).await?;
        for came in &went.1 {
            fake.astral.hears_of(came.clone()).await.unwrap();
        }
        Ok(went)
    }

    /// Without telling the Astral that is on.
    pub async fn quietly(
        &self,
        fake: &Fake,
        store: &Store,
        old: Old,
        really: bool,
    ) -> anyhow::Result<(Numbers, Vec<Came>)> {
        let bucket = reach(&fake.pictures);
        let copy = Copy {
            store,
            seal: &seal("A"),
            bucket: really.then_some(&bucket),
            folder: self.folder.path(),
        };
        bring(&copy, old).await
    }
}

pub fn picture(x: f64) -> Option<OldPicture> {
    Some(OldPicture {
        changed: 1,
        x,
        y: 50.0,
        scale: 1.0,
    })
}

/// Somebody who has signed in to Astral.
pub struct Here {
    pub me: Person,
    pub key: String,
    pub line: WebSocket,
    pub asks: u32,
    pub heard: Vec<FromAstral>,
}

impl Here {
    pub async fn new(fake: &Fake, name: &str) -> Self {
        let discord = format!("{name}'s Discord");
        let me = match fake.store.find(discord.clone()).await.unwrap() {
            Some(me) => me,
            None => fake.store.join(discord, name.to_string()).await.unwrap(),
        };
        let device = Device::new("Inn", Kind::Pc);
        let key = fake.store.sign_in(me.id.clone(), device).await.unwrap();
        let line = Client::new().get(fake.url(CONNECT)).bearer_auth(&key);
        let line = line.upgrade().send().await.unwrap();
        let mut here = Self {
            me,
            key,
            line: line.into_websocket().await.unwrap(),
            asks: 0,
            heard: Vec::new(),
        };
        here.says(&ToAstral::Friends).await;
        here
    }

    pub async fn says(&mut self, what: &ToAstral) {
        let what = serde_json::to_string(what).unwrap();
        self.line.send(Line::Text(what)).await.unwrap();
    }

    pub async fn asks(&mut self, what: impl FnOnce(u32) -> ToAstral) -> Told {
        self.asks += 1;
        let number = self.asks;
        self.says(&what(number)).await;
        loop {
            let Line::Text(said) = self.line.next().await.unwrap().unwrap() else {
                continue;
            };
            match serde_json::from_str(&said).unwrap() {
                FromAstral::Told { ask, told } if ask == number => return told,
                other => self.heard.push(other),
            }
        }
    }

    /// Everything Astral has said until now is heard after this.
    pub async fn settles(&mut self) {
        let friend = self.me.id.clone();
        let what = LookUp::Pins { friend };
        self.asks(|ask| ToAstral::LookUp { ask, what }).await;
    }

    pub async fn does(&mut self, what: Do) {
        let told = self.asks(|ask| ToAstral::Do { ask, what }).await;
        assert!(told == Told::Done);
    }

    pub async fn writes(&mut self, friend: &Person, words: &str) {
        let mark = format!("mark {}", self.asks);
        let friend = friend.id.clone();
        let words = words.to_string();
        let (reply, file, with) = (None, None, None);
        let write = Do::Write {
            friend,
            mark,
            words,
            reply,
            file,
            with,
        };
        self.does(write).await;
    }

    pub async fn page(&mut self, friend: &Person) -> Vec<Message> {
        let friend = friend.id.clone();
        let what = LookUp::Page {
            friend,
            near: Near::Newest,
            many: 200,
        };
        match self.asks(|ask| ToAstral::LookUp { ask, what }).await {
            Told::Page(page) => page.messages,
            _ => panic!("no page"),
        }
    }

    /// What this friend sees of them then.
    pub async fn idle(&mut self, fake: &Fake, on: bool, friend: &Here) -> Option<Status> {
        self.says(&ToAstral::Idle { on }).await;
        // It's heard before this is answered.
        self.page(&friend.me).await;
        friend.friends(fake).await.online[0].status
    }

    pub async fn words(&mut self, friend: &Person) -> Vec<String> {
        let page = self.page(friend).await.into_iter();
        page.map(|one| one.words.unwrap_or("deleted".to_string()))
            .collect()
    }

    pub async fn new_from(&mut self, fake: &Fake, friend: &Person) -> u32 {
        let again = Self::again(fake, self).await;
        let chats = again.iter().find_map(|said| match said {
            FromAstral::Chats { chats, .. } => Some(chats.clone()),
            _ => None,
        });
        let chat = chats
            .unwrap()
            .into_iter()
            .find(|chat| chat.friend == friend.id);
        chat.unwrap().new
    }

    /// What another of their computers hears at first.
    pub async fn again(fake: &Fake, here: &Self) -> Vec<FromAstral> {
        let line = Client::new().get(fake.url(CONNECT)).bearer_auth(&here.key);
        let line = line.upgrade().send().await.unwrap();
        let mut again = Self {
            me: here.me.clone(),
            key: here.key.clone(),
            line: line.into_websocket().await.unwrap(),
            asks: 0,
            heard: Vec::new(),
        };
        again.says(&ToAstral::Friends).await;
        again.settles().await;
        again.heard
    }

    pub async fn friends(&self, fake: &Fake) -> Friends {
        let friends = Client::new().get(fake.url(FRIENDS)).bearer_auth(&self.key);
        friends.send().await.unwrap().json().await.unwrap()
    }

    pub async fn names(&self, fake: &Fake) -> Vec<String> {
        let friends = self.friends(fake).await;
        let all = friends.online.into_iter().chain(friends.offline);
        let mut all: Vec<_> = all.map(|friend| friend.name).collect();
        all.sort();
        all
    }

    pub async fn changes(&self, fake: &Fake, change: Change) -> Changed {
        let asked = Client::new().post(fake.url(FRIENDS)).json(&change);
        let answer = asked.bearer_auth(&self.key).send().await.unwrap();
        answer.json().await.unwrap()
    }

    pub async fn profile(&self, fake: &Fake) -> Vec<(String, String, bool)> {
        let mine = Client::new().get(fake.url(PROFILE)).bearer_auth(&self.key);
        let mine: Mine = mine.send().await.unwrap().json().await.unwrap();
        let things = mine.things.into_iter();
        things
            .map(|one| (one.said.what, one.said.text, one.shown.everyone))
            .collect()
    }
}

pub async fn account(fake: &Fake, name: &str) -> Person {
    let discord = format!("{name}'s Discord");
    fake.store.find(discord).await.unwrap().unwrap()
}
