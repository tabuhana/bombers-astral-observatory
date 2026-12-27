//! Tells a `cup` which address it is seen from. Its router hides that from it, and a
//! friend's `cup` needs it to knock there.

use std::io::ErrorKind;
use std::time::Duration;

use shared::stun::{answer, asked};
use tokio::net::UdpSocket;
use tokio::time::sleep;

// Questions are far smaller, and what doesn't fit isn't one.
const LARGEST: usize = 1500;
const AFTER_TROUBLE: Duration = Duration::from_secs(1);

/// Keeps nothing of who asked.
pub async fn keep_finding(door: UdpSocket) {
    let mut packet = vec![0; LARGEST];
    loop {
        match door.recv_from(&mut packet).await {
            Ok((size, from)) => {
                if let Some(ask) = asked(&packet[..size]) {
                    // Whoever hears nothing asks again.
                    let _ = door.send_to(&answer(&ask, from), from).await;
                }
            }
            // An answer that couldn't be brought, as Windows says it.
            Err(error) if error.kind() == ErrorKind::ConnectionReset => {}
            Err(error) => {
                eprintln!("finder: {error}");
                sleep(AFTER_TROUBLE).await;
            }
        }
    }
}
