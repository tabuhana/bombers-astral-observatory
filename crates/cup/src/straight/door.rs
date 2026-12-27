use std::io::{self, ErrorKind};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use anyhow::Result;
use shared::Spot;
use shared::stun::{Ask, answered, question};
use socket2::{Domain, SockRef, Socket, Type};
use tokio::net::UdpSocket;
use tokio::time::{Instant, timeout_at};

use crate::straight::key::Key;
use crate::straight::lent::Lent;

const TRIES: [Duration; 3] = [
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
];
const ROOM: usize = 4 * 1024 * 1024;
// Nothing is sent there. The computer only says which address it would send from.
const FAR_AWAY: SocketAddr = SocketAddr::new(
    IpAddr::V6(Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888)),
    53,
);

/// Where this computer can be knocked at, for one friend. The same socket asks Astral how
/// it's seen, knocks and is knocked at: a router only knows it by that.
pub struct Door {
    socket: UdpSocket,
    pub(super) lent: Lent,
    pub(super) key: Key,
    /// What says where it is seen from.
    finder: SocketAddr,
    own: Vec<SocketAddr>,
    seen: Option<SocketAddr>,
}

impl Door {
    pub async fn open(finder: SocketAddr) -> Result<Self> {
        // With an Astral on this computer it's a try, and nobody outside is let in.
        let only = Some(finder.ip()).filter(IpAddr::is_loopback);
        let socket = UdpSocket::from_std(socket(only)?)?;
        let port = socket.local_addr()?.port();
        let own = match only {
            Some(ip) => vec![ip],
            None => [finder, FAR_AWAY].into_iter().filter_map(own).collect(),
        };
        let mut door = Self {
            lent: Lent::new(&socket)?,
            socket,
            key: Key::new()?,
            finder,
            own: own
                .into_iter()
                .map(|ip| SocketAddr::new(ip, port))
                .collect(),
            seen: None,
        };
        door.look().await?;
        Ok(door)
    }

    /// What the friend's `cup` has to know.
    pub fn spot(&self) -> Spot {
        let mut places = self.own.clone();
        places.extend(self.seen.filter(|seen| !self.own.contains(seen)));
        Spot {
            key: self.key.public.clone(),
            places,
        }
    }

    /// Has to be done now and then while waiting, or the router forgets it. True when the
    /// friend has to be told the new spot.
    pub async fn look(&mut self) -> Result<bool> {
        self.lent.back();
        let mut ask = Ask::default();
        for wait in TRIES {
            getrandom::fill(&mut ask)?;
            self.send(&question(&ask), self.finder).await?;
            if let Some(seen) = self.hears(&ask, Instant::now() + wait).await? {
                return Ok(self.seen.replace(seen) != Some(seen));
            }
        }
        // Two in the same house can still meet.
        Ok(false)
    }

    async fn hears(&self, ask: &Ask, until: Instant) -> Result<Option<SocketAddr>> {
        let mut packet = [0; 1500];
        loop {
            match timeout_at(until, self.socket.recv_from(&mut packet)).await {
                Ok(Ok((size, from))) if plain(from) == self.finder => {
                    if let Some(seen) = answered(&packet[..size], ask) {
                        return Ok(Some(seen));
                    }
                }
                // A friend who knocks too early, or a stranger.
                Ok(Ok(_)) => {}
                // What was sent before couldn't be brought, as Windows says it.
                Ok(Err(error)) if error.kind() == ErrorKind::ConnectionReset => {}
                Ok(Err(error)) => return Err(error.into()),
                Err(_) => return Ok(None),
            }
        }
    }

    async fn send(&self, packet: &[u8], to: SocketAddr) -> Result<()> {
        let to = match (self.socket.local_addr()?, to) {
            (SocketAddr::V6(_), SocketAddr::V4(to)) => {
                SocketAddr::new(to.ip().to_ipv6_mapped().into(), to.port())
            }
            (_, to) => to,
        };
        match self.socket.send_to(packet, to).await {
            // No internet right now, which the next try may have.
            Err(error) if is_away(&error) => Ok(()),
            sent => Ok(sent.map(|_| ())?),
        }
    }
}

fn is_away(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::NetworkUnreachable
            | ErrorKind::HostUnreachable
            | ErrorKind::NetworkDown
            | ErrorKind::ConnectionReset
    )
}

/// The way it's written everywhere but in a socket for both kinds.
pub(super) fn plain(place: SocketAddr) -> SocketAddr {
    SocketAddr::new(place.ip().to_canonical(), place.port())
}

/// For both kinds of addresses, unless this computer only has the older one.
fn socket(only: Option<IpAddr>) -> io::Result<std::net::UdpSocket> {
    let both = || {
        let socket = Socket::new(Domain::IPV6, Type::DGRAM, None)?;
        socket.set_only_v6(false)?;
        socket.bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0)).into())?;
        Ok(std::net::UdpSocket::from(socket))
    };
    let socket = match only {
        Some(ip) => std::net::UdpSocket::bind((ip, 0))?,
        None => {
            both().or_else(|_: io::Error| std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)))?
        }
    };
    // Windows gives so little that much is lost and sent again. Less than asked for works too.
    let has = SockRef::from(&socket);
    let _ = has.set_recv_buffer_size(ROOM);
    let _ = has.set_send_buffer_size(ROOM);
    socket.set_nonblocking(true)?;
    Ok(socket)
}

/// The address this computer uses towards that one.
fn own(to: SocketAddr) -> Option<IpAddr> {
    let any: IpAddr = match to {
        SocketAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
        SocketAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
    };
    let socket = std::net::UdpSocket::bind((any, 0)).ok()?;
    socket.connect(to).ok()?;
    Some(socket.local_addr().ok()?.ip())
}
