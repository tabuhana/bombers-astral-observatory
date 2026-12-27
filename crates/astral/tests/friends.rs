//! Asking, being friends and blocking, as the people doing it see it.

mod fake;

use std::time::Duration;

use astral::Limit;
use fake::Fake;
use fake::buckets::DOT;
use futures_util::{SinkExt, StreamExt};
use reqwest::{Client, Response, StatusCode};
use reqwest_websocket::{Message, Upgrade, WebSocket};
use shared::{
    CONNECT, Change, Changed, Device, Edit, FRIENDS, Friends, FromAstral, Kind, Other, PICTURE,
    PICTURES, PROFILE, STATUS, Shown, Status, ToAstral,
};
use tokio::time::timeout;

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

    async fn sees(&self) -> Friends {
        let asked = Client::new().get(self.fake.url(FRIENDS));
        let answer = asked.bearer_auth(&self.key).send().await.unwrap();
        answer.json().await.unwrap()
    }

    async fn does(&self, change: Change) -> Changed {
        self.tries(change).await.json().await.unwrap()
    }

    async fn tries(&self, change: Change) -> Response {
        let asked = Client::new().post(self.fake.url(FRIENDS)).json(&change);
        asked.bearer_auth(&self.key).send().await.unwrap()
    }

    async fn shows(&self, status: Status) {
        let asked = Client::new().post(self.fake.url(STATUS)).json(&status);
        let answer = asked.bearer_auth(&self.key).send().await.unwrap();
        assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    }

    async fn is_on(&self) -> WebSocket {
        let line = Client::new().get(self.fake.url(CONNECT));
        let answer = line.bearer_auth(&self.key).upgrade().send().await.unwrap();
        answer.into_websocket().await.unwrap()
    }

    async fn watches(&self) -> Watching {
        let mut line = self.is_on().await;
        let asks = serde_json::to_string(&ToAstral::Friends).unwrap();
        line.send(Message::Text(asks)).await.unwrap();
        Watching(line)
    }

    async fn edits(&self, edit: Edit) {
        let asked = Client::new().post(self.fake.url(PROFILE)).json(&edit);
        let answer = asked.bearer_auth(&self.key).send().await.unwrap();
        assert_eq!(answer.status(), StatusCode::OK);
    }

    async fn adds(&self, other: &Someone<'_>) -> Changed {
        let code = other.sees().await.code;
        self.does(Change::Add { code }).await
    }

    fn id(&self) -> String {
        self.id.clone()
    }
}

/// Someone who is told of their friends without asking again.
struct Watching(WebSocket);

impl Watching {
    async fn next(&mut self) -> Friends {
        let next = async {
            loop {
                let Message::Text(said) = self.0.next().await.unwrap().unwrap() else {
                    continue;
                };
                if let FromAstral::Friends(friends) = serde_json::from_str(&said).unwrap() {
                    return friends;
                }
            }
        };
        timeout(Duration::from_secs(5), next).await.unwrap()
    }

    /// Whose page changed.
    async fn page(&mut self) -> String {
        let next = async {
            loop {
                let Message::Text(said) = self.0.next().await.unwrap().unwrap() else {
                    continue;
                };
                if let FromAstral::Profile { of } = serde_json::from_str(&said).unwrap() {
                    return of;
                }
            }
        };
        timeout(Duration::from_secs(5), next).await.unwrap()
    }
}

fn names(others: &[Other]) -> Vec<&str> {
    others.iter().map(|other| other.name.as_str()).collect()
}

fn asked(name: &str) -> Changed {
    let name = name.to_string();
    Changed::Asked { name }
}

fn friends(name: &str) -> Changed {
    let name = name.to_string();
    Changed::Friends { name }
}

async fn two_friends(fake: &Fake) -> (Someone<'_>, Someone<'_>) {
    let anju = Someone::new(fake, "Anju").await;
    let kafei = Someone::new(fake, "Kafei").await;
    assert_eq!(anju.adds(&kafei).await, asked("Kafei"));
    assert_eq!(kafei.adds(&anju).await, friends("Anju"));
    (anju, kafei)
}

#[tokio::test]
async fn asking_and_saying_yes_makes_friends_who_see_each_other_online() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let kafei = Someone::new(&fake, "Kafei").await;

    assert_eq!(anju.adds(&kafei).await, asked("Kafei"));
    assert_eq!(anju.adds(&kafei).await, asked("Kafei"), "asking twice");
    assert_eq!(names(&anju.sees().await.asked), ["Kafei"]);
    assert_eq!(names(&kafei.sees().await.asking), ["Anju"]);

    let yes = Change::Accept { id: kafei.id() };
    assert_eq!(anju.does(yes).await, Changed::Gone, "said yes for them");
    let yes = Change::Accept { id: anju.id() };
    assert_eq!(kafei.does(yes).await, Changed::Done);
    let (hers, his) = (anju.sees().await, kafei.sees().await);
    assert_eq!(names(&hers.offline), ["Kafei"]);
    assert_eq!(names(&his.offline), ["Anju"]);
    assert!(hers.asked.is_empty() && his.asking.is_empty());

    let _line = anju.is_on().await;
    let his = kafei.sees().await;
    assert_eq!(names(&his.online), ["Anju"]);
    assert!(his.offline.is_empty());
}

#[tokio::test]
async fn two_people_asking_each_other_are_friends() {
    let fake = Fake::start().await;
    let (anju, kafei) = two_friends(&fake).await;

    let (hers, his) = (anju.sees().await, kafei.sees().await);
    assert_eq!(names(&hers.offline), ["Kafei"]);
    assert_eq!(names(&his.offline), ["Anju"]);
    assert!(hers.asked.is_empty() && hers.asking.is_empty());
    let already = Changed::Already {
        name: "Kafei".to_string(),
    };
    assert_eq!(anju.adds(&kafei).await, already);
}

#[tokio::test]
async fn asking_each_other_at_the_same_moment_makes_one_friendship() {
    let fake = Fake::start().await;
    for pair in 0..8 {
        let anju = Someone::new(&fake, &format!("Anju {pair}")).await;
        let kafei = Someone::new(&fake, &format!("Kafei {pair}")).await;
        let hers = Change::Add {
            code: anju.sees().await.code,
        };
        let his = Change::Add {
            code: kafei.sees().await.code,
        };
        let went = tokio::join!(anju.does(his), kafei.does(hers));
        let settled = |went: &Changed| matches!(went, Changed::Friends { .. });
        assert!(settled(&went.0) != settled(&went.1), "{went:?}");

        for one in [&anju, &kafei] {
            let seen = one.sees().await;
            assert_eq!(seen.offline.len(), 1);
            assert!(seen.asked.is_empty() && seen.asking.is_empty());
        }
    }
}

#[tokio::test]
async fn a_yes_and_taking_it_back_at_the_same_moment_agree_on_both_sides() {
    let fake = Fake::start().await;
    for pair in 0..8 {
        let anju = Someone::new(&fake, &format!("Anju {pair}")).await;
        let kafei = Someone::new(&fake, &format!("Kafei {pair}")).await;
        anju.adds(&kafei).await;
        // Taking it back after the yes ends the friendship, so either way it's over.
        let back = anju.does(Change::Remove { id: kafei.id() });
        let yes = kafei.does(Change::Accept { id: anju.id() });
        assert_eq!(tokio::join!(back, yes).0, Changed::Done);
        for one in [&anju, &kafei] {
            let seen = one.sees().await;
            assert!(seen.offline.is_empty() && seen.asked.is_empty() && seen.asking.is_empty());
        }
    }
}

#[tokio::test]
async fn nobody_else_sees_or_settles_what_is_between_two_people() {
    let fake = Fake::start().await;
    let (anju, kafei) = two_friends(&fake).await;
    let sakon = Someone::new(&fake, "Sakon").await;
    let romani = Someone::new(&fake, "Romani").await;
    romani.adds(&anju).await;

    for id in [anju.id(), kafei.id(), romani.id(), "made up".to_string()] {
        for change in [
            Change::Accept { id: id.clone() },
            Change::Decline { id: id.clone() },
            Change::Remove { id: id.clone() },
            Change::Block { id: id.clone() },
            Change::Unblock { id: id.clone() },
        ] {
            assert_eq!(
                sakon.does(change.clone()).await,
                Changed::Gone,
                "{change:?}"
            );
        }
    }
    let seen = sakon.sees().await;
    assert!(seen.offline.is_empty() && seen.asking.is_empty() && seen.blocked.is_empty());
    assert_eq!(names(&anju.sees().await.offline), ["Kafei"]);
    assert_eq!(names(&anju.sees().await.asking), ["Romani"]);
}

#[tokio::test]
async fn no_and_taking_it_back_clear_both_sides() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let kafei = Someone::new(&fake, "Kafei").await;

    anju.adds(&kafei).await;
    let no = Change::Decline { id: anju.id() };
    assert_eq!(kafei.does(no).await, Changed::Done);
    assert!(anju.sees().await.asked.is_empty());

    anju.adds(&kafei).await;
    let back = Change::Remove { id: kafei.id() };
    assert_eq!(anju.does(back).await, Changed::Done);
    assert!(kafei.sees().await.asking.is_empty());
    let late = Change::Accept { id: anju.id() };
    assert_eq!(kafei.does(late).await, Changed::Gone);
    assert!(anju.sees().await.offline.is_empty());
}

#[tokio::test]
async fn removing_a_friend_is_for_both() {
    let fake = Fake::start().await;
    let (anju, kafei) = two_friends(&fake).await;

    let over = Change::Remove { id: kafei.id() };
    assert_eq!(anju.does(over.clone()).await, Changed::Done);
    assert_eq!(anju.does(over).await, Changed::Gone);
    assert!(anju.sees().await.offline.is_empty());
    assert!(kafei.sees().await.offline.is_empty());
}

#[tokio::test]
async fn someone_removed_or_blocked_stops_seeing_you_online_at_once() {
    let fake = Fake::start().await;
    let (anju, kafei) = two_friends(&fake).await;
    let _hers = anju.is_on().await;
    let _his = kafei.is_on().await;

    for over in [
        Change::Remove { id: kafei.id() },
        Change::Block { id: kafei.id() },
    ] {
        assert_eq!(names(&kafei.sees().await.online), ["Anju"]);
        assert_eq!(anju.does(over).await, Changed::Done);
        for one in [&anju, &kafei] {
            let seen = one.sees().await;
            assert!(seen.online.is_empty() && seen.offline.is_empty());
        }
        // Does nothing after the block, which is the last one.
        anju.adds(&kafei).await;
        kafei.adds(&anju).await;
    }
}

#[tokio::test]
async fn a_block_gives_nothing_away() {
    let fake = Fake::start().await;
    let (anju, sakon) = two_friends(&fake).await;
    let block = Change::Block { id: sakon.id() };
    assert_eq!(anju.does(block.clone()).await, Changed::Done);
    assert_eq!(anju.does(block).await, Changed::Done, "blocking twice");
    assert_eq!(names(&anju.sees().await.blocked), ["Kafei"]);

    // The same as being removed, and asking again goes the way it always does.
    let seen = sakon.sees().await;
    assert!(seen.offline.is_empty() && seen.blocked.is_empty());
    assert_eq!(sakon.adds(&anju).await, asked("Anju"));
    assert_eq!(names(&sakon.sees().await.asked), ["Anju"]);

    assert!(anju.sees().await.asking.is_empty());
    let yes = Change::Accept { id: sakon.id() };
    assert_eq!(anju.does(yes).await, Changed::Gone);
    let blocked = Changed::Blocked {
        name: "Kafei".to_string(),
    };
    assert_eq!(anju.adds(&sakon).await, blocked);

    let unblock = Change::Unblock { id: sakon.id() };
    assert_eq!(anju.does(unblock).await, Changed::Done);
    assert_eq!(names(&anju.sees().await.asking), ["Kafei"]);
}

#[tokio::test]
async fn someone_asking_can_be_blocked_without_knowing() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let sakon = Someone::new(&fake, "Sakon").await;
    sakon.adds(&anju).await;

    let block = Change::Block { id: sakon.id() };
    assert_eq!(anju.does(block).await, Changed::Done);
    assert!(anju.sees().await.asking.is_empty());
    assert_eq!(names(&sakon.sees().await.asked), ["Anju"]);
}

#[tokio::test]
async fn someone_you_asked_can_be_blocked_before_they_answer() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let sakon = Someone::new(&fake, "Sakon").await;
    anju.adds(&sakon).await;

    let block = Change::Block { id: sakon.id() };
    assert_eq!(anju.does(block).await, Changed::Done);
    assert!(sakon.sees().await.asking.is_empty());
    let late = Change::Accept { id: anju.id() };
    assert_eq!(sakon.does(late).await, Changed::Gone);
    assert_eq!(names(&anju.sees().await.blocked), ["Sakon"]);
}

#[tokio::test]
async fn guessing_codes_is_slowed_even_for_someone_signed_in() {
    let fake = Fake::start_with(|astral| astral.with_limit(Limit::new(5))).await;
    let anju = Someone::new(&fake, "Anju").await;
    let sakon = Someone::new(&fake, "Sakon").await;
    let code = anju.sees().await.code;

    for guess in 0..4 {
        let code = format!("0000-0000-0000-000{guess}");
        assert_eq!(sakon.does(Change::Add { code }).await, Changed::NoSuchCode);
    }
    // Even the right one gets nowhere now.
    let slowed = sakon.tries(Change::Add { code }).await;
    assert_eq!(slowed.status(), StatusCode::TOO_MANY_REQUESTS);
    let asking = "SELECT count(*) FROM requests";
    let file = rusqlite::Connection::open(fake.file()).unwrap();
    let asking: i64 = file.query_row(asking, [], |row| row.get(0)).unwrap();
    assert_eq!(asking, 0);
}

#[tokio::test]
async fn friends_see_the_status_only_while_someone_is_here() {
    let fake = Fake::start().await;
    let (anju, kafei) = two_friends(&fake).await;
    anju.shows(Status::Away).await;
    assert_eq!(kafei.sees().await.offline[0].status, None);

    let _hers = anju.is_on().await;
    for status in [Status::Away, Status::Dnd, Status::Online] {
        anju.shows(status).await;
        assert_eq!(anju.sees().await.status, status);
        let his = kafei.sees().await;
        assert_eq!(his.online[0].status, Some(status));
        assert_eq!(his.status, Status::Online, "his own");
    }
}

#[tokio::test]
async fn hidden_looks_the_same_as_not_being_here() {
    let fake = Fake::start().await;
    let (anju, kafei) = two_friends(&fake).await;
    let _his = kafei.is_on().await;
    let gone = kafei.sees().await;

    anju.shows(Status::Offline).await;
    let _hers = anju.is_on().await;
    assert_eq!(kafei.sees().await, gone);
    let hers = anju.sees().await;
    assert_eq!(hers.status, Status::Offline);
    assert_eq!(names(&hers.online), ["Kafei"], "she still sees him");
}

#[tokio::test]
async fn someone_who_only_asked_never_sees_a_status() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let sakon = Someone::new(&fake, "Sakon").await;
    let _hers = anju.is_on().await;
    anju.shows(Status::Dnd).await;
    sakon.adds(&anju).await;

    let seen = sakon.sees().await;
    assert_eq!(seen.asked[0].status, None);
    assert!(seen.online.is_empty() && seen.offline.is_empty());
}

#[tokio::test]
async fn a_status_is_one_of_four_and_needs_a_key() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let door = fake.url(STATUS);
    let odd = Client::new().post(&door).json("asleep");
    let answer = odd.bearer_auth(&anju.key).send().await.unwrap();
    assert!(answer.status().is_client_error());
    let answer = Client::new().post(&door).json(&Status::Away);
    let answer = answer.send().await.unwrap();
    assert_eq!(answer.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(anju.sees().await.status, Status::Online);
}

#[tokio::test]
async fn codes_that_lead_nowhere() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;

    assert_eq!(anju.adds(&anju).await, Changed::YourOwn);
    for code in ["", "Kafei", "0000-0000-0000-00000"] {
        let code = code.to_string();
        assert_eq!(anju.does(Change::Add { code }).await, Changed::NoSuchCode);
    }
}

#[tokio::test]
async fn friends_are_only_for_someone_signed_in() {
    let fake = Fake::start().await;
    let door = fake.url(FRIENDS);
    let look = Client::new().get(&door).send().await.unwrap();
    assert_eq!(look.status(), StatusCode::UNAUTHORIZED);
    let id = "someone".to_string();
    let change = Client::new().post(&door).json(&Change::Block { id });
    let answer = change.bearer_auth("guess").send().await.unwrap();
    assert_eq!(answer.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_friend_coming_and_going_is_told_by_itself() {
    let fake = Fake::start().await;
    let (anju, kafei) = two_friends(&fake).await;
    let mut his = kafei.watches().await;
    assert_eq!(names(&his.next().await.offline), ["Anju"]);

    let hers = anju.is_on().await;
    assert_eq!(his.next().await.online[0].status, Some(Status::Online));
    anju.shows(Status::Away).await;
    assert_eq!(his.next().await.online[0].status, Some(Status::Away));
    drop(hers);
    assert_eq!(names(&his.next().await.offline), ["Anju"]);
}

#[tokio::test]
async fn nothing_is_told_that_gives_away_someone_hidden() {
    let fake = Fake::start().await;
    let (anju, kafei) = two_friends(&fake).await;
    let mut hers = anju.watches().await;
    hers.next().await;
    let mut his = kafei.watches().await;
    his.next().await;
    assert_eq!(names(&hers.next().await.online), ["Kafei"]);

    anju.shows(Status::Offline).await;
    assert_eq!(names(&his.next().await.offline), ["Anju"]);
    assert_eq!(hers.next().await.status, Status::Offline, "her other PCs");
    let again = anju.is_on().await;
    drop(hers);
    drop(again);
    anju.is_on().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let cremia = Someone::new(&fake, "Cremia").await;
    cremia.adds(&kafei).await;
    assert_eq!(names(&his.next().await.asking), ["Cremia"], "told of Anju");
}

#[tokio::test]
async fn asking_yes_and_no_longer_are_told_and_a_block_is_not() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let kafei = Someone::new(&fake, "Kafei").await;
    let (mut hers, mut his) = (anju.watches().await, kafei.watches().await);
    hers.next().await;
    his.next().await;

    anju.adds(&kafei).await;
    assert_eq!(names(&his.next().await.asking), ["Anju"]);
    assert_eq!(names(&hers.next().await.asked), ["Kafei"]);
    kafei.does(Change::Accept { id: anju.id() }).await;
    assert_eq!(names(&hers.next().await.online), ["Kafei"]);
    assert_eq!(names(&his.next().await.online), ["Anju"]);

    kafei.does(Change::Block { id: anju.id() }).await;
    assert_eq!(names(&his.next().await.blocked), ["Anju"]);
    let left = hers.next().await;
    assert!(left.online.is_empty() && left.offline.is_empty());
    anju.adds(&kafei).await;
    assert_eq!(names(&hers.next().await.asked), ["Kafei"]);
    anju.does(Change::Remove { id: kafei.id() }).await;
    kafei.does(Change::Unblock { id: anju.id() }).await;
    let now = his.next().await;
    assert!(
        now.blocked.is_empty() && now.asking.is_empty(),
        "heard her ask"
    );
}

#[tokio::test]
async fn a_face_is_in_the_list_of_friends_who_may_see_it() {
    let fake = Fake::start().await;
    let (anju, kafei) = two_friends(&fake).await;
    let cremia = Someone::new(&fake, "Cremia").await;
    anju.adds(&cremia).await;
    let mut his = kafei.watches().await;
    assert_eq!(his.next().await.offline[0].picture, None);

    let put = Client::new().put(fake.url(&format!("{PICTURES}/{PICTURE}")));
    let put = put.bearer_auth(&anju.key).body(DOT).send().await.unwrap();
    assert_eq!(put.status(), StatusCode::OK);
    let version = his.next().await.offline[0].picture.clone().unwrap();
    let see = format!("{PICTURES}/{}/{version}", anju.id);
    let see = Client::new().get(fake.url(&see)).bearer_auth(&kafei.key);
    assert_eq!(see.send().await.unwrap().status(), StatusCode::OK);
    assert_eq!(cremia.sees().await.asking[0].picture, None, "only asked");

    let show = |groups: &[&str]| Edit::Show {
        what: PICTURE.to_string(),
        to: Shown {
            everyone: false,
            groups: groups.iter().map(|group| group.to_string()).collect(),
        },
    };
    anju.edits(show(&[])).await;
    assert_eq!(his.next().await.offline[0].picture, None);
    let friends = vec![kafei.id()];
    let group = "close".to_string();
    anju.edits(Edit::Join { group, friends }).await;
    anju.edits(show(&["close"])).await;
    assert_eq!(his.next().await.offline[0].picture, Some(version));
}

#[tokio::test]
async fn how_a_friend_made_their_row_look_is_in_the_list() {
    let fake = Fake::start().await;
    let (anju, kafei) = two_friends(&fake).await;
    let cremia = Someone::new(&fake, "Cremia").await;
    anju.adds(&cremia).await;
    let mut his = kafei.watches().await;
    assert!(his.next().await.offline[0].look.is_empty());

    for (what, text) in [("name-font", "Rune"), ("frame", "neon")] {
        let what = what.to_string();
        let text = text.to_string();
        anju.edits(Edit::Fill { what, text }).await;
    }
    let look = his.next().await.offline[0].look.clone();
    assert_eq!(
        look.into_iter().collect::<Vec<_>>(),
        [("name-font".to_string(), "rune".to_string())]
    );
    assert!(cremia.sees().await.asking[0].look.is_empty(), "only asked");
    let hide = Edit::Show {
        what: "name-font".to_string(),
        to: Shown {
            everyone: false,
            groups: Vec::new(),
        },
    };
    anju.edits(hide).await;
    let hidden = async { while !his.next().await.offline[0].look.is_empty() {} };
    tokio::time::timeout(std::time::Duration::from_secs(10), hidden)
        .await
        .expect("it still shows");
}

#[tokio::test]
async fn a_page_that_changed_is_told_only_to_who_sees_the_difference() {
    let fake = Fake::start().await;
    let (anju, kafei) = two_friends(&fake).await;
    let (mut hers, mut his) = (anju.watches().await, kafei.watches().await);
    his.next().await;
    hers.next().await;
    let fills = |what: &str, text: &str| {
        let (what, text) = (what.to_string(), text.to_string());
        anju.edits(Edit::Fill { what, text })
    };
    // He can't see the first, nor that there was one.
    fills("birthday", "03-14").await;
    assert_eq!(hers.page().await, anju.id);
    fills("about", "Innkeeper").await;
    assert_eq!(his.page().await, anju.id);
    assert_eq!(hers.page().await, anju.id);
    let what = "birthday".to_string();
    let to = Shown {
        everyone: true,
        groups: Vec::new(),
    };
    anju.edits(Edit::Show { what, to }).await;
    assert_eq!(his.page().await, anju.id);
    // Nobody hears of the same page twice.
    fills("about", "Innkeeper").await;
    let (what, text) = ("about".to_string(), "Postman".to_string());
    kafei.edits(Edit::Fill { what, text }).await;
    assert_eq!(his.page().await, kafei.id);
}
