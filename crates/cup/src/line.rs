use std::time::Duration;

use anyhow::{Context, Result, bail};
use futures_util::{Stream, StreamExt};
use reqwest::{Client, StatusCode};
use reqwest_websocket::{Message, Upgrade, WebSocket};
use shared::{CONNECT, FromAstral};
use tokio::time::timeout;
use url::Url;

const WAIT: Duration = Duration::from_secs(15);
// Astral makes a sound every 25 seconds.
const SILENT: Duration = Duration::from_secs(60);

/// The open line to Astral.
pub struct Line {
    pub name: String,
    socket: WebSocket,
}

impl Line {
    /// None when Astral doesn't accept the key.
    pub async fn open(astral: &Url, key: &str) -> Result<Option<Line>> {
        timeout(WAIT, reach(astral, key))
            .await
            .unwrap_or_else(|late| Err(late.into()))
            .context("Astral can't be reached")
    }

    /// Returns when the line is gone.
    pub async fn hold(&mut self) {
        until_silent(&mut self.socket).await;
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
            let FromAstral::Hello { name } = serde_json::from_str(&said)?;
            return Ok(Some(Line { name, socket }));
        }
    }
    bail!("it hung up")
}

// Hearing is also what answers Astral when it checks the line.
async fn until_silent<E>(mut socket: impl Stream<Item = Result<Message, E>> + Unpin) {
    while let Ok(Some(Ok(_))) = timeout(SILENT, socket.next()).await {}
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
        until_silent(socket).await;

        assert_eq!(began.elapsed().as_secs(), (SILENT * 5 / 2).as_secs());
    }
}
