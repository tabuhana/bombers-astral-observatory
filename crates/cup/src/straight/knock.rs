use std::collections::BTreeSet;
use std::future::pending;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use quinn::{
    ClientConfig, Connecting, Connection, ConnectionError, Endpoint, EndpointConfig, IdleTimeout,
    Incoming, ServerConfig, TokioRuntime, TransportConfig, VarInt,
};
use shared::Spot;
use tokio::time::timeout;

use crate::straight::door::{Door, plain};

const MOST_TRIED: usize = 16;
const MOST_COMING: usize = 16;
const SILENT: Duration = Duration::from_secs(30);
/// A goodbye can get lost, and then this finds out.
const STILL_HERE: Duration = Duration::from_secs(5);
/// So the first knocks come quickly one after another.
const FIRST_GUESS: Duration = Duration::from_millis(100);
/// How much can be on its way at once: 100 Mbit a second to the other side of the world.
const ON_ITS_WAY: u32 = 4 * 1024 * 1024;
const NAME: &str = "bombers";
const NO_WAY: &str = "There is no way straight to them from here.";

/// An open way to a friend's `cup`, without Astral.
pub struct Way {
    pub(super) connection: Connection,
    endpoint: Endpoint,
}

/// Why a way isn't there any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// Somebody closed it.
    Left,
    /// It broke, and may come back.
    Lost,
}

impl Way {
    /// Returns once the friend's side knows it too, or can't be told.
    pub async fn close(&self, why: Ended) {
        self.connection.close(why.code(), b"");
        self.endpoint.wait_idle().await;
    }

    /// Returns when it's gone.
    pub async fn gone(&self) -> Ended {
        match self.connection.closed().await {
            ConnectionError::ApplicationClosed(told) if told.error_code == Ended::Left.code() => {
                Ended::Left
            }
            _ => Ended::Lost,
        }
    }

    pub fn is_gone(&self) -> bool {
        self.connection.close_reason().is_some()
    }
}

impl Ended {
    // Just dropping a way says 0.
    fn code(self) -> VarInt {
        match self {
            Self::Lost => VarInt::from_u32(0),
            Self::Left => VarInt::from_u32(1),
        }
    }
}

impl Door {
    /// Both sides have to do it at about the same time. A router lets in only who was
    /// knocked at from inside, so each knocks at every place of the other. It can be done
    /// again from the same door when the way broke.
    pub async fn meet(&self, them: &Spot, within: Duration) -> Result<Way> {
        let (takes, knocks) = self.key.only(&them.key)?;
        let carries = Arc::new(carries()?);
        let mut server = ServerConfig::with_crypto(Arc::new(takes));
        server.transport_config(carries.clone());
        let mut client = ClientConfig::new(Arc::new(knocks));
        client.transport_config(carries);

        let picks = self.key.public < them.key;
        let mut endpoint = Endpoint::new_with_abstract_socket(
            EndpointConfig::default(),
            Some(server),
            self.lent.next(),
            Arc::new(TokioRuntime),
        )?;
        endpoint.set_default_client_config(client);
        let met = async {
            match picks {
                true => pick(&endpoint, &them.places).await,
                false => be_picked(&endpoint, &them.places).await,
            }
        };
        let met = timeout(within, met).await;
        endpoint.set_server_config(None);
        let connection = met.context(NO_WAY)?;
        Ok(Way {
            connection,
            endpoint,
        })
    }
}

fn carries() -> Result<TransportConfig> {
    let mut carries = TransportConfig::default();
    carries
        .initial_rtt(FIRST_GUESS)
        .keep_alive_interval(Some(STILL_HERE))
        .max_idle_timeout(Some(IdleTimeout::try_from(SILENT)?))
        .stream_receive_window(ON_ITS_WAY.into())
        .receive_window((2 * ON_ITS_WAY).into())
        .send_window(2 * u64::from(ON_ITS_WAY));
    Ok(carries)
}

/// One of the two decides, or each could end up on another way than the other.
async fn pick(endpoint: &Endpoint, places: &[SocketAddr]) -> Connection {
    let mut tried = BTreeSet::new();
    let mut knocks = FuturesUnordered::new();
    let mut knock = |place: SocketAddr, knocks: &mut FuturesUnordered<Connecting>| {
        if tried.len() < MOST_TRIED && tried.insert(plain(place)) {
            knocks.extend(endpoint.connect(place, NAME));
        }
    };
    for place in places {
        knock(*place, &mut knocks);
    }
    loop {
        tokio::select! {
            Some(came) = endpoint.accept() => {
                // Their router may show them somewhere Astral doesn't know of.
                knock(came.remote_address(), &mut knocks);
                came.ignore();
            }
            Some(met) = knocks.next() => {
                if let Ok(way) = met && this_one(&way).await.is_ok() {
                    return way;
                }
            }
            else => pending().await,
        }
    }
}

async fn be_picked(endpoint: &Endpoint, places: &[SocketAddr]) -> Connection {
    // These never get in. They only make this side's router let the other's in.
    let _knocks: Vec<_> = places
        .iter()
        .filter_map(|place| endpoint.connect(*place, NAME).ok())
        .collect();
    let mut coming = FuturesUnordered::new();
    loop {
        tokio::select! {
            Some(came) = endpoint.accept() => match coming.len() < MOST_COMING {
                true => coming.push(until_picked(came)),
                false => came.ignore(),
            },
            Some(picked) = coming.next() => {
                if let Ok(way) = picked {
                    return way;
                }
            }
            else => pending().await,
        }
    }
}

async fn this_one(way: &Connection) -> Result<()> {
    let mut says = way.open_uni().await?;
    says.write_all(b"this one").await?;
    says.finish()?;
    says.stopped().await?;
    Ok(())
}

async fn until_picked(came: Incoming) -> Result<Connection> {
    let way = came.await?;
    way.accept_uni().await?.read_to_end(8).await?;
    Ok(way)
}
