//! What Bombers asks of the real `cup` for a phone, and for themes and quick notes.

mod computer;
#[path = "../../astral/tests/fake/mod.rs"]
mod fake;
#[path = "../../astral/tests/phone/mod.rs"]
mod phone;

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::Duration;

use computer::Computer;
use cup::{Answer, Ask, Screen, ask};
use fake::Fake;
use image::{ImageFormat, Rgb, RgbImage};
use phone::Browser;
use serde_json::json;
use shared::{
    Digits, Kind, LetIn, News, QuickNote, ThemeChange, ThemeChanged, Wallpaper, fingerprint,
};
use tokio::time::timeout;

const SEA: &str = "k3f9a7c1k3f9a7c1";

async fn asks(computer: &Computer, what: Ask) -> Answer {
    ask(&computer.cup.home, &what).await.unwrap().unwrap()
}

async fn hears<T>(screen: &mut Screen, like: impl Fn(News) -> Option<T>) -> T {
    let hear = async {
        loop {
            let said = screen.hear().await.unwrap().expect("cup went off");
            if let Some(found) = like(said) {
                return found;
            }
        }
    };
    let hear = timeout(Duration::from_secs(20), hear);
    hear.await.expect("heard nothing like it")
}

fn waiting(news: News) -> Option<u32> {
    match news {
        News::Notes { waiting } => Some(waiting),
        _ => None,
    }
}

async fn next_note(computer: &Computer, folder: &Path) -> Option<QuickNote<PathBuf>> {
    let folder = folder.to_path_buf();
    match asks(computer, Ask::NextNote { folder }).await {
        Answer::Note(note) => note,
        other => panic!("not an answer: {other:?}"),
    }
}

async fn on_for_anju(fake: &Fake) -> (Computer, Screen) {
    fake.store.join("7".into(), "Anju".into()).await.unwrap();
    let computer = Computer::new(&fake.url(""));
    computer.on().await;
    computer.until_connected(true).await;
    let screen = Screen::open(&computer.cup.home).await.unwrap().unwrap();
    (computer, screen)
}

async fn signs_in<'a>(fake: &'a Fake, computer: &Computer, screen: &mut Screen) -> Browser<'a> {
    let Answer::PhoneCode(Some(code)) = asks(computer, Ask::PhoneCode).await else {
        panic!("no code");
    };
    let phone = Browser::new(fake);
    let code = code.address.strip_prefix(&fake.site("/#")).unwrap();
    let digits = Some(phone.takes(code).await);
    let asking = hears(screen, |news| match news {
        News::Phone { asking, device, .. } if device.kind == Kind::Phone => Some(asking),
        _ => None,
    });
    let asking = asking.await;
    let said = asks(computer, Ask::PhoneDigits(Digits { asking, digits })).await;
    assert!(matches!(said, Answer::Phone(LetIn::SignedIn)), "{said:?}");
    let waited = phone.asks("code/wait", json!(null)).await;
    assert_eq!(waited, json!({ "says": "signed-in" }));
    phone
}

#[tokio::test]
async fn a_phone_signs_in_and_is_signed_out() {
    let fake = Fake::start().await;
    let (inn, mut screen) = on_for_anju(&fake).await;
    let phone = signs_in(&fake, &inn, &mut screen).await;
    let new = hears(&mut screen, |news| match news {
        News::Devices { new: Some(new) } if new.kind == Kind::Phone => Some(new.name),
        _ => None,
    });
    assert_eq!(new.await, "iPhone");

    let Answer::Devices(devices) = asks(&inn, Ask::Devices).await else {
        panic!("no devices");
    };
    assert!(devices[0].here);
    let id = devices[1].id.clone();
    let out = asks(&inn, Ask::SignOutDevice(id.clone())).await;
    assert!(matches!(out, Answer::SignedOut(true)));
    let out = asks(&inn, Ask::SignOutDevice(id)).await;
    assert!(matches!(out, Answer::SignedOut(false)));
    assert_eq!(phone.gets("me").await.status(), 401);
    let hidden = asks(&inn, Ask::HidePhoneCode).await;
    assert!(matches!(hidden, Answer::Phone(LetIn::Over)));
}

#[tokio::test]
async fn a_note_comes_with_its_files() {
    let fake = Fake::start().await;
    let (inn, mut screen) = on_for_anju(&fake).await;
    assert_eq!(hears(&mut screen, waiting).await, 0);
    let phone = signs_in(&fake, &inn, &mut screen).await;
    let files: [(&str, &[u8]); 2] = [("photo-1", b"one"), ("recording", b"two")];
    phone.sends_note("note-one-1", "Shirt", &files).await;
    assert_eq!(hears(&mut screen, waiting).await, 1);
    // One that opens later hears it as well.
    let mut late = Screen::open(&inn.cup.home).await.unwrap().unwrap();
    assert_eq!(hears(&mut late, waiting).await, 1);

    let folder = tempfile::tempdir().unwrap();
    let note = next_note(&inn, folder.path()).await.unwrap();
    assert_eq!((&*note.words, &*note.from), ("Shirt", "iPhone"));
    let came: Vec<_> = note
        .files
        .iter()
        .map(|one| one.file.clone().unwrap())
        .collect();
    assert_eq!(came[0], folder.path().join("photo-1.jpg"));
    assert_eq!(came[1], folder.path().join("recording.m4a"));
    assert_eq!(fs::read(&came[0]).unwrap(), b"one");
    assert_eq!(fs::read(&came[1]).unwrap(), b"two");
    let got = asks(&inn, Ask::GotNote(note.id)).await;
    assert!(matches!(got, Answer::Got(true)));
    assert!(next_note(&inn, folder.path()).await.is_none());
    assert_eq!(phone.where_is("note-one-1").await, "fetched");
}

#[tokio::test]
async fn a_note_whose_photo_is_lost_still_comes() {
    let fake = Fake::start().await;
    let (inn, mut screen) = on_for_anju(&fake).await;
    let phone = signs_in(&fake, &inn, &mut screen).await;
    phone
        .sends_note("note-one-1", "Shirt", &[("photo-1", b"one")])
        .await;
    fake.bucket.files.lock().unwrap().clear();
    let folder = tempfile::tempdir().unwrap();
    let note = next_note(&inn, folder.path()).await.unwrap();
    assert_eq!(note.words, "Shirt");
    assert_eq!(note.files[0].file, None);
}

fn keep(wallpaper: Wallpaper<PathBuf>) -> Ask {
    Ask::ChangeTheme(ThemeChange::Keep {
        key: SEA.to_string(),
        from: None,
        words: json!({ "name": "Night Sea" }),
        wallpaper,
    })
}

async fn changed(computer: &Computer, change: Ask) -> ThemeChanged {
    match asks(computer, change).await {
        Answer::ThemeChanged(Some(changed)) => changed,
        other => panic!("not an answer: {other:?}"),
    }
}

#[tokio::test]
async fn a_theme_goes_up_with_its_wallpaper_and_comes_back() {
    let fake = Fake::start().await;
    let (inn, mut screen) = on_for_anju(&fake).await;
    let folder = tempfile::tempdir().unwrap();
    let file = |name: &str| folder.path().join(name);
    for (name, wide) in [("small.jpg", 30), ("large.jpg", 60)] {
        let mut bytes = Cursor::new(Vec::new());
        let picture = RgbImage::from_pixel(wide, 20, Rgb([1, 2, 3]));
        picture.write_to(&mut bytes, ImageFormat::Jpeg).unwrap();
        fs::write(file(name), bytes.into_inner()).unwrap();
    }
    changed(&inn, Ask::ChangeTheme(ThemeChange::Wallpapers { on: true })).await;
    let both = Wallpaper::There {
        small: file("small.jpg"),
        large: file("large.jpg"),
    };
    let done = changed(&inn, keep(both)).await;
    let large = fs::read(file("large.jpg")).unwrap();
    let mark = fingerprint(&large);
    let ThemeChanged::Done {
        now: Some(now),
        why: None,
    } = done
    else {
        panic!("{done:?}");
    };
    assert_eq!(now.large.as_ref(), Some(&mark));
    let entry = hears(&mut screen, |news| match news {
        News::Themes(themes) => themes.themes.into_iter().next(),
        _ => None,
    });
    assert_eq!(entry.await.mark, now.mark);

    let Answer::Theme(Some(theme)) = asks(&inn, Ask::ReadTheme(SEA.to_string())).await else {
        panic!("no theme");
    };
    assert_eq!(theme.words["name"], "Night Sea");
    let to = file("back.jpg");
    let fetch = Ask::FetchWallpaper {
        mark,
        to: to.clone(),
    };
    assert!(matches!(asks(&inn, fetch).await, Answer::Seen(true)));
    assert_eq!(fs::read(to).unwrap(), large);
    let none = asks(&inn, Ask::ReadTheme("a111111111111111".to_string())).await;
    assert!(matches!(none, Answer::Theme(None)));
}

#[tokio::test]
async fn a_picture_that_is_not_taken_never_holds_up_its_theme() {
    let fake = Fake::start().await;
    let (inn, _screen) = on_for_anju(&fake).await;
    changed(&inn, Ask::ChangeTheme(ThemeChange::Wallpapers { on: true })).await;
    let folder = tempfile::tempdir().unwrap();
    let odd = folder.path().join("odd.jpg");
    fs::write(&odd, b"no picture").unwrap();
    for file in [odd, folder.path().join("missing.jpg")] {
        let both = Wallpaper::There {
            small: file.clone(),
            large: file,
        };
        let done = changed(&inn, keep(both)).await;
        let ThemeChanged::Done {
            now: Some(now),
            why: Some(_),
        } = done
        else {
            panic!("{done:?}");
        };
        assert_eq!(now.large, None);
    }
}
