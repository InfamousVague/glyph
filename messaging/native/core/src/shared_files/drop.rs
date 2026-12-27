//! Something handed from one device straight to another: words, files kept elsewhere, or a place on the map. Whoever is to
//! have it first gives a fresh key, and only then does anything leave the sender, sealed for that one device. An exchange
//! lasts fifteen seconds and nothing of it is written down.
//!
//! Whoever runs this asks before every call, and again before it does what was queued, whether the app is locked, whether the
//! friend is verified, and, for this account's own packets, whether the device is one of its own. [`Drop::close`] ends all of
//! it as soon as one of them isn't so.
use crate::crypto::p256::{conversation_key, new_key, public_key};
use crate::crypto::{BOUND, derive, random, seal, unseal};
use crate::files::hex;
use crate::files::is_hex;
use crate::json;
use crate::json::{Json, Map};
use crate::signed::FileCard;
use crate::spaces::file::File;
use crate::text::base64;
use std::collections::{HashMap, VecDeque};

const LASTS: i64 = 15_000;
/// How far another device's clock may be ahead.
const AHEAD: i64 = 5_000;
const SESSIONS_MOST: usize = 32;
const SEEN_MOST: usize = 256;
/// How many of the devices of one person may take what they were offered.
const TAKERS_MOST: usize = 16;
pub(super) const TEXT_MOST: usize = 16_384;
pub(super) const FILE_MOST: i64 = 512 << 20;
/// The most of what is sealed, and of a sealed box in base64.
const CLEAR_MOST: usize = 32_000;
const BOX_MOST: usize = 43_000;

/// A place on the map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pin {
    pub lat: f64,
    pub lon: f64,
    /// Only which kilometre or so it is in: two digits after the point.
    pub area: bool,
}

impl Pin {
    pub fn new(lat: f64, lon: f64, area: bool) -> Option<Self> {
        // Dart rounded to an integer before dividing, including for -0.004.
        let round = |it: f64| if area { (it * 100.0).round() as i64 as f64 / 100.0 } else { it };
        (lat.abs() <= 90.0 && lon.abs() <= 180.0).then(|| Self { lat: round(lat), lon: round(lon), area })
    }

    /// None for anything with more in it, or for an area that says more than one does.
    pub fn read(j: &Json) -> Option<Self> {
        let (lat, lon) = (j.get("lat")?.real()?, j.get("lon")?.real()?);
        let it = Self::new(lat, lon, j.get("area")?.bool()?)?;
        (j.map()?.0.len() == 3 && it.lat == lat && it.lon == lon).then_some(it)
    }

    pub fn write(&self) -> Json {
        json!({"lat": self.lat, "lon": self.lon, "area": self.area})
    }
}

/// Whether this may be handed over: a place, or else some words or some files.
pub(super) fn fits(body: &Json, location: bool) -> bool {
    if location {
        return Pin::read(body).is_some();
    }
    if body.map().is_none_or(|it| it.0.len() != 1) {
        return false;
    }
    if let Some(words) = body.get("text").and_then(Json::text) {
        return (1..=TEXT_MOST).contains(&words.len());
    }
    let is_whole = |file: &Json| File::read(file).is_some_and(|it| !it.sha.is_empty() && it.size <= FILE_MOST);
    body.get("files").and_then(FileCard::from_json).is_some_and(|it| it.files.iter().all(is_whole))
}

/// What is to be done, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Send this to all of someone's devices, sealed as anything to them is. Where an offer can't be, [`Drop::unsent`].
    Send { peer: String, packet: Json },
    /// Another device of this account asks for what is on the clipboard: for [`Drop::clipboard`], with the text only where the
    /// person has just let it be asked for.
    Clipboard(Ask),
    Arrived {
        peer: String,
        body: Json,
        /// Whether it was asked for here.
        pulled: bool,
    },
    /// Whether an offer was taken. Others of the same person may still take it after the first.
    Over { id: String, taken: bool },
}

/// Who asks for the clipboard, and the fresh key it is to be sealed for.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    peer: String,
    device: String,
    id: String,
    pub(super) until: i64,
    key: String,
}

struct Session {
    peer: String,
    until: i64,
    /// What is offered; none for what is awaited.
    body: Option<Json>,
    pull: bool,
    key: Vec<u8>,
    /// What each device that took it is to say, to be believed that it did.
    receipts: HashMap<String, String>,
    taken: bool,
}

impl Session {
    fn new(peer: &str, until: i64, body: Option<Json>, pull: bool) -> Self {
        Self { peer: peer.into(), until, body, pull, key: new_key(), receipts: HashMap::new(), taken: false }
    }

    fn public(&self) -> String {
        base64::encode(&public_key(&self.key).unwrap_or_default())
    }
}

pub struct Drop {
    /// The account's name and this device's, 32 hex digits each.
    account: String,
    device: String,
    /// Whether this hands over places, and nothing else.
    location: bool,
    /// What was offered here by its id, and what is coming by who offers it as well.
    sessions: HashMap<String, Session>,
    /// What was heard of already, each until its time is over.
    seen: HashMap<String, i64>,
    out: Vec<Do>,
}

pub(super) fn incoming(peer: &str, device: &str, id: &str) -> String {
    format!("{peer}/{device}/{id}")
}

pub(super) fn new_id() -> String {
    hex(&random::<16>())
}

impl Drop {
    pub fn new(account: &str, device: &str, location: bool) -> Self {
        Self { account: account.into(), device: device.into(), location, sessions: HashMap::new(), seen: HashMap::new(), out: Vec::new() }
    }

    #[cfg(test)]
    pub fn known_key(&mut self, key: &[u8]) {
        self.sessions.values_mut().for_each(|it| it.key = key.into());
    }

    pub fn todo(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.out)
    }

    /// When it wants to be woken ([`Drop::pass`]).
    pub fn wake(&self) -> Option<i64> {
        self.sessions.values().map(|it| it.until).min()
    }

    /// Lets go of what has lasted long enough.
    pub fn pass(&mut self, now: i64) {
        self.seen.retain(|_, until| *until > now);
        self.end(|it| it.until <= now);
    }

    /// Ends everything at once.
    pub fn close(&mut self) {
        self.seen.clear();
        self.end(|_| true);
    }

    fn end(&mut self, ends: impl Fn(&Session) -> bool) {
        for (id, session) in self.sessions.extract_if(|_, it| ends(it)) {
            if !session.taken && (session.body.is_some() || session.pull) {
                self.out.push(Do::Over { id, taken: false });
            }
        }
    }

    /// Offers something to someone, or, with nothing, asks this account's other devices for what is on their clipboard. The
    /// offer's id; none where it can't be made.
    pub fn offer(&mut self, peer: &str, body: Option<Json>, now: i64) -> Option<String> {
        self.pass(now);
        let own = peer == self.account;
        let may = match &body {
            None => own && !self.location,
            Some(body) => !(own && self.location) && fits(body, self.location),
        };
        if !may || self.sessions.len() >= SESSIONS_MOST || !is_hex(peer, 32) {
            return None;
        }
        let (id, until, pull) = (new_id(), now + LASTS, body.is_none());
        let session = Session::new(peer, until, body, pull);
        let mut packet = Map::default();
        packet.set("op", if pull { "pull" } else { "offer" });
        packet.set("d", &*self.device);
        packet.set("id", &*id);
        packet.set("until", until);
        if pull {
            packet.set("key", session.public());
        }
        self.sessions.insert(id.clone(), session);
        self.out.push(Do::Send { peer: peer.into(), packet: packet.into() });
        Some(id)
    }

    /// An offer that could not be sent, or that the person takes back.
    pub fn unsent(&mut self, id: &str) {
        if self.sessions.remove(id).is_some_and(|it| !it.taken) {
            self.out.push(Do::Over { id: id.into(), taken: false });
        }
    }

    /// A packet from a device of `peer`'s. One that is malformed, late, played again or not for here does nothing.
    pub fn receive(&mut self, peer: &str, packet: &Json, now: i64) {
        self.pass(now);
        let _ = self.take(peer, packet, now);
    }

    fn take(&mut self, peer: &str, packet: &Json, now: i64) -> Option<()> {
        let id = |key| packet.get(key).and_then(Json::str).filter(|it| is_hex(it, 32));
        let (from, id, until, op) = (id("d")?, id("id")?, packet.get("until")?.int()?, packet.get("op")?.str()?);
        let own = peer == self.account;
        let is_now = until > now && until <= now.saturating_add(LASTS + AHEAD);
        if !is_hex(peer, 32) || from == self.device || (own && self.location) || !is_now {
            return None;
        }
        let slot = incoming(peer, from, id);
        if matches!(op, "offer" | "pull") {
            let is_new = packet.get("to").is_none() && !self.seen.contains_key(&slot);
            if !is_new || self.sessions.len() >= SESSIONS_MOST || self.seen.len() >= SEEN_MOST {
                return None;
            }
            self.seen.insert(slot.clone(), until);
            if op == "offer" {
                let session = Session::new(peer, until, None, false);
                let key = session.public();
                self.sessions.insert(slot, session);
                self.reply(peer, "ready", from, id, until, [("key", key)]);
            } else if own && !self.location {
                let key = key_of(packet)?;
                crate::crypto::p256::public_point(&base64::exactly::<33>(key)?)?;
                let ask = Ask { peer: peer.into(), device: from.into(), id: id.into(), until, key: key.into() };
                self.out.push(Do::Clipboard(ask));
            }
            return Some(());
        }
        let slot = if op == "data" { &*slot } else { id };
        let session = self.sessions.get_mut(slot).filter(|it| it.peer == peer && it.until == until)?;
        if packet.get("to")?.str()? != self.device {
            return None;
        }
        match op {
            "got" if session.receipts.get(from).is_some_and(|it| packet.get("proof").and_then(Json::str) == Some(it)) => {
                if !std::mem::replace(&mut session.taken, true) {
                    self.out.push(Do::Over { id: id.into(), taken: true });
                }
            }
            "ready" if session.body.is_some() && !session.receipts.contains_key(from) && session.receipts.len() < TAKERS_MOST => {
                let bound = format!("push/{id}/{}/{}/{peer}/{from}", self.account, self.device);
                let key = shared(self.location, session, key_of(packet)?, &bound)?;
                let proof = new_id();
                session.receipts.insert(from.into(), proof.clone());
                let clear = json!({"proof": proof, "body": session.body.clone().unwrap_or(Json::Null)}).to_string();
                if clear.len() <= CLEAR_MOST {
                    let fields = [("key", session.public()), ("box", base64::encode(&seal(&key, BOUND, clear.as_bytes())))];
                    self.reply(peer, "data", from, id, until, fields);
                }
            }
            "data" | "clipboard" => {
                let pulled = op == "clipboard";
                let sealed = packet.get("box")?.str().filter(|it| it.len() <= BOX_MOST)?;
                if pulled != session.pull || session.body.is_some() {
                    return None;
                }
                let bound = format!("{}/{id}/{peer}/{from}/{}/{}", if pulled { "pull" } else { "push" }, self.account, self.device);
                let key = shared(self.location, session, key_of(packet)?, &bound)?;
                let clear = unseal(&key, BOUND, &base64::decode(sealed)?)?;
                let said = Json::read(std::str::from_utf8(&clear).ok()?)?;
                let body = if pulled { &said } else { said.get("body")? };
                let proof = said.get_text("proof").filter(|it| is_hex(it, 32));
                if !fits(body, self.location) || (pulled && body.get("text").is_none()) || (!pulled && proof.is_none()) {
                    return None;
                }
                self.sessions.remove(slot);
                self.out.push(Do::Arrived { peer: peer.into(), body: body.clone(), pulled });
                match proof {
                    Some(proof) if !pulled => self.reply(peer, "got", from, id, until, [("proof", proof)]),
                    _ => self.out.push(Do::Over { id: id.into(), taken: true }),
                }
            }
            _ => {}
        }
        Some(())
    }

    /// What was on the clipboard when another device asked.
    pub fn clipboard(&mut self, ask: &Ask, words: &str, now: i64) {
        let body = json!({"text": words});
        if ask.until <= now || !fits(&body, false) {
            return;
        }
        let (session, Ask { peer, device, id, until, key }) = (Session::new(&ask.peer, ask.until, None, true), ask);
        let bound = format!("pull/{id}/{}/{}/{peer}/{device}", self.account, self.device);
        if let Some(key) = shared(false, &session, key, &bound) {
            let sealed = base64::encode(&seal(&key, BOUND, body.to_string().as_bytes()));
            self.reply(peer, "clipboard", device, id, *until, [("box", sealed), ("key", session.public())]);
        }
    }

    fn reply<const N: usize>(&mut self, peer: &str, op: &str, to: &str, id: &str, until: i64, fields: [(&str, String); N]) {
        let mut packet = Map::default();
        for (key, one) in [("op", op), ("d", &self.device), ("id", id), ("to", to)] {
            packet.set(key, one);
        }
        packet.set("until", until);
        for (key, one) in fields {
            packet.set(key, one);
        }
        self.out.push(Do::Send { peer: peer.into(), packet: packet.into() });
    }
}

fn key_of(packet: &Json) -> Option<&str> {
    packet.get("key")?.str().filter(|it| it.len() == 44)
}

/// The key for one box, which only the two devices can make: from both their fresh keys, and bound to who they are, to the
/// exchange and to which way it goes.
fn shared(location: bool, session: &Session, other: &str, bound: &str) -> Option<zeroize::Zeroizing<Vec<u8>>> {
    let secret = zeroize::Zeroizing::new(conversation_key(&session.key, &base64::exactly::<33>(other)?)?);
    let kind = if location { "pin" } else { "drop" };
    Some(derive(&secret, &format!("{kind}/v1/{bound}")))
}

/// Something that arrived.
#[derive(Clone, Debug, PartialEq)]
pub struct Parcel {
    pub peer: String,
    pub body: Json,
    pub location: bool,
    pub(super) until: i64,
}

/// What has arrived, newest first: thirty-two things at most, each for a quarter of an hour, and never written down.
#[derive(Default)]
pub struct Arrived(VecDeque<Parcel>);

impl Arrived {
    pub(super) const LASTS: i64 = 15 * 60 * 1000;
    const MOST: usize = 32;

    pub fn add(&mut self, peer: &str, body: Json, location: bool, now: i64) {
        self.0.push_front(Parcel { peer: peer.into(), body, location, until: now + Self::LASTS });
        self.0.truncate(Self::MOST);
    }

    /// Lets go of what is too old, and of what came from someone who isn't trusted any more. Whether anything went.
    pub fn pass(&mut self, now: i64, trusted: impl Fn(&Parcel) -> bool) -> bool {
        let before = self.0.len();
        self.0.retain(|it| it.until > now && trusted(it));
        before != self.0.len()
    }

    pub fn all(&self, location: bool) -> impl Iterator<Item = &Parcel> {
        self.0.iter().filter(move |it| it.location == location)
    }

    pub fn forget(&mut self, which: &Parcel) {
        self.0.retain(|it| it != which);
    }
}
