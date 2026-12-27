//! A pretend router, all on this computer. Whoever is inside sends to a stand-in for each
//! place outside, and the place outside sees the router's address.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;

use tokio::net::UdpSocket;
use tokio::sync::Mutex;

/// Whom from outside it lets in.
#[derive(Clone, Copy, PartialEq)]
pub enum Lets {
    Everybody,
    /// The usual one at home.
    WhoWasKnockedAt,
    /// It also shows another address to each place outside, like many offices and phones.
    OnlyThatOne,
}

/// What goes through it still does when this is dropped.
pub struct Router(Arc<Inside>);

struct Inside {
    lets: Lets,
    now: Mutex<Now>,
}

#[derive(Default)]
struct Now {
    /// Who is inside, once they sent something.
    who: Option<SocketAddr>,
    /// The stand-in for each place outside.
    stand_ins: HashMap<SocketAddr, Arc<UdpSocket>>,
    knocked: Vec<SocketAddr>,
    /// What the outside sees. One for all, or one for each.
    outside: HashMap<Option<SocketAddr>, Arc<UdpSocket>>,
}

impl Router {
    pub fn new(lets: Lets) -> Self {
        let now = Mutex::default();
        Self(Arc::new(Inside { lets, now }))
    }

    /// Where whoever is inside sends what is for `place`.
    pub async fn inside_of(&self, place: SocketAddr) -> SocketAddr {
        let mut now = self.0.now.lock().await;
        self.0.stand_in(&mut now, place).await.local_addr().unwrap()
    }

    /// As if it was turned off and on.
    pub async fn forgets(&self) {
        let mut now = self.0.now.lock().await;
        now.knocked.clear();
        now.outside.clear();
    }
}

async fn socket() -> Arc<UdpSocket> {
    Arc::new(UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap())
}

impl Inside {
    async fn stand_in(self: &Arc<Self>, now: &mut Now, place: SocketAddr) -> Arc<UdpSocket> {
        if let Some(there) = now.stand_ins.get(&place) {
            return there.clone();
        }
        let made = socket().await;
        now.stand_ins.insert(place, made.clone());
        tokio::spawn(self.clone().works_for(made.clone(), place));
        made
    }

    /// Apart, because the two ways start each other.
    fn works_for(
        self: Arc<Self>,
        stand_in: Arc<UdpSocket>,
        place: SocketAddr,
    ) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        Box::pin(self.goes_out(stand_in, place))
    }

    async fn goes_out(self: Arc<Self>, stand_in: Arc<UdpSocket>, place: SocketAddr) {
        let mut packet = vec![0; 65536];
        loop {
            let Ok((size, from)) = stand_in.recv_from(&mut packet).await else {
                continue;
            };
            let mut now = self.now.lock().await;
            now.who = Some(from);
            if !now.knocked.contains(&place) {
                now.knocked.push(place);
            }
            let which = (self.lets == Lets::OnlyThatOne).then_some(place);
            let outside = match now.outside.get(&which) {
                Some(there) => there.clone(),
                None => {
                    let made = socket().await;
                    now.outside.insert(which, made.clone());
                    tokio::spawn(self.clone().comes_in(made.clone(), which));
                    made
                }
            };
            drop(now);
            let _ = outside.send_to(&packet[..size], place).await;
        }
    }

    async fn comes_in(self: Arc<Self>, outside: Arc<UdpSocket>, only: Option<SocketAddr>) {
        let mut packet = vec![0; 65536];
        loop {
            let Ok((size, from)) = outside.recv_from(&mut packet).await else {
                continue;
            };
            let mut now = self.now.lock().await;
            let lets = match self.lets {
                Lets::Everybody => true,
                Lets::WhoWasKnockedAt => now.knocked.contains(&from),
                Lets::OnlyThatOne => only == Some(from),
            };
            let (true, Some(who)) = (lets, now.who) else {
                continue;
            };
            let stand_in = self.stand_in(&mut now, from).await;
            drop(now);
            let _ = stand_in.send_to(&packet[..size], who).await;
        }
    }
}
