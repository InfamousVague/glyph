//! The short-lived keys that packets are sealed to: this device's own, and those that other devices offered.
//!
//! A device makes a new one every six hours, when something is to be sent, and deletes each after thirty-eight days: seven
//! in which others may seal to it, thirty that a relay may keep what they sealed, and one more. It offers the newest in
//! every envelope, so no server has to know of it. The private halves are kept in the system's own store and nowhere else.
use super::sealed::{Ends, Keys, Reader, open, packet_outside};
use super::{LATER, Name, SOON, digits, push, sooner, tag};
use crate::crypto::kem::kem_fits;
use crate::crypto::p256::{new_secret, public_point};
use crate::crypto::random;
use crate::files::{hex, unhex};
use crate::json;
use crate::json::{Json, Map};
use crate::text::base64;
use crate::time::{DAY, HOUR};
use std::collections::VecDeque;
use zeroize::Zeroizing;

/// What this device's own keys are kept under, in the system's store.
pub const SECRETS: &str = "fs_prekeys";
const PEERS: &str = "fs_peers";
const SEEN: &str = "fs_seen";
/// The newest of [`SEEN`] that it hasn't got yet, as the envelopes' list has its short one (seen.rs).
const TAIL: &str = "seen_env_tail_fs";
const OLD: &str = "fs_old";
const PASSED: &str = "fs_passed";

/// How often a new one is made, how long others seal to one, and how long its private half is kept.
const NEW_AFTER: i64 = 6 * HOUR;
const USED: i64 = 7 * DAY;
const KEPT: i64 = 38 * DAY;
/// How long a device restored from another's backup says whose place it took.
const REPLACED: i64 = 30 * DAY;
/// How long someone is taken to have a device that can't be sealed to so.
const OLD_FOR: i64 = 7 * DAY;
/// The most devices of one account.
const MOST_DEVICES: usize = 8;
const MOST_SEEN: usize = 5000;
const MOST_TAIL: usize = 256;
const MOST_PASSED: usize = 1000;
/// How many times one packet is put on the account's own name.
const MOST_TRIES: i64 = 3;
/// What this version reads of the forms that older ones drop: a seal for one direction, and a post-quantum packet bound to
/// its reader's keys.
const READS: i64 = 2;

/// A key's own name, which is written as 8 hex digits.
type KeyName = [u8; 4];

/// The devices of an account that can't be sealed to so, none for one that can't say which it is, and when each was seen.
type OldDevices = Vec<(Option<Name>, i64)>;

/// One of this device's own.
#[derive(Clone)]
struct Prekey {
    name: KeyName,
    made: i64,
    keys: Keys,
}

impl Prekey {
    fn read(it: &Json) -> Option<Self> {
        let part = |key: &str| unhex(it.get(key)?.str()?).map(Zeroizing::new);
        // One from before post-quantum has no seed.
        let seed = part("q").filter(|seed| seed.len() == 64);
        let keys = Keys::of(&part("s")?, seed.as_ref().map(|seed| &seed[..]))?;
        Some(Self { name: digits(it.get("i")?.str()?)?, made: it.get("m")?.int()?, keys })
    }

    fn write(&self) -> Json {
        let mut it = json!({"i": hex(&self.name), "s": hex(&self.keys.own.to_bytes()), "m": self.made});
        if let (Json::Map(it), Some(seed)) = (&mut it, &self.keys.seed) {
            it.set("q", hex(&seed[..]));
        }
        it
    }

    fn is_past(&self, now: i64) -> bool {
        now.saturating_sub(self.made) >= KEPT
    }
}

/// The one to offer. Not one from more than a day ahead, made before the clock was set back: nobody takes it.
fn newest(all: &[Prekey], now: i64) -> Option<&Prekey> {
    all.iter().filter(|it| it.made <= now + DAY).reduce(|a, b| if b.made > a.made { b } else { a })
}

/// Whether one is to be made or to be deleted.
fn due(all: &[Prekey], now: i64) -> bool {
    let good = newest(all, now).is_some_and(|it| now.saturating_sub(it.made) < NEW_AFTER && it.keys.seed.is_some());
    !good || all.iter().any(|it| it.is_past(now))
}

/// A device's key as it offers it, with what else it says of itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Bundle {
    pub device: Name,
    prekey: KeyName,
    key: [u8; 33],
    pub made: i64,
    /// Its ML-KEM key.
    pub kem: Option<Vec<u8>>,
    /// The keys of the other side's devices whose ML-KEM halves it holds.
    holds: Vec<KeyName>,
    /// Whether it is set to use post-quantum packets.
    pub wants: bool,
    /// The device of the same account whose place it says it took.
    replaces: Option<Name>,
    reads: i64,
}

impl Bundle {
    /// None for what is no key. What is said beside it is each left out by itself where it doesn't fit.
    fn read(it: &Map) -> Option<Self> {
        let device = digits(it.get("d")?.str()?)?;
        let holds = it.get("h").and_then(Json::list).unwrap_or_default();
        Some(Self {
            device,
            prekey: digits(it.get("p")?.str()?)?,
            key: base64::exactly(it.get("k")?.str()?).filter(|key: &[u8; 33]| matches!(key[0], 2 | 3))?,
            made: it.get("m")?.int()?,
            kem: it.get("q").and_then(Json::str).and_then(base64::decode).filter(|kem| kem_fits(kem)),
            holds: names(holds.iter().take(2 * MOST_DEVICES).filter_map(|name| digits(name.str()?))),
            wants: it.get("w").is_some_and(Json::is_one),
            replaces: it.get("r").and_then(Json::str).and_then(digits).filter(|it| *it != device),
            reads: it.get("v").and_then(Json::int).filter(|it| (1..1000).contains(it)).unwrap_or(0),
        })
    }

    pub fn write(&self) -> Map {
        let mut it = Map::default();
        it.set("d", hex(&self.device));
        it.set("p", hex(&self.prekey));
        it.set("k", base64::encode(&self.key));
        it.set("m", self.made);
        if let Some(kem) = &self.kem {
            it.set("q", base64::encode(kem));
        }
        if !self.holds.is_empty() {
            it.set("h", self.holds.iter().map(|name| hex(name)).collect::<Vec<_>>());
        }
        if self.wants {
            it.set("w", 1);
        }
        if let Some(replaces) = &self.replaces {
            it.set("r", hex(replaces));
        }
        if self.reads > 0 {
            it.set("v", self.reads);
        }
        it
    }

    pub fn reader(&self, kem: bool) -> Reader<'_> {
        Reader { device: &self.device, prekey: &self.prekey, key: &self.key, kem: self.kem.as_deref().filter(|_| kem) }
    }
}

/// Each once, in order.
fn names(all: impl Iterator<Item = KeyName>) -> Vec<KeyName> {
    let mut all: Vec<_> = all.collect();
    all.sort_unstable();
    all.dedup();
    all
}

/// A device that offered a key newer than what was held of it.
#[derive(Debug, PartialEq)]
pub struct Newer {
    pub device: Name,
    /// The device it says it took the place of. Only a claim.
    pub replaces: Option<Name>,
    /// Whether they had, of late, a device that couldn't say which it was. It may be this one, updated.
    pub unnamed_old: bool,
}

/// What became of a packet for devices.
pub enum Opened {
    /// What was said in it, and whether this packet came before.
    Here { clear: Vec<u8>, before: bool },
    /// It is for other devices, or for a key that this one has no more, or can't read yet.
    Elsewhere,
    /// Changed on the way, cut short, or not from whom it says.
    Bad,
}

pub struct Prekeys {
    pub device: Name,
    /// None until the system's store could be read.
    mine: Option<Vec<Prekey>>,
    /// The same as it is being written there.
    next: Option<Vec<Prekey>>,
    /// Whether this device is set to use post-quantum packets.
    pub wants_pq: bool,
    /// The device whose place this one took, restored from its backup, and when.
    pub replaced: Option<(Name, i64)>,
    /// What others' devices offered, by account.
    peers: Vec<(Name, Vec<Bundle>)>,
    old: Vec<(Name, OldDevices)>,
    /// The packets that came, each by the tag of the key made for it, and to which of this device's keys it was sealed.
    seen: VecDeque<(u64, KeyName)>,
    /// How many of these, the last ones, only the short list has, and that list as it is kept.
    left: usize,
    tail: String,
    /// The packets passed on to the account's other devices, and how often.
    passed: VecDeque<(u64, i64)>,
    /// Which lists are to be written whole.
    write_seen: bool,
    write_peers: bool,
    write_old: bool,
    write_passed: bool,
    pub save_at: Option<i64>,
}

/// What is held for an account, which is given a place where it has none. The order is the one they are written in.
fn of<'a, T: Default>(all: &'a mut Vec<(Name, T)>, who: &Name) -> &'a mut T {
    let at = all.iter().position(|(name, _)| name == who).unwrap_or_else(|| {
        all.push((*who, T::default()));
        all.len() - 1
    });
    &mut all[at].1
}

/// A map that is kept, as its names and what each has.
fn entries(text: &str) -> Vec<(String, Json)> {
    Json::read(text).map(Json::into_map).unwrap_or_default().0
}

fn seen_list(text: &str) -> Vec<(u64, KeyName)> {
    let one = |it: &Json| if let [tag, key] = it.list()? { Some((u64::from_be_bytes(digits(tag.str()?)?), digits(key.str()?)?)) } else { None };
    Json::read(text).iter().filter_map(Json::list).flatten().filter_map(one).collect()
}

fn seen_text<'a>(all: impl Iterator<Item = &'a (u64, KeyName)>) -> String {
    Json::from(all.map(|(tag, key)| vec![format!("{tag:016x}"), hex(key)]).collect::<Vec<_>>()).to_string()
}

impl Prekeys {
    pub fn read<'a>(device: Name, kept: impl Fn(&str) -> &'a str) -> Self {
        let mut peers = Vec::new();
        for (who, devices) in entries(kept(PEERS)) {
            let devices: Vec<_> = devices.members().iter().filter_map(|(_, it)| Bundle::read(it.map()?)).filter(|it| it.device != device).collect();
            peers.extend(digits(&who).filter(|_| !devices.is_empty()).map(|who| (who, devices)));
        }
        let mut old = Vec::new();
        for (who, devices) in entries(kept(OLD)) {
            let devices = match devices {
                // As it was kept before devices said which they are.
                Json::Int(at) => vec![(None, at)],
                Json::Map(it) => {
                    let of = |(name, at): &(String, Json)| Some((if name.is_empty() { None } else { Some(digits(name)?) }, at.int()?));
                    it.0.iter().filter_map(of).collect()
                }
                _ => continue,
            };
            old.extend(digits(&who).map(|who| (who, devices)));
        }
        let passed = match Json::read(kept(PASSED)) {
            // As it was kept before the tries were counted.
            Some(Json::List(all)) => all.iter().filter_map(|tag| Some((digits(tag.str()?)?, 1))).collect(),
            Some(Json::Map(all)) => all.0.iter().filter_map(|(tag, tries)| Some((digits(tag)?, tries.int()?))).collect(),
            _ => VecDeque::new(),
        };
        Self {
            device,
            mine: None,
            next: None,
            wants_pq: false,
            replaced: None,
            peers,
            old,
            seen: seen_list(kept(SEEN)).into(),
            left: 0,
            tail: kept(TAIL).into(),
            passed: passed.into_iter().map(|(tag, tries)| (u64::from_be_bytes(tag), tries)).collect(),
            write_seen: false,
            write_peers: false,
            write_old: false,
            write_passed: false,
            save_at: None,
        }
    }

    pub fn locked(&self) -> bool {
        self.mine.is_none()
    }

    /// Takes this device's own keys, once, as the system's store has them under [`SECRETS`], empty where it has none.
    /// Never where it could not be read: new ones would then be written over them.
    pub fn unlock(&mut self, secrets: &str) {
        let mine: Vec<_> = Json::read(secrets).iter().filter_map(Json::list).flatten().filter_map(Prekey::read).collect();
        // The short list goes after the rest, as they came. What was sealed to a key since deleted opens no more, and
        // would push out one that counts.
        for (tag, key) in seen_list(&self.tail) {
            if mine.iter().any(|it| it.name == key) {
                self.seen.retain(|it| it.0 != tag);
                self.note(tag, key);
            }
        }
        self.mine = Some(mine);
    }

    /// This device's own keys as they are to be kept from now on, where a new one is due or an old one is to go. It is
    /// asked before anything is sent. They are used, and the old forgotten, only when the store has them
    /// ([`Prekeys::renewed`]): until then this gives the same again.
    pub fn renew(&mut self, now: i64) -> Option<String> {
        let mine = self.mine.as_ref()?;
        if self.next.as_ref().is_none_or(|next| due(next, now)) {
            if !due(mine, now) {
                return None;
            }
            let mut next: Vec<_> = mine.iter().filter(|it| !it.is_past(now)).cloned().collect();
            let last = newest(&next, now).filter(|it| now.saturating_sub(it.made) < NEW_AFTER).map(|it| it.name);
            match next.iter_mut().find(|it| Some(it.name) == last) {
                // One from before post-quantum is given its other half.
                Some(it) if it.keys.seed.is_none() => it.keys = Keys::new(it.keys.own.clone()),
                Some(_) => {}
                None => {
                    let mut name = random();
                    while next.iter().any(|it| it.name == name) {
                        name = random();
                    }
                    next.push(Prekey { name, made: now, keys: Keys::new(new_secret()) });
                }
            }
            self.next = Some(next);
        }
        let next = self.next.iter().flatten().map(Prekey::write).collect::<Vec<_>>();
        Some(Json::List(next).to_string())
    }

    /// The store has what [`Prekeys::renew`] gave.
    pub fn renewed(&mut self, now: i64) {
        let Some(next) = self.next.take() else { return };
        let held = |all: &[Prekey], key: KeyName| all.iter().any(|it| it.name == key);
        let had = self.mine.replace(next.clone()).unwrap_or_default();
        let before = self.seen.len();
        self.seen.retain(|(_, key)| held(&next, *key) || !held(&had, *key));
        if self.seen.len() < before {
            self.write_seen = true;
            sooner(&mut self.save_at, now + SOON);
        }
    }

    /// What this device offers someone: its newest key, and where post-quantum is used with them its ML-KEM key, until
    /// each of their devices said that it holds it, and which of theirs it holds.
    pub fn offer(&self, now: i64, to: &Name, me: &Name) -> Option<Bundle> {
        let newest = newest(self.mine.as_ref()?, now)?;
        let mut offer = Bundle {
            device: self.device,
            prekey: newest.name,
            key: newest.keys.key().try_into().ok()?,
            made: newest.made,
            kem: None,
            holds: Vec::new(),
            wants: false,
            replaces: self.replaced.filter(|(_, at)| now.saturating_sub(*at) < REPLACED).map(|(name, _)| name),
            reads: READS,
        };
        if self.post_quantum(now, to, me) {
            let theirs = self.devices(now, to);
            let held = !theirs.is_empty() && theirs.iter().all(|it| it.holds.contains(&newest.name));
            offer.kem = newest.keys.kem().filter(|_| !held).map(<[u8]>::to_vec);
            offer.holds = names(theirs.iter().filter(|it| it.kem.is_some()).map(|it| it.prekey));
            offer.wants = self.wants_pq;
        }
        Some(offer)
    }

    /// The devices of theirs that a packet is sealed for, in order.
    pub fn devices(&self, now: i64, who: &Name) -> Vec<&Bundle> {
        let all = self.peers.iter().filter(|(name, _)| name == who).flat_map(|(_, devices)| devices);
        let mut all: Vec<_> = all.filter(|it| now.saturating_sub(it.made) < USED).collect();
        all.sort_by_key(|it| it.device);
        all
    }

    /// Lets go of the devices of these accounts that offered nothing for as long as a key is sealed to.
    pub fn forget_quiet(&mut self, now: i64, of: &[Name]) {
        for (_, devices) in self.peers.iter_mut().filter(|(who, _)| of.contains(who)) {
            let before = devices.len();
            devices.retain(|it| now.saturating_sub(it.made) < USED);
            if devices.len() < before {
                self.write_peers = true;
                sooner(&mut self.save_at, now + SOON);
            }
        }
        self.peers.retain(|(_, devices)| !devices.is_empty());
    }

    /// Whether post-quantum packets are used with them: where this device is set to it, or one of theirs, or another of
    /// this account's.
    pub fn post_quantum(&self, now: i64, with: &Name, me: &Name) -> bool {
        let wants = |who| self.devices(now, who).iter().any(|it| it.wants);
        self.wants_pq || wants(with) || wants(me)
    }

    /// Whether all their devices read what older versions drop.
    pub fn read_new(&self, now: i64, who: &Name) -> bool {
        let theirs = self.devices(now, who);
        !theirs.is_empty() && theirs.iter().all(|it| it.reads >= READS) && !self.needs_old(now, who)
    }

    /// Whether a device of theirs said of late that it can't open what is sealed for devices, and which it is.
    pub fn needs_old(&self, now: i64, who: &Name) -> bool {
        let mut all = self.old.iter().filter(|(name, _)| name == who).flat_map(|(_, devices)| devices);
        all.any(|(device, at)| device.is_some() && now.saturating_sub(*at) < OLD_FOR)
    }

    /// Takes a key that a device of theirs offered, in an envelope only they could have sealed.
    pub fn heard(&mut self, now: i64, who: &Name, said: &Map) -> Option<Newer> {
        let said = Bundle::read(said).filter(|it| it.device != self.device)?;
        let mut unnamed_old = false;
        if let Some((_, old)) = self.old.iter_mut().find(|(name, _)| name == who) {
            unnamed_old = old.iter().any(|(device, at)| device.is_none() && now.saturating_sub(*at) < OLD_FOR);
            // It can be sealed to now.
            let before = old.len();
            old.retain(|(device, _)| *device != Some(said.device));
            if old.len() < before {
                self.old.retain(|(_, devices)| !devices.is_empty());
                self.write_old = true;
                sooner(&mut self.save_at, now + SOON);
            }
        }
        // By a clock so far ahead it would be sealed to for longer than it is kept.
        if said.made > now + DAY {
            return None;
        }
        let devices = of(&mut self.peers, who);
        let at = devices.iter().position(|it| it.device == said.device);
        if let Some(had) = at.map(|at| &mut devices[at]) {
            if (had.made, had.prekey) == (said.made, said.prekey) {
                // Said again, with other words beside it. Its ML-KEM key is said only until it is held. What it reads
                // never goes down: that is an earlier offer, sent again by whoever carried it.
                let (kem, reads) = (said.kem.or_else(|| had.kem.clone()), said.reads.max(had.reads));
                let now_said = Bundle { kem, holds: said.holds, wants: said.wants, reads, ..had.clone() };
                if *had != now_said {
                    *had = now_said;
                    self.write_peers = true;
                    sooner(&mut self.save_at, now + SOON);
                }
                return None;
            }
            if had.made >= said.made {
                return None;
            }
        }
        // Looked at once, as it comes: nothing could be sealed to one that is no point on the curve.
        public_point(&said.key)?;
        let newer = Newer { device: said.device, replaces: said.replaces, unnamed_old };
        match at {
            Some(at) => devices[at] = said,
            None => devices.push(said),
        }
        if devices.len() > MOST_DEVICES {
            drop_oldest(devices, |it| it.made);
        }
        self.write_peers = true;
        sooner(&mut self.save_at, now + SOON);
        Some(newer)
    }

    /// They have a device that can't be sealed to so, which said which it is, or couldn't.
    pub fn saw_old(&mut self, now: i64, who: &Name, device: Option<Name>) {
        let devices = of(&mut self.old, who);
        devices.retain(|(_, at)| now.saturating_sub(*at) < OLD_FOR);
        let mut before = 0;
        match devices.iter_mut().find(|(name, _)| *name == device) {
            Some((_, at)) => before = std::mem::replace(at, now),
            None => devices.push((device, now)),
        }
        if devices.len() > MOST_DEVICES {
            drop_oldest(devices, |(_, at)| *at);
        }
        // It is a matter of days, so it needn't be written each time.
        if now.saturating_sub(before) > HOUR {
            self.write_old = true;
            sooner(&mut self.save_at, now + SOON);
        }
    }

    /// Opens a packet for devices with this one's key, and remembers that it came.
    pub fn open(&mut self, now: i64, ends: &Ends, packet: &[u8]) -> Opened {
        let Some(mine) = &self.mine else { return Opened::Elsewhere };
        let Some(outside) = packet_outside(packet) else { return Opened::Bad };
        let named = outside.entries.iter().find(|it| it.device == self.device);
        let Some(own) = named.and_then(|named| mine.iter().find(|it| it.name == named.prekey && !it.is_past(now))) else {
            return Opened::Elsewhere;
        };
        let Some(clear) = open(ends, packet, &self.device, &own.keys) else { return Opened::Bad };
        let (tag, key) = (tag(outside.once), own.name);
        let before = self.seen.iter().any(|it| it.0 == tag);
        if !before {
            self.note(tag, key);
            sooner(&mut self.save_at, now + LATER);
        }
        Opened::Here { clear, before }
    }

    fn note(&mut self, tag: u64, key: KeyName) {
        push(&mut self.seen, (tag, key), MOST_SEEN);
        self.left += 1;
    }

    /// Takes back the last packet that was opened: it is to be new when it comes again.
    pub fn unnote(&mut self) {
        self.seen.pop_back();
        self.left -= 1;
    }

    pub fn was_passed(&self, tag: u64) -> bool {
        self.passed.iter().any(|it| it.0 == tag)
    }

    pub fn mark_passed(&mut self, now: i64, tag: u64) {
        if !self.was_passed(tag) {
            push(&mut self.passed, (tag, 1), MOST_PASSED);
            self.write_passed = true;
            sooner(&mut self.save_at, now + SOON);
        }
    }

    /// Whether a packet that came back is one this device passed on, and may be once more; that is counted.
    pub fn pass_again(&mut self, now: i64, tag: u64) -> bool {
        let Some((_, tries)) = self.passed.iter_mut().find(|it| it.0 == tag).filter(|it| it.1 < MOST_TRIES) else { return false };
        *tries += 1;
        self.write_passed = true;
        sooner(&mut self.save_at, now + SOON);
        true
    }

    /// What isn't kept yet, by name, in the order it is to be written.
    pub fn save(&mut self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        if self.save_at.take().is_none() {
            return out;
        }
        let mut keep = |name: &str, text: String| out.push((name.to_owned(), text));
        // While the keys can't be read the short list isn't taken in, and nothing is added to it.
        if self.mine.is_some() {
            if self.write_seen || self.left > MOST_TAIL {
                self.left = 0;
                keep(SEEN, seen_text(self.seen.iter()));
            }
            let left = self.seen.iter().skip(self.seen.len().saturating_sub(self.left));
            let tail = if self.left == 0 { String::new() } else { seen_text(left) };
            if tail != self.tail {
                self.tail.clone_from(&tail);
                keep(TAIL, tail);
            }
        }
        if self.write_passed {
            let all = self.passed.iter().map(|(tag, tries)| (format!("{tag:016x}"), Json::from(*tries)));
            keep(PASSED, Json::Map(Map(all.collect())).to_string());
        }
        if self.write_peers {
            let devices = |all: &[Bundle]| Json::Map(Map(all.iter().map(|it| (hex(&it.device), it.write().into())).collect()));
            keep(PEERS, Json::Map(Map(self.peers.iter().map(|(who, all)| (hex(who), devices(all))).collect())).to_string());
        }
        if self.write_old {
            let name = |device: &Option<Name>| device.map(|it| hex(&it)).unwrap_or_default();
            let devices = |all: &OldDevices| Json::Map(Map(all.iter().map(|(device, at)| (name(device), Json::from(*at))).collect()));
            keep(OLD, Json::Map(Map(self.old.iter().map(|(who, all)| (hex(who), devices(all))).collect())).to_string());
        }
        (self.write_seen, self.write_passed, self.write_peers, self.write_old) = (false, false, false, false);
        out
    }

    /// Forgets everything, this device's own keys too.
    pub fn forget(&mut self) -> Vec<(String, String)> {
        *self = Self::read(self.device, |_| "");
        [PEERS, SEEN, TAIL, OLD, PASSED].map(|name| (name.into(), String::new())).into()
    }
}

fn drop_oldest<T>(all: &mut Vec<T>, at: impl Fn(&T) -> i64) {
    if let Some((oldest, _)) = all.iter().enumerate().min_by_key(|(_, it)| at(it)) {
        all.remove(oldest);
    }
}
