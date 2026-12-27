//! Whispering in a call: someone's tile is held, and they alone hear it. The microphone is closed to the room from before
//! the first word until after the last, and whatever goes wrong meanwhile leaves it closed until the person lets go.
//!
//! Everyone in a call has its key. So whispers have one of their own, made for this join and signed with the account's,
//! that goes with what a device says of itself (its card); and what is whispered is sealed from the one to the other.
//! Incoming whispers close the microphone too, or the room would hear them from the speaker.
use super::session::{Do, Session, Stage, Way};
use crate::crypto::p256::conversation_key;
use crate::crypto::{name_of, new_key, public_key, verify};
use crate::files::unhex;
use crate::json::Json;
use crate::packets::{Ends, open_one_way, seal_one_way};
use crate::text::base64;
use crate::{json, names};
use std::collections::{HashMap, HashSet};
use zeroize::Zeroizing;

/// How long either side goes on with nothing from the other; how often the microphone is read; and every how many pieces
/// of sound the other side says that they came.
const WATCH: i64 = 2_000;
const READ: i64 = 40;
const ACK: u32 = 5;
/// How long the microphone's gate and the player that closes are waited for.
const GATE: i64 = 1_000;
const PLAYER: i64 = 2_000;
/// The quiet before the room hears the microphone again, and how long it is said that it does.
const QUIET: i64 = 250;
const SAID: i64 = 2_000;
/// The cards one person may whisper under in a call: they have a new one each time they come in.
const CARDS: usize = 1_000;
/// The longest a packet is, in letters. Sound is 16 kHz, in blocks of a hundredth of a second, twelve at most.
const BODY: usize = 5_200;
const BLOCK: usize = 320;
const PCM: usize = 12 * BLOCK;

names! {
    /// Who the microphone is open to, in the order the native gate counts them.
    pub enum WhisperGate { Room, Closed, Aside }
    /// What a packet is, in the order of their numbers.
    pub enum Kind { Request, Ready, Audio, Ack, End, Reject }
}
pub use WhisperGate as Gate;

/// What the whispers' own sound is to do, in order. How each ended goes to `did` with its number.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Sign this with the account's key, for `signed`.
    Sign(Vec<u8>),
    /// Where this device has no such gate, that is well done.
    Gate(u32, Gate),
    /// Open the player, and close it.
    Listen(u32),
    Hush(u32),
    /// Hand what the microphone heard since the last time to `mic_read`.
    Read(u32),
    /// Play this, the piece `seq` of a whisper, and tell `played`.
    Play {
        whisper: u32,
        seq: u32,
        pcm: Vec<u8>,
    },
}

/// How it stands, for the screen.
#[derive(Debug, PartialEq)]
pub struct Aside<'a> {
    /// Whom this person whispers to, and whether they hear it. It stays on with no finger down where it is `hands_free`.
    pub to: Option<&'a str>,
    pub talking: bool,
    pub hands_free: bool,
    pub failed: bool,
    pub from: Option<&'a str>,
    /// The room does not hear the microphone; and it does only once the person says so (`back_to_room`).
    pub blocked: bool,
    pub interrupted: bool,
    /// The room has just begun to hear it again.
    pub returned: bool,
}

struct Out {
    to: String,
    number: u32,
    step: Step,
    until: i64,
    seq: u32,
    heard: u32,
    failed: bool,
    hands_free: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    /// The finger is down, and it may yet be a tap.
    Pressed,
    Asked,
    /// They are ready. A player that still closes is waited for, and then the gate, until some time.
    Waiting,
    Opening(u32, i64),
    /// When the microphone is read next, the reading that is under way, and whether anything was heard. What was heard
    /// first is of before.
    Open(i64, Option<u32>, bool),
}

struct In {
    from: String,
    /// Their number for it, and this device's.
    theirs: u32,
    ours: u32,
    step: Hearing,
    until: i64,
    seq: u32,
}

#[derive(Clone, Copy, PartialEq)]
enum Hearing {
    Waiting,
    Gate(u32, i64),
    Player(u32),
    Ready,
}

/// How the microphone gets back to the room.
#[derive(Clone, Copy, Default, PartialEq)]
enum Back {
    #[default]
    No,
    At(i64),
    Gate(u32, i64),
    Said(i64),
}

/// Someone's card, and what it comes to: worked out once it is needed, for few people whisper.
struct Card {
    text: String,
    pair: Option<Option<Vec<u8>>>,
}

#[derive(Default)]
pub struct Whispers {
    /// This device can close its microphone to all but one, and its relay hands a packet to one alone.
    pub able: bool,
    /// The system itself turns a muted microphone off, so that it has to be on for a whisper (Apple's).
    pub live_mic: bool,
    pub(super) blocked: bool,
    away: bool,
    interrupted: bool,
    /// Who is not heard here at all.
    unheard: HashSet<String>,
    own: Zeroizing<Vec<u8>>,
    card: Option<String>,
    cards: HashMap<String, Card>,
    /// The last whisper each person asked for under each of their cards, so that none is heard twice.
    asked: HashMap<String, Vec<(String, u32)>>,
    out: Option<Out>,
    hears: Option<In>,
    hush: Option<(u32, i64)>,
    /// Who was heard last. Until the room is open again nobody else is whispered to, who might hear the end of it.
    last: Option<String>,
    back: Back,
    numbers: u32,
}

impl Whispers {
    pub(super) fn card(&self) -> Option<&str> {
        self.card.as_deref()
    }
    pub(super) fn wake(&self) -> Option<i64> {
        let out = self.out.as_ref().filter(|it| !it.failed);
        let watch = out.filter(|it| it.step != Step::Pressed).map(|it| it.until);
        let step = out.and_then(|it| match it.step {
            Step::Opening(_, until) => Some(until),
            Step::Open(next, ..) => Some(next),
            _ => None,
        });
        let gate = self.hears.as_ref().and_then(|it| if let Hearing::Gate(_, until) = it.step { Some(until) } else { None });
        let back = match self.back {
            Back::At(at) | Back::Gate(_, at) | Back::Said(at) => Some(at),
            Back::No => None,
        };
        let hears = self.hears.as_ref().map(|it| it.until);
        [watch, step, hears, gate, self.hush.map(|it| it.1), back].into_iter().flatten().min()
    }
    fn number(&mut self) -> u32 {
        self.numbers += 1;
        self.numbers
    }
    /// The number of the press that is on.
    #[cfg(test)]
    pub fn pressed(&self) -> Option<u32> {
        self.out.as_ref().map(|it| it.number)
    }
    pub fn stand(&self) -> Aside<'_> {
        let out = self.out.as_ref();
        Aside {
            to: out.map(|it| it.to.as_str()),
            talking: out.is_some_and(|it| !it.failed && matches!(it.step, Step::Open(_, _, true))),
            hands_free: out.is_some_and(|it| it.hands_free),
            failed: out.is_some_and(|it| it.failed),
            from: self.hears.as_ref().filter(|it| it.step == Hearing::Ready).map(|it| it.from.as_str()),
            blocked: self.blocked,
            interrupted: self.interrupted,
            returned: matches!(self.back, Back::Said(_)),
        }
    }
}

/// What a card's key is signed as.
pub(super) fn words(room: &str, key: &[u8]) -> Vec<u8> {
    [format!("uplink whisper v1|{room}|").as_bytes(), key].concat()
}

/// The key two people whisper with, where a card is of who shows it.
pub(super) fn pair(id: &str, room: &str, card: &str, own: &[u8]) -> Option<Vec<u8>> {
    let bytes = base64::decode(card).filter(|bytes| bytes.len() == 130)?;
    let (account, rest) = bytes.split_at(33);
    let (key, signature) = rest.split_at(33);
    (name_of(account)? == id && verify(account, &words(room, key), signature)).then_some(())?;
    let shared = conversation_key(own, key)?;
    Some(crate::crypto::derive(&shared, &format!("whisper v1|{room}")).to_vec())
}

/// What is said of a whisper, or in it.
#[derive(Debug, PartialEq)]
pub(super) struct Packet {
    pub kind: Kind,
    pub whisper: u32,
    pub seq: u32,
    pub pcm: Vec<u8>,
}

impl Packet {
    pub fn seal(&self, pair: &[u8], from: &str, to: &str) -> Option<String> {
        let clear = [&[self.kind as u8], &self.whisper.to_be_bytes()[..], &self.seq.to_be_bytes(), &self.pcm].concat();
        let (from, to) = (unhex(from)?, unhex(to)?);
        Some(base64::encode(&seal_one_way(&Ends { from: &from, to: &to, pair }, &clear)))
    }
    pub fn open(body: &str, pair: &[u8], from: &str, to: &str) -> Option<Self> {
        let (from, to) = (unhex(from)?, unhex(to)?);
        let sealed = base64::decode(Some(body).filter(|body| body.len() <= BODY)?)?;
        let clear = open_one_way(&Ends { from: &from, to: &to, pair }, &sealed)?;
        let (head, pcm) = clear.split_at_checked(9)?;
        let number = |at: usize| Some(u32::from_be_bytes(head.get(at..at + 4)?.try_into().ok()?));
        let kind = *Kind::ALL.get(head[0] as usize)?;
        let fits = if kind == Kind::Audio { (BLOCK..=PCM).contains(&pcm.len()) && pcm.len().is_multiple_of(BLOCK) } else { pcm.is_empty() };
        fits.then_some(Self { kind, whisper: number(1)?, seq: number(5)?, pcm: pcm.into() })
    }
}

impl Session {
    fn act(&mut self, act: Act) {
        self.out.push(Do::Whisper(act));
    }
    fn gate(&mut self, to: Gate) -> u32 {
        let number = self.whispers.number();
        self.act(Act::Gate(number, to));
        number
    }

    // Cards.

    /// Makes this join's own key, where this device can whisper. Its card is there once that is signed.
    pub(super) fn make_card(&mut self) {
        if !self.whispers.able || name_of(&self.key).as_ref() != Some(&self.me) {
            return;
        }
        self.whispers.own = Zeroizing::new(new_key());
        if let Some(key) = public_key(&self.whispers.own) {
            self.act(Act::Sign(words(&self.room, &key)));
        }
    }
    pub fn signed(&mut self, signature: &[u8]) {
        let key = public_key(&self.whispers.own).filter(|_| self.stage == Stage::In && signature.len() == 64);
        if let Some(key) = key {
            self.whispers.card = Some(base64::encode(&[&self.key, &key, signature].concat()));
            self.say_mine();
        }
    }
    pub(super) fn has_card(&mut self, id: &str, card: Option<&str>) {
        let card = card.filter(|card| card.len() == 176);
        let cards = &mut self.whispers.cards;
        if cards.get(id).map(|had| had.text.as_str()) != card {
            match card {
                Some(card) => cards.insert(id.into(), Card { text: card.into(), pair: None }),
                None => cards.remove(id),
            };
            self.lose_whispers(Some(id));
        }
    }
    fn pair_with(&mut self, id: &str) -> Option<&[u8]> {
        let Whispers { cards, own, .. } = &mut self.whispers;
        let card = cards.get_mut(id)?;
        card.pair.get_or_insert_with(|| pair(id, &self.room, &card.text, own)).as_deref()
    }

    // Who may be whispered to, and heard.

    fn is_with(&self, id: &str) -> bool {
        let it = &self.whispers;
        let whispers = self.stage == Stage::In && !self.lost && !it.away && it.able && it.card.is_some();
        let one = it.last.as_ref().is_none_or(|last| last == id);
        whispers && one && self.at(id).is_some_and(|at| self.people[at].way() == Some(Way::Through))
    }
    fn may_whisper_to(&self, id: &str) -> bool {
        self.is_with(id) && !self.mine.muted && !self.deafened && !self.locked
    }
    fn may_hear(&self, id: &str) -> bool {
        self.is_with(id) && !self.deafened && !self.mine.screen_sound && !self.starting && !self.whispers.unheard.contains(id)
    }
    /// Who is not heard here at all: silenced, turned down to nothing, or not allowed to speak.
    pub fn unheard(&mut self, those: HashSet<String>, now: i64) {
        self.now = now;
        self.whispers.unheard = those;
        if self.whispers.hears.as_ref().is_some_and(|it| self.whispers.unheard.contains(&it.from)) {
            self.stop_hearing(true);
        }
    }

    // What the person does.

    /// A finger is down on someone's tile. The room hears nothing from here on, before it is known whether this is a tap or
    /// a hold. The number is this finger's alone.
    pub fn press(&mut self, id: &str, now: i64) -> Option<u32> {
        self.now = now;
        if self.stage != Stage::In || self.whispers.interrupted || id == self.me {
            return None;
        }
        if self.whispers.out.is_some() {
            // Two fingers can't choose two people, and the first to let go is not to open the room to the other.
            self.interrupt(now);
            return None;
        }
        let number = self.whispers.number();
        let (step, until) = (Step::Pressed, now);
        self.whispers.out = Some(Out { to: id.into(), number, step, until, seq: 0, heard: 0, failed: false, hands_free: false });
        self.gate(Gate::Closed);
        self.block();
        if !self.may_whisper_to(id) {
            self.fail();
        }
        Some(number)
    }
    /// It was a hold: they are asked to listen.
    pub fn hold(&mut self, number: u32, now: i64) {
        self.now = now;
        let Some(it) = self.whispers.out.as_ref().filter(|it| it.number == number && it.step == Step::Pressed && !it.failed) else { return };
        let to = it.to.clone();
        let hears_another = self.whispers.hears.as_ref().is_some_and(|it| it.from != to);
        if hears_another || !self.may_whisper_to(&to) || !self.whisper(&to, Kind::Request, number, 0, Vec::new()) {
            return self.fail();
        }
        if let Some(it) = &mut self.whispers.out {
            (it.step, it.until) = (Step::Asked, now + WATCH);
        }
    }
    pub fn release(&mut self, number: u32, now: i64) {
        self.now = now;
        let Some(it) = self.whispers.out.take_if(|it| it.number == number) else { return };
        self.mic(true);
        self.gate(Gate::Closed);
        if it.step != Step::Pressed {
            self.whisper(&it.to, Kind::End, it.number, it.seq, Vec::new());
        }
        self.open_soon();
    }
    /// The finger was lost to something else. The room is not to hear this person all of a sudden.
    pub fn cancel(&mut self, number: u32, now: i64) {
        if self.whispers.out.as_ref().is_some_and(|it| it.number == number) {
            self.interrupt(now);
        }
    }
    /// Whispers with no finger down, or stops.
    pub fn toggle(&mut self, id: &str, now: i64) {
        match &self.whispers.out {
            Some(it) if it.hands_free && it.to == id => self.back_to_room(now),
            Some(_) => {}
            None => {
                let Some(number) = self.press(id, now) else { return };
                if let Some(it) = &mut self.whispers.out {
                    it.hands_free = true;
                }
                self.hold(number, now);
            }
        }
    }
    pub fn interrupt(&mut self, now: i64) {
        self.now = now;
        if let Some(number) = self.whispers.out.as_ref().map(|it| it.number) {
            self.whispers.interrupted = true;
            self.release(number, now);
        }
        self.stop_hearing(true);
    }
    /// The person wants the room to hear them again.
    pub fn back_to_room(&mut self, now: i64) {
        self.now = now;
        if self.whispers.away {
            return;
        }
        self.whispers.interrupted = false;
        match self.whispers.out.as_ref().map(|it| it.number) {
            Some(number) => self.release(number, now),
            None if self.whispers.blocked => self.open_soon(),
            None => {}
        }
    }
    /// The app is put away, or back. Nothing is whispered from behind another.
    pub fn put_away(&mut self, away: bool, now: i64) {
        if away {
            self.interrupt(now);
        }
        self.whispers.away = away;
    }

    // The microphone.

    fn block(&mut self) {
        self.whispers.back = Back::No;
        if !self.whispers.blocked {
            self.whispers.blocked = true;
            self.mic(true);
            self.say_mine();
        }
        self.out.push(Do::Changed);
    }
    fn open_soon(&mut self) {
        let it = &mut self.whispers;
        if self.stage == Stage::In && it.out.is_none() && it.hears.is_none() && it.hush.is_none() && !it.interrupted {
            it.back = Back::At(self.now + QUIET);
        }
        self.out.push(Do::Changed);
    }
    fn open(&mut self, well: bool) {
        let it = &mut self.whispers;
        if well {
            (it.blocked, it.last, it.back) = (false, None, Back::Said(self.now + SAID));
            self.mic(self.is_mic_off());
            self.say_mine();
        } else {
            (it.interrupted, it.back) = (true, Back::No);
        }
        self.out.push(Do::Changed);
    }

    /// The whisper goes no further. The microphone stays closed until the person lets go.
    fn fail(&mut self) {
        let Some(it) = self.whispers.out.as_mut().filter(|it| !it.failed) else { return };
        it.failed = true;
        let (to, number, seq, told) = (it.to.clone(), it.number, it.seq, it.step != Step::Pressed);
        self.mic(true);
        self.gate(Gate::Closed);
        if told {
            self.whisper(&to, Kind::End, number, seq, Vec::new());
        }
        self.out.push(Do::Changed);
    }
    fn stop_hearing(&mut self, tell: bool) {
        let Some(it) = self.whispers.hears.take() else { return };
        if tell {
            self.whisper(&it.from, Kind::Reject, it.theirs, it.seq, Vec::new());
        }
        if self.whispers.hush.is_none() {
            let number = self.whispers.number();
            self.whispers.hush = Some((number, self.now + PLAYER));
            self.act(Act::Hush(number));
        }
        self.out.push(Do::Changed);
    }
    /// The way to this one is gone, or to everyone.
    pub(super) fn lose_whispers(&mut self, id: Option<&str>) {
        let is = |one: &str| id.is_none_or(|id| id == one);
        if self.whispers.out.as_ref().is_some_and(|it| is(&it.to)) {
            self.fail();
        }
        if self.whispers.hears.as_ref().is_some_and(|it| is(&it.from)) {
            self.stop_hearing(true);
        }
    }

    pub(super) fn leave_whispers(&mut self) {
        let it = &mut self.whispers;
        (it.back, it.out, it.card) = (Back::No, None, None);
        self.stop_hearing(false);
        if self.whispers.blocked {
            self.mic(true);
            self.gate(Gate::Closed);
        }
    }
    /// The microphone is off by now, and the next call finds its gate as it is to be.
    pub(super) fn end_whispers(&mut self) {
        if std::mem::take(&mut self.whispers.blocked) {
            self.gate(Gate::Room);
        }
        (self.whispers.interrupted, self.whispers.hush) = (false, None);
    }

    // What becomes of what was to be done.

    pub(super) fn tick_whispers(&mut self) {
        let now = self.now;
        let due = |at: i64| at <= now;
        if self.whispers.hush.is_some_and(|it| due(it.1)) {
            self.hushed(false);
        }
        if let Some(it) = self.whispers.out.as_ref().filter(|it| !it.failed) {
            match it.step {
                Step::Opening(_, until) if due(until) => self.fail(),
                Step::Asked | Step::Waiting | Step::Opening(..) | Step::Open(..) if due(it.until) => self.fail(),
                Step::Open(next, reading, talks) if due(next) => self.read_mic(next, reading, talks),
                _ => {}
            }
        }
        if let Some(it) = &self.whispers.hears {
            let gate = matches!(it.step, Hearing::Gate(_, until) if due(until));
            if gate || due(it.until) {
                self.stop_hearing(true);
            }
        }
        match self.whispers.back {
            Back::At(at) if due(at) => {
                let number = self.gate(Gate::Room);
                self.whispers.back = Back::Gate(number, now + GATE);
            }
            Back::Gate(_, at) if due(at) => self.open(false),
            Back::Said(at) if due(at) => {
                self.whispers.back = Back::No;
                self.out.push(Do::Changed);
            }
            _ => {}
        }
    }

    /// Whether what this number stands for went well: a gate, or a player that opened or closed.
    pub fn did(&mut self, number: u32, well: bool, now: i64) {
        self.now = now;
        let it = &self.whispers;
        if it.hush.is_some_and(|it| it.0 == number) {
            self.hushed(well);
        } else if matches!(it.back, Back::Gate(asked, _) if asked == number) {
            self.open(well);
        } else if let Some(out) = it.out.as_ref().filter(|it| !it.failed && matches!(it.step, Step::Opening(asked, _) if asked == number)) {
            if !well || !self.may_whisper_to(&out.to) {
                self.fail();
            } else if let Some(out) = &mut self.whispers.out {
                out.step = Step::Open(now + READ, None, false);
            }
        } else if let Some(hears) = &it.hears {
            match hears.step {
                Hearing::Gate(asked, _) if asked == number && well => self.open_player(),
                Hearing::Player(asked) if asked == number && well => self.ready(),
                Hearing::Gate(asked, _) | Hearing::Player(asked) if asked == number => self.stop_hearing(true),
                _ => {}
            }
        }
    }
    fn hushed(&mut self, well: bool) {
        if !well {
            // A player that did not say that it closed may still be heard.
            self.whispers.interrupted = true;
            self.interrupt(self.now);
        }
        self.whispers.hush = None;
        self.open_soon();
        if self.whispers.out.as_ref().is_some_and(|it| it.step == Step::Waiting && !it.failed) {
            self.open_aside();
        }
        if self.whispers.hears.as_ref().is_some_and(|it| it.step == Hearing::Waiting) {
            self.close_to_hear();
        }
    }

    // This device whispers.

    fn open_aside(&mut self) {
        let number = self.gate(Gate::Aside);
        let until = self.now + GATE;
        if let Some(it) = &mut self.whispers.out {
            it.step = Step::Opening(number, until);
        }
    }
    fn read_mic(&mut self, next: i64, reading: Option<u32>, talks: bool) {
        let Some(to) = self.whispers.out.as_ref().map(|it| it.to.clone()) else { return };
        if reading.is_none() && !self.may_whisper_to(&to) {
            return self.fail();
        }
        let number = reading.unwrap_or_else(|| {
            let number = self.whispers.number();
            self.act(Act::Read(number));
            number
        });
        let next = if self.now - next < READ { next + READ } else { self.now + READ };
        if let Some(it) = &mut self.whispers.out {
            it.step = Step::Open(next, Some(number), talks);
        }
    }
    /// What the microphone heard; none where it could not be read.
    pub fn mic_read(&mut self, number: u32, pcm: Option<Vec<u8>>, now: i64) {
        self.now = now;
        let Some(it) = self.whispers.out.as_mut().filter(|it| !it.failed) else { return };
        let Step::Open(next, Some(reading), talks) = it.step else { return };
        if reading != number {
            return;
        }
        let begins = !talks && pcm.as_ref().is_some_and(|pcm| !pcm.is_empty());
        it.step = Step::Open(next, None, talks || begins);
        let (to, number) = (it.to.clone(), it.number);
        let Some(pcm) = pcm.filter(|_| self.may_whisper_to(&to)) else { return self.fail() };
        if begins {
            if self.whispers.live_mic {
                self.mic(false);
            }
            self.out.push(Do::Changed);
        } else if !pcm.is_empty() {
            let Some(it) = &mut self.whispers.out else { return };
            it.seq += 1;
            let seq = it.seq;
            if !self.whisper(&to, Kind::Audio, number, seq, pcm) {
                self.fail();
            }
        }
    }

    // This device is whispered to.

    fn listen(&mut self, from: &str, theirs: u32) {
        let it = &self.whispers;
        let busy = it.interrupted || it.hears.is_some() || it.out.as_ref().is_some_and(|it| it.to != from);
        if busy || !self.may_hear(from) {
            self.whisper(from, Kind::Reject, theirs, 0, Vec::new());
            return;
        }
        let ours = self.whispers.number();
        let until = self.now + WATCH;
        self.whispers.hears = Some(In { from: from.into(), theirs, ours, step: Hearing::Waiting, until, seq: 0 });
        self.block();
        if self.whispers.hush.is_none() {
            self.close_to_hear();
        }
    }
    fn close_to_hear(&mut self) {
        // Who whispers back to them has it closed to the room already.
        if self.whispers.out.as_ref().is_some_and(|it| !it.failed && !matches!(it.step, Step::Pressed | Step::Asked)) {
            return self.open_player();
        }
        let step = Hearing::Gate(self.gate(Gate::Closed), self.now + GATE);
        if let Some(it) = &mut self.whispers.hears {
            it.step = step;
        }
    }
    fn open_player(&mut self) {
        let number = self.whispers.number();
        self.act(Act::Listen(number));
        if let Some(it) = &mut self.whispers.hears {
            it.step = Hearing::Player(number);
        }
    }
    fn ready(&mut self) {
        let Some((from, theirs)) = self.whispers.hears.as_ref().map(|it| (it.from.clone(), it.theirs)) else { return };
        if !self.may_hear(&from) || !self.whisper(&from, Kind::Ready, theirs, 0, Vec::new()) {
            return self.stop_hearing(true);
        }
        if let Some(it) = &mut self.whispers.hears {
            it.step = Hearing::Ready;
        }
        self.out.push(Do::Changed);
    }
    fn play_whisper(&mut self, packet: Packet) {
        let Some(it) = self.whispers.hears.as_mut().filter(|it| it.step == Hearing::Ready && packet.seq > it.seq) else { return };
        let (from, whisper) = (it.from.clone(), it.ours);
        if !self.may_hear(&from) {
            return self.stop_hearing(true);
        }
        if let Some(it) = &mut self.whispers.hears {
            it.seq = packet.seq;
        }
        self.whispers.last = Some(from);
        self.act(Act::Play { whisper, seq: packet.seq, pcm: packet.pcm });
    }
    pub fn played(&mut self, whisper: u32, seq: u32, well: bool, now: i64) {
        self.now = now;
        let Some(it) = self.whispers.hears.as_mut().filter(|it| it.ours == whisper) else { return };
        it.until = now + WATCH;
        let (from, theirs, last) = (it.from.clone(), it.theirs, it.seq);
        if !well || seq % ACK == 1 && !self.whisper(&from, Kind::Ack, theirs, last, Vec::new()) {
            self.stop_hearing(true);
        }
    }

    // What goes between the two.

    fn whisper(&mut self, to: &str, kind: Kind, whisper: u32, seq: u32, pcm: Vec<u8>) -> bool {
        if !self.whispers.able || self.whispers.card.is_none() || self.whispers.away || self.lost {
            return false;
        }
        let me = self.me.clone();
        let Some(body) = self.pair_with(to).and_then(|pair| Packet { kind, whisper, seq, pcm }.seal(pair, &me, to)) else { return false };
        self.out.push(Do::SayTo(to.into(), json!({"t": "wh", "to": to, "b": body})));
        true
    }

    pub(super) fn whispered(&mut self, from: &str, what: &Json) {
        let me = self.me.clone();
        let ready = self.whispers.able && self.whispers.card.is_some() && !self.whispers.away && !self.lost && self.at(from).is_some();
        let Some(body) = what.get("b").and_then(Json::str).filter(|_| ready) else { return };
        let Some(it) = self.pair_with(from).and_then(|pair| Packet::open(body, pair, from, &me)) else { return };
        let hears = self.whispers.hears.as_ref().is_some_and(|had| had.from == from && had.theirs == it.whisper);
        match it.kind {
            Kind::Request => {
                let Some(card) = self.whispers.cards.get(from).map(|card| card.text.clone()) else { return };
                let asked = self.whispers.asked.entry(from.into()).or_default();
                if !asked.iter().any(|(of, _)| *of == card) && asked.len() < CARDS {
                    asked.push((card.clone(), 0));
                }
                let Some((_, last)) = asked.iter_mut().find(|(of, last)| *of == card && it.whisper > *last) else { return };
                *last = it.whisper;
                self.listen(from, it.whisper);
            }
            Kind::Audio if hears => self.play_whisper(it),
            Kind::End if hears => self.stop_hearing(false),
            Kind::Ready | Kind::Ack | Kind::Reject => self.whispered_back(from, &it),
            _ => {}
        }
    }
    fn whispered_back(&mut self, from: &str, it: &Packet) {
        let until = self.now + WATCH;
        let ours = |out: &&mut Out| !out.failed && out.to == from && out.number == it.whisper && out.step != Step::Pressed;
        let Some(out) = self.whispers.out.as_mut().filter(ours) else { return };
        match it.kind {
            Kind::Reject => self.fail(),
            Kind::Ready if out.step == Step::Asked => {
                out.step = Step::Waiting;
                if self.whispers.hush.is_none() {
                    self.open_aside();
                }
            }
            Kind::Ack if it.seq > out.heard && it.seq <= out.seq => (out.heard, out.until) = (it.seq, until),
            _ => {}
        }
    }
}
