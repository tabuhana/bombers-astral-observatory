//! Every call that goes on, and what the programs on people's computers ask of them.
//! Astral only brings people together: no sound, no picture, and never a look at what
//! their programs pass each other.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use shared::{CallEnd, CallHeard, CallNow, CallSeat, CallWhy, FromAstral, LARGEST_PASSED};
use tokio::sync::{Mutex as Turns, MutexGuard as Turn};
use tokio::time::sleep;
use ulid::Ulid;

use crate::app::Astral;
use crate::call::{Away, Call, CallWaits};
use crate::room::{Out, text};
use crate::store::{Person, now as clock};

const MOST_PROGRAMS: usize = 8;
const MINUTE: Duration = Duration::from_secs(60);
/// How often someone can ring in a minute.
const MOST_RINGS: usize = 10;
/// How often it's written down that a call still goes on, in seconds.
const SEEN: i64 = 10;

pub struct Calls {
    waits: CallWaits,
    // Two who ring each other at once have to come one after the other.
    now: Turns<Option<Now>>,
    /// Which program each person who is in a call has it on.
    on: Mutex<HashMap<String, Program>>,
}

#[derive(Default)]
struct Now {
    calls: HashMap<String, Call>,
    programs: HashMap<String, Vec<Open>>,
    rang: HashMap<String, VecDeque<Instant>>,
}

/// One program on someone's computer.
#[derive(Clone)]
struct Program {
    talk: u32,
    out: Arc<Out>,
}

struct Open {
    program: Program,
    /// The last it was told. The same again would only say that something happened that
    /// it can't see.
    heard: Option<CallNow>,
}

impl Program {
    fn tell(&self, heard: CallHeard) {
        let talk = self.talk;
        self.out.sure(text(&FromAstral::Call { talk, heard }));
    }

    fn sits(&self, seat: CallSeat) {
        let talk = self.talk;
        self.out.sure(text(&FromAstral::InCall { talk, seat }));
    }

    fn is(&self, other: &Self) -> bool {
        self.talk == other.talk && Arc::ptr_eq(&self.out, &other.out)
    }
}

/// Why something didn't happen.
enum No {
    Why(CallWhy),
    Broke(anyhow::Error),
}

impl From<CallWhy> for No {
    fn from(why: CallWhy) -> Self {
        Self::Why(why)
    }
}

impl From<anyhow::Error> for No {
    fn from(error: anyhow::Error) -> Self {
        Self::Broke(error)
    }
}

impl Now {
    fn forget(&mut self, person: &str, which: impl Fn(&Program) -> bool) {
        if let Some(open) = self.programs.get_mut(person) {
            open.retain(|one| !which(&one.program));
            if open.is_empty() {
                self.programs.remove(person);
            }
        }
    }

    fn of(&self, person: &str) -> Option<&Call> {
        self.calls.values().find(|call| call.has(person).is_some())
    }

    fn shown(&self, person: &str, here: bool) -> CallNow {
        let calls = self.calls.values();
        let rings = calls.filter_map(|call| Some(call.ringing(call.rings(person)?)));
        let mut rings: Vec<_> = rings.collect();
        rings.sort_by(|one, other| (one.until, &one.call).cmp(&(other.until, &other.call)));
        let call = self.of(person).map(|call| call.shown(person));
        CallNow {
            rings,
            elsewhere: call.is_some() && !here,
            call: call.filter(|_| here),
            finder: None,
        }
    }

    fn rings_too_often(&mut self, person: &str) -> bool {
        let now = Instant::now();
        self.rang.retain(|_, rang| {
            while rang
                .pop_front_if(|at| now.duration_since(*at) > MINUTE)
                .is_some()
            {}
            !rang.is_empty()
        });
        let rang = self.rang.entry(person.to_string()).or_default();
        let too_often = rang.len() >= MOST_RINGS;
        if !too_often {
            rang.push_back(now);
        }
        too_often
    }
}

impl Calls {
    pub fn new(waits: CallWaits) -> Self {
        Self {
            waits,
            now: Turns::default(),
            on: Mutex::default(),
        }
    }

    /// Whether a dropped line has to be noticed soon.
    pub fn holds(&self, person: &str, out: &Arc<Out>) -> bool {
        let on = self.on();
        on.get(person).is_some_and(|on| Arc::ptr_eq(&on.out, out))
    }

    fn is_on(&self, person: &str, program: &Program) -> bool {
        self.on().get(person).is_some_and(|on| on.is(program))
    }

    fn on(&self) -> MutexGuard<'_, HashMap<String, Program>> {
        self.on.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Astral {
    /// Read from disk the first time.
    async fn calls_now(&self) -> Result<Turn<'_, Option<Now>>> {
        let mut turn = self.calls.now.lock().await;
        if turn.is_none() {
            let calls = self.store.calls(self.calls.waits.back).await?;
            let calls = calls.into_iter().map(|call| (call.id.clone(), call));
            *turn = Some(Now {
                calls: calls.collect(),
                ..Now::default()
            });
        }
        Ok(turn)
    }

    /// A program wants to hear of calls, or is back on a new line.
    pub(crate) async fn listen(
        &self,
        me: &Person,
        out: &Arc<Out>,
        talk: u32,
        seat: Option<CallSeat>,
    ) -> Result<()> {
        let mut turn = self.calls_now().await?;
        let now = turn.get_or_insert_default();
        let out = out.clone();
        let program = Program { talk, out };
        let open = now.programs.entry(me.id.clone()).or_default();
        if open.iter().any(|one| one.program.is(&program)) {
            return Ok(());
        }
        if open.len() >= MOST_PROGRAMS {
            let (to, why) = (String::new(), CallWhy::TooMuch);
            program.tell(CallHeard::No { to, why });
            return Ok(());
        }
        open.push(Open {
            program: program.clone(),
            heard: None,
        });
        if let Some(seat) = seat {
            let mine = now.calls.get(&seat.call).cloned();
            let mine = mine.filter(|call| has(call, &me.id, &seat));
            match mine {
                Some(mut call) => {
                    call.come_back(&me.id, millis()?);
                    self.calls.on().insert(me.id.clone(), program.clone());
                    program.sits(seat);
                    self.settle(now, vec![call]).await?;
                }
                None => {
                    let why = match now.of(&me.id) {
                        Some(_) => CallEnd::Elsewhere,
                        None => CallEnd::Gone,
                    };
                    let call = seat.call;
                    program.tell(CallHeard::Over { call, why });
                }
            }
        }
        self.show(now, &me.id);
        Ok(())
    }

    /// The program closed, and that is leaving.
    pub(crate) async fn stop_listening(&self, me: &str, out: &Arc<Out>, talk: u32) -> Result<()> {
        let mut turn = self.calls_now().await?;
        let now = turn.get_or_insert_default();
        let out = out.clone();
        let program = Program { talk, out };
        now.forget(me, |one| one.is(&program));
        if self.calls.is_on(me, &program)
            && let Some(call) = now.of(me).cloned()
        {
            self.leaves(now, me, call).await?;
        }
        Ok(())
    }

    /// The line is gone. Whoever is in a call over it has a while to be back.
    pub(crate) async fn drop_calls(&self, me: &str, out: &Arc<Out>) -> Result<()> {
        let mut turn = self.calls_now().await?;
        let now = turn.get_or_insert_default();
        now.forget(me, |one| Arc::ptr_eq(&one.out, out));
        if !self.calls.holds(me, out) {
            return Ok(());
        }
        self.calls.on().remove(me);
        if let Some(mut call) = now.of(me).cloned() {
            let since = clock()?;
            let until = since + self.calls.waits.back;
            call.drop(me, Away { since, until });
            self.settle(now, vec![call]).await?;
        }
        Ok(())
    }

    /// They left while the line was gone.
    pub(crate) async fn left_call(&self, me: &str, seat: CallSeat) -> Result<()> {
        let mut turn = self.calls_now().await?;
        let now = turn.get_or_insert_default();
        let call = now.calls.get(&seat.call).cloned();
        if let Some(call) = call.filter(|call| has(call, me, &seat)) {
            self.leaves(now, me, call).await?;
        }
        Ok(())
    }

    pub(crate) async fn call(
        &self,
        me: &Person,
        out: &Arc<Out>,
        talk: u32,
        asked: shared::Call,
    ) -> Result<()> {
        let out = out.clone();
        let program = Program { talk, out };
        let mut turn = self.calls_now().await?;
        let now = turn.get_or_insert_default();
        // One that never asked to listen has nowhere to be told anything.
        let mut open = now.programs.get(&me.id).into_iter().flatten();
        if !open.any(|one| one.program.is(&program)) {
            return Ok(());
        }
        let to = asked.word().to_string();
        match self.asks(now, me, &program, asked).await {
            Ok(()) => Ok(()),
            Err(No::Why(why)) => {
                program.tell(CallHeard::No { to, why });
                Ok(())
            }
            Err(No::Broke(error)) => Err(error),
        }
    }

    async fn asks(
        &self,
        now: &mut Now,
        me: &Person,
        program: &Program,
        asked: shared::Call,
    ) -> Result<(), No> {
        use shared::Call as Ask;
        match asked {
            Ask::Ring { friend, video } => self.ring(now, me, program, &friend, video).await,
            Ask::PickUp { call } => {
                let call = now.calls.get(&call).cloned();
                let call = call.filter(|call| call.rings(&me.id).is_some());
                self.pick_up(now, me, program, call.ok_or(CallWhy::NotThere)?)
                    .await
            }
            Ask::No { call } => {
                let call = now.calls.get(&call).cloned();
                let call = call.filter(|call| call.rings(&me.id).is_some());
                let mut call = call.ok_or(CallWhy::NotThere)?;
                call.refuse(&me.id);
                Ok(self.settle(now, vec![call]).await?)
            }
            Ask::AskIn { friend } => {
                let mut call = self.its_call(now, me, program)?;
                let friend = self.store.friend(me.id.clone(), friend).await?;
                let friend = friend.ok_or(CallWhy::NotFriends)?;
                if call.has(&friend.id).is_some() {
                    return Err(CallWhy::ThereAlready.into());
                }
                if !self.friend_of_all(&call, &friend.id).await? {
                    return Err(CallWhy::NotAllFriends.into());
                }
                call.ring(me.clone(), friend, self.rings_until()?)?;
                if now.rings_too_often(&me.id) {
                    return Err(CallWhy::TooMuch.into());
                }
                Ok(self.settle(now, vec![call]).await?)
            }
            Ask::Leave => {
                let call = self.its_call(now, me, program)?;
                Ok(self.leaves(now, &me.id, call).await?)
            }
            Ask::Pass { to, came, words } => {
                if words.len() > LARGEST_PASSED {
                    return Err(CallWhy::TooMuch.into());
                }
                let call = self.its_call(now, me, program)?;
                let from = call.has(&me.id).ok_or(CallWhy::NotInOne)?;
                // Meant for how it was before a break, and no use after it.
                let there = call.has(&to).filter(|there| there.came == came);
                let on = self.calls.on().get(&to).cloned();
                if let (Some(_), Some(on)) = (there, on) {
                    on.tell(CallHeard::Passed {
                        from: me.id.clone(),
                        came: from.came,
                        words,
                    });
                }
                Ok(())
            }
        }
    }

    async fn ring(
        &self,
        now: &mut Now,
        me: &Person,
        program: &Program,
        friend: &str,
        video: bool,
    ) -> Result<(), No> {
        if self.calls.is_on(&me.id, program) {
            return Err(CallWhy::InOne.into());
        }
        let friend = self.store.friend(me.id.clone(), friend.to_string()).await?;
        let friend = friend.ok_or(CallWhy::NotFriends)?;
        let mut theirs = now.calls.values();
        let theirs = theirs.find(|call| call.rung_by(&friend.id, &me.id));
        if let Some(theirs) = theirs.cloned() {
            return self.pick_up(now, me, program, theirs).await;
        }
        if now.rings_too_often(&me.id) {
            return Err(CallWhy::TooMuch.into());
        }
        let mut call = Call::new(Ulid::generate().to_string(), video, clock()?);
        let until = self.rings_until()?;
        self.comes(now, me, program, &mut call, Some((friend, until)))
            .await
    }

    async fn pick_up(
        &self,
        now: &mut Now,
        me: &Person,
        program: &Program,
        mut call: Call,
    ) -> Result<(), No> {
        if !self.friend_of_all(&call, &me.id).await? {
            call.refuse(&me.id);
            self.settle(now, vec![call]).await?;
            return Err(CallWhy::Cannot.into());
        }
        self.comes(now, me, program, &mut call, None).await
    }

    /// Out of any other call and into this one, with this program.
    async fn comes(
        &self,
        now: &mut Now,
        me: &Person,
        program: &Program,
        call: &mut Call,
        rings: Option<(Person, i64)>,
    ) -> Result<(), No> {
        let at = clock()?;
        let chair = Ulid::generate().to_string();
        let seat = CallSeat {
            call: call.id.clone(),
            chair: chair.clone(),
        };
        let mut change = Vec::new();
        if let Some(mut before) = now.of(&me.id).cloned() {
            let why = match self.calls.is_on(&me.id, program) {
                true => CallEnd::Left,
                false => CallEnd::Elsewhere,
            };
            before.leave(&me.id, why, at);
            change.push(before);
        }
        call.come(me.clone(), chair, at, millis()?);
        if let Some((friend, until)) = rings {
            call.ring(me.clone(), friend, until)?;
        }
        change.push(call.clone());
        let told = self.save(now, change).await?;
        self.calls.on().insert(me.id.clone(), program.clone());
        program.sits(seat);
        self.show_all(now, told);
        Ok(())
    }

    async fn leaves(&self, now: &mut Now, me: &str, mut call: Call) -> Result<()> {
        call.leave(me, CallEnd::Left, clock()?);
        self.settle(now, vec![call]).await
    }

    /// The call that this program is in.
    fn its_call(&self, now: &Now, me: &Person, program: &Program) -> Result<Call, CallWhy> {
        let on = self.calls.is_on(&me.id, program);
        let call = now.of(&me.id).filter(|_| on);
        call.cloned().ok_or(CallWhy::NotInOne)
    }

    fn rings_until(&self) -> Result<i64> {
        Ok(clock()? + self.calls.waits.ring)
    }

    async fn friend_of_all(&self, call: &Call, person: &str) -> Result<bool> {
        for there in &call.people {
            let friend = self
                .store
                .friend(there.person.id.clone(), person.to_string());
            if there.person.id != person && friend.await?.is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    async fn settle(&self, now: &mut Now, change: Vec<Call>) -> Result<()> {
        let told = self.save(now, change).await?;
        self.show_all(now, told);
        Ok(())
    }

    /// Saved first, so nobody hears of something that starting again would take back.
    /// Gives everyone who may see it differently now.
    async fn save(&self, now: &mut Now, change: Vec<Call>) -> Result<BTreeSet<String>> {
        let at = clock()?;
        let change = change.into_iter().map(|mut call| {
            let over = call.is_over(at);
            (call, over)
        });
        let change: Vec<_> = change.collect();
        let seal = self.messages.seal().cloned();
        let lines = self.store.save_calls(change.clone(), seal).await?;
        let mut told = BTreeSet::new();
        for (mut call, over) in change {
            let before = now.calls.remove(&call.id);
            let reached = before.iter().flat_map(Call::reaches).chain(call.reaches());
            told.extend(reached.map(str::to_string));
            call.ended.clear();
            for (person, why) in std::mem::take(&mut call.out) {
                if let Some(program) = self.calls.on().remove(&person) {
                    let call = call.id.clone();
                    program.tell(CallHeard::Over { call, why });
                }
                told.insert(person);
            }
            if !over {
                now.calls.insert(call.id.clone(), call);
            }
        }
        for line in lines {
            self.tell_line(line).await?;
        }
        Ok(told)
    }

    fn show_all(&self, now: &mut Now, people: BTreeSet<String>) {
        for person in people {
            self.show(now, &person);
        }
    }

    fn show(&self, now: &mut Now, person: &str) {
        let (here, not) = (now.shown(person, true), now.shown(person, false));
        for open in now.programs.get_mut(person).into_iter().flatten() {
            let shown = match self.calls.is_on(person, &open.program) {
                true => &here,
                false => &not,
            };
            if open.heard.as_ref() != Some(shown) {
                open.program.tell(CallHeard::Now(shown.clone()));
                open.heard = Some(shown.clone());
            }
        }
    }

    /// They aren't friends any more. Whoever ended it leaves, which looks like leaving.
    pub(crate) async fn part_calls(&self, me: &str, other: &str) -> Result<()> {
        let mut turn = self.calls_now().await?;
        let now = turn.get_or_insert_default();
        let calls: Vec<Call> = now.calls.values().cloned().collect();
        for before in calls {
            let mut call = before.clone();
            call.part(me, other);
            if call.has(other).is_some() {
                call.leave(me, CallEnd::Left, clock()?);
            }
            if call != before {
                self.settle(now, vec![call]).await?;
            }
        }
        Ok(())
    }

    async fn calls_go_on(&self) -> Result<()> {
        let mut turn = self.calls_now().await?;
        let now = turn.get_or_insert_default();
        let calls: Vec<Call> = now.calls.values().cloned().collect();
        let mut went = Ok(());
        for before in calls {
            let at = clock()?;
            let mut call = before.clone();
            call.time_passes(at);
            if at - call.seen >= SEEN {
                call.seen = at;
            }
            if call != before {
                went = self.settle(now, vec![call]).await.and(went);
            }
        }
        went
    }
}

fn has(call: &Call, person: &str, seat: &CallSeat) -> bool {
    call.has(person)
        .is_some_and(|there| there.chair == seat.chair)
}

fn millis() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64)
}

/// Keeps the clock of every call, for as long as Astral runs.
pub async fn keep_calls(astral: Arc<Astral>) {
    loop {
        if let Err(error) = astral.calls_go_on().await {
            eprintln!("calls: {error:#}");
        }
        sleep(astral.pace.tick.max(Duration::from_millis(10))).await;
    }
}
