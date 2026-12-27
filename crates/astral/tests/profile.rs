//! Profiles: what people say about themselves, and who gets to see it.

mod fake;

use std::sync::atomic::Ordering;

use fake::Fake;
use fake::towns::{TOWNS, bomb, zipped};
use reqwest::{Client, Response, StatusCode};
use shared::{
    Change, Device, Edit, Edited, FRIENDS, Found, Kind, Look, Mine, PLACES, PROFILE, Shown, Theirs,
};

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

    async fn post(&self, path: &str, what: &impl serde::Serialize) -> Response {
        let asked = Client::new().post(self.fake.url(path)).json(what);
        asked.bearer_auth(&self.key).send().await.unwrap()
    }

    async fn get(&self, path: &str) -> Response {
        let asked = Client::new().get(self.fake.url(path));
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

    async fn says(&self, what: &str, text: &str) {
        let (what, text) = (what.to_string(), text.to_string());
        assert_eq!(self.edits(Edit::Fill { what, text }).await, Edited::Done);
    }

    async fn shows(&self, what: &str, groups: &[&str]) {
        let to = Shown {
            everyone: false,
            groups: groups.iter().map(|group| group.to_string()).collect(),
        };
        let what = what.to_string();
        assert_eq!(self.edits(Edit::Show { what, to }).await, Edited::Done);
    }

    async fn groups(&self, group: &str, friend: &Someone<'_>) -> Edited {
        let friends = vec![friend.id.clone()];
        let group = group.to_string();
        self.edits(Edit::Join { group, friends }).await
    }

    async fn mine(&self) -> Mine {
        self.get(PROFILE).await.json().await.unwrap()
    }

    /// The words of what they see on a friend's profile.
    async fn sees(&self, friend: &Someone<'_>) -> Vec<String> {
        let theirs = self.get(&format!("{PROFILE}/{}", friend.id)).await;
        let theirs: Theirs = theirs.json().await.unwrap();
        theirs.things.into_iter().map(|said| said.what).collect()
    }

    async fn looks(&self, look: Look) -> Vec<String> {
        let found: Vec<Found> = self.post(PLACES, &look).await.json().await.unwrap();
        found.into_iter().map(|found| found.label).collect()
    }

    async fn called(&self, name: &str) -> Vec<String> {
        let name = name.to_string();
        self.looks(Look::Called { name }).await
    }
}

#[tokio::test]
async fn everything_but_a_few_words_starts_hidden() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let kafei = Someone::new(&fake, "Kafei").await;
    anju.befriends(&kafei).await;

    anju.says("about", "I run the inn").await;
    anju.says("birthday", "03-14").await;
    anju.says("steam", "anju").await;
    anju.says("timezone", "Asia/Tokyo").await;
    assert_eq!(kafei.sees(&anju).await, ["about"]);
    assert_eq!(anju.mine().await.things.len(), 4);
}

#[tokio::test]
async fn a_group_sees_what_it_is_shown_until_it_isnt() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let kafei = Someone::new(&fake, "Kafei").await;
    let cremia = Someone::new(&fake, "Cremia").await;
    anju.befriends(&kafei).await;
    anju.befriends(&cremia).await;
    anju.says("birthday", "03-14").await;
    assert_eq!(anju.groups("Close", &kafei).await, Edited::Done);

    anju.shows("birthday", &["close"]).await;
    assert_eq!(kafei.sees(&anju).await, ["birthday"]);
    assert!(cremia.sees(&anju).await.is_empty());
    assert_eq!(anju.mine().await.things[0].shown.groups, ["Close"]);

    // Changing what it says doesn't change who sees it.
    anju.says("birthday", "1999-03-14").await;
    assert_eq!(kafei.sees(&anju).await, ["birthday"]);

    let leave = Edit::Leave {
        group: "close".to_string(),
        friends: vec![kafei.id.clone()],
    };
    assert_eq!(anju.edits(leave).await, Edited::Done);
    assert!(kafei.sees(&anju).await.is_empty());

    anju.groups("close", &kafei).await;
    assert_eq!(kafei.sees(&anju).await, ["birthday"]);
    anju.groups("Inn", &cremia).await;
    let rename = |group: &str, to: &str| {
        let (group, to) = (group.to_string(), to.to_string());
        anju.edits(Edit::Rename { group, to })
    };
    let taken = rename("close", "inn").await;
    assert!(matches!(taken, Edited::Wrong { .. }));
    let group = "Farm".to_string();
    assert_eq!(rename("Farm", "Ranch").await, Edited::NoGroup { group });
    assert_eq!(rename("close", "CLOSE").await, Edited::Done);
    assert_eq!(rename("close", "Game night").await, Edited::Done);
    assert_eq!(kafei.sees(&anju).await, ["birthday"]);
    for group in ["Inn", "game night"] {
        let group = group.to_string();
        assert_eq!(anju.edits(Edit::Drop { group }).await, Edited::Done);
    }
    assert!(kafei.sees(&anju).await.is_empty());
    let mine = anju.mine().await;
    assert!(mine.groups.is_empty() && mine.things[0].shown == Shown::default());
}

#[tokio::test]
async fn a_whole_set_goes_on_at_once_or_not_at_all() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let dress = |things: &[(&str, Option<&str>)]| {
        let things = things.iter().map(|(what, text)| {
            let text = text.map(str::to_string);
            (what.to_string(), text)
        });
        let things = things.collect();
        anju.edits(Edit::Dress { things })
    };
    let worn = async || {
        let things = anju.mine().await.things.into_iter();
        let things = things.map(|one| format!("{} {}", one.said.what, one.said.text));
        things.collect::<Vec<_>>()
    };
    anju.says("about", "Innkeeper").await;
    let set = [
        ("banner", Some("tide")),
        ("name-color", Some("#7AA2F7 #bb9af7")),
        ("frame", None),
    ];
    assert_eq!(dress(&set).await, Edited::Done);
    let on = [
        "about Innkeeper",
        "banner tide",
        "name-color #7aa2f7 #bb9af7",
    ];
    assert_eq!(worn().await, on);
    for bad in [
        ("page-effect", Some("<b>")),
        ("wings", Some("big")),
        ("picture", Some("01ABC.png")),
        ("location", Some("Clock Town")),
    ] {
        let went = dress(&[("banner", None), ("bubble", Some("hi")), bad]).await;
        assert!(matches!(went, Edited::Wrong { .. }), "{bad:?}");
        assert_eq!(worn().await, on);
    }
    assert_eq!(dress(&[("banner", None)]).await, Edited::Done);
    assert_eq!(worn().await.len(), 2);
}

#[tokio::test]
async fn something_taken_off_comes_back_hidden() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let kafei = Someone::new(&fake, "Kafei").await;
    anju.befriends(&kafei).await;
    anju.says("steam", "anju").await;
    let to = Shown {
        everyone: true,
        groups: Vec::new(),
    };
    let what = "steam".to_string();
    anju.edits(Edit::Show { what, to }).await;
    assert_eq!(kafei.sees(&anju).await, ["steam"]);

    let what = "steam".to_string();
    assert_eq!(anju.edits(Edit::Clear { what }).await, Edited::Done);
    assert!(kafei.sees(&anju).await.is_empty());
    anju.says("steam", "anju").await;
    assert!(kafei.sees(&anju).await.is_empty());
}

#[tokio::test]
async fn only_friends_see_a_profile_and_making_up_shows_nothing_old() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let kafei = Someone::new(&fake, "Kafei").await;
    anju.says("about", "I run the inn").await;
    anju.says("birthday", "03-14").await;
    let door = format!("{PROFILE}/{}", anju.id);

    let stranger = kafei.get(&door).await;
    let nobody = kafei.get(&format!("{PROFILE}/nobody")).await;
    assert_eq!(stranger.status(), StatusCode::NOT_FOUND);
    assert_eq!(nobody.status(), StatusCode::NOT_FOUND);
    let (stranger, nobody) = (stranger.text().await.unwrap(), nobody.text().await.unwrap());
    assert_eq!(stranger, nobody, "gives away who is here");

    anju.befriends(&kafei).await;
    anju.groups("close", &kafei).await;
    anju.shows("birthday", &["close"]).await;
    assert_eq!(kafei.sees(&anju).await.len(), 2);

    let id = anju.id.clone();
    kafei.post(FRIENDS, &Change::Remove { id }).await;
    assert_eq!(kafei.get(&door).await.status(), StatusCode::NOT_FOUND);
    assert!(anju.mine().await.groups[0].friends.is_empty());
    anju.befriends(&kafei).await;
    assert_eq!(kafei.sees(&anju).await, ["about"]);
}

#[tokio::test]
async fn groups_are_the_owners_alone() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let kafei = Someone::new(&fake, "Kafei").await;
    let sakon = Someone::new(&fake, "Sakon").await;
    anju.befriends(&kafei).await;
    assert_eq!(anju.groups("close", &sakon).await, Edited::NotFriends);
    assert!(anju.mine().await.groups.is_empty(), "made half a group");
    anju.groups("close", &kafei).await;

    let theirs = kafei.get(&format!("{PROFILE}/{}", anju.id)).await;
    assert!(!theirs.text().await.unwrap().contains("close"));
    assert!(kafei.mine().await.groups.is_empty());

    let group = "close".to_string();
    let none = Edited::NoGroup {
        group: group.clone(),
    };
    assert_eq!(kafei.edits(Edit::Drop { group }).await, none);
    kafei.says("birthday", "03-14").await;
    let to = Shown {
        everyone: true,
        groups: vec!["close".to_string()],
    };
    let what = "birthday".to_string();
    assert_eq!(kafei.edits(Edit::Show { what, to }).await, none);
    assert_eq!(kafei.mine().await.things[0].shown, Shown::default());
}

#[tokio::test]
async fn what_makes_no_sense_isnt_kept() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    for (what, text) in [
        ("birthday", "soon"),
        ("location", "Clock Town"),
        ("mask", "Couple's"),
        ("about", "\u{1b}[2J"),
    ] {
        let (what, text) = (what.to_string(), text.to_string());
        let went = anju.edits(Edit::Fill { what, text }).await;
        assert!(matches!(went, Edited::Wrong { .. }), "{went:?}");
    }
    let everyone = "everyone".to_string();
    let friends = Vec::new();
    let went = anju
        .edits(Edit::Join {
            group: everyone,
            friends,
        })
        .await;
    assert!(matches!(went, Edited::Wrong { .. }));
    let went = anju.edits(Edit::Live { number: 1 }).await;
    assert!(matches!(went, Edited::Wrong { .. }), "there is no list yet");
    assert!(anju.mine().await.things.is_empty());
}

#[tokio::test]
async fn places_are_found_by_any_of_their_names() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let name = "Tokyo".to_string();
    let early = anju.post(PLACES, &Look::Called { name }).await;
    assert_eq!(early.status(), StatusCode::SERVICE_UNAVAILABLE);
    fake.places.refresh().await.unwrap();

    let tokyo = "Tokyo, Japan";
    for name in [
        "Tokyo",
        "tokyo",
        " TOKYO  japan ",
        "東京",
        "Tokio, Japan",
        "Tokyo, Tokyo",
        "Tokyo, JP",
    ] {
        assert_eq!(anju.called(name).await, [tokyo], "{name}");
    }
    let (france, texas) = (
        "Paris, Île-de-France, France",
        "Paris, Texas, United States",
    );
    assert_eq!(
        anju.called("paris").await,
        [france, texas],
        "the biggest first"
    );
    for name in ["Paris Texas", "Paris, TX", "paris, tx, usa", "Paris, US"] {
        assert_eq!(anju.called(name).await, [texas], "{name}");
    }
    let york = ["New York City, New York, United States"];
    assert_eq!(anju.called("New York").await, york);
    assert_eq!(
        anju.called("York, UK").await,
        ["York, England, United Kingdom"]
    );
    assert_eq!(anju.called("zurich").await, ["Zürich, Switzerland"]);
    for name in [
        "Clock Town",
        "Paris, Japan",
        "",
        ",",
        "%",
        &"x".repeat(5000),
    ] {
        assert!(anju.called(name).await.is_empty(), "{name}");
    }
}

#[tokio::test]
async fn near_somewhere_the_nearest_town_comes_first() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    fake.places.refresh().await.unwrap();
    let near = async |latitude, longitude| {
        let look = Look::Near {
            latitude,
            longitude,
        };
        anju.looks(look).await
    };

    let renton = "Renton, Washington, United States";
    let kent = "Kent, Washington, United States";
    assert_eq!(near(47.475, -122.21).await, [renton, kent]);
    assert_eq!(near(47.39, -122.23).await, [kent, renton]);
    assert!(near(0.0, -150.0).await.is_empty(), "the sea");
    assert!(near(90.0, 0.0).await.is_empty());
    assert!(near(500.0, 9000.0).await.is_empty());
}

#[tokio::test]
async fn living_somewhere_sets_the_time_zone_and_starts_hidden() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let kafei = Someone::new(&fake, "Kafei").await;
    anju.befriends(&kafei).await;
    fake.places.refresh().await.unwrap();

    assert_eq!(anju.edits(Edit::Live { number: 1 }).await, Edited::Done);
    let things = anju.mine().await.things;
    let said = |what: &str| {
        let mut things = things.iter().map(|filled| &filled.said);
        things.find(|said| said.what == what).unwrap()
    };
    assert_eq!(said("location").text, "Tokyo, Japan");
    assert_eq!(said("location").place.as_ref().unwrap().latitude, 35.6895);
    assert_eq!(said("timezone").text, "Asia/Tokyo");
    assert!(kafei.sees(&anju).await.is_empty());

    let went = anju.edits(Edit::Live { number: 404 }).await;
    assert!(matches!(went, Edited::Wrong { .. }));
    assert_eq!(anju.mine().await.things, things);
}

#[tokio::test]
async fn a_broken_new_list_leaves_the_old_one() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    fake.places.refresh().await.unwrap();
    let fetched = || fake.discord.fetched.load(Ordering::SeqCst);
    fake.places.refresh().await.unwrap();
    assert_eq!(fetched(), 1, "fetched again right away");

    let list = fake.file().with_file_name("places.db");
    let old = rusqlite::Connection::open(&list).unwrap();
    old.execute("UPDATE list SET made = 1", []).unwrap();
    drop(old);
    let whole = zipped(&TOWNS);
    let halfway = whole[..whole.len() / 2].to_vec();
    let bomb = bomb();
    assert!(bomb.len() < 100_000, "only big once it's open");
    let short = zipped(&TOWNS[..6]);
    let page = b"<html>Back soon</html>".to_vec();
    for broken in [page, Vec::new(), halfway, bomb, short] {
        *fake.discord.towns.lock().unwrap() = Some(broken);
        assert!(fake.places.refresh().await.is_err());
        assert_eq!(anju.called("Tokyo").await.len(), 1);
        assert_eq!(anju.called("Zurich").await.len(), 1);
    }
    *fake.discord.towns.lock().unwrap() = None;
    fake.places.refresh().await.unwrap();
    assert_eq!(anju.called("Tokyo").await.len(), 1);
    let new = rusqlite::Connection::open(&list).unwrap();
    let made = "SELECT made FROM list";
    let made: i64 = new.query_row(made, [], |row| row.get(0)).unwrap();
    assert!(made > 1);
}

#[tokio::test]
async fn a_first_list_that_is_too_short_isnt_used() {
    let fake = Fake::start().await;
    *fake.discord.towns.lock().unwrap() = Some(zipped(&TOWNS[..4]));
    assert!(fake.places.refresh().await.is_err());
    assert!(!fake.file().with_file_name("places.db").exists());
}

#[tokio::test]
async fn a_town_gone_from_the_list_stays_on_a_profile() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    fake.places.refresh().await.unwrap();
    assert_eq!(anju.edits(Edit::Live { number: 1 }).await, Edited::Done);
    let before = anju.mine().await;

    let list = fake.file().with_file_name("places.db");
    let old = rusqlite::Connection::open(&list).unwrap();
    old.execute("UPDATE list SET made = 1", []).unwrap();
    drop(old);
    *fake.discord.towns.lock().unwrap() = Some(zipped(&TOWNS[1..]));
    fake.places.refresh().await.unwrap();
    assert!(anju.called("Tokyo").await.is_empty());
    assert_eq!(anju.mine().await, before);
}

#[tokio::test]
async fn where_a_computer_is_isnt_kept() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    fake.places.refresh().await.unwrap();
    let (latitude, longitude) = (47.475, -122.21);
    let look = Look::Near {
        latitude,
        longitude,
    };
    assert_eq!(anju.looks(look).await.len(), 2);

    // How SQLite writes a number down.
    let kept = |number: f64| {
        let folder = std::fs::read_dir(fake.file().parent().unwrap()).unwrap();
        folder.into_iter().any(|file| {
            let file = std::fs::read(file.unwrap().path()).unwrap();
            let number = number.to_be_bytes();
            file.windows(8).any(|part| part == number)
        })
    };
    assert!(kept(35.6895), "looks in the wrong place");
    assert!(!kept(latitude) && !kept(longitude));
}

#[tokio::test]
async fn hidden_looks_the_same_as_never_said() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let kafei = Someone::new(&fake, "Kafei").await;
    anju.befriends(&kafei).await;
    anju.says("about", "I run the inn").await;
    fake.places.refresh().await.unwrap();
    let everything = async || {
        let profile = kafei.get(&format!("{PROFILE}/{}", anju.id)).await;
        let friends = kafei.get(FRIENDS).await;
        (profile.text().await.unwrap(), friends.text().await.unwrap())
    };

    let never = everything().await;
    anju.says("birthday", "03-14").await;
    anju.edits(Edit::Live { number: 1 }).await;
    anju.edits(Edit::Join {
        group: "close".to_string(),
        friends: Vec::new(),
    })
    .await;
    anju.shows("birthday", &["close"]).await;
    assert_eq!(everything().await, never);
}

#[tokio::test]
async fn blocking_ends_what_someone_sees() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let sakon = Someone::new(&fake, "Sakon").await;
    anju.befriends(&sakon).await;
    anju.says("about", "I run the inn").await;
    assert_eq!(sakon.sees(&anju).await, ["about"]);

    let id = sakon.id.clone();
    anju.post(FRIENDS, &Change::Block { id }).await;
    let door = format!("{PROFILE}/{}", anju.id);
    assert_eq!(sakon.get(&door).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn profiles_and_places_are_only_for_someone_signed_in() {
    let fake = Fake::start().await;
    let look = Look::Called {
        name: "Tokyo".to_string(),
    };
    for asked in [
        Client::new().get(fake.url(PROFILE)),
        Client::new().get(fake.url(&format!("{PROFILE}/someone"))),
        Client::new()
            .post(fake.url(PROFILE))
            .json(&Edit::Live { number: 1 }),
        Client::new().post(fake.url(PLACES)).json(&look),
    ] {
        let answer = asked.send().await.unwrap();
        assert_eq!(answer.status(), StatusCode::UNAUTHORIZED);
    }
}
