//! One call, from the press that comes into it until it is left: who is in it, what each says of themselves, and a
//! connection to each. It has no clock, socket or WebRTC: it is told what happened and when, and queues what is to be done
//! about it ([`Do`]).
//!
//! Whoever comes in offers a connection to all who are there. One that breaks is made again: the one of the two with the
//! lower id offers, and the other where that one never does, further apart each time. Where two offers cross, the higher
//! id's stands.
use super::whispers::{Act, Whispers};
use crate::json;
use crate::json::{Json, Map};
use crate::names;
use crate::spaces::bare_name;
use crate::text::units;
use std::collections::HashSet;

/// How long the relay has to let this device into the call's room.
const ANSWER: i64 = 15_000;
/// How often every connection is looked at. How long one that is missing is left to the other side, by the lower id and by
/// the higher, and how long one may be finding its way before that.
const LOOK: i64 = 2_000;
const LOWER: i64 = 3_000;
const HIGHER: i64 = 10_000;
const FINDING: i64 = 15_000;
/// How long the higher id waits for an answer while the other side's offer is there too. Uplink 0.12.18 and 0.12.19 let the
/// lower id's stand, and never answer this one.
const CROSSED: i64 = 1_500;
/// How many ways to connect are held with such an offer.
const WAYS: usize = 64;
/// Who is back this soon only lost their connection. Others are heard as they come in, one in so long, and none in a call
/// with this many others.
const BACK: i64 = 30_000;
const CAME: i64 = 2_000;
const CROWD: usize = 25;
/// The end of a call is heard once: as the last of the others goes, or as this device does.
const ENDED: i64 = 5_000;
/// The longest a recording says it goes to, and the most of a line of captions that is said.
const DESTINATION: usize = 512;
const CAPTION: usize = 600;
/// How many of the recordings someone answered are read.
const ANSWERS: usize = 1_000;
/// How long the microphone is still said to be starting. What it hears is not looked at while the app is out of sight.
pub(super) const MICROPHONE: i64 = 8_000;

names! {
    pub enum CallSound { Connected, Moved, Disconnected, UserJoined, Mute, Unmute, Deafen, Undeafen, StreamStarted, StreamEnded }
    /// How a connection stands: still finding its way or having lost it, through, or with no way there.
    pub enum CallLink { Finding, Through, Failed }
    /// Why the call is over with nobody here having left it: the relay did not answer, it put this account out, or another
    /// of this account's devices took the call over.
    pub enum CallEnded { Unanswered, PutOut, Moved }
}
pub use CallEnded as Why;
pub use CallRecording as Recording;
pub use CallSays as Says;
pub use CallSound as Sound;

pub use CallLink as Way;

/// How far coming into the call has got.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Stage {
    /// Not begun: the space's own room is being opened.
    #[default]
    Before,
    Microphone,
    /// Waiting for the relay to let it in, until then.
    Relay(i64),
    In,
    Left,
}

/// What a call waits for before everyone in it can be heard.
#[derive(Debug, PartialEq)]
pub enum Wait<'a> {
    /// The space's own room; the call's, at the relay; and the relay itself, which was there before.
    Space,
    Relay,
    Back,
    Microphone,
    /// These are in the call, and there is no way through to anyone yet; or there was one to each, and it is `lost`.
    People {
        who: Vec<&'a str>,
        lost: bool,
    },
}

/// What is to be done, in order. What is for one connection waits for what came before it on that one; and a connection is
/// closed before the next to the same person is made.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Start the microphone and all of the call's sound, and tell `started`; or stop them, and the camera.
    Media(bool),
    /// Come into the call's room, and tell `entered`.
    Enter,
    Exit,
    /// Seal this and say it to everyone in the call. Where the key for that is wanted, tell `key_missing`.
    Say(Json),
    /// Say it to this one alone.
    SayTo(String, Json),
    /// Make a connection by this number to someone, through the relay alone or any way there is. What becomes of it goes to
    /// `way`, and each way to connect it finds to `found`.
    Connect {
        number: u32,
        to: String,
        relay_only: bool,
    },
    /// Make an offer on it, or an answer to this one. Its text goes to `described`.
    Offer(u32),
    Answer(u32, String),
    /// Take their answer, and a way to connect they found.
    Take(u32, String),
    Try(u32, Json),
    Close(u32),
    /// Nothing this device's microphone hears is sent; nobody is heard.
    Muted(bool),
    Deafened(bool),
    Camera(bool),
    StopSharing,
    Play(Sound),
    Whisper(Act),
    /// Something of the call's that is another part's: music, a sound, a place on the floor, a caption, a film.
    Heard(String, Json),
    /// It is over, and all of this is done with.
    Over(Why),
    Changed,
}

crate::wire! {
    /// A recording someone makes of the call.
    pub struct CallRecording {
        pub id: String,
        /// It takes cameras and shared screens too.
        pub video: bool,
        /// Who will be able to hear it, where it goes further than the device it is made on.
        pub destination: Option<String>,
    }
}

crate::wire! {
    /// What someone in a call says of themselves, this device among them.
    pub struct CallSays {
        pub name: String,
        pub username: Option<String>,
        /// Came in from a browser, by a link.
        pub guest: bool,
        pub muted: bool,
        /// A picture is sent: the camera's, or the screen where that is shared.
        pub video: bool,
        pub screen: bool,
        /// What the computer plays goes with the screen.
        pub screen_sound: bool,
        /// Wants to speak, listening on a stage.
        pub hand: bool,
        /// Wants what is said in writing.
        pub captions: bool,
        /// Shows that a call is recorded, and asks.
        pub asks: bool,
        pub recording: Option<Recording>,
        /// The recordings their voice may be in and may not, those their picture may be in, and those that may go where they
        /// were said to go.
        pub agreed: Vec<String>,
        pub declined: Vec<String>,
        pub pictured: Vec<String>,
        pub shared: Vec<String>,
    }
}

#[allow(clippy::derivable_impls)] // not by wire!
impl Default for Says {
    fn default() -> Self {
        Self {
            name: String::new(),
            username: None,
            guest: false,
            muted: false,
            video: false,
            screen: false,
            screen_sound: false,
            hand: false,
            captions: false,
            asks: false,
            recording: None,
            agreed: Vec::new(),
            declined: Vec::new(),
            pictured: Vec::new(),
            shared: Vec::new(),
        }
    }
}

impl Says {
    /// Whether their voice may be in a recording: only once they said so.
    #[cfg(test)]
    pub fn is_heard_in(&self, recording: &str) -> bool {
        has(&self.agreed, recording) && !has(&self.declined, recording)
    }
    /// Whether their picture may, for which they were asked as well.
    #[cfg(test)]
    pub fn is_seen_in(&self, recording: &str) -> bool {
        has(&self.pictured, recording) && self.is_heard_in(recording)
    }

    fn read(j: &Json, username: Option<String>) -> Self {
        let is = |key| j.get(key) == Some(&Json::Bool(true));
        let all = |key| {
            let mut all: Vec<String> = Vec::new();
            for one in j.get(key).and_then(Json::list).unwrap_or_default().iter().filter_map(Json::str).take(ANSWERS) {
                put(&mut all, one, true);
            }
            all
        };
        let destination = j.get_text("rd").filter(|to| units::length(to) <= DESTINATION);
        Self {
            name: bare_name(&j.get_text("n").unwrap_or_default()),
            username: j.get_text("u").or(username),
            guest: is("g"),
            muted: is("m"),
            video: is("v"),
            screen: j.get("s").is_some_and(Json::is_one),
            screen_sound: j.get("s").is_some_and(Json::is_one) && j.get("sa").is_some_and(Json::is_one),
            hand: j.get("h").is_some_and(Json::is_one),
            captions: j.get("cw").is_some_and(Json::is_one),
            asks: j.get("rs").is_some_and(Json::is_one),
            recording: j.get_text("r").map(|id| Recording { id, video: j.get("rv").is_some_and(Json::is_one), destination }),
            agreed: all("ry"),
            declined: all("rn"),
            pictured: all("rp"),
            shared: all("ra"),
        }
    }

    /// `card`: what whispers to them are sealed for.
    fn json(&self, muted: bool, card: Option<&str>) -> Json {
        let mut out = Map::default();
        out.set("t", "me");
        out.set("n", self.name.as_str());
        out.set("m", muted);
        if let Some(card) = card {
            out.set("wh1", card);
        }
        // Whoever knows nothing of screens shows it as a picture.
        out.set("v", self.video || self.screen);
        flag(&mut out, "s", self.screen);
        flag(&mut out, "sa", self.screen && self.screen_sound);
        if let Some(name) = &self.username {
            out.set("u", name.as_str());
        }
        out.set("rs", 1);
        if let Some(it) = &self.recording {
            out.set("r", it.id.as_str());
            flag(&mut out, "rv", it.video);
            out.set("rd", it.destination.as_deref().unwrap_or_default());
        }
        for (key, all) in [("ra", &self.shared), ("ry", &self.agreed), ("rn", &self.declined), ("rp", &self.pictured)] {
            if !all.is_empty() {
                out.set(key, Json::List(all.iter().map(|one| one.as_str().into()).collect()));
            }
        }
        flag(&mut out, "cw", self.captions);
        flag(&mut out, "h", self.hand);
        Json::Map(out)
    }
}

fn flag(out: &mut Map, key: &str, is: bool) {
    if is {
        out.set(key, 1);
    }
}
fn has(all: &[String], one: &str) -> bool {
    all.iter().any(|it| it == one)
}
fn put(all: &mut Vec<String>, one: &str, there: bool) {
    if there && !has(all, one) {
        all.push(one.into());
    } else if !there {
        all.retain(|it| it != one);
    }
}

/// Someone else in the call.
#[derive(Debug, Default)]
pub struct Person {
    pub id: String,
    pub says: Says,
    line: Option<Line>,
    /// This device offered; once more, after there was no way through; and through the relay alone.
    offered: bool,
    retried: bool,
    relayed: bool,
    /// Both of them listen on a stage, and have nothing to send each other.
    apart: bool,
    /// An offer of this device's is not answered yet. True for one that mends.
    awaiting: Option<bool>,
    crossed: Option<Crossed>,
    /// Since when nothing goes through, and how often it was made again.
    unwell: Option<i64>,
    tries: u32,
    /// What their last offer came from: another of their devices has another.
    join: Option<Json>,
}

impl Person {
    pub fn way(&self) -> Option<Way> {
        self.line.as_ref().map(|line| line.way)
    }
    /// All that is remembered of connecting to them goes. The connection has to be let go of first.
    fn forget(&mut self) {
        *self = Self { id: std::mem::take(&mut self.id), says: std::mem::take(&mut self.says), ..Self::default() };
    }
}

#[derive(Debug)]
struct Line {
    number: u32,
    way: Way,
    /// It was through before.
    lost: bool,
    /// What its own words are to go out with: an offer of this device's, or the answer to one that came from this join.
    says: Words,
    // Local ICE can arrive synchronously while the platform creates the offer.
    // A replacement line drops its pending candidates along with the old handle.
    early: Option<Vec<Json>>,
}

#[derive(Clone, Debug)]
enum Words {
    Offer { relay: bool, again: bool },
    Answer(Option<Json>),
}

/// An offer of theirs that is let wait, with the ways to connect that came after it.
#[derive(Debug)]
struct Crossed {
    offer: Json,
    ways: Vec<Json>,
    until: i64,
}

#[derive(Default)]
pub struct Session {
    pub(super) times: Option<super::CallTimes>,
    pub(super) me: String,
    pub(super) key: Vec<u8>,
    pub(super) room: String,
    /// This join, among those of all the devices this account has.
    join: String,
    pub stage: Stage,
    /// When this device came in.
    pub since: i64,
    /// What this device says of itself. `muted` is the person's own choice.
    pub mine: Says,
    pub deafened: bool,
    /// The space lets this device say nothing, or show nothing.
    pub locked: bool,
    pub video_locked: bool,
    /// There is a relay that connections can go through.
    pub relay: bool,
    /// Who may be connected to directly, and so learn this device's address. None where everyone may.
    pub direct: Option<HashSet<String>>,
    pub people: Vec<Person>,
    /// The relay is lost, and nobody is heard of until it is back.
    pub lost: bool,
    pub whispers: Whispers,
    refused: HashSet<String>,
    /// Who only listens on the space's stage. None where it has none.
    listening: Option<HashSet<String>>,
    /// A screen is about to be shared with its sound.
    pub(super) starting: bool,
    key_wanted: bool,
    arriving: bool,
    look: i64,
    /// When the current round of link readings was requested from the device.
    checking: Option<i64>,
    lines: u32,
    /// Who went, while others stayed, and when. When someone coming was last heard, and the end.
    went: Vec<(String, i64)>,
    came: Option<i64>,
    ended: Option<i64>,
    /// Whether the microphone was last told to be muted.
    pub(super) mic_off: bool,
    pub(super) now: i64,
    pub(super) out: Vec<Do>,
}

impl Session {
    /// `room`: the call's, as the relay has it. `key`: the account's public one.
    pub fn new(me: &str, key: &[u8], room: &str, name: &str, username: Option<&str>) -> Self {
        let join = crate::files::hex(&crate::crypto::random::<8>());
        let mine = Says { name: name.into(), username: username.map(Into::into), ..Says::default() };
        Self { me: me.into(), key: key.into(), room: room.into(), join, mine, ..Self::default() }
    }

    pub fn todo(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.out)
    }

    pub fn wake(&self) -> Option<i64> {
        let stage = match self.stage {
            Stage::Relay(until) => Some(until),
            Stage::In => Some(self.look),
            _ => None,
        };
        let crossed = self.people.iter().filter_map(|it| Some(it.crossed.as_ref()?.until));
        crossed.chain(stage).chain(self.whispers.wake()).min()
    }

    /// True when this wake needs a fresh reading of the connections before deciding which to mend.
    pub(super) fn advance(&mut self, now: i64) -> bool {
        self.now = now;
        if matches!(self.stage, Stage::Relay(until) if until <= now) {
            self.over(Why::Unanswered);
        }
        for at in 0..self.people.len() {
            if let Some(it) = self.people[at].crossed.take_if(|it| it.until <= now) {
                self.give_way(at, it);
            }
        }
        let check = self.stage == Stage::In && self.look <= now;
        if check {
            self.look = now + self.times.as_ref().map_or(LOOK, |it| it.every.max(1));
            // A late answer may itself wake the next timer. Keep the start of the
            // outstanding check so its reading cannot be aged by an extra interval.
            self.checking.get_or_insert(now);
        }
        self.tick_whispers();
        check
    }

    /// In a recorded session the readings themselves have already been supplied.
    #[cfg(test)]
    pub fn tick(&mut self, now: i64) {
        if self.advance(now) {
            self.mend(now);
        }
    }

    // Coming in and leaving.

    /// `arriving`: straight from another call, which was left without a sound.
    pub fn enter(&mut self, video: bool, arriving: bool, now: i64) {
        self.now = now;
        (self.stage, self.mine.video, self.arriving) = (Stage::Microphone, video, arriving);
        self.out.extend([Do::Media(true), Do::Changed]);
    }
    /// The microphone runs. Where the call was left meanwhile, it is let go of again.
    pub fn started(&mut self, now: i64) {
        self.now = now;
        if self.stage != Stage::Microphone {
            return self.out.push(Do::Media(false));
        }
        if self.mine.video {
            self.out.push(Do::Camera(true));
        }
        self.stage = Stage::Relay(now + ANSWER);
        self.out.extend([Do::Enter, Do::Changed]);
    }
    /// The relay let this device in, with these there.
    pub fn entered(&mut self, there: &[String], now: i64) {
        self.now = now;
        if !matches!(self.stage, Stage::Relay(_)) {
            return self.out.push(Do::Exit);
        }
        (self.stage, self.since, self.look) = (Stage::In, now, now + self.times.as_ref().map_or(LOOK, |it| it.every.max(1)));
        self.play(if self.arriving { Sound::Moved } else { Sound::Connected });
        self.make_card();
        // Another of this account's devices that is in the call leaves it, and the others let go of their connections to it.
        self.say(json!({"t": "moved", "at": now, "j": self.join.as_str()}));
        self.offer_all(there, false);
    }
    /// Says who this device is and offers a connection to everyone there, or a new one.
    fn offer_all(&mut self, there: &[String], again: bool) {
        for id in there.iter().filter(|id| **id != self.me && !self.refused.contains(*id)) {
            if self.at(id).is_none() {
                self.people.push(Person { id: id.clone(), ..Person::default() });
            }
        }
        self.say_mine();
        for at in 0..self.people.len() {
            if self.are_apart(at) {
                self.people[at].apart = true;
            } else {
                self.hang_up(at);
                self.people[at].forget();
                self.offer(at, self.relay, again);
            }
        }
        self.out.push(Do::Changed);
    }

    /// `quiet`: another call is about to be come into, and that is what is heard.
    pub fn leave(&mut self, quiet: bool, now: i64) {
        if self.stage == Stage::Left {
            return;
        }
        self.interrupt(now);
        let was = std::mem::replace(&mut self.stage, Stage::Left);
        self.leave_whispers();
        if was == Stage::In && !quiet {
            self.play_end();
        }
        // The relay also holds a room while it waits for an answer to the join.
        if matches!(was, Stage::Relay(_) | Stage::In) {
            self.out.push(Do::Exit);
        }
        for at in 0..self.people.len() {
            self.hang_up(at);
        }
        self.people.clear();
        self.checking = None;
        (self.lost, self.key_wanted) = (false, false);
        self.out.push(Do::Media(false));
        self.end_whispers();
        self.out.push(Do::Changed);
    }
    fn over(&mut self, why: Why) {
        self.leave(false, self.now);
        self.out.push(Do::Over(why));
    }

    // What the relay says of the room.

    pub fn came(&mut self, id: &str, now: i64) {
        self.now = now;
        if id == self.me || self.refused.contains(id) || self.stage == Stage::Left {
            return;
        }
        if self.at(id).is_none() {
            self.play_came(id);
        }
        let at = self.person(id);
        // They offer. One of this device's that is still unanswered was to them as they were before.
        self.people[at].says = Says::default();
        self.people[at].awaiting = None;
        self.people[at].apart |= self.are_apart(at);
        self.say_mine();
        self.out.push(Do::Changed);
    }
    pub fn went(&mut self, id: &str, now: i64) {
        self.now = now;
        let Some(at) = self.at(id) else { return };
        self.remove(at);
        if self.people.is_empty() {
            self.play_end();
        } else {
            self.note_went(id);
        }
        self.out.push(Do::Changed);
    }
    /// The relay is gone. Whoever carries the call joins the room again as soon as there is one, and tells `back`.
    pub fn lose(&mut self, now: i64) {
        self.now = now;
        self.lose_whispers(None);
        if self.stage == Stage::In && !self.lost {
            self.lost = true;
            self.out.push(Do::Changed);
        }
    }
    pub fn back(&mut self, there: &[String], now: i64) {
        self.now = now;
        if self.lost {
            self.again(there);
        }
    }
    /// Another run of the app on this device has its place at the relay. The two would take it from each other in turn.
    pub fn replaced(&mut self, now: i64) {
        self.now = now;
        if self.stage == Stage::In {
            self.over(Why::Moved);
        }
    }
    /// Not among those whom the room is for any more.
    pub fn put_out(&mut self, now: i64) {
        self.now = now;
        if self.stage == Stage::In {
            self.over(Why::PutOut);
        }
    }

    /// Something could not be said or read, for want of the circle's newest key. When that is here everyone is told all
    /// over again: `key_came`.
    pub fn key_missing(&mut self) {
        self.key_wanted = true;
    }
    pub fn key_came(&mut self, now: i64) {
        self.now = now;
        if self.stage == Stage::In && self.key_wanted {
            let there: Vec<String> = self.people.iter().map(|it| it.id.clone()).collect();
            self.again(&there);
        }
    }

    /// Everyone who was told that this device went has let go of their connection to it, so each is made anew.
    fn again(&mut self, there: &[String]) {
        self.lose_whispers(None);
        (self.lost, self.key_wanted) = (false, false);
        for at in (0..self.people.len()).rev() {
            if !there.contains(&self.people[at].id) {
                let id = self.people[at].id.clone();
                self.remove(at);
                self.note_went(&id);
            }
        }
        self.offer_all(there, true);
    }

    // What the space says.

    /// Those who are put out of the space or its circle. They are not answered, and nothing goes to them.
    pub fn refuse(&mut self, those: HashSet<String>, now: i64) {
        self.now = now;
        self.refused = those;
        for at in (0..self.people.len()).rev() {
            if self.refused.contains(&self.people[at].id) {
                self.remove(at);
                self.out.push(Do::Changed);
            }
        }
    }
    /// Who only listens on the space's stage; none where it has none. Two of them make no connection, so that a stage holds
    /// many more than a call does.
    pub fn listen_only(&mut self, those: Option<HashSet<String>>, now: i64) {
        self.now = now;
        self.listening = those;
        if self.stage != Stage::In {
            return;
        }
        for at in 0..self.people.len() {
            let apart = self.are_apart(at);
            let it = &mut self.people[at];
            if apart {
                (it.apart, it.crossed, it.awaiting) = (true, None, None);
                if it.line.is_some() {
                    it.offered = false;
                    self.hang_up(at);
                }
            } else if it.apart && self.me < it.id {
                self.offer(at, self.relay, false);
            }
        }
    }
    /// What this device may no longer do, or may again.
    pub fn lock(&mut self, mic: bool, video: bool, now: i64) {
        self.now = now;
        (self.locked, self.video_locked) = (mic, video);
        if mic && !self.mine.muted {
            self.mute(true, false, now);
        }
        if !mic {
            self.raise_hand(false);
        }
        if video && self.mine.video {
            self.camera(false);
        }
        if video && self.mine.screen {
            self.out.push(Do::StopSharing);
        }
    }

    // What this device does.

    /// Whether nothing the microphone hears goes to the call.
    pub fn is_mic_off(&self) -> bool {
        self.mine.muted || self.deafened || self.locked || self.whispers.blocked
    }
    pub(super) fn mic(&mut self, off: bool) {
        if self.mic_off != off {
            self.mic_off = off;
            self.out.push(Do::Muted(off));
        }
    }
    /// `quiet`: with no sound, as a key that is held does it.
    pub fn mute(&mut self, on: bool, quiet: bool, now: i64) {
        self.now = now;
        if !on && self.locked {
            return;
        }
        if on != self.mine.muted && !quiet {
            self.play(if on { Sound::Mute } else { Sound::Unmute });
        }
        self.mine.muted = on;
        self.hold_mic(on);
    }
    /// Hears nobody, and says nothing for as long.
    pub fn deafen(&mut self, on: bool, now: i64) {
        self.now = now;
        if on != self.deafened {
            self.play(if on { Sound::Deafen } else { Sound::Undeafen });
            self.deafened = on;
            self.out.push(Do::Deafened(on));
        }
        self.hold_mic(on);
    }
    fn hold_mic(&mut self, on: bool) {
        if on {
            self.lose_whispers(None);
        }
        if on || !self.whispers.blocked {
            self.mic(self.is_mic_off());
        }
        self.say_changed();
    }
    pub fn camera(&mut self, on: bool) {
        if !on || !self.video_locked {
            self.mine.video = on;
            // Before the microphone runs it is only remembered (`started`).
            if matches!(self.stage, Stage::Relay(_) | Stage::In) {
                self.out.push(Do::Camera(on));
            }
            self.say_changed();
        }
    }
    /// Whether the screen may be shared now, with what the computer plays or without. `sharing` is told what became of it.
    pub fn share(&mut self, sound: bool) -> bool {
        let may = !(self.video_locked || sound && self.whispers.blocked);
        self.starting = may && sound;
        may
    }
    /// The screen is shared, or is not: it did not start, was stopped here, or by the system.
    pub fn sharing(&mut self, on: bool, sound: bool) {
        self.starting = false;
        let was = std::mem::replace(&mut self.mine.screen, on);
        self.mine.screen_sound = on && sound;
        if on != was {
            self.play(if on { Sound::StreamStarted } else { Sound::StreamEnded });
        }
        if on || was {
            self.say_changed();
        }
    }
    pub fn raise_hand(&mut self, on: bool) {
        if self.mine.hand != on {
            self.mine.hand = on;
            self.say_changed();
        }
    }
    pub fn want_captions(&mut self, on: bool) {
        self.mine.captions = on;
        self.say_changed();
    }
    /// This device records the call from now on, or stopped.
    pub fn record(&mut self, it: Option<Recording>) {
        self.mine.recording = it;
        self.say_changed();
    }
    /// Whether this person may be in a recording: their picture too where it takes pictures, for that is what they were
    /// asked. That it goes further than the device it is made on is agreed to apart, for older apps don't ask it.
    pub fn answer_recording(&mut self, id: &str, yes: bool) {
        let all = self.people.iter().map(|it| &it.says).chain([&self.mine]);
        let (mut video, mut goes) = (false, false);
        for it in all.filter_map(|says| says.recording.as_ref()).filter(|it| it.id == id) {
            video |= it.video;
            goes |= it.destination.as_ref().is_some_and(|to| !to.is_empty());
        }
        put(&mut self.mine.agreed, id, yes);
        put(&mut self.mine.declined, id, !yes);
        put(&mut self.mine.pictured, id, yes && video);
        put(&mut self.mine.shared, id, yes && goes);
        self.say_changed();
    }
    /// The recordings others make, and who, that this person has not answered yet.
    pub fn unanswered(&self) -> impl Iterator<Item = (&Recording, &str)> {
        let answered = |id: &str| has(&self.mine.agreed, id) || has(&self.mine.declined, id);
        let all = self.people.iter().filter_map(|it| Some((it.says.recording.as_ref()?, it.id.as_str())));
        all.filter(move |(it, _)| !answered(&it.id))
    }

    /// Says something of another part's to the call: whatever [`Do::Heard`] is there.
    pub fn say(&mut self, what: Json) {
        if self.stage == Stage::In {
            self.out.push(Do::Say(what));
        }
    }
    /// Says what this person just said, in writing.
    pub fn caption(&mut self, words: &str, done: bool) {
        if !self.is_mic_off() {
            let before = units::cut(words, units::length(words).saturating_sub(CAPTION)).len();
            self.say(json!({"t": "cap", "x": &words[before..], "f": done}));
        }
    }
    pub(super) fn say_mine(&mut self) {
        let mine = self.mine.json(self.is_mic_off(), self.whispers.card());
        self.say(mine);
    }
    pub(super) fn say_changed(&mut self) {
        self.say_mine();
        self.out.push(Do::Changed);
    }

    #[cfg(test)]
    pub fn waits(&self, heard: bool, now: i64) -> Option<Wait<'_>> {
        let links = self.people.iter().filter_map(|it| Some((it.id.as_str(), it.line.as_ref()?.way, it.line.as_ref()?.lost)));
        waiting(self.stage, self.lost, !heard && now - self.since < MICROPHONE, links)
    }

    // Everyone's connections.

    /// Whether someone is heard to be silent for certain. Where the relay or a key is wanted they may have unmuted unheard.
    #[cfg(test)]
    pub fn is_silent(&self, id: &str) -> bool {
        self.at(id).is_some_and(|at| self.silent(&self.people[at]))
    }
    pub(super) fn silent(&self, person: &Person) -> bool {
        !self.lost && !self.key_wanted && person.says.muted
    }
    pub(super) fn at(&self, id: &str) -> Option<usize> {
        self.people.iter().position(|it| it.id == id)
    }
    /// Where they are in the list, which they are put in if need be.
    fn person(&mut self, id: &str) -> usize {
        self.at(id).unwrap_or_else(|| {
            self.people.push(Person { id: id.into(), ..Person::default() });
            self.people.len() - 1
        })
    }
    fn remove(&mut self, at: usize) {
        let id = self.people[at].id.clone();
        self.lose_whispers(Some(&id));
        self.hang_up(at);
        self.people.remove(at);
    }
    fn are_apart(&self, at: usize) -> bool {
        self.listening.as_ref().is_some_and(|all| all.contains(&self.me) && all.contains(&self.people[at].id))
    }
    fn may_go_direct(&self, at: usize) -> bool {
        self.direct.as_ref().is_none_or(|all| all.contains(&self.people[at].id))
    }

    fn hang_up(&mut self, at: usize) {
        if let Some(line) = self.people[at].line.take() {
            let id = self.people[at].id.clone();
            self.lose_whispers(Some(&id));
            self.out.push(Do::Close(line.number));
        }
    }
    fn connect(&mut self, at: usize, relay_only: bool, says: Words) -> u32 {
        self.hang_up(at);
        self.lines += 1;
        let number = self.lines;
        let relay_only = relay_only || !self.may_go_direct(at);
        let it = &mut self.people[at];
        (it.apart, it.line) = (false, Some(Line { number, way: Way::Finding, lost: false, says, early: Some(Vec::new()) }));
        self.out.push(Do::Connect { number, to: it.id.clone(), relay_only });
        number
    }
    fn offer(&mut self, at: usize, relay: bool, again: bool) {
        let relay = relay || !self.may_go_direct(at);
        let number = self.connect(at, relay, Words::Offer { relay, again });
        let it = &mut self.people[at];
        (it.offered, it.relayed, it.awaiting) = (true, relay, Some(again));
        self.out.push(Do::Offer(number));
    }

    /// What the connection with this number is offered or answered with. One that was let go of is not heard.
    pub fn described(&mut self, number: u32, words: &str) {
        let Some((it, line)) = self.line(number) else { return };
        let mut out = match &line.says {
            Words::Offer { .. } => json!({"t": "offer", "to": it.id.as_str(), "sdp": words, "j": self.join.as_str()}),
            Words::Answer(_) => json!({"t": "answer", "to": it.id.as_str(), "sdp": words}),
        };
        let Json::Map(to) = &mut out else { return };
        let answers = match line.says.clone() {
            Words::Offer { relay, again } => {
                for (key, is) in [("r", relay), ("a", again)] {
                    if is {
                        to.set(key, 1);
                    }
                }
                false
            }
            Words::Answer(join) => {
                if let Some(join) = join {
                    to.set("j", join);
                }
                true
            }
        };
        self.say(out);
        if answers {
            // They may have come in after this was last said.
            self.say_mine();
        }
        if let Some(pending) = self.local_line(number).and_then(|line| line.early.take()) {
            for candidate in pending {
                self.found(number, candidate);
            }
        }
    }
    fn local_line(&mut self, number: u32) -> Option<&mut Line> {
        self.people.iter_mut().filter_map(|it| it.line.as_mut()).find(|line| line.number == number)
    }
    /// A native peer may report a candidate while it is still making the offer.
    /// Buffer only these device callbacks. Already released signaling events,
    /// including those in the original session recordings, have no such wait.
    pub fn local_candidate(&mut self, number: u32, way: Json) {
        if let Some(pending) = self.local_line(number).and_then(|line| line.early.as_mut()) {
            pending.push(way);
        } else {
            self.found(number, way);
        }
    }
    /// Emit a candidate released by the device adapter for this active line.
    pub fn found(&mut self, number: u32, way: Json) {
        if let Some((it, _)) = self.line(number) {
            let out = json!({"t": "ice", "to": it.id.as_str(), "c": way});
            self.say(out);
        }
    }
    #[cfg(test)]
    pub fn line_to(&self, number: u32) -> Option<&String> {
        self.line(number).map(|(it, _)| &it.id)
    }
    fn line(&self, number: u32) -> Option<(&Person, &Line)> {
        self.people.iter().find_map(|it| Some((it, it.line.as_ref().filter(|line| line.number == number)?)))
    }

    /// How a connection stands now. Where there is no way through, whoever offered tries once more by the other way: the
    /// relay alone, or any.
    pub fn way(&mut self, number: u32, way: Way, now: i64) {
        self.now = now;
        let Some(at) = self.people.iter().position(|it| it.line.as_ref().is_some_and(|line| line.number == number)) else { return };
        if let Some(line) = &mut self.people[at].line {
            (line.lost, line.way) = (line.lost || line.way == Way::Through, way);
        }
        if way != Way::Through {
            let id = self.people[at].id.clone();
            self.lose_whispers(Some(&id));
        }
        let it = &self.people[at];
        let other_way = if it.relayed { self.may_go_direct(at) } else { self.relay };
        if way == Way::Failed && it.offered && !it.retried && other_way {
            let relay = !it.relayed;
            self.people[at].retried = true;
            self.offer(at, relay, true);
        }
    }

    /// Finish the round even if no link changed. Count from the check itself so the time the
    /// host takes to send the readings back cannot add another full interval to a repair.
    pub(super) fn mend(&mut self, now: i64) {
        let Some(checked) = self.checking.take() else { return };
        if self.stage != Stage::In || self.lost {
            return;
        }
        self.now = now;
        for at in 0..self.people.len() {
            let apart = self.are_apart(at);
            let it = &mut self.people[at];
            if apart {
                it.unwell = None;
                continue;
            }
            if it.way() == Some(Way::Through) {
                (it.unwell, it.tries, it.retried, it.awaiting) = (None, 0, false, None);
                continue;
            }
            let (lower, higher, finding) = self.times.as_ref().map_or((LOWER, HIGHER, FINDING), |it| (it.first, it.second, it.finding));
            let turn = (if self.me < it.id { lower } else { higher }) << it.tries.min(3);
            let patience = if it.way() == Some(Way::Finding) { finding + turn } else { turn };
            if checked - *it.unwell.get_or_insert(checked) < patience {
                continue;
            }
            // Through the relay alone and by any way, in turn.
            let relay = self.relay && it.tries.is_multiple_of(2);
            it.tries += 1;
            it.unwell = Some(checked);
            self.offer(at, relay, true);
        }
    }

    // What the others say.

    /// Something someone said, opened. `from` is the relay's word.
    pub fn heard(&mut self, from: &str, what: &Json, now: i64) {
        self.now = now;
        if self.stage != Stage::In || self.refused.contains(from) {
            return;
        }
        let kind = what.get("t").and_then(Json::str).unwrap_or_default();
        if from == self.me {
            // Of two that come in at once, the later stays.
            let at = what.get("at").and_then(Json::whole).unwrap_or(0);
            let join = what.get("j").and_then(Json::str).unwrap_or_default();
            if kind == "moved" && (at, join) > (self.since, self.join.as_str()) {
                self.over(Why::Moved);
            }
            return;
        }
        let to = what.get("to").filter(|to| !to.is_null());
        if to.is_some_and(|to| to.str() != Some(&self.me)) {
            return;
        }
        match kind {
            "me" => self.says(from, what),
            "offer" => {
                let at = self.person(from);
                self.offered(at, what, false);
            }
            "answer" => self.answered(from, what),
            "ice" => self.found_by(from, what),
            // They are in on another device, whose offer comes next.
            "moved" => {
                self.has_card(from, None);
                if let Some(at) = self.at(from) {
                    self.people[at].awaiting = None;
                    self.hang_up(at);
                    self.out.push(Do::Changed);
                }
            }
            "wh" if to.is_some() => self.whispered(from, what),
            "wt" | "mu" | "ss" | "os" | "osg" => self.out.push(Do::Heard(from.into(), what.clone())),
            "sb" if what.get_text("s").is_some() => self.out.push(Do::Heard(from.into(), what.clone())),
            "cap" if what.get_text("x").is_some() => self.out.push(Do::Heard(from.into(), what.clone())),
            _ => {}
        }
    }

    fn says(&mut self, from: &str, what: &Json) {
        self.has_card(from, what.get("wh1").and_then(Json::str));
        let at = self.person(from);
        let was = std::mem::take(&mut self.people[at].says);
        let is = Says::read(what, was.username);
        if is.screen != was.screen {
            self.play(if is.screen { Sound::StreamStarted } else { Sound::StreamEnded });
        }
        // Whoever agreed to a recording did not agree to it going anywhere else.
        let same = |had: &Recording| is.recording.as_ref().is_some_and(|it| it.id == had.id && it.destination != had.destination);
        if let Some(had) = was.recording.filter(same).filter(|had| has(&self.mine.agreed, &had.id)) {
            self.answer_recording(&had.id, false);
        }
        self.people[at].says = is;
        self.out.push(Do::Changed);
    }

    /// An offer. `given_way`: it crossed this device's, which nobody answers.
    fn offered(&mut self, at: usize, offer: &Json, given_way: bool) {
        let Some(words) = offer.get_text("sdp") else { return };
        let it = &mut self.people[at];
        let mends = given_way || offer.get("a").is_some_and(Json::is_one);
        // One that mends is answered at once, unless this device's mends too.
        let crosses = it.line.is_some() && it.awaiting.is_some_and(|mine| mine || !mends);
        if crosses && self.me > it.id {
            let until = it.crossed.as_ref().map_or(self.now + self.times.as_ref().map_or(CROSSED, |it| it.first / 2), |it| it.until);
            it.crossed = Some(Crossed { offer: offer.clone(), ways: Vec::new(), until });
            return;
        }
        let relay = offer.get("r").is_some_and(Json::is_one);
        // Older apps mark a second try with nothing but the relay.
        let again = crosses || mends || relay && !it.offered;
        let join = offer.get("j").filter(|join| !join.is_null()).cloned();
        let other = join.is_some() && it.join != join;
        let anew = again || other || it.way() == Some(Way::Failed);
        if !again || crosses {
            it.offered = false;
        }
        (it.crossed, it.awaiting, it.unwell, it.join) = (None, None, None, join.clone());
        let says = Words::Answer(join);
        let number = match &mut it.line {
            Some(line) if !anew => {
                line.says = says;
                line.number
            }
            _ => self.connect(at, relay, says),
        };
        self.out.push(Do::Answer(number, words));
    }
    fn give_way(&mut self, at: usize, to: Crossed) {
        if self.people[at].awaiting.take().is_none() || self.are_apart(at) {
            return;
        }
        self.hang_up(at);
        self.offered(at, &to.offer, true);
        self.try_ways(at, to.ways);
    }

    fn answered(&mut self, from: &str, what: &Json) {
        // One for another device of this account has the mark of its offer.
        let ours = what.get("j").is_none_or(|join| join.is_null() || join.str() == Some(&self.join));
        let (Some(at), Some(words)) = (self.at(from).filter(|_| ours), what.get_text("sdp")) else { return };
        let it = &mut self.people[at];
        if it.awaiting.take().is_none() {
            return;
        }
        let held = it.crossed.take().map(|it| it.ways).unwrap_or_default();
        if let Some(line) = &it.line {
            self.out.push(Do::Take(line.number, words));
        }
        self.try_ways(at, held);
    }
    /// A way to connect they found. With an offer that waits, it waits too.
    fn found_by(&mut self, from: &str, what: &Json) {
        let (Some(at), Some(way)) = (self.at(from), what.get("c").filter(|way| way.map().is_some())) else { return };
        match &mut self.people[at].crossed {
            Some(it) if it.ways.len() < WAYS => it.ways.push(way.clone()),
            Some(_) => {}
            None => self.try_ways(at, vec![way.clone()]),
        }
    }
    fn try_ways(&mut self, at: usize, ways: Vec<Json>) {
        if let Some(line) = &self.people[at].line {
            self.out.extend(ways.into_iter().map(|way| Do::Try(line.number, way)));
        }
    }

    // What is heard as people come and go.

    fn play(&mut self, sound: Sound) {
        self.out.push(Do::Play(sound));
    }
    fn play_came(&mut self, id: &str) {
        let went = self.went.iter().position(|it| it.0 == id).map(|at| self.went.remove(at).1);
        let soon = |at: Option<i64>, most| at.is_some_and(|at| self.now - at < most);
        let heard = self.stage == Stage::In && !self.deafened && self.people.len() < CROWD;
        if heard && !soon(went, BACK) && !soon(self.came, CAME) {
            self.came = Some(self.now);
            self.play(Sound::UserJoined);
        }
    }
    fn note_went(&mut self, id: &str) {
        self.went.retain(|it| self.now - it.1 < BACK && it.0 != id);
        self.went.push((id.into(), self.now));
    }
    fn play_end(&mut self) {
        self.went.clear();
        if self.ended.is_none_or(|at| self.now - at >= ENDED) {
            self.ended = Some(self.now);
            self.play(Sound::Disconnected);
        }
    }
}

/// What the screen says it waits for. The host sees the links before the next check.
pub(super) fn waiting<'a>(stage: Stage, lost: bool, starting: bool, links: impl Iterator<Item = (&'a str, Way, bool)>) -> Option<Wait<'a>> {
    match stage {
        Stage::Before => return Some(Wait::Space),
        Stage::Microphone => return Some(Wait::Microphone),
        Stage::Relay(_) => return Some(Wait::Relay),
        Stage::Left => return None,
        Stage::In if lost => return Some(Wait::Back),
        Stage::In => {}
    }
    let mut who = vec![];
    let mut retry = true;
    for (id, way, lost) in links {
        match way {
            Way::Through => return starting.then_some(Wait::Microphone),
            Way::Finding => {
                who.push(id);
                retry &= lost;
            }
            Way::Failed => {}
        }
    }
    if who.is_empty() { starting.then_some(Wait::Microphone) } else { Some(Wait::People { who, lost: retry }) }
}
