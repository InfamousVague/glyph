//! Which call rings here, which this device rings out, and until when: a friend's, a group's, and the spaces people hand
//! on. It is told what came and what the person did, and queues what is to be done ([`Do`]).
use super::names::Channel;
use crate::crypto::random;
use crate::files::hex;
use crate::json::Json;
use crate::{json, names};

/// How long a friend's call rings, and a group's. Neither is heard for longer than the second.
const FRIEND: i64 = 35_000;
const GROUP: i64 = 30_000;
/// A call that comes this long after it had stopped ringing was missed. It may be a little late, for two clocks differ.
const LATE: i64 = 30_000;
/// How long a space that was offered waits to be taken up, and how many do.
const OFFER_LASTS: i64 = 30 * 24 * 60 * 60 * 1000;
const OFFERS: usize = 100;
/// How long a call that went on to another device can be brought back with one press.
const MOVED: i64 = 10 * 60 * 1000;

names! {
    /// What the conversation with a friend keeps of a call: one from them that was missed, or that came from a relay
    /// calls don't cross to, and what became of one to them.
    pub enum CallLine { Missed, OtherRelay, NoAnswer, Declined, Cancelled }
    /// Why a friend can't be called.
    pub enum NoCall { Unreachable, OtherRelay }
    pub enum Tone { In, Out }
}
pub use CallLine as Line;

/// A friend, as far as a call goes.
#[derive(Clone, Debug, PartialEq)]
pub struct Friend {
    pub id: String,
    /// As they are called here.
    pub name: String,
    /// There is a way to them.
    pub reachable: bool,
    /// They are on a relay whose rooms can't be come into from here.
    pub apart: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// A friend's call by its number, and who calls.
    Friend {
        call: String,
        from: String,
        video: bool,
    },
    Group,
    /// A space a friend shared, which is among the spaces already.
    Shared,
    /// A space that anyone could have offered: it is not among the spaces before it is taken up. Put off, it waits for the
    /// next start of the app.
    Offered {
        later: bool,
    },
}

/// Something to answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Ring {
    pub channel: Channel,
    /// Who it is from, as they are called here.
    pub name: String,
    pub at: i64,
    pub what: What,
}

impl Ring {
    fn ends(&self) -> Option<i64> {
        match self.what {
            What::Friend { .. } => Some(self.at + FRIEND),
            What::Group => Some(self.at + GROUP),
            What::Shared | What::Offered { .. } => None,
        }
    }
    fn is_call(&self, number: &str) -> bool {
        matches!(&self.what, What::Friend { call, .. } if call == number)
    }
}

/// A friend's call this device is in, or on its way into, until they are in it too.
#[derive(Clone, Debug, PartialEq)]
pub struct Waiting {
    pub friend: String,
    pub channel: Channel,
    pub video: bool,
    pub(super) call: String,
    stage: Stage,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    /// It rings nowhere before this device is in it.
    Joining,
    Sending,
    Ringing(i64),
    /// They called.
    Answered,
}

impl Waiting {
    pub fn rings_out(&self) -> bool {
        self.stage != Stage::Answered
    }
    fn is(&self, room: &str) -> bool {
        self.channel.room() == room
    }
}

/// A `voice` packet that came: whose, when it was made by their clock, and whether from this account's own device.
pub struct Came<'a> {
    pub from: &'a str,
    pub mine: bool,
    pub at: i64,
    pub body: &'a Json,
}

/// What is to be done, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Come into this call, with video or without. `joining` is told as that begins, and `came_in` or `left` how it ended;
    /// where this device is in it already, `came_in` at once.
    Join(Channel, bool),
    /// Leave the call in this room.
    Leave(String),
    /// A `voice` packet for a friend. Where it `rings`, `sent` is told what became of it.
    Send {
        to: String,
        body: Json,
        rings: bool,
    },
    /// A `voice` packet for this account's other devices.
    Mine(Json),
    Loop(Tone),
    Stop(Tone),
    Note {
        friend: String,
        line: Line,
        video: bool,
    },
    /// The ring could not be sent.
    Unreached(String),
    /// Put this space among the spaces.
    Take(Channel),
    /// Keep this as `voice_offers`.
    Keep(Json),
    /// What is on top is something else now, or whom is waited for.
    Changed,
}

#[derive(Default)]
pub struct Rings {
    pub(super) me: String,
    /// The room of the call this device is in.
    here: Option<String>,
    /// A space that was shared, then the calls, the newest last.
    rings: Vec<Ring>,
    pub(super) offers: Vec<Ring>,
    waiting: Option<Waiting>,
    /// A group's call this device rings out, and until when.
    group: Option<(String, i64)>,
    moved: Option<(Channel, i64)>,
    /// What was last told: whether it sounds, in and out, and who is on top.
    tones: [bool; 2],
    told: (Option<Ring>, Option<Waiting>, Option<Channel>),
    out: Vec<Do>,
}

impl Rings {
    /// `offers`: what was kept as `voice_offers`.
    pub fn new(me: &str, offers: Option<&Json>, now: i64) -> Self {
        let read = |j: &Json| {
            let at = j.get("at")?.int().filter(|at| *at > now - OFFER_LASTS)?;
            Some(Ring { channel: Channel::read(j.get("c")?)?, name: j.get_text("f")?, at, what: What::Offered { later: false } })
        };
        let offers = offers.and_then(Json::list).unwrap_or_default().iter().filter_map(read).collect();
        let mut it = Self { me: me.into(), offers, ..Self::default() };
        it.settle(now);
        it
    }

    pub fn todo(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.out)
    }

    /// What is on the screen to be answered: the newest call, then a space that was shared, then the first that was offered.
    pub fn top(&self) -> Option<&Ring> {
        let waits = |one: &&Ring| one.what == What::Offered { later: false } && self.here != Some(one.channel.room());
        self.rings.last().or_else(|| self.offers.iter().find(waits))
    }
    /// The friend whose call this device is in alone.
    pub fn waiting(&self) -> Option<&Waiting> {
        self.waiting.as_ref()
    }
    /// The call that went on to another of this person's devices.
    pub fn moved(&self) -> Option<&Channel> {
        self.moved.as_ref().map(|(channel, _)| channel)
    }

    pub fn wake(&self) -> Option<i64> {
        let rings = self.rings.iter().filter_map(Ring::ends).min();
        let heard = self.tones[0].then(|| self.top().map(|ring| ring.at + GROUP)).flatten();
        let out = self.waiting.as_ref().and_then(|it| if let Stage::Ringing(until) = it.stage { Some(until) } else { None });
        let others = [self.group.as_ref().map(|it| it.1), self.moved.as_ref().map(|it| it.1)];
        [rings, heard, out].into_iter().chain(others).flatten().min()
    }

    pub fn tick(&mut self, now: i64) {
        while let Some(at) = self.rings.iter().position(|ring| ring.ends().is_some_and(|end| end <= now)) {
            let ring = self.rings.remove(at);
            self.missed(&ring);
        }
        if let Some(it) = self.waiting.take_if(|it| matches!(it.stage, Stage::Ringing(until) if until <= now)) {
            self.call_off(&it, Line::NoAnswer);
            self.out.push(Do::Leave(it.channel.room()));
        }
        self.group.take_if(|it| it.1 <= now);
        self.moved.take_if(|it| it.1 <= now);
        self.settle(now);
    }

    // What the person does.

    /// Calls a friend. This device goes into the call first, so that whoever answers finds it there.
    pub fn call(&mut self, friend: &Friend, video: bool, now: i64) -> Result<(), NoCall> {
        if !friend.reachable {
            return Err(NoCall::Unreachable);
        }
        if friend.apart {
            return Err(NoCall::OtherRelay);
        }
        let channel = Channel::of_friends(&self.me, &friend.id, &friend.name);
        if self.waiting.as_ref().is_some_and(|it| it.channel.seed == channel.seed) {
            return Ok(());
        }
        if let Some(before) = self.waiting.as_ref().map(|it| it.channel.room()) {
            self.left(&before, now);
        }
        self.waiting = Some(Waiting { friend: friend.id.clone(), channel: channel.clone(), video, call: String::new(), stage: Stage::Joining });
        self.out.push(Do::Join(channel, video));
        self.settle(now);
        Ok(())
    }

    /// Rings the other members of a group, as `name`. `group_rung` is told how many that reached.
    pub fn call_group(&mut self, id: &str, members: &[String], name: &str) {
        let to = members.iter().filter(|member| **member != self.me);
        self.out.extend(to.map(|to| Do::Send { to: to.clone(), body: json!({"t": "ring", "g": id, "n": name}), rings: false }));
    }
    pub fn group_rung(&mut self, id: &str, reached: usize, now: i64) {
        if reached > 0 {
            self.group = Some((Channel::of_group(id, "").room(), now + GROUP));
        }
        self.settle(now);
    }

    /// Takes up what rings from the space or call with this seed.
    pub fn answer(&mut self, seed: &str, now: i64) {
        let Some(ring) = self.rings.iter().chain(&self.offers).find(|ring| ring.channel.seed == seed).cloned() else { return };
        if matches!(ring.what, What::Offered { .. }) {
            self.out.push(Do::Take(ring.channel.clone()));
            self.have(seed, now);
        }
        // A space with no call in it is only taken.
        if ring.channel.kind.has_voice() {
            let video = matches!(ring.what, What::Friend { video: true, .. });
            self.out.push(Do::Join(ring.channel, video));
        } else {
            self.rings.retain(|one| one.channel.seed != seed);
        }
        self.settle(now);
    }

    /// Puts away what rings with this seed. Whoever calls is told, and an offer comes up again at the next start.
    pub fn dismiss(&mut self, seed: &str, now: i64) {
        if let Some(at) = self.rings.iter().position(|ring| ring.channel.seed == seed) {
            if let What::Friend { call, from, .. } = self.rings.remove(at).what {
                self.out.push(Do::Send { to: from, body: json!({"t": "decline", "i": call.as_str()}), rings: false });
                self.answered(&call);
            }
        } else if let Some(offer) = self.offers.iter_mut().find(|offer| offer.channel.seed == seed) {
            offer.what = What::Offered { later: true };
        }
        self.settle(now);
    }

    /// A space offered by someone who may be a stranger. It is not one of this person's already, nor one they took away.
    pub fn offer(&mut self, channel: Channel, name: &str, now: i64) {
        let new = Ring { channel, name: name.into(), at: now, what: What::Offered { later: false } };
        // One that waits already keeps its place, or it would change under the person's hand.
        match self.offers.iter_mut().find(|had| had.channel.seed == new.channel.seed && had.what == new.what) {
            Some(had) => *had = new,
            None => {
                self.offers.retain(|had| had.channel.seed != new.channel.seed);
                self.offers.push(new);
                self.offers.drain(..self.offers.len().saturating_sub(OFFERS));
            }
        }
        self.keep();
        self.settle(now);
    }
    /// The space with this seed is among the spaces.
    pub fn have(&mut self, seed: &str, now: i64) {
        let had = self.offers.len();
        self.offers.retain(|offer| offer.channel.seed != seed);
        if self.offers.len() < had {
            self.keep();
        }
        self.settle(now);
    }

    // What becomes of the call this device is in.

    /// This device is about to come into a call. If that one rings here, it is answered.
    pub fn joining(&mut self, channel: &Channel, now: i64) {
        let room = channel.room();
        if let Some(at) = self.rings.iter().position(|ring| ring.channel.room() == room) {
            let ring = self.rings.remove(at);
            if let What::Friend { call, from, video } = ring.what {
                return self.accepted(ring.channel, from, call, video, now);
            }
        }
        (self.here, self.moved) = (Some(room), None);
        self.settle(now);
    }

    /// This device is in the call. If it is one to a friend, their devices are to ring: `name` is what they show.
    pub(super) fn accepted(&mut self, channel: Channel, friend: String, call: String, video: bool, now: i64) {
        self.answered(&call);
        self.rings.retain(|one| !one.is_call(&call));
        (self.here, self.moved) = (Some(channel.room()), None);
        self.waiting = Some(Waiting { friend, channel, video, call, stage: Stage::Answered });
        self.settle(now);
    }

    pub fn came_in(&mut self, room: &str, name: &str, now: i64) {
        if let Some(it) = self.waiting.as_mut().filter(|it| it.stage == Stage::Joining && it.is(room)) {
            (it.call, it.stage) = (hex(&random::<8>()), Stage::Sending);
            let body = json!({"t": "call", "i": it.call.as_str(), "v": it.video, "n": name});
            self.out.push(Do::Send { to: it.friend.clone(), body, rings: true });
        }
        self.settle(now);
    }
    /// Whether the ring is on its way. Where it is not, this device does not wait in the call for nobody.
    pub fn sent(&mut self, reached: bool, now: i64) {
        if let Some(mut it) = self.waiting.take_if(|it| it.stage == Stage::Sending) {
            if reached {
                it.stage = Stage::Ringing(now + FRIEND);
                self.waiting = Some(it);
            } else {
                self.out.extend([Do::Leave(it.channel.room()), Do::Unreached(it.friend)]);
            }
        }
        self.settle(now);
    }
    /// Someone else is in the call this device is in.
    pub fn met(&mut self, room: &str, now: i64) {
        self.waiting.take_if(|it| it.is(room));
        self.group.take_if(|it| it.0 == room);
        self.settle(now);
    }
    /// This device is out of the call, or did not get in.
    pub fn left(&mut self, room: &str, now: i64) {
        if let Some(it) = self.waiting.take_if(|it| it.is(room)).filter(|it| matches!(it.stage, Stage::Sending | Stage::Ringing(_))) {
            self.call_off(&it, Line::Cancelled);
        }
        self.group.take_if(|it| it.0 == room);
        self.here.take_if(|here| here == room);
        self.settle(now);
    }
    /// Another of this person's devices took the call over.
    pub fn moved_away(&mut self, channel: Channel, now: i64) {
        self.moved = Some((channel, now + MOVED));
        self.settle(now);
    }
    pub fn moved_noted(&mut self, now: i64) {
        self.moved = None;
        self.settle(now);
    }
    /// Nobody is in this room any more, so there is no call to bring back.
    pub fn emptied(&mut self, room: &str, now: i64) {
        self.moved.take_if(|it| it.0.room() == room);
        self.settle(now);
    }

    // What came.

    /// `friend`: the friend it is from. `group`: what a group is called that they are both in.
    pub fn received(&mut self, came: &Came, friend: Option<&Friend>, group: impl Fn(&str) -> Option<String>, now: i64) {
        let (from, j) = (came.from, came.body);
        let call = j.get("i").and_then(Json::str).unwrap_or_default();
        match (j.get("t").and_then(Json::str).unwrap_or_default(), friend) {
            ("call", Some(friend)) if !call.is_empty() => self.rung(friend, call, j.get("v") == Some(&Json::Bool(true)), came.at, now),
            ("cancel", _) => {
                let theirs = |ring: &Ring| matches!(&ring.what, What::Friend { call: it, from: by, .. } if it == call && by == from);
                if let Some(at) = self.rings.iter().position(theirs) {
                    let ring = self.rings.remove(at);
                    self.missed(&ring);
                }
            }
            ("decline", _) => {
                if let Some(it) = self.waiting.take_if(|it| it.rings_out() && it.friend == from && it.call == call && !call.is_empty()) {
                    self.out.extend([Do::Note { friend: it.friend, line: Line::Declined, video: it.video }, Do::Leave(it.channel.room())]);
                }
            }
            ("answered", _) if came.mine => self.rings.retain(|ring| !ring.is_call(call)),
            ("ring", _) => {
                let Some((id, name)) = j.get("g").and_then(Json::str).and_then(|id| Some((id, group(id)?))) else { return };
                let ring = Ring { channel: Channel::of_group(id, &name), name: j.get_text("n").unwrap_or_default(), at: now, what: What::Group };
                self.ring(ring);
            }
            ("channel", Some(friend)) => {
                let Some(channel) = Channel::read(j).map(|it| Channel { mine: false, ..it }) else { return };
                self.out.push(Do::Take(channel.clone()));
                self.rings.retain(|ring| ring.what != What::Shared);
                if self.here != Some(channel.room()) && !self.rings.iter().any(|ring| ring.channel.seed == channel.seed) {
                    self.rings.insert(0, Ring { channel, name: friend.name.clone(), at: now, what: What::Shared });
                }
            }
            _ => {}
        }
        self.settle(now);
    }

    fn rung(&mut self, friend: &Friend, call: &str, video: bool, at: i64, now: i64) {
        let note = |line| Do::Note { friend: friend.id.clone(), line, video };
        if friend.apart {
            return self.out.push(note(Line::OtherRelay));
        }
        if now.saturating_sub(at) > FRIEND + LATE {
            return self.out.push(note(Line::Missed));
        }
        let channel = Channel::of_friends(&self.me, &friend.id, &friend.name);
        let what = What::Friend { call: call.into(), from: friend.id.clone(), video };
        self.ring(Ring { channel, name: friend.name.clone(), at: now, what });
    }

    fn ring(&mut self, ring: Ring) {
        if self.here == Some(ring.channel.room()) {
            // Both called at once, or this device is in the group's call: there is nothing to answer.
            if let What::Friend { call, .. } = &ring.what {
                self.answered(call);
            }
            return;
        }
        self.rings.retain(|one| one.channel.seed != ring.channel.seed);
        self.rings.push(ring);
    }

    /// This account's other devices stop ringing, and none of them takes it for missed.
    fn answered(&mut self, call: &str) {
        self.out.push(Do::Mine(json!({"t": "answered", "i": call})));
    }
    fn missed(&mut self, ring: &Ring) {
        if let What::Friend { from, video, .. } = &ring.what {
            self.out.push(Do::Note { friend: from.clone(), line: Line::Missed, video: *video });
        }
    }
    fn call_off(&mut self, it: &Waiting, line: Line) {
        let body = json!({"t": "cancel", "i": it.call.as_str()});
        self.out.extend([Do::Send { to: it.friend.clone(), body, rings: false }, Do::Note { friend: it.friend.clone(), line, video: it.video }]);
    }
    fn keep(&mut self) {
        let one = |it: &Ring| json!({"c": it.channel.json(), "f": it.name.as_str(), "at": it.at});
        self.out.push(Do::Keep(self.offers.iter().map(one).collect::<Vec<_>>().into()));
    }

    /// Says what is different now: what sounds, and what is on the screen.
    fn settle(&mut self, now: i64) {
        let calls = |ring: &Ring| ring.ends().is_some() && now < ring.at + GROUP;
        let ringing_out = |it: &Waiting| matches!(it.stage, Stage::Ringing(until) if now < until);
        let tones = [self.top().is_some_and(calls), self.waiting.as_ref().is_some_and(ringing_out) || self.group.is_some()];
        for (at, tone) in Tone::ALL.iter().enumerate() {
            if tones[at] != self.tones[at] {
                self.out.push(if tones[at] { Do::Loop(*tone) } else { Do::Stop(*tone) });
            }
        }
        self.tones = tones;
        let is = (self.top().cloned(), self.waiting.clone(), self.moved().cloned());
        if is != self.told {
            self.told = is;
            self.out.push(Do::Changed);
        }
    }
}
