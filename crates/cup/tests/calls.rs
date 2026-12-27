//! Two real `cup` in a call that a real Astral brought together. No sound: that is the
//! page's, and here there is none.

mod computer;
#[path = "../../astral/tests/fake/mod.rs"]
mod fake;

use std::time::Duration;

use computer::{Cable, Computer, Is};
use cup::{Act, Phone, Screen};
use fake::Fake;
use shared::{Call, CallEnd, CallHeard, CallNow, CallWhy, News};
use tokio::time::{Instant, timeout};

const WAIT: Duration = Duration::from_secs(20);

struct Someone {
    computer: Computer,
    phone: Phone,
    /// How the other one is called here.
    friend: String,
}

impl Someone {
    async fn asks(&self, call: Call) {
        self.phone.say(&call).await.unwrap();
    }

    async fn rings(&self) {
        let friend = self.friend.clone();
        let video = false;
        self.asks(Call::Ring { friend, video }).await;
    }

    /// The next that is like this.
    async fn hears<T>(&self, like: impl Fn(&CallHeard) -> Option<T>) -> T {
        let mut others = Vec::new();
        let hear = async {
            loop {
                let heard = self.phone.hear().await.unwrap().expect("cup went off");
                if let Some(found) = like(&heard) {
                    return found;
                }
                others.push(heard);
            }
        };
        let heard = timeout(WAIT, hear).await;
        heard.unwrap_or_else(|_| panic!("only heard {others:#?}"))
    }

    async fn now(&self, like: impl Fn(&CallNow) -> bool) -> CallNow {
        self.hears(|heard| match heard {
            CallHeard::Now(now) if like(now) => Some(now.clone()),
            _ => None,
        })
        .await
    }

    async fn picks_up(&self) {
        let now = self.now(|now| !now.rings.is_empty()).await;
        let call = now.rings[0].call.clone();
        self.asks(Call::PickUp { call }).await;
    }

    async fn over(&self, wanted: CallEnd) {
        let why = self.hears(|heard| match heard {
            CallHeard::Over { why, .. } => Some(*why),
            _ => None,
        });
        assert_eq!(why.await, wanted);
        self.now(|now| now.call.is_none()).await;
    }

    async fn cannot(&self, wanted: CallWhy) {
        let why = self.hears(|heard| match heard {
            CallHeard::No { why, .. } => Some(*why),
            _ => None,
        });
        assert_eq!(why.await, wanted);
    }

    async fn line(&self, wanted: bool) {
        let is =
            |heard: &CallHeard| (*heard == CallHeard::Line { connected: wanted }).then_some(());
        self.hears(is).await;
    }
}

fn both(now: &CallNow) -> bool {
    let call = now.call.as_ref();
    call.is_some_and(|call| call.people.len() == 2 && call.people.iter().all(|one| one.here))
}

async fn two(fake: &Fake, his_way: &str) -> (Someone, Someone) {
    let mut computers = Vec::new();
    for (id, name, address) in [("7", "Anju", fake.url("")), ("8", "Kafei", his_way.into())] {
        *fake.discord.who.lock().unwrap() = Some((id.to_string(), name.to_string()));
        let computer = Computer::typing(&address, &["", ""]);
        computer.on().await;
        computers.push(computer);
    }
    let code = computers[0].cup.friends().await.unwrap().code;
    computers[1].cup.add(&code).await.unwrap();
    computers[0].cup.act(Act::Accept, "Kafei").await.unwrap();
    let mut someone = Vec::new();
    for computer in computers {
        let friend = computer.cup.friends().await.unwrap().online[0].id.clone();
        let phone = Phone::open(&computer.cup.home).await.unwrap().unwrap();
        someone.push(Someone {
            computer,
            phone,
            friend,
        });
    }
    let kafei = someone.pop().unwrap();
    (someone.pop().unwrap(), kafei)
}

#[tokio::test]
async fn it_goes_on_without_astral_and_is_left_without_it_too() {
    let fake = Fake::start().await;
    let cable = Cable::to(&fake).await;
    let (anju, kafei) = two(&fake, &cable.address).await;
    kafei.line(true).await;
    anju.rings().await;
    kafei.picks_up().await;
    let now = kafei.now(both).await;
    let finder = now.finder.unwrap();
    assert!(finder.starts_with("stun:127.0.0.1:"), "{finder}");
    let hers = anju.now(both).await.call.unwrap();

    let (to, came) = (anju.friend.clone(), hers.people[1].came);
    let words = "offer".to_string();
    anju.asks(Call::Pass { to, came, words }).await;
    let words = kafei.hears(|heard| match heard {
        CallHeard::Passed { words, .. } => Some(words.clone()),
        _ => None,
    });
    assert_eq!(words.await, "offer");

    // A break, and he is back by himself.
    cable.is(Is::Cut);
    kafei.line(false).await;
    assert!(kafei.now(|_| true).await.call.is_some());
    anju.now(|now| now.call.is_some() && !both(now)).await;
    kafei.rings().await;
    kafei.cannot(CallWhy::NotConnected).await;
    cable.is(Is::In);
    kafei.line(true).await;
    kafei.now(both).await;
    let after = anju.now(both).await.call.unwrap();
    assert!(after.people[1].came > came);

    // He hangs up during one.
    cable.is(Is::Cut);
    kafei.line(false).await;
    kafei.asks(Call::Leave).await;
    kafei.over(CallEnd::Left).await;
    cable.is(Is::In);
    kafei.line(true).await;
    anju.over(CallEnd::Done).await;
}

#[tokio::test]
async fn whoever_closes_bombers_or_turns_cup_off_has_left() {
    let fake = Fake::start().await;
    let (anju, mut kafei) = two(&fake, &fake.url("")).await;
    let home = &anju.computer.cup.home;
    let mut screen = Screen::open(home).await.unwrap().unwrap();
    anju.rings().await;
    kafei.picks_up().await;
    anju.now(both).await;
    let again = Phone::open(&kafei.computer.cup.home)
        .await
        .unwrap()
        .unwrap();
    drop(std::mem::replace(&mut kafei.phone, again));
    anju.over(CallEnd::Done).await;
    let line = async {
        loop {
            if let News::Message { message, .. } = screen.hear().await.unwrap().unwrap() {
                return message;
            }
        }
    };
    let line = timeout(WAIT, line).await.unwrap();
    assert!(line.call.unwrap().lasted.is_some());

    kafei.rings().await;
    anju.picks_up().await;
    anju.now(both).await;
    let began = Instant::now();
    kafei.computer.off().await;
    anju.over(CallEnd::Done).await;
    assert!(
        began.elapsed() < Duration::from_secs(10),
        "his place waited"
    );
}
