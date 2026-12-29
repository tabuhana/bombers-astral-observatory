//! A browser on the website, and a computer of the same person with its line open.
#![allow(dead_code, reason = "each program of tests uses its own part")]

use std::sync::Mutex;
use std::time::Duration;

use futures_util::stream::BoxStream;
use futures_util::{SinkExt, StreamExt};
use reqwest::header::{LOCATION, SET_COOKIE};
use reqwest::{Client, Method, Response, StatusCode, redirect};
use reqwest_websocket::{Message, Upgrade, WebSocket};
use serde_json::{Value, json};
use shared::{
    CONNECT, DEVICES, Device, Digits, FromAstral, GOT, Kind, LetIn, PHONE_CODE, PHONE_DIGITS,
    PhoneCode, QUICK, QuickNote, SignedIn, Themes, ToAstral,
};
use tokio::time::{sleep, timeout};

use crate::fake::Fake;

const SOON: Duration = Duration::from_secs(5);

pub fn a_note(words: &str, files: &[(&str, usize)]) -> Value {
    let files = files.iter().map(|(part, size)| {
        let kind = match part.starts_with("photo") {
            true => "image/jpeg",
            false => "audio/mp4",
        };
        json!({ "part": part, "type": kind, "size": size })
    });
    json!({ "made": 5, "words": words, "files": files.collect::<Vec<_>>() })
}

pub struct Browser<'a> {
    fake: &'a Fake,
    http: Client,
    cookies: Mutex<Vec<(String, String)>>,
    last: Mutex<String>,
}

impl<'a> Browser<'a> {
    pub fn new(fake: &'a Fake) -> Self {
        let stay = redirect::Policy::none();
        Self {
            fake,
            http: Client::builder().redirect(stay).build().unwrap(),
            cookies: Mutex::default(),
            last: Mutex::default(),
        }
    }

    pub fn with_key(fake: &'a Fake, key: &str) -> Self {
        let browser = Self::new(fake);
        let cookie = ("__Host-bombers".to_string(), key.to_string());
        browser.cookies.lock().unwrap().push(cookie);
        browser
    }

    /// Signed in with a code from this computer.
    pub async fn of(fake: &'a Fake, computer: &mut Computer<'a>) -> Self {
        let phone = Self::new(fake);
        let digits = phone.takes(&computer.code().await).await;
        let (asking, _) = computer.asked().await;
        let let_in = computer.says(&asking, Some(&digits)).await;
        assert_eq!(let_in, LetIn::SignedIn);
        let waited = phone.asks("code/wait", json!(null)).await;
        assert_eq!(waited, json!({ "says": "signed-in" }));
        phone
    }

    /// Gives the digits it shows.
    pub async fn takes(&self, code: &str) -> String {
        let take = json!({ "code": code, "device": { "name": "iPhone", "kind": "phone" } });
        let taken = self.asks("code/take", take).await;
        taken["digits"].as_str().unwrap().to_string()
    }

    pub fn key(&self) -> String {
        let cookies = self.cookies.lock().unwrap();
        let key = cookies.iter().find(|(name, _)| name == "__Host-bombers");
        key.unwrap().1.clone()
    }

    pub fn cookies(&self) -> String {
        let cookies = self.cookies.lock().unwrap();
        let cookies = cookies
            .iter()
            .map(|(name, value)| format!("{name}={value}"));
        cookies.collect::<Vec<_>>().join("; ")
    }

    /// The one that holds the key, as it was set last.
    pub fn last_cookie(&self) -> String {
        self.last.lock().unwrap().clone()
    }

    fn keep(&self, answer: &Response) {
        let mut cookies = self.cookies.lock().unwrap();
        for set in answer.headers().get_all(SET_COOKIE) {
            let set = set.to_str().unwrap();
            for part in ["Path=/", "HttpOnly", "Secure", "SameSite=Lax"] {
                assert!(set.contains(part), "{set}");
            }
            let (name, rest) = set.split_once('=').unwrap();
            let value = rest.split(';').next().unwrap();
            cookies.retain(|(there, _)| there != name);
            if !value.is_empty() {
                cookies.push((name.to_string(), value.to_string()));
            }
            if name == "__Host-bombers" {
                *self.last.lock().unwrap() = set.to_string();
            }
        }
    }

    pub async fn gets(&self, path: &str) -> Response {
        let asked = self.http.get(self.fake.site(&format!("/site/{path}")));
        let answer = asked.header("cookie", self.cookies()).send().await.unwrap();
        self.keep(&answer);
        answer
    }

    pub async fn sees(&self, path: &str) -> Value {
        let answer = self.gets(path).await;
        assert_eq!(answer.status(), StatusCode::OK, "{path}");
        assert_eq!(answer.headers()["cache-control"], "no-store", "{path}");
        answer.json().await.unwrap()
    }

    pub async fn says(&self, how: Method, path: &str, what: Option<Value>) -> Response {
        let mut asked = self.changes(how, path);
        if let Some(what) = what {
            asked = asked.json(&what);
        }
        let answer = asked.send().await.unwrap();
        self.keep(&answer);
        answer
    }

    fn changes(&self, how: Method, path: &str) -> reqwest::RequestBuilder {
        let asked = self
            .http
            .request(how, self.fake.site(&format!("/site/{path}")));
        asked
            .header("cookie", self.cookies())
            .header("origin", self.fake.site(""))
    }

    pub async fn asks(&self, path: &str, what: Value) -> Value {
        let answer = self.says(Method::POST, path, Some(what)).await;
        assert_eq!(answer.status(), StatusCode::OK, "{path}");
        answer.json().await.unwrap()
    }

    pub async fn sends(&self, path: &str, bytes: Vec<u8>) -> Response {
        let put = self.changes(Method::PUT, path).body(bytes);
        put.send().await.unwrap()
    }

    /// Where it ends.
    pub async fn goes_to_discord(&self, stay: &str) -> String {
        let back = self.up_to_the_way_back(stay).await;
        self.follows(&back).await
    }

    pub async fn up_to_the_way_back(&self, stay: &str) -> String {
        let start = format!("sign-in?stay={stay}&name=Browser+on+Windows&kind=browser");
        let there = next(&self.gets(&start).await);
        next(&self.http.get(there).send().await.unwrap())
    }

    pub async fn follows(&self, address: &str) -> String {
        let asked = self.http.get(address).header("cookie", self.cookies());
        let answer = asked.send().await.unwrap();
        self.keep(&answer);
        next(&answer)
    }

    pub async fn begins_note(&self, id: &str, words: &str, files: &[(&str, &[u8])]) -> Value {
        let sizes: Vec<_> = files
            .iter()
            .map(|(part, bytes)| (*part, bytes.len()))
            .collect();
        let note = a_note(words, &sizes);
        let says = self
            .says(Method::PUT, &format!("notes/{id}"), Some(note))
            .await;
        says.json().await.unwrap()
    }

    pub async fn puts(&self, id: &str, part: &str, bytes: &[u8]) -> Value {
        let answer = self
            .sends(&format!("notes/{id}/{part}"), bytes.to_vec())
            .await;
        assert_eq!(answer.status(), StatusCode::OK, "{part}");
        answer.json().await.unwrap()
    }

    /// The last thing it hears.
    pub async fn sends_note(&self, id: &str, words: &str, files: &[(&str, &[u8])]) -> Value {
        let mut says = self.begins_note(id, words, files).await;
        for (part, bytes) in files {
            if says["says"] == "go-on" {
                says = self.puts(id, part, bytes).await;
            }
        }
        says
    }

    pub async fn where_is(&self, id: &str) -> String {
        let says = self.asks("notes/now", json!({ "ids": [id] })).await;
        says["notes"][0]["now"].as_str().unwrap().to_string()
    }

    pub async fn takes_back(&self, id: &str) -> Value {
        let says = self
            .says(Method::DELETE, &format!("notes/{id}"), None)
            .await;
        says.json().await.unwrap()
    }

    pub async fn listens(&self) -> Listening {
        self.listens_to("news").await
    }

    pub async fn listens_to(&self, news: &str) -> Listening {
        let answer = self.gets(news).await;
        assert_eq!(answer.headers()["content-type"], "text/event-stream");
        let bytes = answer.bytes_stream();
        Listening {
            hears: bytes.map(|part| part.unwrap().to_vec()).boxed(),
            text: String::new(),
        }
    }
}

fn next(page: &Response) -> String {
    assert_eq!(page.status(), StatusCode::SEE_OTHER);
    page.headers()[LOCATION].to_str().unwrap().to_string()
}

pub struct Listening {
    hears: BoxStream<'static, Vec<u8>>,
    text: String,
}

impl Listening {
    pub async fn next(&mut self) -> Value {
        timeout(SOON, async {
            loop {
                if let Some((event, rest)) = self.text.split_once("\n\n") {
                    let event = event.to_string();
                    self.text = rest.to_string();
                    if let Some(data) = event.strip_prefix("data: ") {
                        return serde_json::from_str(data).unwrap();
                    }
                    continue;
                }
                let part = self.hears.next().await.expect("it ended");
                self.text += &String::from_utf8(part).unwrap();
            }
        })
        .await
        .unwrap()
    }

    pub async fn is_over(&mut self) -> bool {
        timeout(SOON, self.hears.next()).await.unwrap().is_none()
    }
}

pub struct Computer<'a> {
    pub fake: &'a Fake,
    pub id: String,
    pub key: String,
    pub line: Line,
}

pub struct Line(WebSocket);

impl Line {
    async fn open(fake: &Fake, key: &str) -> Self {
        let asked = Client::new().get(fake.url(CONNECT)).bearer_auth(key);
        let answer = asked.upgrade().send().await.unwrap();
        let mut line = answer.into_websocket().await.unwrap();
        let asks = serde_json::to_string(&ToAstral::Friends).unwrap();
        line.send(Message::Text(asks)).await.unwrap();
        Self(line)
    }

    /// None once it's over.
    pub async fn next_text(&mut self) -> Option<String> {
        let next = async {
            loop {
                match self.0.next().await {
                    Some(Ok(Message::Text(text))) => return Some(text),
                    Some(Ok(Message::Close { .. }) | Err(_)) | None => return None,
                    _ => {}
                }
            }
        };
        timeout(SOON, next).await.unwrap()
    }

    pub async fn hears<T>(&mut self, wanted: impl Fn(FromAstral) -> Option<T>) -> T {
        loop {
            let text = self.next_text().await.expect("the line is gone");
            if let Some(wanted) = wanted(serde_json::from_str(&text).unwrap()) {
                return wanted;
            }
        }
    }
}

impl<'a> Computer<'a> {
    pub async fn new(fake: &'a Fake, name: &str) -> Self {
        let discord = format!("{name}'s Discord");
        let person = fake.store.join(discord, name.to_string()).await.unwrap();
        Self::on(fake, person.id, "Inn").await
    }

    /// Of whoever has this Discord id.
    pub async fn of(fake: &'a Fake, discord: &str) -> Self {
        let person = fake.store.find(discord.to_string()).await.unwrap();
        Self::on(fake, person.unwrap().id, "Inn").await
    }

    /// Of the same person.
    pub async fn another(&self, name: &str) -> Self {
        Self::on(self.fake, self.id.clone(), name).await
    }

    async fn on(fake: &'a Fake, id: String, name: &str) -> Self {
        let device = Device::new(name, Kind::Pc);
        let key = fake.store.sign_in(id.clone(), device).await.unwrap();
        let line = Line::open(fake, &key).await;
        Self {
            fake,
            id,
            key,
            line,
        }
    }

    pub async fn comes_back(&mut self) {
        self.line = Line::open(self.fake, &self.key).await;
    }

    pub async fn asks(&self, how: Method, path: &str, what: Option<Value>) -> Response {
        let mut asked = Client::new().request(how, self.fake.url(path));
        if let Some(what) = what {
            asked = asked.json(&what);
        }
        asked.bearer_auth(&self.key).send().await.unwrap()
    }

    /// What a phone finds in the picture.
    pub async fn code(&self) -> String {
        let code = self.asks(Method::POST, PHONE_CODE, None).await;
        let code: PhoneCode = code.json().await.unwrap();
        let start = self.fake.site("/#");
        code.address.strip_prefix(&start).unwrap().to_string()
    }

    pub async fn asked(&mut self) -> (String, Device) {
        let asked = |said| match said {
            FromAstral::Phone { asking, device, .. } => Some((asking, device)),
            _ => None,
        };
        self.line.hears(asked).await
    }

    pub async fn says(&self, asking: &str, digits: Option<&str>) -> LetIn {
        let says = Digits {
            asking: asking.to_string(),
            digits: digits.map(str::to_string),
        };
        let says = serde_json::to_value(says).unwrap();
        let answer = self.asks(Method::POST, PHONE_DIGITS, Some(says)).await;
        answer.json().await.unwrap()
    }

    pub async fn devices(&self) -> Vec<SignedIn> {
        let devices = self.asks(Method::GET, DEVICES, None).await;
        devices.json().await.unwrap()
    }

    pub async fn signs_out(&self, id: &str) -> bool {
        let path = format!("{DEVICES}/{id}");
        let out = self.asks(Method::DELETE, &path, None).await;
        out.json().await.unwrap()
    }

    pub async fn themes(&mut self) -> Themes {
        let themes = |said| match said {
            FromAstral::Themes(themes) => Some(themes),
            _ => None,
        };
        self.line.hears(themes).await
    }

    /// The next number it hears.
    pub async fn notes_waiting(&mut self) -> u32 {
        let waiting = |said| match said {
            FromAstral::Quick { waiting } => Some(waiting),
            _ => None,
        };
        self.line.hears(waiting).await
    }

    pub async fn until_waiting(&mut self, wanted: u32) -> u32 {
        loop {
            let waiting = self.notes_waiting().await;
            if waiting == wanted {
                return waiting;
            }
        }
    }

    pub async fn next_note(&self) -> Option<QuickNote> {
        let next = self.asks(Method::POST, QUICK, None).await;
        next.json().await.unwrap()
    }

    pub async fn got(&self, id: &str) -> bool {
        let path = format!("{QUICK}/{id}/{GOT}");
        let got = self.asks(Method::POST, &path, None).await;
        got.json().await.unwrap()
    }
}

impl Fake {
    pub async fn until_bucket_has(&self, many: usize) {
        let wait = async {
            while self.bucket.names().len() != many {
                sleep(Duration::from_millis(10)).await;
            }
        };
        timeout(SOON, wait).await.unwrap();
    }
}
