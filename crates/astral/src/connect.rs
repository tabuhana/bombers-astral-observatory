use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use shared::FromAstral;
use tokio::time::{MissedTickBehavior, interval};

use crate::app::Astral;
use crate::store::Session;

// `cup` has nothing long to say yet.
const LONGEST: usize = 4 * 1024;

/// The line a `cup` holds open for as long as it is on.
pub async fn connect(
    State(astral): State<Arc<Astral>>,
    session: Session,
    line: WebSocketUpgrade,
) -> Response {
    line.max_message_size(LONGEST)
        .on_upgrade(async move |mut line| {
            let _here = astral.online.arrive(&session.person.id);
            // An error here is a line that broke, which is how most of them end.
            let _ = hold(&mut line, session, &astral).await;
        })
}

async fn hold(line: &mut WebSocket, session: Session, astral: &Astral) -> Result<()> {
    let name = session.person.name.clone();
    let hello = FromAstral::Hello { name };
    line.send(Message::text(serde_json::to_string(&hello)?))
        .await?;
    let mut ping = interval(astral.pace.ping);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut heard = Instant::now();
    let mut used = Instant::now();
    loop {
        tokio::select! {
            _ = ping.tick() => {
                // A sleeping laptop never hangs up.
                if heard.elapsed() > astral.pace.gone {
                    return Ok(());
                }
                if used.elapsed() > astral.pace.using {
                    if !astral.store.still_uses(&session).await? {
                        return Ok(());
                    }
                    used = Instant::now();
                }
                line.send(Message::Ping(Default::default())).await?;
            }
            said = line.recv() => match said {
                Some(Ok(_)) => heard = Instant::now(),
                Some(Err(error)) => return Err(error.into()),
                None => return Ok(()),
            },
        }
    }
}
