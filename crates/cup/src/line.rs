use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use reqwest::{Client, StatusCode};
use reqwest_websocket::{Message, Upgrade, WebSocket};
use shared::{CONNECT, FromAstral};
use tokio::net::lookup_host;
use tokio::time::timeout;
use url::Url;

use crate::on::NotOn;
use crate::programs::Programs;
use crate::talks::ToSend;

const WAIT: Duration = Duration::from_secs(15);
// Astral makes a sound every 25 seconds.
const SILENT: Duration = Duration::from_secs(60);
// And every 2 while someone here is in a lobby or a call.
const SILENT_PLAYING: Duration = Duration::from_secs(6);

/// The open line to Astral.
pub struct Line {
    pub name: String,
    socket: WebSocket,
    out: Arc<ToSend>,
    /// What says where this computer is seen from.
    finder: Option<SocketAddr>,
}

impl Line {
    /// None when Astral doesn't accept the key.
    pub async fn open(astral: &Url, key: &str) -> Result<Option<Line>> {
        timeout(WAIT, reach(astral, key))
            .await
            .unwrap_or_else(|late| Err(late.into()))
            .context(NotOn::NoAstral)
    }

    /// Before any program can ask, or it would hear that there's no line.
    pub fn is_there(&self, programs: &Programs) {
        programs.connected(self.out.clone(), self.finder);
    }

    /// Returns when the line is gone.
    pub async fn hold(self, programs: &Programs) {
        let (sends, hears) = self.socket.split();
        tokio::select! {
            () = send(sends, &self.out) => {}
            () = until_silent(hears, programs) => {}
        }
        programs.disconnected();
    }
}

async fn reach(astral: &Url, key: &str) -> Result<Option<Line>> {
    let http = Client::builder().http1_only().build()?;
    let asked = http.get(astral.join(CONNECT)?).bearer_auth(key);
    let answer = asked.upgrade().send().await?;
    if answer.status() == StatusCode::UNAUTHORIZED {
        return Ok(None);
    }
    let mut socket = answer.into_websocket().await?;
    while let Some(said) = socket.next().await {
        if let Message::Text(said) = said? {
            let FromAstral::Hello { name, finder } = serde_json::from_str(&said)? else {
                bail!("it didn't say hello");
            };
            let out = Arc::default();
            let finder = match finder {
                Some(port) => find(astral, port).await,
                None => None,
            };
            return Ok(Some(Line {
                name,
                socket,
                out,
                finder,
            }));
        }
    }
    bail!("it hung up")
}

/// It listens on the older kind of address, where routers are in the way most.
async fn find(astral: &Url, port: u16) -> Option<SocketAddr> {
    let mut all = lookup_host((astral.host_str()?, port)).await.ok()?;
    all.find(SocketAddr::is_ipv4)
}

// Hearing is also what answers Astral when it checks the line.
async fn until_silent<E>(
    mut socket: impl Stream<Item = Result<Message, E>> + Unpin,
    programs: &Programs,
) {
    loop {
        let silent = match programs.need_the_line() {
            true => SILENT_PLAYING,
            false => SILENT,
        };
        let Ok(Some(Ok(said))) = timeout(silent, socket.next()).await else {
            return;
        };
        // A newer Astral may say things this one doesn't know.
        if let Message::Text(said) = said
            && let Ok(said) = serde_json::from_str(&said)
        {
            programs.heard(said);
        }
    }
}

async fn send(mut socket: impl Sink<Message> + Unpin, out: &ToSend) {
    while let Some(text) = out.next().await {
        if socket.send(Message::Text(text)).await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::stream;
    use tokio::time::{Instant, sleep};

    #[tokio::test(start_paused = true)]
    async fn a_line_gone_quiet_is_let_go() {
        let began = Instant::now();
        let sounds = stream::iter(0..3).then(async |_| {
            sleep(SILENT / 2).await;
            Ok::<_, ()>(Message::Ping(Default::default()))
        });
        let socket = std::pin::pin!(sounds.chain(stream::pending()));
        let folder = tempfile::tempdir().unwrap();
        until_silent(socket, &Programs::new(folder.path())).await;

        assert_eq!(began.elapsed().as_secs(), (SILENT * 5 / 2).as_secs());
    }
}
