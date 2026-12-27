//! One friend, from joining to leaving: waiting, knocking, passing files, and all of that
//! again after a break.

use std::fs::File;
use std::future::pending;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use shared::{Between, Passes, Passing, Spot, safe_name};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::{sleep, timeout};

use crate::direct::{Directs, Hears, LONGEST_MARK, TELLS_AGAIN, Who};
use crate::save::Part;
use crate::straight::{Door, Ended, Offer, Offered, Way, send};

const PATIENCE: Duration = Duration::from_secs(10);
/// A router forgets a door that nothing goes through, some after half a minute.
const LOOK_AGAIN: Duration = Duration::from_secs(15);
/// The friend may have noticed the break first, and then Astral says so in a moment.
const THEY_NOTICED: Duration = Duration::from_secs(3);
const MOST_TRIES: u32 = 5;

/// Why there's nothing more to do.
enum Over {
    Left,
    NoWay,
    Elsewhere,
}

impl Directs {
    pub(super) async fn meeting(
        self: Arc<Self>,
        who: Who,
        finder: SocketAddr,
        hears: UnboundedReceiver<Hears>,
    ) {
        let over = self.meets(&who, finder, hears).await;
        let mut now = self.now();
        if now.mine(&who).is_none() {
            return;
        }
        match over {
            Over::Left => {
                now.leave(&who.friend);
                now.kept.forget_friend(&who.friend);
            }
            Over::Elsewhere => now.leave(&who.friend),
            Over::NoWay => {
                now.say(&who.friend, None);
                if let Some(with) = now.mine(&who) {
                    with.now = Between::NoWay;
                }
            }
        }
        self.tell(&now);
    }

    async fn meets(
        &self,
        who: &Who,
        finder: SocketAddr,
        mut hears: UnboundedReceiver<Hears>,
    ) -> Over {
        let Ok(mut door) = Door::open(finder).await else {
            return Over::NoWay;
        };
        self.joins(who, &door);
        let mut next = None;
        let mut tries = MOST_TRIES;
        loop {
            let them = match next.take() {
                Some(them) => them,
                None => match self.waits(who, &mut door, &mut hears).await {
                    Ok(them) => them,
                    Err(over) => return over,
                },
            };
            let met = tokio::select! {
                biased;
                newer = newer_place(&mut hears) => match newer {
                    Ok(them) => {
                        next = Some(them);
                        continue;
                    }
                    Err(over) => return over,
                },
                met = door.meet(&them, PATIENCE) => met,
            };
            let Ok(way) = met.map(Arc::new) else {
                tries += 1;
                // When it never worked, it won't.
                if tries >= MOST_TRIES {
                    return Over::NoWay;
                }
                sleep(THEY_NOTICED).await;
                self.joins(who, &door);
                continue;
            };
            tries = 0;
            self.is_now(who, Between::Open, Some(way.clone()));
            tokio::select! {
                biased;
                // They lost it, and are at the door again.
                newer = newer(&mut hears) => match newer {
                    Ok(them) => next = Some(them),
                    Err(over) => return over,
                },
                ended = way.gone() => if ended == Ended::Left {
                    return Over::Left;
                },
                () = self.passes(who, &way) => {}
            }
            self.is_now(who, Between::Waiting, None);
            drop(way);
            if next.is_none() {
                match timeout(THEY_NOTICED, newer(&mut hears)).await {
                    Ok(Ok(them)) => next = Some(them),
                    Ok(Err(over)) => return over,
                    Err(_) => self.joins(who, &door),
                }
            }
        }
    }

    /// Until the friend is there too.
    async fn waits(
        &self,
        who: &Who,
        door: &mut Door,
        hears: &mut UnboundedReceiver<Hears>,
    ) -> Result<Spot, Over> {
        loop {
            let again = tokio::select! {
                said = hears.recv() => match said {
                    Some(Hears::Meet(them)) => return Ok(them),
                    Some(Hears::Left) => return Err(Over::Left),
                    Some(Hears::Elsewhere) | None => return Err(Over::Elsewhere),
                    Some(Hears::Line) => true,
                },
                () = sleep(LOOK_AGAIN) => false,
            };
            let moved = door.look().await.unwrap_or(false);
            if again || moved {
                self.joins(who, door);
            }
        }
    }

    fn joins(&self, who: &Who, door: &Door) {
        let mut now = self.now();
        if now.mine(who).is_some() {
            now.say(&who.friend, Some(door.spot()));
        }
    }

    fn is_now(&self, who: &Who, is: Between, way: Option<Arc<Way>>) {
        let mut now = self.now();
        if let Some(with) = now.mine(who) {
            with.now = is;
            with.way = way;
            for file in &mut with.files {
                if file.now == Passes::Goes {
                    file.now = Passes::Waits;
                }
            }
            self.tell(&now);
        }
    }

    /// Never returns. One file at a time each way.
    async fn passes(&self, who: &Who, way: &Way) {
        let Some(mut changed) = self.changes(who) else {
            return pending().await;
        };
        let out = async {
            loop {
                match self.next_out(who) {
                    Some((mark, file)) => self.gives(who, way, &mark, file).await,
                    None if changed.changed().await.is_err() => pending().await,
                    None => {}
                }
            }
        };
        let into = async {
            loop {
                match Offered::next(way).await {
                    Ok(offered) => self.gets(who, way, offered).await,
                    Err(_) if way.is_gone() => pending().await,
                    Err(_) => {}
                }
            }
        };
        tokio::join!(out, into);
    }

    fn changes(&self, who: &Who) -> Option<tokio::sync::watch::Receiver<()>> {
        Some(self.now().mine(who)?.changed.subscribe())
    }

    fn next_out(&self, who: &Who) -> Option<(String, PathBuf)> {
        let mut now = self.now();
        let files = &mut now.mine(who)?.files;
        let next = files
            .iter_mut()
            .find(|one| one.out && one.now == Passes::Waits)?;
        next.now = Passes::Goes;
        let mark = next.mark.clone();
        let file = now.kept.out(&who.friend).find(|one| one.mark == mark);
        let file = file.map(|one| one.file.clone());
        self.tell(&now);
        // Without it, sending says that there's no such file.
        Some((mark, file.unwrap_or_default()))
    }

    async fn gives(&self, who: &Who, way: &Way, mark: &str, file: PathBuf) {
        let tell = |here| self.has_come(who, mark, here);
        let sent = tokio::select! {
            sent = send(way, &file, mark, &tell) => sent,
            () = self.is_stopped(who, mark) => return,
        };
        if sent.is_err() && way.is_gone() {
            return pending().await;
        }
        self.is_over(who, mark, sent.map(|()| None));
    }

    async fn gets(&self, who: &Who, way: &Way, mut offered: Offered) {
        let offer = offered.offer.clone();
        let mark = offer.mark.as_str();
        let (part, to, here) = match self.makes_room(who, &offer) {
            Ok(room) => room,
            Err(error) => {
                offered.cant_save().await;
                return self.is_over(who, mark, Err(error));
            }
        };
        let tell = |here| self.has_come(who, mark, here);
        let kept = |here| self.now().kept.reached(&who.friend, mark, here);
        let took = tokio::select! {
            took = offered.take(part, to, here, &tell, &kept) => took,
            () = self.is_stopped(who, mark) => return,
        };
        if took.is_err() && way.is_gone() {
            return pending().await;
        }
        self.is_over(who, mark, took.map(Some));
        offered.is_heard().await;
    }

    /// Goes on with what is there of it.
    fn makes_room(&self, who: &Who, offer: &Offer) -> anyhow::Result<(Part, File, u64)> {
        let mut now = self.now();
        let friend = &who.friend;
        let mark = &offer.mark;
        let sensible = mark.len() <= LONGEST_MARK;
        let with = now.mine(who).filter(|_| sensible);
        let with = with.ok_or_else(|| anyhow::anyhow!("It can't be taken."))?;
        let folder = with.folder.clone();
        with.files.retain(|one| one.mark != *mark);
        with.files.push(Passing {
            mark: mark.clone(),
            name: safe_name(&offer.name),
            size: offer.size,
            here: 0,
            out: false,
            now: Passes::Goes,
            why: None,
            place: None,
        });
        self.tell(&now);

        if let Some(there) = now.kept.coming(friend, mark)
            && there.size == offer.size
            && let Ok((part, to)) = Part::again(&folder, &offer.name, &there.part)
        {
            return Ok((part, to, there.here));
        }
        now.kept.forget(friend, mark);
        let (mut part, to) = Part::begin(&folder, &offer.name)?;
        // Takes the room now, so a full disk says so before anything comes.
        to.set_len(offer.size)?;
        now.kept.takes(friend, mark, part.stays(), offer.size);
        Ok((part, to, 0))
    }

    fn has_come(&self, who: &Who, mark: &str, here: u64) {
        let mut now = self.now();
        let Some(with) = now.mine(who) else {
            return;
        };
        if let Some(file) = with.file(mark) {
            file.here = here;
        }
        if with.told.elapsed() >= TELLS_AGAIN {
            with.told = Instant::now();
            self.tell(&now);
        }
    }

    /// Where it was saved, or why it isn't there.
    fn is_over(&self, who: &Who, mark: &str, went: anyhow::Result<Option<PathBuf>>) {
        let mut now = self.now();
        let Some(with) = now.mine(who) else {
            return;
        };
        if let Some(file) = with.file(mark) {
            match went {
                Ok(place) => {
                    file.now = Passes::Done;
                    file.here = file.size;
                    file.place = place;
                }
                Err(error) => {
                    file.now = Passes::Failed;
                    file.why = Some(error.to_string());
                }
            }
        }
        with.tidy();
        now.kept.forget(&who.friend, mark);
        self.tell(&now);
    }

    /// Returns once somebody here stopped it.
    async fn is_stopped(&self, who: &Who, mark: &str) {
        let Some(mut changed) = self.changes(who) else {
            return pending().await;
        };
        while self
            .now()
            .mine(who)
            .is_some_and(|with| with.file(mark).is_some())
        {
            if changed.changed().await.is_err() {
                return pending().await;
            }
        }
    }
}

/// The friend's newest place.
async fn newer(hears: &mut UnboundedReceiver<Hears>) -> Result<Spot, Over> {
    loop {
        match hears.recv().await {
            Some(Hears::Meet(them)) => return Ok(them),
            Some(Hears::Left) => return Err(Over::Left),
            Some(Hears::Elsewhere) | None => return Err(Over::Elsewhere),
            Some(Hears::Line) => {}
        }
    }
}

/// While both knock. A friend who gives up a moment earlier found no way either.
async fn newer_place(hears: &mut UnboundedReceiver<Hears>) -> Result<Spot, Over> {
    loop {
        match newer(hears).await {
            Err(Over::Left) => {}
            heard => return heard,
        }
    }
}
