//! How much people can keep here, and the admins, who have no limit.

mod fake;

use std::sync::atomic::Ordering;
use std::time::Duration;

use fake::Fake;
use fake::buckets::DOT;
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use rusqlite::Connection;
use shared::{
    ADMIN, Decide, Decided, Device, Edit, Edited, Everyone, FRIENDS, Friends, Kind, PICTURES,
    PROFILE, Role, SPACE, Space,
};
use tokio::time::{sleep, timeout};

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

    async fn owner(fake: &'a Fake, name: &str) -> Self {
        let owner = Self::new(fake, name).await;
        let friends: Friends = owner.get(FRIENDS).await.json().await.unwrap();
        let made = fake.store.make_owner(&friends.code).await.unwrap();
        assert_eq!(made.unwrap().id, owner.id);
        owner
    }

    async fn send(&self, asked: RequestBuilder) -> Response {
        asked.bearer_auth(&self.key).send().await.unwrap()
    }

    async fn get(&self, path: &str) -> Response {
        self.send(Client::new().get(self.fake.url(path))).await
    }

    async fn puts(&self, what: &str) -> Response {
        let url = self.fake.url(&format!("{PICTURES}/{what}"));
        self.send(Client::new().put(url).body(DOT)).await
    }

    async fn hangs(&self, what: &str) -> Edited {
        self.puts(what).await.json().await.unwrap()
    }

    async fn clears(&self, what: &str) {
        let what = what.to_string();
        let clear = Client::new().post(self.fake.url(PROFILE));
        let clear = self.send(clear.json(&Edit::Clear { what })).await;
        assert_eq!(clear.json::<Edited>().await.unwrap(), Edited::Done);
    }

    async fn space(&self) -> Space {
        self.get(SPACE).await.json().await.unwrap()
    }

    async fn asks(&self, decide: Decide) -> Response {
        let asked = Client::new().post(self.fake.url(ADMIN)).json(&decide);
        self.send(asked).await
    }

    async fn decides(&self, decide: Decide) -> Decided {
        self.asks(decide).await.json().await.unwrap()
    }

    async fn limits(&self, bytes: u64) {
        let limit = Decide::Limit { bytes };
        assert_eq!(self.decides(limit).await, Decided::Done);
    }
}

#[tokio::test]
async fn nobody_goes_over_and_making_room_works_at_once() {
    let fake = Fake::start().await;
    let anju = Someone::owner(&fake, "Anju").await;
    let kafei = Someone::new(&fake, "Kafei").await;
    assert_eq!(kafei.space().await.limit, Some(1 << 30));
    assert_eq!(kafei.hangs("picture").await, Edited::Done);
    let one = kafei.space().await;
    assert!(one.used > 0);
    assert_eq!(
        (one.things.len(), one.things[0].what.as_str()),
        (1, "picture")
    );

    anju.limits(one.used).await;
    let Edited::Wrong { why } = kafei.hangs("banner").await else {
        panic!("went over");
    };
    assert!(why.starts_with("There's no room for that."), "{why}");
    assert!(why.contains("your picture"), "{why}");
    assert_eq!(kafei.space().await.used, one.used);
    assert_eq!(fake.bucket.names().len(), 1);
    assert_eq!(kafei.hangs("picture").await, Edited::Done, "no bigger");

    // Even while the old file can't be deleted yet.
    fake.bucket.down.store(true, Ordering::SeqCst);
    kafei.clears("picture").await;
    assert_eq!(kafei.space().await.used, 0);
    let away = kafei.puts("banner").await.status();
    assert_eq!(away, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(kafei.space().await.used, 0, "counts what never came");
    fake.bucket.down.store(false, Ordering::SeqCst);
    assert_eq!(kafei.hangs("banner").await, Edited::Done);
}

#[tokio::test]
async fn two_at_once_cant_both_have_the_last_of_the_room() {
    let fake = Fake::start().await;
    let anju = Someone::owner(&fake, "Anju").await;
    let kafei = Someone::new(&fake, "Kafei").await;
    kafei.hangs("picture").await;
    let one = kafei.space().await.used;
    kafei.clears("picture").await;
    anju.limits(one * 3 / 2).await;

    let (picture, banner) = tokio::join!(kafei.hangs("picture"), kafei.hangs("banner"));
    let done = [picture, banner];
    let done = done.iter().filter(|went| **went == Edited::Done);
    assert_eq!(done.count(), 1);
    assert_eq!(kafei.space().await.used, one);
}

#[tokio::test]
async fn an_admin_has_no_limit_until_that_is_taken_back() {
    let fake = Fake::start().await;
    let anju = Someone::owner(&fake, "Anju").await;
    let kafei = Someone::new(&fake, "Kafei").await;
    let makes = |person: &Someone, is| Decide::Admin {
        person: person.id.clone(),
        is,
    };
    anju.limits(1).await;
    assert_eq!(kafei.get(ADMIN).await.status(), StatusCode::FORBIDDEN);
    let own = kafei.asks(makes(&kafei, true)).await;
    assert_eq!(own.status(), StatusCode::FORBIDDEN);
    assert!(matches!(kafei.hangs("picture").await, Edited::Wrong { .. }));

    assert_eq!(anju.decides(makes(&kafei, true)).await, Decided::Done);
    assert_eq!(kafei.hangs("picture").await, Edited::Done);
    let used = kafei.space().await;
    assert_eq!(used.limit, None);
    let everyone: Everyone = kafei.get(ADMIN).await.json().await.unwrap();
    let [first, second] = &everyone.people[..] else {
        panic!("{everyone:?}");
    };
    assert_eq!((everyone.limit, first.role), (1, Role::Owner));
    assert_eq!((second.role, second.used), (Role::Admin, used.used));
    for (person, is) in [(&kafei, false), (&anju, false)] {
        let went = kafei.decides(makes(person, is)).await;
        assert_eq!(went, Decided::OnlyOwner);
    }
    assert_eq!(anju.decides(makes(&anju, false)).await, Decided::Gone);

    // What they have stays, however much it is.
    assert_eq!(anju.decides(makes(&kafei, false)).await, Decided::Done);
    assert_eq!(kafei.get(ADMIN).await.status(), StatusCode::FORBIDDEN);
    let after = kafei.space().await;
    assert_eq!((after.used, after.limit), (used.used, Some(1)));

    let person = kafei.id.clone();
    for (bytes, limit) in [(Some(5000), 5000), (None, 1)] {
        let person = person.clone();
        anju.decides(Decide::LimitOf { person, bytes }).await;
        assert_eq!(kafei.space().await.limit, Some(limit));
    }
}

#[tokio::test]
async fn there_is_one_owner() {
    let fake = Fake::start().await;
    let anju = Someone::owner(&fake, "Anju").await;
    let kafei = Someone::owner(&fake, "Kafei").await;
    assert_eq!(anju.get(ADMIN).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(kafei.get(ADMIN).await.status(), StatusCode::OK);

    let nobody = fake.store.make_owner("0000-0000").await.unwrap();
    assert_eq!(nobody, None);
    assert_eq!(kafei.get(ADMIN).await.status(), StatusCode::OK);
}

#[tokio::test]
async fn a_picture_without_a_size_gets_one() {
    let fake = Fake::start().await;
    let kafei = Someone::new(&fake, "Kafei").await;
    kafei.hangs("picture").await;
    let used = kafei.space().await.used;
    let (id, key) = (kafei.id, kafei.key);
    let db = Connection::open(fake.file()).unwrap();
    db.execute("UPDATE files SET size = NULL", []).unwrap();
    drop(db);

    let fake = fake.stop().start().await;
    let fake = &fake;
    let kafei = Someone { fake, id, key };
    let known = async {
        while kafei.space().await.used != used {
            sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(Duration::from_secs(10), known).await.unwrap();
}
