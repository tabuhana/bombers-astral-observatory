use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use shared::{FromAstral, ToAstral};
use tokio::sync::Notify;
use tokio::time::{sleep, timeout};

use crate::app::{Astral, Pace};
use crate::lobbies::Line;
use crate::messages::{self, Asks};
use crate::news::By;
use crate::online::Here;
use crate::pages::until_signed_out;
use crate::room::{Out, text};
use crate::store::Session;

const LONGEST: usize = 1024 * 1024;

/// The line a `cup` holds open for as long as it is on.
pub async fn connect(
    State(astral): State<Arc<Astral>>,
    session: Session,
    line: WebSocketUpgrade,
) -> Response {
    line.max_message_size(LONGEST)
        .on_upgrade(async move |line| {
            let me = &session.person.id;
            let here = astral.online.arrive(me);
            astral.news.about(me);
            let out = Arc::new(Out::default());
            let name = session.person.name.clone();
            let finder = astral.finder;
            out.sure(text(&FromAstral::Hello { name, finder }));
            let mut programs = Line::new(session.person.clone(), out.clone());
            let (sends, hears) = line.split();
            let plays = Plays::default();
            let (asks, asked) = messages::waiting();
            let to = (&session, &out, asks, &here);
            let signed_out = astral.pages.listen();
            let over = Notify::new();
            let others = async {
                tokio::select! {
                    // An error here is a line that broke, which is how most of them end.
                    _ = send(sends, &out, &plays, &astral.pace) => {}
                    () = messages::work(&astral, me, &out, asked) => {}
                    () = until_signed_out(&astral, &session.device, signed_out) => {}
                }
                over.notify_one();
            };
            // What it has begun it also finishes: other people may still have to be told.
            let heard = {
                let mut hears = pin!(hear(hears, &mut programs, to, (&plays, &over), &astral));
                tokio::select! {
                    heard = &mut hears => heard,
                    () = others => hears.await,
                }
            };
            astral.news.forget(me, &out);
            astral.leave(me, &out).await;
            let left = astral.lobbies.hang_up(programs).await;
            let left = left.and(astral.drop_calls(me, &out).await);
            drop(here);
            astral.news.about(me);
            for error in heard.err().into_iter().chain(left.err()) {
                eprintln!("line: {error:#}");
            }
        })
}

/// Whether anyone plays over this line, and so has to be missed soon.
#[derive(Default)]
struct Plays {
    now: AtomicBool,
    changed: Notify,
}

impl Plays {
    fn set(&self, plays: bool) {
        if self.now.swap(plays, Ordering::Relaxed) != plays {
            self.changed.notify_one();
        }
    }

    fn pick(&self, playing: Duration, not: Duration) -> Duration {
        match self.now.load(Ordering::Relaxed) {
            true => playing,
            false => not,
        }
    }
}

async fn send(
    mut line: SplitSink<WebSocket, Message>,
    out: &Out,
    plays: &Plays,
    pace: &Pace,
) -> Result<()> {
    let mut pinged = Instant::now();
    loop {
        let every = plays.pick(pace.ping_playing, pace.ping);
        tokio::select! {
            next = out.next() => match next {
                Some(text) => line.send(Message::text(text)).await?,
                None => return Ok(()),
            },
            () = sleep(every.saturating_sub(pinged.elapsed())) => {
                line.send(Message::Ping(Default::default())).await?;
                pinged = Instant::now();
            }
            () = plays.changed.notified() => {}
        }
    }
}

async fn hear(
    mut line: SplitStream<WebSocket>,
    programs: &mut Line,
    (session, out, asks, here): (&Session, &Arc<Out>, Asks, &Here),
    (plays, over): (&Plays, &Notify),
    astral: &Arc<Astral>,
) -> Result<()> {
    let person = &session.person;
    let me = person.id.as_str();
    let mut flow = Flow::new(Instant::now());
    let mut told = false;
    loop {
        // A sleeping laptop never hangs up.
        let gone = plays.pick(astral.pace.gone_playing, astral.pace.gone);
        let next = tokio::select! {
            biased;
            () = over.notified() => return Ok(()),
            next = timeout(gone, line.next()) => next,
        };
        let Ok(Some(Ok(said))) = next else {
            return Ok(());
        };
        // Someone else can end a call, and every answer to a ping comes by here.
        plays.set(programs.plays() || astral.calls.holds(me, out));
        let Message::Text(said) = said else {
            continue;
        };
        let wait = flow.after(said.len(), Instant::now());
        // Even a sleep of nothing takes a millisecond or more.
        if !wait.is_zero() {
            tokio::select! {
                biased;
                () = over.notified() => return Ok(()),
                () = sleep(wait) => {}
            }
        }
        // From a newer `cup`, or not from one at all.
        match serde_json::from_str(&said) {
            Ok(ToAstral::Friends) if !told => {
                told = true;
                astral.watch(me, &session.device, out, By::Cup).await?;
                astral.ask_for_digits(me, &session.device);
                astral.show_waiting(me, out).await;
            }
            Ok(ToAstral::Do { ask, what }) => asks.does(out, ask, what),
            Ok(ToAstral::LookUp { ask, what }) => asks.looks(out, ask, what),
            Ok(ToAstral::Straight { friend, spot }) => {
                astral.straight(me, friend, spot, out).await?;
            }
            Ok(ToAstral::Calls { talk, seat }) => astral.listen(person, out, talk, seat).await?,
            Ok(ToAstral::Call { talk, call }) => astral.call(person, out, talk, call).await?,
            Ok(ToAstral::LeaveCall { seat }) => astral.left_call(me, seat).await?,
            Ok(ToAstral::CallsClosed { talk }) => astral.stop_listening(me, out, talk).await?,
            Ok(ToAstral::Idle { on }) => {
                if here.idle(on) {
                    astral.news.about(me);
                }
            }
            Ok(said) => astral.lobbies.hear(programs, said).await?,
            Err(_) => {}
        }
        plays.set(programs.plays() || astral.calls.holds(me, out));
    }
}

/// Holds one line to what everyone can have, by reading it slower.
struct Flow {
    paid: Instant,
}

const MESSAGE: Duration = Duration::from_millis(5);
const BYTES_A_SECOND: f64 = 256.0 * 1024.0;
const AT_ONCE: Duration = Duration::from_secs(4);

impl Flow {
    fn new(now: Instant) -> Self {
        Self { paid: now }
    }

    fn after(&mut self, size: usize, now: Instant) -> Duration {
        let costs = MESSAGE.max(Duration::from_secs_f64(size as f64 / BYTES_A_SECOND));
        self.paid = self.paid.max(now) + costs;
        self.paid.duration_since(now).saturating_sub(AT_ONCE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_can_say_a_lot_at_once_but_not_for_long() {
        let now = Instant::now();
        let mut flow = Flow::new(now);
        let first = (0..800).map(|_| flow.after(10, now)).max().unwrap();
        assert_eq!(first, Duration::ZERO);
        assert_eq!(flow.after(10, now), MESSAGE);

        let later = now + Duration::from_secs(5);
        assert_eq!(flow.after(1024 * 1024, later), Duration::ZERO);
        assert!(flow.after(1024 * 1024, later) >= Duration::from_secs(3));
    }
}
