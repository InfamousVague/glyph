//! What goes from one device to another: an [`Envelope`], sealed for those who are to open it (sealed.rs) and wrapped so
//! that any route can carry it (packet.rs). [`Packets`] keeps what that takes: this device's short-lived keys and those
//! that others offered (prekeys.rs), and what came before (seen.rs).
//!
//! Which route a packet goes by, who is known and what is sent again is for others to say. They hand over what came and
//! are told what it was.
pub mod envelope;
pub mod packet;
pub mod prekeys;
mod sealed;
mod seen;
#[cfg(test)]
mod tests;

use crate::crypto::sha256;
use crate::files::{hex, unhex};
use crate::json::{Json, Map};
use crate::time::{DAY, MINUTE};
use envelope::{ANSWER, ASK, Envelope};
pub use packet::MOST as PACKET;
use packet::{Form, HEAD, Joiner, Packet, wrap};
use prekeys::{Newer, Opened, Prekeys};
pub use sealed::CALLS as SEALED;
pub(crate) use sealed::{Ends, open_one_way, seal_one_way};
use seen::{Seen, outside};
use std::collections::{HashMap, VecDeque};

/// The name an account or a device goes by, which is written as 32 hex digits.
pub type Name = [u8; 16];

/// How long after a change it is written, once for all that change meanwhile; and after one that says nothing that lasts.
const SOON: i64 = 2_000;
const LATER: i64 = 5 * MINUTE;

/// How far an envelope's date may be from now to say what sort of device there is now.
const OF_NOW: i64 = 5 * MINUTE;
/// How long someone is not asked again to say again what could not be opened.
const ASKED: i64 = 10 * MINUTE;
/// The most this device passes on to the account's others in such a while, so that nobody's junk echoes among them.
const PASSED: i64 = 10 * MINUTE;
const MOST_PASSED: usize = 256 * 1024;
/// How many names of what came lately are held, of any kind.
const LATELY: usize = 2000;

/// Something a route brought, and what the route knows of it.
pub struct Came<'a> {
    pub bytes: &'a [u8],
    /// Who sent it, where the route vouches for that.
    pub from: Option<Name>,
    /// Whether the route carries small packets only, in which nobody offers a prekey.
    pub small: bool,
    /// Whether it may be passed on to the account's other devices: a route to them is up, and it came by none that brought
    /// it to them all.
    pub passes: bool,
}

/// Someone whose key is held.
pub struct Known {
    /// What the two seal with.
    pub key: [u8; 32],
    /// They started over with new keys: nothing under this name is theirs now but a word of the move.
    pub gone: bool,
}

/// What a packet turned out to be.
#[derive(Debug)]
pub struct Taken {
    pub from: Name,
    pub what: What,
    /// A prekey that one of their devices offered with it, newer than what was held of that device.
    pub device: Option<Newer>,
    /// It shows that they have a device of a version from before prekeys, which can't say which it is.
    pub unnamed: bool,
    /// It was sealed for this device, and so opens as new only once.
    pub once: bool,
}

#[derive(Debug)]
pub enum What {
    /// It is sealed for other devices of the account, or to a key this one has no more. `ask` goes back by the way it came,
    /// and `pass` to the account's own name ([`Packets::passed`]).
    Shut { ask: Option<Envelope>, pass: Option<Pass> },
    /// In the clear, from someone no key is held for, or who asks again.
    Greeting(Envelope),
    /// They have a device that could not open something: what they haven't answered goes again.
    Again,
    /// They have the envelope of this id.
    Answered(String),
    /// Something they said. It is answered every time it comes, where it asks for that, since the first answer may be what
    /// was lost; it is handed on only where it is `new`.
    Said { envelope: Envelope, new: bool },
    /// Theirs, but not taken, nor answered: dated too far from now, or from before they started over.
    Dropped,
}

/// A packet for the account's own name.
#[derive(Debug)]
pub struct Pass {
    pub tag: u64,
    pub packet: Vec<u8>,
}

pub struct Packets {
    /// Whose device this is.
    me: Name,
    pub prekeys: Prekeys,
    seen: Seen,
    joiner: Joiner,
    /// What came lately, by its tag: copies of what is not worth keeping come by other routes too.
    lately: VecDeque<u64>,
    asked: HashMap<Name, i64>,
    /// What is on its way to the account's other devices, and since when how many bytes went there.
    passing: Vec<u64>,
    passed: (i64, usize),
}

impl Packets {
    /// From what was kept, all but this device's own keys: those are in the system's store, which may not open yet
    /// ([`Prekeys::unlock`]). Until it does all is sealed the old way, and nothing for devices can be opened.
    pub fn read<'a>(me: Name, device: Name, now: i64, kept: impl Fn(&str) -> &'a str) -> Self {
        Self {
            me,
            prekeys: Prekeys::read(device, &kept),
            seen: Seen::read(now, &kept),
            joiner: Joiner::default(),
            lately: VecDeque::new(),
            asked: HashMap::new(),
            passing: Vec::new(),
            passed: (0, 0),
        }
    }

    /// When what changed is to be written, with [`Packets::save`].
    pub fn save_at(&self) -> Option<i64> {
        self.prekeys.save_at.into_iter().chain(self.seen.save_at).min()
    }

    /// What isn't kept yet, by name, in the order it is to be written.
    pub fn save(&mut self, now: i64) -> Vec<(String, String)> {
        [self.prekeys.save(), self.seen.save(now)].concat()
    }

    /// Forgets everything, for signing out. What was kept is to be written over with nothing, [`prekeys::SECRETS`] too.
    pub fn forget(&mut self) -> Vec<(String, String)> {
        [self.prekeys.forget(), self.seen.forget()].concat()
    }

    /// An envelope sealed for someone, with this device's prekey in it, and where one of their devices can't open that a
    /// second for it: for routes that carry large packets, `room` bytes at most. Before it, [`Prekeys::renew`].
    pub fn seal(&mut self, now: i64, to: &Name, key: &[u8; 32], envelope: &Envelope, room: usize) -> (Vec<u8>, Option<Vec<u8>>) {
        if self.prekeys.locked() {
            return (self.seal_small(now, to, key, envelope), None);
        }
        self.prekeys.forget_quiet(now, &[*to, self.me]);
        let offer = self.prekeys.offer(now, to, &self.me).map(|it| it.write());
        let clear = Envelope { fs: offer, ..envelope.clone() }.write();
        let one_way = self.one_way(now, to);
        let theirs = self.prekeys.devices(now, to);
        let kem = theirs.iter().all(|it| it.kem.is_some())
            && self.prekeys.post_quantum(now, to, &self.me)
            && HEAD + sealed::length(theirs.len(), clear.len()) <= room;
        let readers = theirs.iter().map(|it| it.reader(kem)).collect();
        // An answer or an ask has nothing to keep secret, and has to be read by a device that has lost its keys.
        let plain = [ANSWER, ASK].contains(&envelope.kind.as_str());
        // None too where they have no device that offered a key.
        let packet = if plain { None } else { sealed::packet_seal(&self.me, to, key, &clear, readers, one_way) };
        let Some(packet) = packet else {
            return (self.seal_old(now, to, key, &envelope.id, &clear, one_way), None);
        };
        // Not for a device that can't say which it is: such a copy opens with the lasting keys, and would never end.
        let copy = self.prekeys.needs_old(now, to).then(|| self.seal_old(now, to, key, &envelope.id, &clear, false));
        (wrap(&self.me, Form::Secret, &packet), copy)
    }

    /// The same for a route of small packets: nothing is added to it.
    pub fn seal_small(&mut self, now: i64, to: &Name, key: &[u8; 32], envelope: &Envelope) -> Vec<u8> {
        self.prekeys.forget_quiet(now, &[*to, self.me]);
        let one_way = self.one_way(now, to);
        self.seal_old(now, to, key, &envelope.id, &envelope.write(), one_way)
    }

    /// Whether all their devices read what is sealed one way, and post-quantum packets bound to their keys. Not while this
    /// device's own keys can't be read: that it says so is believed only of what is sealed the older way.
    fn one_way(&self, now: i64, to: &Name) -> bool {
        *to != self.me && !self.prekeys.locked() && self.prekeys.read_new(now, to)
    }

    fn seal_old(&mut self, now: i64, to: &Name, key: &[u8; 32], id: &str, clear: &[u8], one_way: bool) -> Vec<u8> {
        if one_way {
            return wrap(&self.me, Form::Directed, &sealed::seal_one_way(&Ends { from: &self.me, to, pair: key }, clear));
        }
        // It reads the same from either end, so whoever carries it could hand it back as theirs.
        if *to != self.me {
            self.seen.note(&own(&name(to, id)), now, false);
        }
        wrap(&self.me, Form::Shared, &sealed::seal_pair(key, clear))
    }

    /// What came, opened and told apart from what came before. None where it is nothing, or not whole yet.
    pub fn take(&mut self, now: i64, came: &Came, known: impl Fn(&Name) -> Option<Known>) -> Option<Taken> {
        let packet = Packet::read(came.bytes)?;
        let (from, form) = (packet.from, packet.form);
        let peer = known(&from);
        let sender = if form == Form::Passed { self.me } else { from };
        if came.from.is_some_and(|by| by != sender) || peer.is_none() && (form != Form::Clear || from == self.me) {
            return None;
        }
        // Without a key it is in the clear, and none is asked for.
        let (body, opened) = self.open(now, packet, peer.as_ref().map_or(&[], |it| &it.key))?;
        let mut taken = Taken { from, what: What::Dropped, device: None, unnamed: false, once: form.for_devices() };
        let (clear, before) = match opened {
            Opened::Here { clear, before } => (clear, before),
            Opened::Elsewhere => {
                let pass = came.passes.then(|| self.pass(now, &from, form, &body)).flatten();
                taken.what = What::Shut { ask: self.ask(now, from), pass };
                return Some(taken);
            }
            Opened::Bad => return None,
        };
        let envelope = Envelope::read(&clear);
        if form.for_devices() && !before && !envelope.as_ref().is_some_and(Envelope::passing) {
            sooner(&mut self.prekeys.save_at, now + SOON);
        }
        let envelope = envelope?;
        let name = name(&from, &envelope.id);
        if form == Form::Shared && self.seen.had(&own(&name)) {
            return None;
        }
        let kind = envelope.kind.as_str();
        if form == Form::Clear {
            // Only a greeting is taken so. From someone whose key is held, only where the route vouches for them: two who
            // ask each other at once would else both wait for good.
            let greets = kind == "hello" && from != self.me && (peer.is_none() || came.from.is_some());
            taken.what = What::Greeting(envelope);
            return (greets && self.fresh(&name)).then_some(taken);
        }
        taken.device = envelope.fs.as_ref().and_then(|said| self.prekeys.heard(now, &from, said));
        match kind {
            ASK => {
                taken.unnamed = self.fresh(&name) && self.shows_old(now, came, &from, form, &envelope);
                taken.what = What::Again;
            }
            ANSWER => {
                if let Some(id) = envelope.says("i") {
                    taken.what = What::Answered(id.into());
                }
            }
            _ if peer.is_some_and(|it| it.gone) && kind != "moved" => {}
            // One that opens for ever is held to its date, and before it is answered. What nobody wrote does no harm twice,
            // but under the key both ends have it may be this device's own, from longer ago than it remembers.
            _ if !form.for_devices() && (form == Form::Shared || !envelope.nobody_wrote()) && outside(envelope.at, now) => {}
            _ => {
                let new = !before && self.fresh(&name) && (envelope.nobody_wrote() || self.seen.note(&name, now, envelope.passing()));
                taken.unnamed = new && self.shows_old(now, came, &from, form, &envelope);
                taken.what = What::Said { envelope, new };
            }
        }
        Some(taken)
    }

    /// Forgets that the envelope came which was just taken, `once`: see [`Taken`]. Nobody here can do anything with it yet,
    /// and it is to be new when it comes again.
    pub fn untake(&mut self, from: &Name, envelope: &Envelope, once: bool) {
        let tag = tag(name(from, &envelope.id).as_bytes());
        self.lately.pop_back_if(|it| *it == tag);
        // A typing notice and the like made no durable entry. Leave any older message of that name alone.
        if !envelope.nobody_wrote() {
            self.seen.unnote(tag);
        }
        if once {
            self.prekeys.unnote();
        }
    }

    /// Remembers one that was forgotten so: it is taken now.
    pub fn take_after_all(&mut self, now: i64, from: &Name, envelope: &Envelope) {
        let name = name(from, &envelope.id);
        self.fresh(&name);
        if !envelope.nobody_wrote() {
            self.seen.note(&name, now, envelope.passing());
        }
    }

    /// What is in a packet, whole or the last piece of one, and its body. Of the ways its pieces go together the one that
    /// opens, or else the first.
    fn open(&mut self, now: i64, packet: Packet, pair: &[u8]) -> Option<(Vec<u8>, Opened)> {
        let Packet { from, form, body, piece } = packet;
        let (me, prekeys) = (&self.me, &mut self.prekeys);
        let mut open = |body: &[u8]| {
            let ends = Ends { from: &from, to: me, pair };
            let clear = match form {
                Form::Clear => Some(body.to_vec()),
                Form::Shared => sealed::open_pair(pair, body),
                Form::Directed => sealed::open_one_way(&ends, body),
                Form::Secret | Form::Passed => return prekeys.open(now, &ends, body),
            };
            clear.map_or(Opened::Bad, |clear| Opened::Here { clear, before: false })
        };
        let Some(piece) = piece else {
            let opened = open(&body);
            return Some((body, opened));
        };
        let mut it = None;
        let mut done = false;
        for whole in self.joiner.join(now, from, form, piece, body) {
            let opened = open(&whole);
            done = matches!(opened, Opened::Here { .. });
            if done || it.is_none() {
                it = Some((whole, opened));
            }
            if done {
                break;
            }
        }
        // While this device's keys can't be read nothing says which it is, and the same pieces must not be passed over later.
        if done || it.is_some() && form.for_devices() && self.prekeys.locked() {
            self.joiner.done(&from, piece.of);
        }
        it
    }

    /// Whether this name is new, of those that came lately.
    fn fresh(&mut self, name: &str) -> bool {
        let tag = tag(name.as_bytes());
        let new = !self.lately.contains(&tag);
        if new {
            push(&mut self.lately, tag, LATELY);
        }
        new
    }

    /// Notes that they have a device without prekeys, where something sealed the old way that offers none shows it. Whether
    /// it is one that can't say which it is. Only something new and of now shows it, not what someone sends again.
    fn shows_old(&mut self, now: i64, came: &Came, from: &Name, form: Form, envelope: &Envelope) -> bool {
        let of_now = (-OF_NOW..=OF_NOW).contains(&now.saturating_sub(envelope.at));
        if form != Form::Shared || envelope.fs.is_some() || came.small || !of_now || self.prekeys.locked() {
            return false;
        }
        let says = envelope.kind == ASK && envelope.body.get("nofs").is_some_and(Json::is_one);
        let device = envelope.says("d").filter(|_| says).and_then(digits);
        self.prekeys.saw_old(now, from, device);
        device.is_none()
    }

    /// Asks someone to say again what could not be opened, sealed for this device's prekey, which goes with it. While that
    /// can't be read it says so, and which device this is: they then seal the old way for it too.
    fn ask(&mut self, now: i64, from: Name) -> Option<Envelope> {
        if self.asked.get(&from).is_some_and(|at| now - at < ASKED) {
            return None;
        }
        self.asked.insert(from, now);
        let mut body = Map::default();
        if self.prekeys.locked() {
            body.set("d", hex(&self.prekeys.device));
            body.set("nofs", 1);
        }
        Some(Envelope::new(ASK, body, now))
    }

    /// A packet that is for other devices of the account, to be passed on to them as it is: once each, and one that another
    /// device passed on never, but where it is this one's come back.
    fn pass(&mut self, now: i64, from: &Name, form: Form, body: &[u8]) -> Option<Pass> {
        let outside = sealed::packet_outside(body)?;
        if outside.entries.iter().all(|it| it.device == self.prekeys.device) {
            return None;
        }
        let tag = tag(body);
        if form == Form::Passed && !self.prekeys.pass_again(now, tag) {
            return None;
        }
        if now - self.passed.0 > PASSED {
            self.passed = (now, 0);
        }
        let new = form == Form::Passed || !self.prekeys.was_passed(tag) && !self.passing.contains(&tag);
        if !new || self.passed.1 + body.len() > MOST_PASSED {
            return None;
        }
        self.passed.1 += body.len();
        self.passing.push(tag);
        Some(Pass { tag, packet: wrap(from, Form::Passed, body) })
    }

    /// Whether a route took what was to be passed on. Where none did, a copy that comes another way is passed on after all.
    pub fn passed(&mut self, now: i64, tag: u64, went: bool) {
        self.passing.retain(|it| *it != tag);
        if went {
            self.prekeys.mark_passed(now, tag);
        }
    }
}

/// What an envelope is remembered under.
fn name(from: &Name, id: &str) -> String {
    format!("{}:{id}", hex(from))
}

/// What this device sealed is remembered under a name that nothing that comes has.
fn own(name: &str) -> String {
    format!("mine:{name}")
}

fn tag(bytes: &[u8]) -> u64 {
    u64::from_be_bytes(sha256(bytes)[..8].try_into().expect("32 bytes"))
}

/// What so many bytes are written as, in small hex digits and no other way.
pub fn digits<const N: usize>(text: &str) -> Option<[u8; N]> {
    let bytes: [u8; N] = unhex(text)?.try_into().ok()?;
    (hex(&bytes) == text).then_some(bytes)
}

/// Adds one at the end of a list that lets go of its first where it holds more than `most`.
fn push<T>(all: &mut VecDeque<T>, one: T, most: usize) {
    all.push_back(one);
    if all.len() > most {
        all.pop_front();
    }
}

fn sooner(at: &mut Option<i64>, then: i64) {
    *at = Some(at.map_or(then, |at| at.min(then)));
}
