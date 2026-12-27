use std::io::{self, IoSliceMut};
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};

use quinn::udp::{RecvMeta, Transmit};
use quinn::{AsyncUdpSocket, Runtime, TokioRuntime, UdpPoller};
use socket2::SockRef;
use tokio::net::UdpSocket;

/// A door's socket, for one meeting after the other. A way that ended goes on for a moment,
/// and would take what is for the next one, so only the newest hears anything.
#[derive(Debug)]
pub struct Lent {
    socket: Arc<dyn AsyncUdpSocket>,
    newest: Arc<Mutex<u64>>,
    number: u64,
}

impl Lent {
    pub fn new(socket: &UdpSocket) -> io::Result<Self> {
        let socket = SockRef::from(socket).try_clone()?;
        Ok(Self {
            socket: TokioRuntime.wrap_udp_socket(socket.into())?,
            newest: Arc::default(),
            number: 0,
        })
    }

    /// The ones before hear nothing any more.
    pub fn next(&self) -> Arc<Self> {
        Arc::new(Self {
            socket: self.socket.clone(),
            newest: self.newest.clone(),
            number: self.back(),
        })
    }

    /// Nobody it was lent to hears anything any more.
    pub fn back(&self) -> u64 {
        let mut newest = self.newest();
        *newest += 1;
        *newest
    }

    fn newest(&self) -> MutexGuard<'_, u64> {
        self.newest.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl AsyncUdpSocket for Lent {
    fn create_io_poller(self: Arc<Self>) -> Pin<Box<dyn UdpPoller>> {
        self.socket.clone().create_io_poller()
    }

    fn try_send(&self, transmit: &Transmit) -> io::Result<()> {
        self.socket.try_send(transmit)
    }

    fn poll_recv(
        &self,
        context: &mut Context,
        into: &mut [IoSliceMut<'_>],
        about: &mut [RecvMeta],
    ) -> Poll<io::Result<usize>> {
        // Held while asking: only the last who asked is woken.
        let newest = self.newest();
        match *newest == self.number {
            true => self.socket.poll_recv(context, into, about),
            false => Poll::Pending,
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    fn max_transmit_segments(&self) -> usize {
        self.socket.max_transmit_segments()
    }

    fn max_receive_segments(&self) -> usize {
        self.socket.max_receive_segments()
    }

    fn may_fragment(&self) -> bool {
        self.socket.may_fragment()
    }
}
