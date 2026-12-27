//! A connection to one relay, kept up: signed in, its rooms joined again each time, and made again when it is lost. It is
//! told what happened and when, and queues what is to be done about it ([`Do`]). Whoever runs it owns the socket, the way
//! there (Tor, a hop) and the key.
//!
//! Every dial has a number, and what comes on a connection comes with it. So a dial that was given up is known when it
//! succeeds after all, and packets still on their way on a connection that was let go of are taken until it ends: the relay
//! has told whoever sent them that they went.
use super::address::{Hosted, host_of};
use super::choice::shared_hub;
use super::wire::{self, Hello, How, InRoom, Mark, Pass, RelayNo, RoomNo, Said, SignIn, Word};
use crate::json::{Json, Map};
use crate::{json, names};
use std::collections::{HashMap, HashSet};

/// How long a relay has to answer a packet or a join.
const ANSWER: i64 = 8_000;
/// How long an app is away before its connection is asked that.
const STALE: i64 = 45_000;
/// The wait after too many wrong pass phrases, where the relay names none.
const PASS_WAIT: i64 = 600;
/// What a room kept just before the last join is asked for again: a message taken twice is taken once.
const GRACE: i64 = 5_000;
/// How many connections that were let go of are still listened to.
const LATE_MOST: usize = 4;
/// How many rooms are looked at before the rooms' keeper is no longer asked by a look: a relay answers no more than 200.
const LOOKS_MOST: usize = 150;

crate::wire! {
    /// The waits of a connection to a relay that a test has others of.
    pub struct LinkPace {
        /// Before the next dial. It doubles, to ten times this.
        pub retry: i64,
        /// How long an app that was away waits to hear whether its connection still is one.
        pub nudge: i64,
        /// How long a mark is waited for before one is left.
        pub mark: i64,
    }
}

pub(crate) const PACE: LinkPace = LinkPace { retry: 3_000, nudge: 3_000, mark: 2_000 };

names! {
    /// How a connection to a relay stands.
    pub enum LinkPhase { Off, Connecting, Up, Down }

    /// How the person is shown to those who watch them.
    pub enum LinkMode { Online, Away, Busy, Invisible }
}

// `names!` derives none.
#[allow(clippy::derivable_impls)]
impl Default for LinkPhase {
    fn default() -> Self {
        Self::Off
    }
}
#[allow(clippy::derivable_impls)]
impl Default for LinkMode {
    fn default() -> Self {
        Self::Online
    }
}

/// Why it is down.
#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    Unreached,
    Lost,
    /// Another relay answered than the one the address names.
    WrongRelay,
    /// In the relay's words, where it had any.
    Refused(Option<String>),
    Pass(Pass, Option<String>),
    /// This account has new keys on another device, and these are good no more.
    StartedOver,
}

/// What became of a packet for a name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sent {
    /// The relay has it: handed to them `here`, passed on to their own relay (`crossed`), or, with neither, kept here for
    /// them. It waits where their relay can't be reached now.
    Taken {
        here: bool,
        crossed: bool,
        waiting: bool,
    },
    No(RelayNo),
    Unanswered,
    /// The connection went before the answer.
    Lost,
}

/// What happened in a room.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    Joined(Vec<String>),
    /// It is not joined again, unless the relay said that it may be.
    Refused(RoomNo),
    /// No answer to a join. It is asked for again on the next connection.
    Unanswered,
    Came(String),
    Went(String),
    Packet {
        from: String,
        bytes: Vec<u8>,
    },
    Reaction {
        from: String,
        bytes: Vec<u8>,
    },
    /// All it kept has been handed over. Once that is written down, `room_kept` with this number moves the room's place on.
    CaughtUp(u32),
    /// Put out by the relay: this account is not among those it is for.
    Out,
    /// The connection went; where `replaced`, to another run of the app on this same device.
    Gone {
        replaced: bool,
    },
}

/// What is to be done, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Dial the link's address, as the connection with this number.
    Dial(u32),
    Say(u32, Said),
    Close(u32),
    /// Sign this with the account's key, for `signed`.
    Sign(u32, Vec<u8>),
    /// The relay said hello (`Link::hello`): it is about to be signed in to, and `Link::first` is to be right by then.
    Greeted,
    State(LinkPhase),
    /// Who is there changed (`Link::person`).
    Presence,
    Packet {
        from: String,
        device: Option<String>,
        bytes: Vec<u8>,
    },
    Sent {
        number: u32,
        to: String,
        how: Sent,
    },
    Room(String, News),
    /// Who is in a room that is only looked at.
    Looked(String, Vec<String>),
    /// Whether the room keeps the packet with this number.
    Receipt(u32, bool),
    /// Whether the connection asked under this name was there.
    There(String, bool),
    /// What the relay said of names and accounts, and of where they live, as it said it.
    Directory(String),
    Home(String),
    /// Someone started over with new keys, it is said. Where the statement holds, `moved` is told.
    Moved {
        old: String,
        statement: Json,
    },
    /// Keep this place under this name, for `Link::places` the next time.
    Keep(String, i64),
}

/// What is waited for, until some time.
#[derive(Clone, Debug, PartialEq)]
enum Wait {
    Dial,
    Sent(u32, String),
    /// Whether the connection is there: the number a ping went with, or the made-up `room` a look did; and whether it was
    /// this link that asked, to dial again where nothing comes.
    There {
        name: String,
        room: bool,
        own: bool,
    },
    Join(String),
    Mark(String),
    Receipt(u32),
}

#[derive(Clone, Debug, PartialEq)]
enum Stage {
    Dialled,
    /// Waiting for the hello, on the device of someone's it was found to be on.
    Open(Option<String>),
    /// Waiting for the signature: the host it is bound to, and the proof of a pass phrase.
    Signing(Option<String>, Option<String>),
    Signed,
    In,
}

/// A room to be in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Join {
    pub room: String,
    pub token: String,
    /// Who may write in it and by whose word, for one that is read only.
    pub ro: Option<Map>,
    /// The circle it is one of, by a name that says nothing.
    pub circle: Option<String>,
    /// What it hands over is written down here, so it may hand over what it lost once.
    pub recover: bool,
    /// The room this account's devices share: its place is kept by device.
    pub own: bool,
}

struct Room {
    join: Join,
    here: Here,
}

/// How a room stands on the connection in use.
#[derive(Default)]
struct Here {
    /// The number of the last join; what is left to come of what it kept, once that is known; and the relay's time of it.
    tag: u32,
    left: Option<i64>,
    at: i64,
    /// A place it moves on to once what came is written down, by the number that is said with.
    due: Option<(u32, i64)>,
    /// The relay says of a packet that it is kept.
    answers: bool,
    /// The mark waited for with the time of its join. There is one try on each connection: a later join of the same room
    /// would find its mark ahead of what it is owed.
    mark: Option<(Mark, i64)>,
    marked: bool,
}

/// Someone else, as this relay has them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Person {
    watched: bool,
    pub here: bool,
    /// With the app put away.
    pub away: bool,
    pub busy: bool,
    /// When they last used the app; 0 where that is not known.
    pub seen: i64,
    /// Of the last packet to them: it was passed on to another relay, waits for it, or was not taken.
    pub crossed: bool,
    pub waiting: bool,
    pub refused: Option<RelayNo>,
}

struct Look {
    room: String,
    token: String,
    members: Option<Vec<String>>,
}

#[derive(Default)]
pub struct Link {
    pub url: String,
    pub id: String,
    pub key: Vec<u8>,
    device: String,
    /// What is said first at each sign-in, as JSON: where this account and its friends live. The relay is to know that
    /// before anything can be sent.
    pub first: Vec<String>,
    /// The pass phrase for this relay.
    pub pass: Option<String>,
    /// How far each room has been taken in, by the name that is kept under.
    pub places: HashMap<String, i64>,
    /// Where bytes nobody can guess come from.
    pub dice: Option<fn(&mut [u8])>,
    /// Waits other than the usual, and then no wait is spread.
    pub pace: Option<LinkPace>,

    pub state: LinkPhase,
    pub trouble: Option<Trouble>,
    /// What the relay said of itself on the last connection, and as it let this account in.
    pub hello: Hello,
    pub welcome: wire::Welcome,
    /// When the connection signed in, when anything last came on it, and when the relay started: by the clock here, 0 where
    /// that is not known.
    pub signed_in_at: i64,
    pub heard_at: i64,
    pub started_at: i64,
    /// A server for calls, from the last room that was joined.
    pub ice: Option<Json>,

    wanted: bool,
    line: Option<(u32, Stage)>,
    late: Vec<u32>,
    lines: u32,
    tries: u32,
    waits: Vec<(i64, Wait)>,
    numbers: u32,
    tags: u32,
    pings: u32,
    rooms: Vec<Room>,
    looks: Vec<Look>,
    watched: Vec<String>,
    people: HashMap<String, Person>,
    /// Those of whom something changed since this was last asked.
    changed: HashSet<String>,
    away: bool,
    mode: LinkMode,
    push: Option<Json>,
    out: Vec<Do>,
}

impl Link {
    pub fn new(url: &str, id: &str, key: &[u8], device: &str) -> Self {
        Self { url: url.into(), id: id.into(), key: key.into(), device: device.into(), ..Self::default() }
    }

    /// What there is to do since this was last asked.
    pub fn todo(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.out)
    }

    /// When it wants to be woken, if nothing happens before.
    pub fn wake(&self) -> Option<i64> {
        self.waits.iter().map(|(at, _)| *at).min()
    }

    pub fn person(&self, id: &str) -> Option<&Person> {
        self.people.get(id)
    }

    /// Everyone this relay was asked about, or something was sent to.
    pub fn people(&self) -> impl Iterator<Item = &String> {
        self.people.keys()
    }

    /// Those of whom something changed since this was last asked.
    pub fn changed(&mut self) -> HashSet<String> {
        std::mem::take(&mut self.changed)
    }

    /// Whether it is told when this one comes and goes.
    pub fn watches(&self, id: &str) -> bool {
        self.people.get(id).is_some_and(|it| it.watched)
    }

    // The way there.

    pub fn start(&mut self) {
        if !self.wanted {
            self.wanted = true;
            self.dial();
        }
    }

    pub fn stop(&mut self) {
        self.wanted = false;
        self.let_go(false);
        self.late.clear();
        self.now_is(LinkPhase::Off);
    }

    /// The app is back after `away`. A dial that waits is made now, and a connection held for long is asked whether it is
    /// there: the device may have let it die and said nothing.
    pub fn nudge(&mut self, now: i64, away: i64) {
        if !self.wanted || self.line.is_none() && matches!(self.trouble, Some(Trouble::Pass(..))) {
            return;
        }
        if !matches!(self.line, Some((_, Stage::Open(_) | Stage::Signing(..) | Stage::Signed | Stage::In))) {
            self.dial_now();
        } else if away >= STALE && !self.waits.iter().any(|(_, it)| matches!(it, Wait::There { own: true, .. })) {
            if self.is_up() { self.ping(now, self.pace().nudge, true) } else { self.dial_now() }
        }
    }

    /// The way out is another now (a hop, Tor, or neither).
    pub fn dial_now(&mut self) {
        if self.wanted {
            if self.line.is_some() {
                self.let_go(false);
            }
            self.tries = 0;
            self.dial();
        }
    }

    /// A pass phrase was given.
    pub fn pass_is(&mut self, phrase: &str) {
        self.pass = Some(phrase.into());
        self.trouble = self.trouble.take().filter(|it| !matches!(it, Trouble::Pass(..)));
        self.dial_now();
    }

    fn dial(&mut self) {
        self.waits.retain(|(_, it)| *it != Wait::Dial);
        if matches!(self.trouble, Some(Trouble::Pass(Pass::Needed | Pass::Wrong, _))) {
            return self.now_is(LinkPhase::Down);
        }
        self.now_is(LinkPhase::Connecting);
        self.lines += 1;
        self.line = Some((self.lines, Stage::Dialled));
        self.out.push(Do::Dial(self.lines));
    }

    /// Lets the connection go. Whoever waits for something on it hears that nothing comes. Whether this link itself was
    /// asking if it is there.
    fn let_go(&mut self, replaced: bool) -> bool {
        let mut met = !self.wanted;
        if let Some((line, stage)) = self.line.take() {
            met |= stage != Stage::Dialled;
            if stage == Stage::In {
                self.late.push(line);
                if self.late.len() > LATE_MOST {
                    self.late.remove(0);
                }
            }
            self.out.push(Do::Close(line));
        }
        let mut asked = false;
        for (_, wait) in std::mem::take(&mut self.waits) {
            match wait {
                Wait::Sent(number, to) => self.out.push(Do::Sent { number, to, how: Sent::Lost }),
                Wait::There { own: true, .. } => asked = true,
                Wait::There { name, .. } => self.out.push(Do::There(name, false)),
                Wait::Receipt(tag) => self.out.push(Do::Receipt(tag, false)),
                Wait::Dial | Wait::Join(_) | Wait::Mark(_) => {}
            }
        }
        // Where no connection was there yet, a room goes on waiting for one.
        for room in self.rooms.iter_mut().filter(|_| met) {
            room.here = Here::default();
            self.out.push(Do::Room(room.join.room.clone(), News::Gone { replaced }));
        }
        self.looks.iter_mut().for_each(|look| look.members = None);
        let mut known = false;
        for (id, it) in self.people.iter_mut().filter(|(_, it)| it.here || it.away || it.busy) {
            known = true;
            self.changed.insert(id.clone());
            (it.here, it.away, it.busy) = (false, false, false);
        }
        if known {
            self.out.push(Do::Presence);
        }
        asked
    }

    /// It is down, and dialled again: sooner at first, then every half minute, and spread, so that not everyone comes back
    /// at once after a relay was away.
    fn lost(&mut self, now: i64, why: Trouble) {
        let wait = self.pace().retry * if self.tries < 4 { 1 << self.tries } else { 10 };
        self.tries += 1;
        let spread = if self.pace.is_some() { 1000 } else { 900 + self.roll(201) };
        self.down(why, Some(now + wait * spread / 1000));
    }

    fn down(&mut self, why: Trouble, again: Option<i64>) {
        self.trouble = Some(why);
        self.now_is(LinkPhase::Down);
        self.waits.extend(again.map(|at| (at, Wait::Dial)));
    }

    fn now_is(&mut self, state: LinkPhase) {
        if self.state != state {
            self.state = state;
            self.out.push(Do::State(state));
        }
    }

    fn pace(&self) -> &LinkPace {
        self.pace.as_ref().unwrap_or(&PACE)
    }

    fn is_up(&self) -> bool {
        matches!(self.line, Some((_, Stage::In)))
    }

    fn bytes<const N: usize>(&self) -> [u8; N] {
        let mut bytes = [0; N];
        self.dice.unwrap_or(crate::door::random)(&mut bytes);
        bytes
    }

    /// A number under `most`.
    fn roll(&self, most: i64) -> i64 {
        (i64::from(u32::from_be_bytes(self.bytes())) * most) >> 32
    }

    fn say(&mut self, what: impl Into<Said>) {
        if let Some((line, _)) = self.line {
            self.out.push(Do::Say(line, what.into()));
        }
    }

    // What happens to a connection.

    /// The dial with this number succeeded. For a relay in someone's app, `node` is the device it was found on, as the way
    /// there proved.
    pub fn opened(&mut self, line: u32, node: Option<&str>) {
        match &mut self.line {
            Some((it, stage @ Stage::Dialled)) if *it == line => *stage = Stage::Open(node.map(str::to_owned)),
            _ => self.out.push(Do::Close(line)),
        }
    }

    /// A dial failed, or a connection ended, with the code the relay closed it with.
    pub fn closed(&mut self, now: i64, line: u32, code: Option<u16>) {
        match &self.line {
            Some((it, Stage::Dialled)) if *it == line => {
                self.line = None;
                self.lost(now, Trouble::Unreached);
            }
            Some((it, _)) if *it == line => {
                let asked = self.let_go(code == Some(wire::REPLACED));
                if code == Some(wire::ROOMS_MOVED) {
                    // Nothing is wrong with the relay, but not all of its people are to come back in one moment.
                    self.down(Trouble::Lost, Some(now + 100 + self.roll(500)));
                } else {
                    self.lost(now, Trouble::Lost);
                }
                if asked {
                    self.dial_now();
                }
            }
            _ => {}
        }
        self.late.retain(|it| *it != line);
    }

    pub fn heard(&mut self, now: i64, line: u32, said: &Said) {
        let held = self.line.as_ref().filter(|(it, _)| *it == line).is_some();
        if held && self.is_up() {
            self.heard_at = now;
        }
        match said {
            Said::Bytes(bytes) if held && self.is_up() || self.late.contains(&line) => {
                if let Some(frame) = wire::frame(bytes) {
                    self.frame(frame, held);
                }
            }
            Said::Words(words) if held => {
                if let Some(word) = wire::read(words, self.is_up()) {
                    self.word(now, words, word);
                }
            }
            _ => {}
        }
    }

    fn frame(&mut self, frame: wire::Frame, held: bool) {
        match frame {
            wire::Frame::Packet { from, device, bytes } => self.out.push(Do::Packet { from, device, bytes: bytes.into() }),
            wire::Frame::Room { room, from, reaction, bytes } => {
                let Some(it) = self.room(&room) else {
                    if held && !reaction {
                        self.marked(&room);
                    }
                    return;
                };
                if held {
                    it.here.left = it.here.left.map(|left| if left > 0 { left - 1 } else { left });
                }
                let bytes = bytes.into();
                self.out.push(Do::Room(room, if reaction { News::Reaction { from, bytes } } else { News::Packet { from, bytes } }));
            }
            wire::Frame::End { room, tag } => {
                let Some(it) = self.room(&room).filter(|it| held && it.here.tag == tag && it.here.left == Some(0)) else { return };
                (it.here.left, it.here.due) = (None, Some((tag, it.here.at)));
                self.out.push(Do::Room(room, News::CaughtUp(tag)));
            }
        }
    }

    fn word(&mut self, now: i64, words: &str, word: Word) {
        match word {
            Word::Hello(hello) => self.greeted(now, *hello),
            Word::Welcome(welcome) => self.welcomed(now, welcome),
            Word::Refused(refusal) => self.turned_away(now, refusal),
            Word::Receipt { tag, kept } => {
                if self.waited(|it| *it == Wait::Receipt(tag)).is_some() {
                    self.out.push(Do::Receipt(tag, kept));
                }
            }
            Word::Pong(number) => self.is_there(&number.to_string(), false),
            Word::Directory => self.out.push(Do::Directory(words.into())),
            Word::Home => self.out.push(Do::Home(words.into())),
            Word::Moved { old, statement } => self.out.push(Do::Moved { old, statement }),
            Word::Took { number, here, crossed, waiting } => self.answered(number, Sent::Taken { here, crossed, waiting }),
            Word::TookNot { number, why } => self.answered(number, Sent::No(why)),
            Word::Room(room, what) => self.in_room(now, room, what),
            Word::Here { here, away, busy, seen } => {
                here.iter().for_each(|id| self.see(id, |it| (it.here, it.away, it.busy) = (true, false, false)));
                away.iter().for_each(|id| self.see(id, |it| it.away = true));
                busy.iter().for_each(|id| self.see(id, |it| it.busy = true));
                seen.iter().for_each(|(id, at)| self.see(id, |it| it.seen = *at));
                self.out.push(Do::Presence);
            }
            Word::Came(id) => self.seen(&id, |it| (it.here, it.away, it.busy) = (true, false, false)),
            Word::Went(id, at) => self.seen(&id, |it| (it.here, it.away, it.busy, it.seen) = (false, false, false, at.unwrap_or(now))),
            Word::Away(id, away, at) => self.seen(&id, |it| (it.away, it.seen) = (away, at.filter(|_| away).unwrap_or(it.seen))),
            Word::Busy(id, busy) => self.seen(&id, |it| it.busy = busy),
        }
    }

    // Signing in.

    fn greeted(&mut self, now: i64, hello: Hello) {
        let Some((line, stage)) = &mut self.line else { return };
        let Stage::Open(node) = stage else { return };
        let named = Hosted::read(&self.url).map(|it| Hosted { node: node.take().or(it.node), ..it });
        if named.as_ref().is_some_and(|named| !hello.is_from(named)) {
            self.hello = hello;
            self.let_go(false);
            return self.lost(now, Trouble::WrongRelay);
        }
        let host = named.map_or_else(|| host_of(&self.url), |it| it.signed().into());
        let pass = self.pass.as_ref().and_then(|phrase| hello.pass(phrase, &self.id));
        self.out.push(Do::Greeted);
        self.out.push(Do::Sign(*line, hello.to_sign(&host)));
        *stage = Stage::Signing(hello.bound.then_some(host), pass);
        self.hello = hello;
    }

    /// What was to be signed for this connection.
    pub fn signed(&mut self, line: u32, signature: &[u8]) {
        let mode = self.mode_said();
        let Some((_, stage @ Stage::Signing(..))) = self.line.as_mut().filter(|(it, _)| *it == line) else { return };
        let Stage::Signing(host, pass) = std::mem::replace(stage, Stage::Signed) else { return };
        let (id, key, device) = (&*self.id, &*self.key, &*self.device);
        let said = SignIn { id, key, signature, host: host.as_deref(), device, mode, pass: pass.as_deref() }.said();
        self.say(said);
    }

    fn welcomed(&mut self, now: i64, welcome: wire::Welcome) {
        let Some((_, stage @ Stage::Signed)) = &mut self.line else { return };
        *stage = Stage::In;
        self.tries = 0;
        self.trouble = None;
        (self.signed_in_at, self.heard_at) = (now, now);
        self.started_at = welcome.up_for.map_or(0, |it| now - it);
        self.welcome = welcome;
        for first in self.first.clone() {
            self.say(Said::Words(first));
        }
        self.now_is(LinkPhase::Up);
        if !self.watched.is_empty() {
            self.say(json!({"watch": self.watched.clone()}));
        }
        if self.away_said() {
            self.say(json!({"away": true}));
        }
        if let Some(push) = self.push.clone() {
            self.say(json!({"push": push}));
        }
        for i in 0..self.rooms.len() {
            self.say_join(i);
        }
        for i in 0..self.looks.len() {
            self.say(json!({"look": &*self.looks[i].room, "token": &*self.looks[i].token}));
        }
    }

    fn turned_away(&mut self, now: i64, refusal: wire::Refusal) {
        self.let_go(false);
        let Some(pass) = refusal.pass else {
            self.lost(now, Trouble::Refused(refusal.said));
            if let Some(statement) = refusal.moved {
                self.out.push(Do::Moved { old: self.id.clone(), statement });
            }
            return;
        };
        // A phrase that was wrong is wrong the next time too, and every try makes the relay wait longer for the right one.
        let wait = refusal.wait.filter(|it| *it > 0).map_or(PASS_WAIT, |it| it.clamp(60, 3600));
        self.down(Trouble::Pass(pass, refusal.said), (pass == Pass::Busy).then_some(now + wait * 1000));
    }

    /// The statement that `old` started over with new keys holds.
    pub fn moved(&mut self, old: &str) {
        if old == self.id {
            if self.line.is_none() && self.wanted {
                self.waits.clear();
                self.trouble = Some(Trouble::StartedOver);
            }
        } else if let Some(it) = self.people.get_mut(old) {
            (it.waiting, it.refused) = (false, Some(RelayNo::Moved));
            self.changed.insert(old.into());
        }
    }

    // What is waited for.

    /// Ends the wait that `which` is about.
    fn waited(&mut self, which: impl Fn(&Wait) -> bool) -> Option<Wait> {
        let at = self.waits.iter().position(|(_, it)| which(it))?;
        Some(self.waits.remove(at).1)
    }

    /// Nothing but the time.
    pub fn woke(&mut self, now: i64) {
        while let Some(at) = self.waits.iter().map(|(at, _)| *at).min().filter(|at| *at <= now) {
            let i = self.waits.iter().position(|(it, _)| *it == at).unwrap_or_default();
            match self.waits.remove(i).1 {
                Wait::Dial => self.dial(),
                Wait::Sent(number, to) => self.out.push(Do::Sent { number, to, how: Sent::Unanswered }),
                Wait::There { own: true, .. } => self.dial_now(),
                Wait::There { name, room, .. } => {
                    if room {
                        self.say(json!({"unlook": &*name}));
                    }
                    self.out.push(Do::There(name, false));
                }
                Wait::Join(room) => self.out.push(Do::Room(room, News::Unanswered)),
                Wait::Mark(room) => self.leave_mark(&room),
                Wait::Receipt(tag) => self.out.push(Do::Receipt(tag, false)),
            }
        }
    }

    /// Asks whether the connection is there: a phone lets one die and says nothing. `There` answers, under the name that is
    /// given here; none where there is no connection to ask.
    ///
    /// With `rooms`, whoever keeps the rooms is asked, by the way the rooms' packets go: who is in a room made up for it.
    /// The relay answers a ping itself, whether or not its own link to them still carries anything.
    pub fn ask(&mut self, now: i64, within: i64, rooms: bool) -> Option<String> {
        if !self.is_up() {
            return None;
        }
        let asked = self.waits.iter().filter(|(_, it)| matches!(it, Wait::There { room: true, .. })).count();
        if !rooms || self.looks.len() + asked >= LOOKS_MOST {
            self.ping(now, within, false);
            return Some(self.pings.to_string());
        }
        let (name, token) = (crate::files::hex(&self.bytes::<16>()), crate::files::hex(&self.bytes::<32>()));
        self.say(json!({"look": &*name, "token": token}));
        self.waits.push((now + within, Wait::There { name: name.clone(), room: true, own: false }));
        Some(name)
    }

    fn ping(&mut self, now: i64, within: i64, own: bool) {
        self.pings = (self.pings + 1) & 0x7fff_ffff;
        self.say(json!({"ping": i64::from(self.pings)}));
        self.waits.push((now + within, Wait::There { name: self.pings.to_string(), room: false, own }));
    }

    fn is_there(&mut self, asked: &str, by_room: bool) {
        if let Some(Wait::There { name, own, .. }) =
            self.waited(|it| matches!(it, Wait::There { name, room, .. } if name == asked && *room == by_room))
        {
            if by_room {
                self.say(json!({"unlook": &*name}));
            }
            if !own {
                self.out.push(Do::There(name, true));
            }
        }
    }

    // Packets for one name.

    /// Sends a packet to a name, and says the number `Sent` has. None where it can't be sent now.
    pub fn send(&mut self, now: i64, to: &str, packet: &[u8], quiet: bool) -> Option<u32> {
        let number = (self.numbers + 1) & 0x7fff_ffff;
        let said = wire::to_name(number, to, packet, quiet && self.hello.takes_quiet).filter(|_| self.is_up())?;
        self.numbers = number;
        self.say(said);
        self.waits.push((now + ANSWER, Wait::Sent(number, to.into())));
        self.people.entry(to.into()).or_default();
        Some(number)
    }

    fn answered(&mut self, number: u32, how: Sent) {
        let Some(Wait::Sent(_, to)) = self.waited(|it| matches!(it, Wait::Sent(it, _) if *it == number)) else { return };
        if let Some(it) = self.people.get_mut(&to) {
            self.changed.insert(to.clone());
            match how {
                Sent::Taken { crossed, waiting, .. } => (it.crossed, it.waiting, it.refused) = (crossed, waiting, None),
                Sent::No(why) => (it.waiting, it.refused) = (false, Some(why)),
                Sent::Unanswered | Sent::Lost => {}
            }
        }
        self.out.push(Do::Sent { number, to, how });
    }

    /// Says something to the relay's keeper of names, as JSON. False where it is not up.
    pub fn tell(&mut self, what: &str) -> bool {
        if self.is_up() {
            self.say(Said::Words(what.into()));
        }
        self.is_up()
    }

    // Who is there.

    pub fn watch(&mut self, ids: &[String]) {
        let mut fresh = Vec::new();
        for id in ids {
            let it = self.people.entry(id.clone()).or_default();
            if !std::mem::replace(&mut it.watched, true) {
                fresh.push(id.clone());
            }
        }
        self.watched.extend(fresh.iter().cloned());
        if !fresh.is_empty() && self.is_up() {
            self.say(json!({"watch": fresh}));
        }
    }

    /// A relay says who is there of those that were asked about, and nobody else.
    fn see(&mut self, id: &str, how: impl FnOnce(&mut Person)) {
        if let Some(it) = self.people.get_mut(id).filter(|it| it.watched) {
            how(it);
            self.changed.insert(id.into());
        }
    }

    fn seen(&mut self, id: &str, how: impl FnOnce(&mut Person)) {
        self.see(id, how);
        self.out.push(Do::Presence);
    }

    fn away_said(&self) -> bool {
        self.away || self.mode == LinkMode::Away
    }

    fn mode_said(&self) -> &'static str {
        match self.mode {
            LinkMode::Online | LinkMode::Away => "online",
            LinkMode::Busy => "busy",
            LinkMode::Invisible => "invisible",
        }
    }

    /// The app was put away, or is in use again.
    pub fn away_is(&mut self, away: bool) {
        let was = self.away_said();
        self.away = away;
        if self.away_said() != was && self.is_up() {
            self.say(json!({"away": !was}));
        }
    }

    pub fn mode_is(&mut self, mode: LinkMode) {
        let was = self.away_said();
        if std::mem::replace(&mut self.mode, mode) == mode || !self.is_up() {
            return;
        }
        self.say(json!({"mode": self.mode_said()}));
        if self.away_said() != was {
            self.say(json!({"away": !was}));
        }
    }

    /// How the relay wakes this app when it is closed.
    pub fn push_is(&mut self, push: Option<Json>) {
        let had = std::mem::replace(&mut self.push, push).is_some();
        if self.is_up() && (had || self.push.is_some()) {
            self.say(json!({"push": self.push.clone().unwrap_or(Json::Null)}));
        }
    }

    // Rooms.

    fn room(&mut self, name: &str) -> Option<&mut Room> {
        self.rooms.iter_mut().find(|it| it.join.room == name)
    }

    /// Whether this app is in a room, or will be once it is signed in.
    pub fn joins(&self, room: &str) -> bool {
        self.rooms.iter().any(|it| it.join.room == room)
    }

    /// Whether the relay says of a packet for this room that it is kept.
    pub fn answers(&self, room: &str) -> bool {
        self.rooms.iter().any(|it| it.join.room == room && it.here.answers)
    }

    /// Joins a room now and on every connection to come, until it is left.
    pub fn join(&mut self, now: i64, join: Join) {
        let i = self.rooms.iter().position(|it| it.join.room == join.room).unwrap_or(self.rooms.len());
        if let Some(room) = self.rooms.get_mut(i) {
            room.join = join;
        } else {
            self.rooms.push(Room { join, here: Here::default() });
        }
        if self.is_up() {
            let name = self.rooms[i].join.room.clone();
            self.waited(|it| *it == Wait::Join(name.clone()));
            self.waits.push((now + ANSWER, Wait::Join(name)));
            self.say_join(i);
        }
    }

    fn say_join(&mut self, i: usize) {
        let tag = self.next_tag();
        let join = &self.rooms[i].join;
        let at = self.places.get(&self.place(&join.room, join.own)).map_or(0, |at| at.saturating_sub(GRACE).max(0));
        let mut said = Map::default();
        said.set("join", &*join.room);
        said.set("token", &*join.token);
        if let Some(ro) = &join.ro {
            said.set("ro", ro.clone());
        }
        said.set("after", at);
        if self.welcome.ends_rooms {
            said.set("replay", i64::from(tag));
            if join.recover && join.ro.is_none() {
                said.set("recover", true);
            }
        }
        if let Some(circle) = &join.circle {
            said.set("circle", &**circle);
        }
        let here = &mut self.rooms[i].here;
        (here.tag, here.left, here.due) = (tag, None, None);
        self.say(Json::Map(said));
    }

    fn next_tag(&mut self) -> u32 {
        self.tags = self.tags % 0x7fff_ffff + 1;
        self.tags
    }

    /// The name a room's place is kept under: by where the rooms are, since one relay's times say nothing of another's copy
    /// of the room; and of the account's own room by the device, since a place that came from another in a backup is not
    /// this one's.
    fn place(&self, room: &str, own: bool) -> String {
        let at = self.rooms_at();
        if own { format!("own_room_at|{}|{at}|{room}", self.device) } else { format!("hub_room_at|{at}|{room}") }
    }

    /// The relay that keeps the rooms, by its hub.
    pub fn rooms_at(&self) -> &str {
        self.welcome.rooms.as_deref().map_or_else(|| shared_hub(&self.url), |at| if at.is_empty() { &self.url } else { at })
    }

    fn in_room(&mut self, now: i64, name: String, what: InRoom) {
        if let InRoom::Looked(members) = what {
            if let Some(look) = self.looks.iter_mut().find(|it| it.room == name) {
                look.members = Some(members.clone());
                self.out.push(Do::Looked(name, members));
            } else {
                self.is_there(&name, true);
            }
            return;
        }
        let Some(i) = self.rooms.iter().position(|it| it.join.room == name) else {
            // No mark will come from a room that refuses to be one's.
            if let InRoom::Answer(_, Err(_)) = what {
                self.unmark(|mark| mark.room == name);
            }
            return;
        };
        let news = match what {
            InRoom::Answer(Some(to), _) if to != i64::from(self.rooms[i].here.tag) => return,
            InRoom::Answer(to, answer) => {
                self.waited(|it| matches!(it, Wait::Join(it) if *it == name));
                match answer {
                    Ok(joined) => {
                        self.ice = joined.ice.or(self.ice.take());
                        if let Some(at) = joined.at {
                            self.is_owed(now, i, at, joined.count.filter(|_| to.is_some()));
                        }
                        News::Joined(joined.members)
                    }
                    Err((why, again)) => {
                        if !again {
                            self.let_room_go(i);
                        }
                        News::Refused(why)
                    }
                }
            }
            InRoom::Came(id) => News::Came(id),
            InRoom::Went(id) => News::Went(id),
            InRoom::Out => {
                self.let_room_go(i);
                News::Out
            }
            InRoom::Looked(_) => return,
        };
        self.out.push(Do::Room(name, news));
    }

    fn let_room_go(&mut self, i: usize) -> Room {
        let room = self.rooms.remove(i);
        self.waits.retain(|(_, it)| !matches!(it, Wait::Join(it) | Wait::Mark(it) if *it == room.join.room));
        room
    }

    /// The relay timed a join, and hands over what the room kept for it: `count` packets, where it says.
    fn is_owed(&mut self, now: i64, i: usize, at: i64, count: Option<i64>) {
        let Room { join, here } = &mut self.rooms[i];
        if count.is_some() {
            (here.at, here.left, here.answers) = (at, count, true);
        } else if join.own && !std::mem::replace(&mut here.marked, true) {
            let owner = join.ro.as_ref().filter(|ro| ro.get("only") == Some(&Json::Bool(true))).and_then(|ro| ro.get("owner")?.str());
            let Some(mark) = Mark::of(&join.room, &join.token, owner) else { return };
            here.mark = Some((mark, at));
            let wait = self.pace.as_ref().unwrap_or(&PACE).mark;
            self.waits.push((now + wait, Wait::Mark(join.room.clone())));
            self.ask_mark(i);
        }
    }

    fn ask_mark(&mut self, i: usize) {
        let Room { join, here } = &self.rooms[i];
        let Some((mark, _)) = &here.mark else { return };
        let mut said = Map::default();
        said.set("join", &*mark.room);
        said.set("token", &*mark.token);
        if let (Some(base), Some(owner)) = (&mark.base, join.ro.as_ref().and_then(|ro| ro.get("owner"))) {
            said.set("ro", json!({"base": &**base, "owner": owner.clone(), "only": true}));
        }
        said.set("after", 0i64);
        self.say(Json::Map(said));
    }

    /// No mark came: none was left there yet, or not lately. One is left, and asked for.
    fn leave_mark(&mut self, name: &str) {
        let Some(i) = self.rooms.iter().position(|it| it.join.room == name) else { return };
        if let Some(said) = self.rooms[i].here.mark.as_ref().and_then(|(mark, _)| wire::to_room(&mark.room, &[1], How::Kept)) {
            self.say(said);
            self.ask_mark(i);
        }
    }

    /// Lets go of the mark that `which` is about: the room it was for, by its place in the list, and the time of the join.
    fn unmark(&mut self, which: impl Fn(&Mark) -> bool) -> Option<(usize, i64)> {
        let i = self.rooms.iter().position(|it| it.here.mark.as_ref().is_some_and(|(mark, _)| which(mark)))?;
        let (_, at) = self.rooms[i].here.mark.take()?;
        Some((i, at))
    }

    fn marked(&mut self, name: &str) {
        let Some((i, at)) = self.unmark(|mark| mark.room == name) else { return };
        self.say(json!({"leave": name}));
        let Room { join, here } = &mut self.rooms[i];
        here.due = Some((here.tag, at));
        self.out.push(Do::Room(join.room.clone(), News::CaughtUp(here.tag)));
    }

    /// All that a room handed over up to `CaughtUp` is written down. Before that its place stays where it was, and what
    /// could not be written is handed over again.
    pub fn room_kept(&mut self, name: &str, tag: u32) {
        let Some(it) = self.room(name) else { return };
        let Some((_, at)) = it.here.due.take_if(|(it, _)| *it == tag) else { return };
        let own = it.join.own;
        let place = self.place(name, own);
        self.places.insert(place.clone(), at);
        self.out.push(Do::Keep(place, at));
    }

    /// Has the next join of a room hand over all it keeps: what came before is here no more. An answer to the last join is
    /// too late.
    pub fn forget_place(&mut self, name: &str) {
        let mut own = false;
        if let Some(it) = self.room(name) {
            own = it.join.own;
            (it.here.tag, it.here.left, it.here.due) = (0, None, None);
        }
        let place = self.place(name, own);
        if self.places.remove(&place).is_some_and(|at| at > 0) {
            self.out.push(Do::Keep(place, 0));
        }
    }

    pub fn leave(&mut self, name: &str) {
        let Some(i) = self.rooms.iter().position(|it| it.join.room == name) else { return };
        let room = self.let_room_go(i);
        if self.is_up() {
            if let Some((mark, _)) = room.here.mark {
                self.say(json!({"leave": mark.room}));
            }
            self.say(json!({"leave": name}));
        }
    }

    /// The newer list of who may write in a room that is read only, for the relay now and with every join to come.
    pub fn anchor(&mut self, name: &str, grants: &Map) {
        let Some(ro) = self.room(name).and_then(|it| it.join.ro.as_mut()) else { return };
        let mut said = Map(vec![("anchor".into(), name.into())]);
        for (key, one) in &grants.0 {
            ro.set(key, one.clone());
            said.set(key, one.clone());
        }
        if self.is_up() {
            self.say(Json::Map(said));
        }
    }

    /// Sends a packet to a room this app is in. False where it can't be sent now.
    pub fn send_room(&mut self, room: &str, packet: &[u8], how: How) -> bool {
        let said = wire::to_room(room, packet, how).filter(|_| self.is_up() && self.joins(room));
        said.map(|said| self.say(said)).is_some()
    }

    /// Sends a packet for a room to keep, and says the number `Receipt` has. None where nobody will say whether it is kept:
    /// it can't be sent now, or was, to a relay that does not say.
    pub fn keep(&mut self, now: i64, room: &str, packet: &[u8], within: i64) -> Option<u32> {
        if self.welcome.rooms_away {
            return None;
        }
        if !self.answers(room) {
            self.send_room(room, packet, How::Kept);
            return None;
        }
        let tag = self.next_tag();
        self.send_room(room, packet, How::Answered(tag)).then(|| self.waits.push((now + within, Wait::Receipt(tag))))?;
        Some(tag)
    }

    /// Asks who is in a room without being in it, now and on every connection to come.
    pub fn look(&mut self, room: &str, token: &str) {
        match self.looks.iter_mut().find(|it| it.room == room) {
            Some(look) => look.token = token.into(),
            None => self.looks.push(Look { room: room.into(), token: token.into(), members: None }),
        }
        if self.is_up() {
            self.say(json!({"look": room, "token": token}));
        }
    }

    pub fn unlook(&mut self, room: &str) {
        let had = self.looks.len();
        self.looks.retain(|it| it.room != room);
        if self.looks.len() < had && self.is_up() {
            self.say(json!({"unlook": room}));
        }
    }

    /// Who is in a room that is looked at; none until the relay has said.
    #[cfg(test)]
    pub fn looked(&self, room: &str) -> Option<&[String]> {
        self.looks.iter().find(|it| it.room == room)?.members.as_deref()
    }
}
