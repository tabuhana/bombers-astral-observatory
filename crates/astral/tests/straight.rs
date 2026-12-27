//! How Astral tells two friends where to knock, as their computers hear it.

mod fake;

use std::time::Duration;

use fake::Fake;
use futures_util::{SinkExt, StreamExt};
use reqwest::Client;
use reqwest_websocket::{Message as Line, Upgrade, WebSocket};
use shared::{
    CONNECT, Change, Device, FRIENDS, Friends, FromAstral, Kind, Spot, Straight, ToAstral, stun,
};
use tokio::net::UdpSocket;
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(10);

struct Someone {
    id: String,
    key: String,
}

impl Someone {
    async fn new(fake: &Fake, name: &str) -> Self {
        let discord = format!("{name}'s Discord");
        let person = fake.store.join(discord, name.to_string()).await.unwrap();
        let device = Device::new("Inn", Kind::Pc);
        let id = person.id;
        let key = fake.store.sign_in(id.clone(), device).await.unwrap();
        Self { id, key }
    }

    async fn changes(&self, fake: &Fake, change: Change) {
        let asked = Client::new().post(fake.url(FRIENDS)).json(&change);
        let answer = asked.bearer_auth(&self.key).send().await.unwrap();
        assert!(answer.status().is_success());
    }

    async fn befriends(&self, fake: &Fake, other: &Self) {
        let asked = Client::new().get(fake.url(FRIENDS)).bearer_auth(&other.key);
        let friends: Friends = asked.send().await.unwrap().json().await.unwrap();
        self.changes(fake, Change::Add { code: friends.code }).await;
        let id = self.id.clone();
        other.changes(fake, Change::Accept { id }).await;
    }

    /// One of their computers. `watches`: with Bombers open.
    async fn computer(&self, fake: &Fake, watches: bool) -> Computer {
        let line = Client::new().get(fake.url(CONNECT)).bearer_auth(&self.key);
        let answer = line.upgrade().send().await.unwrap();
        let line = answer.into_websocket().await.unwrap();
        let mut computer = Computer { line };
        if watches {
            computer.says(&ToAstral::Friends).await;
            computer.until_told().await;
        }
        computer
    }
}

struct Computer {
    line: WebSocket,
}

impl Computer {
    async fn says(&mut self, what: &ToAstral) {
        let what = serde_json::to_string(what).unwrap();
        self.line.send(Line::Text(what)).await.unwrap();
    }

    async fn joins(&mut self, friend: &Someone, spot: &Spot) {
        let (friend, spot) = (friend.id.clone(), Some(spot.clone()));
        self.says(&ToAstral::Straight { friend, spot }).await;
    }

    async fn leaves(&mut self, friend: &Someone) {
        let (friend, spot) = (friend.id.clone(), None);
        self.says(&ToAstral::Straight { friend, spot }).await;
    }

    async fn next(&mut self) -> FromAstral {
        let hear = async {
            loop {
                if let Line::Text(said) = self.line.next().await.unwrap().unwrap() {
                    return serde_json::from_str(&said).unwrap();
                }
            }
        };
        timeout(WAIT, hear).await.expect("heard nothing")
    }

    async fn hears(&mut self, friend: &Someone, wanted: Straight) {
        loop {
            if let FromAstral::Straight { friend: who, now } = self.next().await {
                assert_eq!((&who, &now), (&friend.id, &wanted));
                return;
            }
        }
    }

    /// Whoever isn't a friend is always answered, so everything before that is here.
    async fn hears_nothing(&mut self) {
        let friend = "nobody".to_string();
        let spot = Some(spot("nobody", 50000));
        self.says(&ToAstral::Straight { friend, spot }).await;
        loop {
            if let FromAstral::Straight { friend, now } = self.next().await {
                assert_eq!((friend.as_str(), now), ("nobody", Straight::No));
                return;
            }
        }
    }

    async fn until_told(&mut self) {
        while !matches!(self.next().await, FromAstral::Chats { .. }) {}
    }
}

fn spot(key: &str, port: u16) -> Spot {
    Spot {
        key: key.to_string(),
        places: vec![([203, 0, 113, 7], port).into()],
    }
}

#[tokio::test]
async fn two_friends_hear_where_the_other_is_once_both_joined() {
    let fake = Fake::start().await;
    let (anju, kafei) = (
        Someone::new(&fake, "Anju").await,
        Someone::new(&fake, "Kafei").await,
    );
    anju.befriends(&fake, &kafei).await;
    let mut hers = anju.computer(&fake, true).await;
    let mut his = kafei.computer(&fake, true).await;
    let mut his_other = kafei.computer(&fake, true).await;

    hers.joins(&kafei, &spot("anju", 50001)).await;
    his.hears(&anju, Straight::There).await;
    his_other.hears(&anju, Straight::There).await;
    // He opens Bombers only now.
    let mut his_third = kafei.computer(&fake, true).await;
    his_third.hears(&anju, Straight::There).await;
    hers.hears_nothing().await;

    his.joins(&anju, &spot("kafei", 50002)).await;
    his.hears(&anju, Straight::Meet(spot("anju", 50001))).await;
    hers.hears(&kafei, Straight::Meet(spot("kafei", 50002)))
        .await;
    his_other.hears_nothing().await;

    // Her router turned her into somebody else, and he has to know.
    hers.joins(&kafei, &spot("anju", 50003)).await;
    his.hears(&anju, Straight::Meet(spot("anju", 50003))).await;
    hers.hears(&kafei, Straight::Meet(spot("kafei", 50002)))
        .await;

    // On another of his computers: the first one is out of it.
    his_other.joins(&anju, &spot("other", 50004)).await;
    his.hears(&anju, Straight::Elsewhere).await;
    his_other
        .hears(&anju, Straight::Meet(spot("anju", 50003)))
        .await;
    hers.hears(&kafei, Straight::Meet(spot("other", 50004)))
        .await;
    // So it can't end it either.
    his.leaves(&anju).await;
    his.hears_nothing().await;
    hers.hears_nothing().await;

    hers.leaves(&kafei).await;
    his_other.hears(&anju, Straight::Left).await;
    his_other.hears(&anju, Straight::Gone).await;
    his_other.hears_nothing().await;
}

#[tokio::test]
async fn it_ends_with_the_line_and_with_the_friendship() {
    let fake = Fake::start().await;
    let (anju, kafei) = (
        Someone::new(&fake, "Anju").await,
        Someone::new(&fake, "Kafei").await,
    );
    let mut hers = anju.computer(&fake, false).await;
    let mut his = kafei.computer(&fake, false).await;

    // Not friends yet, and nothing gives away that he's here.
    his.joins(&anju, &spot("kafei", 50002)).await;
    his.hears(&anju, Straight::No).await;
    hers.joins(&kafei, &spot("anju", 50001)).await;
    hers.hears(&kafei, Straight::No).await;

    anju.befriends(&fake, &kafei).await;
    // A place that everybody listens at.
    let everybody = Spot {
        places: vec![([255, 255, 255, 255], 50000).into()],
        ..spot("anju", 0)
    };
    hers.joins(&kafei, &everybody).await;
    hers.hears(&kafei, Straight::No).await;

    hers.joins(&kafei, &spot("anju", 50001)).await;
    hers.hears_nothing().await;
    his.joins(&anju, &spot("kafei", 50002)).await;
    his.hears(&anju, Straight::Meet(spot("anju", 50001))).await;
    drop(hers);
    his.hears(&anju, Straight::Gone).await;

    let mut hers = anju.computer(&fake, false).await;
    hers.joins(&kafei, &spot("anju", 50005)).await;
    his.hears(&anju, Straight::Meet(spot("anju", 50005))).await;
    hers.hears(&kafei, Straight::Meet(spot("kafei", 50002)))
        .await;
    let id = kafei.id.clone();
    anju.changes(&fake, Change::Remove { id }).await;
    his.hears(&anju, Straight::No).await;
    hers.hears(&kafei, Straight::No).await;
}

#[tokio::test]
async fn astral_says_where_it_sees_somebody() {
    let fake = Fake::start().await;
    let anju = Someone::new(&fake, "Anju").await;
    let FromAstral::Hello { finder, .. } = anju.computer(&fake, false).await.next().await else {
        panic!("no hello");
    };
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    socket
        .connect((fake.address.ip(), finder.unwrap()))
        .await
        .unwrap();
    let ask = [7; 12];
    // Not a question, and so not answered.
    socket.send(b"hello").await.unwrap();
    socket.send(&stun::question(&ask)).await.unwrap();
    let mut packet = [0; 100];
    let size = timeout(WAIT, socket.recv(&mut packet))
        .await
        .unwrap()
        .unwrap();
    let seen = stun::answered(&packet[..size], &ask);
    assert_eq!(seen, Some(socket.local_addr().unwrap()));
}
