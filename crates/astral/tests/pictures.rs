//! Pictures and banners: what is made of them, who gets them, and where they go after.

mod fake;

use std::io::Cursor;
use std::sync::atomic::Ordering;
use std::time::Duration;

use fake::Fake;
use fake::buckets::DOT;
use gif::{ColorOutput, DecodeOptions, Encoder, Frame, Repeat};
use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
use reqwest::{Client, Response, StatusCode};
use shared::{
    Change, Device, Edit, Edited, FRIENDS, Kind, LARGEST_PICTURE, Mine, PICTURES, PROFILE, Shown,
    Theirs,
};
use tokio::time::{sleep, timeout};

const RED: Rgb<u8> = Rgb([200, 30, 30]);

struct Someone<'a> {
    fake: &'a Fake,
    id: String,
    key: String,
}

impl<'a> Someone<'a> {
    async fn new(fake: &'a Fake, name: &str) -> Self {
        let discord = format!("{name}'s Discord");
        let person = fake.store.join(discord, name.to_string()).await.unwrap();
        let device = Device::new("Inn", Kind::Pc);
        let key = fake.store.sign_in(person.id.clone(), device).await.unwrap();
        let id = person.id;
        Self { fake, id, key }
    }

    async fn get(&self, path: &str) -> Response {
        let asked = Client::new().get(self.fake.url(path));
        asked.bearer_auth(&self.key).send().await.unwrap()
    }

    async fn post(&self, path: &str, what: &impl serde::Serialize) -> Response {
        let asked = Client::new().post(self.fake.url(path)).json(what);
        asked.bearer_auth(&self.key).send().await.unwrap()
    }

    async fn befriends(&self, other: &Someone<'_>) {
        for (one, other) in [(self, other), (other, self)] {
            let theirs: shared::Friends = other.get(FRIENDS).await.json().await.unwrap();
            let add = Change::Add { code: theirs.code };
            assert_eq!(one.post(FRIENDS, &add).await.status(), StatusCode::OK);
        }
    }

    async fn edits(&self, edit: Edit) -> Edited {
        self.post(PROFILE, &edit).await.json().await.unwrap()
    }

    async fn shows(&self, what: &str, to: Shown) {
        let what = what.to_string();
        assert_eq!(self.edits(Edit::Show { what, to }).await, Edited::Done);
    }

    async fn puts(&self, what: &str, file: impl Into<reqwest::Body>) -> Response {
        let url = self.fake.url(&format!("{PICTURES}/{what}"));
        let asked = Client::new().put(url).body(file);
        asked.bearer_auth(&self.key).send().await.unwrap()
    }

    async fn hangs(&self, what: &str, file: Vec<u8>) {
        let went: Edited = self.puts(what, file).await.json().await.unwrap();
        assert_eq!(went, Edited::Done);
    }

    async fn is_told(&self, file: Vec<u8>) -> String {
        match self.puts("picture", file).await.json().await.unwrap() {
            Edited::Wrong { why } => why,
            other => panic!("{other:?}"),
        }
    }

    /// Which version is on their own profile.
    async fn has(&self, what: &str) -> Option<String> {
        let mine: Mine = self.get(PROFILE).await.json().await.unwrap();
        let mut things = mine.things.into_iter().map(|filled| filled.said);
        things.find(|said| said.what == what).map(|said| said.text)
    }

    async fn sees(&self, friend: &Someone<'_>, version: &str) -> Response {
        let picture = format!("{PICTURES}/{}/{version}", friend.id);
        self.get(&picture).await
    }

    /// Puts one up and gets it back, the way it is kept.
    async fn gets_back(&self, what: &str, file: Vec<u8>) -> (String, Vec<u8>) {
        self.hangs(what, file).await;
        let version = self.has(what).await.unwrap();
        let kept = self.sees(self, &version).await;
        assert_eq!(kept.status(), StatusCode::OK);
        (version, kept.bytes().await.unwrap().to_vec())
    }
}

fn file(picture: impl Into<DynamicImage>, format: ImageFormat) -> Vec<u8> {
    let mut file = Cursor::new(Vec::new());
    picture.into().write_to(&mut file, format).unwrap();
    file.into_inner()
}

/// Red at the top and blue below.
fn flag(wide: u32, high: u32) -> RgbImage {
    RgbImage::from_fn(wide, high, |_, y| match y < high / 2 {
        true => RED,
        false => Rgb([30, 30, 200]),
    })
}

/// A photo from a phone held sideways, that says where it was taken.
fn photo(wide: u32, high: u32) -> Vec<u8> {
    let plain = file(flag(wide, high), ImageFormat::Jpeg);
    let mut said = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01".to_vec();
    said.extend(b"\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0");
    said.extend(b"47.475 -122.21");
    let long = (said.len() + 2) as u16;
    let mut photo = plain[..2].to_vec();
    photo.extend([0xff, 0xe1]);
    photo.extend(long.to_be_bytes());
    photo.extend(said);
    photo.extend(&plain[2..]);
    photo
}

fn has(file: &[u8], words: &[u8]) -> bool {
    file.windows(words.len()).any(|part| part == words)
}

fn waving(wide: u16, high: u16, frames: u8) -> Vec<u8> {
    let mut file = Vec::new();
    let palette = [200, 30, 30, 30, 30, 200];
    let mut gif = Encoder::new(&mut file, wide, high, &palette).unwrap();
    gif.set_repeat(Repeat::Infinite).unwrap();
    for frame in 0..frames {
        let mut dots = Frame::from_indexed_pixels(
            wide,
            high,
            vec![frame % 2; usize::from(wide) * usize::from(high)],
            None,
        );
        dots.delay = 7;
        gif.write_frame(&dots).unwrap();
        let note = b"47.475 -122.21";
        gif.write_raw_extension(gif::AnyExtension(0xfe), &[note])
            .unwrap();
    }
    drop(gif);
    file
}

async fn until(what: impl Fn() -> bool) {
    let wait = async {
        while !what() {
            sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(Duration::from_secs(10), wait).await.unwrap();
}

#[tokio::test]
async fn a_photo_comes_out_upright_and_says_nothing_about_where() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let photo = photo(1200, 600);
    assert!(has(&photo, b"47.475"));

    let (version, kept) = anju.gets_back("picture", photo).await;
    assert!(version.ends_with(".jpg"), "{version}");
    assert!(!has(&kept, b"47.475") && !has(&kept, b"Exif"));
    let kept = image::load_from_memory(&kept).unwrap().into_rgb8();
    assert_eq!(kept.dimensions(), (512, 1024));
    // Turned a quarter to the right, the red that was on top is on the right.
    assert!(kept.get_pixel(500, 500)[0] > 150, "not turned");
    assert!(kept.get_pixel(10, 500)[2] > 150, "not turned");
}

#[tokio::test]
async fn a_drawing_keeps_what_is_see_through() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let mut drawing = RgbaImage::from_pixel(40, 20, Rgba([1, 2, 3, 0]));
    drawing.put_pixel(3, 4, Rgba([250, 100, 0, 255]));

    for format in [ImageFormat::Png, ImageFormat::WebP] {
        let drawn = file(drawing.clone(), format);
        let (version, kept) = anju.gets_back("banner", drawn).await;
        assert!(version.ends_with(".png"), "{version}");
        let kept = image::load_from_memory(&kept).unwrap();
        assert_eq!(kept.into_rgba8(), drawing);
    }
}

#[tokio::test]
async fn a_banner_can_be_wider_than_a_picture() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let wide = file(flag(3000, 300), ImageFormat::Png);
    for (what, dots) in [("picture", (1024, 102)), ("banner", (2048, 205))] {
        let (_, kept) = anju.gets_back(what, wide.clone()).await;
        let kept = image::load_from_memory(&kept).unwrap().into_rgb8();
        assert_eq!(kept.dimensions(), dots);
    }
}

#[tokio::test]
async fn a_gif_keeps_moving_and_nothing_else() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let gif = waving(30, 20, 5);
    assert!(has(&gif, b"47.475"));

    let (version, kept) = anju.gets_back("picture", gif).await;
    assert!(version.ends_with(".gif"), "{version}");
    assert!(!has(&kept, b"47.475"));
    let mut how = DecodeOptions::new();
    how.set_color_output(ColorOutput::RGBA);
    let mut frames = how.read_info(&kept[..]).unwrap();
    let mut seen = Vec::new();
    while let Some(frame) = frames.read_next_frame().unwrap() {
        assert_eq!((frame.width, frame.height, frame.delay), (30, 20, 7));
        seen.push(frame.buffer[0]);
    }
    assert_eq!(seen, [200, 30, 200, 30, 200]);
    assert_eq!(frames.repeat(), Repeat::Infinite);

    let told = anju.is_told(waving(1100, 10, 2)).await;
    assert!(told.contains("1100 by 10"), "{told}");
    anju.hangs("banner", waving(1100, 10, 2)).await;
}

#[tokio::test]
async fn what_is_no_picture_is_turned_down() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let page = b"<svg onload=alert(1)>".to_vec();
    let mut half = file(flag(200, 200), ImageFormat::Png);
    half.truncate(300);
    let mut half_gif = waving(30, 20, 5);
    half_gif.truncate(20);
    for bad in [Vec::new(), page, half, half_gif] {
        let told = anju.is_told(bad).await;
        assert!(told.contains("can't be opened"), "{told}");
    }

    // Only says it's enormous. Opening it would take gigabytes.
    let mut bomb = DOT.to_vec();
    bomb[16..24].copy_from_slice(&[0, 0, 0x40, 0, 0, 0, 0x40, 0]);
    let sum = crc(&bomb[12..29]);
    bomb[29..33].copy_from_slice(&sum.to_be_bytes());
    let told = anju.is_told(bomb).await;
    assert!(told.contains("too big"), "{told}");

    let huge = vec![0; LARGEST_PICTURE as usize + 1];
    let url = fake.url(&format!("{PICTURES}/picture"));
    let asked = Client::new().put(url).body(huge).bearer_auth(&anju.key);
    // It can stop listening before all of it was sent.
    if let Ok(answer) = asked.send().await {
        assert_eq!(answer.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }
    let elsewhere = anju.puts("about", DOT).await;
    assert_eq!(elsewhere.status(), StatusCode::NOT_FOUND);
    let words = Edit::Fill {
        what: "picture".to_string(),
        text: "01ABC.png".to_string(),
    };
    assert!(matches!(anju.edits(words).await, Edited::Wrong { .. }));
    assert_eq!(anju.has("picture").await, None);
    assert!(fake.bucket.names().is_empty());
}

fn crc(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |sum, byte| {
        (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
            (sum >> 1) ^ (0xedb8_8320 * (sum & 1))
        })
    })
}

#[tokio::test]
async fn only_friends_it_is_shown_to_can_get_it() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let kafei = Someone::new(&fake, "Kafei").await;
    let sakon = Someone::new(&fake, "Sakon").await;
    anju.befriends(&kafei).await;
    anju.hangs("picture", DOT.to_vec()).await;
    let version = anju.has("picture").await.unwrap();

    let theirs = kafei.get(&format!("{PROFILE}/{}", anju.id)).await;
    let theirs: Theirs = theirs.json().await.unwrap();
    assert_eq!(theirs.things[0].text, version);
    let got = kafei.sees(&anju, &version).await;
    assert_eq!(got.status(), StatusCode::OK);
    assert_eq!(got.headers()["content-type"], "image/png");
    assert_eq!(got.headers()["x-content-type-options"], "nosniff");
    let keep = got.headers()["cache-control"].to_str().unwrap();
    assert!(keep.starts_with("private"), "{keep}");

    assert_eq!(
        sakon.sees(&anju, &version).await.status(),
        StatusCode::NOT_FOUND
    );
    let url = fake.url(&format!("{PICTURES}/{}/{version}", anju.id));
    let nobody = reqwest::get(url).await.unwrap();
    assert_eq!(nobody.status(), StatusCode::UNAUTHORIZED);

    anju.shows("picture", Shown::default()).await;
    let hidden = kafei.sees(&anju, &version).await;
    assert_eq!(hidden.status(), StatusCode::NOT_FOUND);
    assert_eq!(anju.sees(&anju, &version).await.status(), StatusCode::OK);

    let join = Edit::Join {
        group: "close".to_string(),
        friends: vec![kafei.id.clone()],
    };
    assert_eq!(anju.edits(join).await, Edited::Done);
    let groups = vec!["close".to_string()];
    let close = Shown {
        everyone: false,
        groups,
    };
    anju.shows("picture", close).await;
    assert_eq!(kafei.sees(&anju, &version).await.status(), StatusCode::OK);
    // A new one is shown to the same friends.
    anju.hangs("picture", DOT.to_vec()).await;
    let newer = anju.has("picture").await.unwrap();
    assert_ne!(newer, version);
    assert_eq!(kafei.sees(&anju, &newer).await.status(), StatusCode::OK);

    let id = kafei.id.clone();
    anju.post(FRIENDS, &Change::Remove { id }).await;
    let gone = kafei.sees(&anju, &newer).await;
    assert_eq!(gone.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_nameplate_is_from_the_set_or_their_own() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let kafei = Someone::new(&fake, "Kafei").await;
    anju.befriends(&kafei).await;
    let (own, _) = anju.gets_back("nameplate", DOT.to_vec()).await;
    assert_eq!(kafei.sees(&anju, &own).await.status(), StatusCode::OK);

    let pick = |text: &str| Edit::Fill {
        what: "nameplate".to_string(),
        text: text.to_string(),
    };
    assert!(matches!(anju.edits(pick(&own)).await, Edited::Wrong { .. }));
    assert_eq!(anju.edits(pick("clover")).await, Edited::Done);
    assert_eq!(anju.has("nameplate").await.as_deref(), Some("clover"));
    until(|| fake.bucket.names().is_empty()).await;
    anju.hangs("nameplate", DOT.to_vec()).await;
    assert_eq!(fake.bucket.names().len(), 1);

    let refused = anju.puts("name-font", DOT.to_vec()).await;
    assert!(!refused.status().is_success());
    let large = file(
        RgbaImage::from_fn(1000, 1000, |x, y| {
            let mix = (x * 7919 + y * 104_729).wrapping_mul(2_654_435_761);
            Rgba(mix.to_be_bytes())
        }),
        ImageFormat::Png,
    );
    assert!(large.len() > 2 * 1024 * 1024);
    let (_, kept) = anju.gets_back("frame", large).await;
    assert!(kept.len() <= 2 * 1024 * 1024, "{}", kept.len());
}

#[tokio::test]
async fn a_picture_that_leaves_a_profile_leaves_the_bucket() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let clear = |what: &str| Edit::Clear {
        what: what.to_string(),
    };
    anju.hangs("banner", DOT.to_vec()).await;
    anju.hangs("picture", DOT.to_vec()).await;
    let first = anju.has("picture").await.unwrap();
    anju.hangs("picture", DOT.to_vec()).await;
    let second = anju.has("picture").await.unwrap();

    until(|| fake.bucket.names().len() == 2).await;
    let old = anju.sees(&anju, &first).await;
    assert_eq!(old.status(), StatusCode::NOT_FOUND);
    // All of one person's sit together.
    let mine = format!("{}/", anju.id);
    let names = fake.bucket.names();
    assert!(names.iter().all(|name| name.starts_with(&mine)));
    assert!(names.contains(&format!("{mine}{second}")));

    // The bucket can be down just then, and Astral can stop before it's back.
    fake.bucket.down.store(true, Ordering::SeqCst);
    assert_eq!(anju.edits(clear("picture")).await, Edited::Done);
    assert_eq!(anju.has("picture").await, None);
    sleep(Duration::from_millis(200)).await;
    let bucket = fake.bucket.clone();
    assert_eq!(bucket.names().len(), 2);
    let stopped = fake.stop();
    bucket.down.store(false, Ordering::SeqCst);
    let _fake = stopped.start().await;
    until(|| bucket.names().len() == 1).await;
}

#[tokio::test]
async fn a_bucket_that_is_down_changes_nothing() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    anju.hangs("picture", DOT.to_vec()).await;
    let version = anju.has("picture").await;

    fake.bucket.down.store(true, Ordering::SeqCst);
    let turned_down = anju.puts("picture", DOT).await;
    assert_eq!(turned_down.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(anju.has("picture").await, version);
    let later = anju.sees(&anju, version.as_ref().unwrap()).await;
    assert_eq!(later.status(), StatusCode::SERVICE_UNAVAILABLE);

    fake.bucket.down.store(false, Ordering::SeqCst);
    let now = anju.sees(&anju, version.as_ref().unwrap()).await;
    assert_eq!(now.status(), StatusCode::OK);
}

#[tokio::test]
async fn without_a_bucket_everything_else_still_works() {
    let fake = Fake::start_with(|astral| astral.with_bucket(None)).await;
    let anju = Someone::new(&fake, "Anju").await;
    let turned_down = anju.puts("picture", DOT).await;
    assert_eq!(turned_down.status(), StatusCode::SERVICE_UNAVAILABLE);
    let (what, text) = ("about".to_string(), "I run the inn".to_string());
    assert_eq!(anju.edits(Edit::Fill { what, text }).await, Edited::Done);
}
