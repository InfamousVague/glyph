//! What an app and a relay say to each other. A packet goes as bytes, whose first says which kind it is; the rest is JSON,
//! told by which key is there. Names are 16 bytes, written as 32 hex digits.
use super::address::{ADDRESS_MOST, Hosted, hub};
use crate::crypto::{hmac, name_of, pbkdf2, sha256, verify};
use crate::files::{hex, is_hex, unhex};
use crate::json::{Json, Map};
use crate::text::{base64, units};
use crate::{names, wire};

/// The longest packet a relay takes, with its head.
const FRAME_MOST: usize = (64 << 10) + 32;
/// Codes a relay closes a connection with: the same device came again, and its rooms are somewhere else now.
pub const REPLACED: u16 = 4409;
pub const ROOMS_MOVED: u16 = 4012;

/// How many link helpers are taken from a relay, and how long what it says of its rooms and in refusing may be.
const HELPERS_MOST: usize = 4;
const ROOMS_AT_MOST: usize = 300;
pub const WORDS_MOST: usize = 200;

#[derive(Clone, Debug, PartialEq)]
pub enum Said {
    Words(String),
    Bytes(Vec<u8>),
}

impl From<Json> for Said {
    fn from(it: Json) -> Self {
        Self::Words(it.to_string())
    }
}

// Packets.

/// Who in a room a packet is for, and what becomes of it.
#[derive(Clone, Copy)]
pub enum How<'a> {
    /// Everyone there now.
    Now,
    /// And whoever comes later.
    Kept,
    Reaction,
    /// One of those there alone.
    To(&'a str),
    /// Kept, and the relay says under this number that it is.
    Answered(u32),
}

fn name(text: &str) -> Option<[u8; 16]> {
    unhex(text)?.try_into().ok()
}

fn framed(parts: &[&[u8]]) -> Option<Said> {
    (parts.iter().map(|it| it.len()).sum::<usize>() <= FRAME_MOST).then(|| Said::Bytes(parts.concat()))
}

/// A packet for one name, with the number its answer has. A quiet one wakes no app that is closed.
pub fn to_name(number: u32, to: &str, packet: &[u8], quiet: bool) -> Option<Said> {
    framed(&[&[if quiet { 8 } else { 1 }], &number.to_be_bytes(), &name(to)?, packet])
}

pub fn to_room(room: &str, packet: &[u8], how: How) -> Option<Said> {
    let (kind, more) = match how {
        How::Now => (2, Vec::new()),
        How::Kept => (3, Vec::new()),
        How::Reaction => (4, Vec::new()),
        How::To(to) => (9, name(to)?.to_vec()),
        How::Answered(number) => (11, number.to_be_bytes().to_vec()),
    };
    framed(&[&[kind], &name(room)?, &more, packet])
}

#[derive(Debug, PartialEq)]
pub enum Frame<'a> {
    /// To this account; from one of its own devices, with which one, as the relay vouches.
    Packet {
        from: String,
        device: Option<String>,
        bytes: &'a [u8],
    },
    Room {
        room: String,
        from: String,
        reaction: bool,
        bytes: &'a [u8],
    },
    /// All that a room kept for the join with this number has been handed over.
    End {
        room: String,
        tag: u32,
    },
}

pub fn frame(bytes: &[u8]) -> Option<Frame<'_>> {
    let (kind, rest) = bytes.split_first()?;
    let (first, rest) = rest.split_at_checked(16)?;
    let first = hex(first);
    let whole = |bytes: &[u8]| !bytes.is_empty();
    match kind {
        1 => whole(rest).then_some(Frame::Packet { from: first, device: None, bytes: rest }),
        7 => {
            let (long, rest) = rest.split_first()?;
            let (device, bytes) = rest.split_at_checked(usize::from(*long))?;
            whole(bytes).then(|| Frame::Packet { from: first, device: String::from_utf8(device.to_vec()).ok(), bytes })
        }
        2 | 4 => {
            let (from, bytes) = rest.split_at_checked(16)?;
            whole(bytes).then(|| Frame::Room { room: first, from: hex(from), reaction: *kind == 4, bytes })
        }
        10 => Some(Frame::End { room: first, tag: u32::from_be_bytes(rest.try_into().ok()?) }),
        _ => None,
    }
}

// Signing in.

/// What a relay says of itself as a connection opens.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hello {
    /// The number to sign, made for this connection.
    pub nonce: Vec<u8>,
    pub relay: Option<RelayIs>,
    /// The relay's signature over the number and where it was dialled.
    pub proof: Option<String>,
    /// It takes a signature that says where it was made.
    pub bound: bool,
    pub takes_reactions: bool,
    pub takes_admins_only: bool,
    pub takes_quiet: bool,
    pub takes_to_one: bool,
    /// It runs in someone's app.
    pub hosted: bool,
    pub asks_pass: bool,
    pub salt: Option<String>,
    /// Where it is reached through Tor, for the host to check and keep.
    pub onion: Option<String>,
    pub place: Option<RelayAt>,
}

impl Hello {
    pub fn read(said: &Json) -> Option<Self> {
        let nonce = said.get("hello")?.str().filter(|it| (16..=128).contains(&it.len()) && is_hex(it, it.len()))?;
        Some(Self {
            nonce: unhex(nonce)?,
            relay: said.get("relay").and_then(RelayIs::read),
            proof: text(said, "relaySig"),
            bound: is(said, "v2"),
            takes_reactions: is(said, "react"),
            takes_admins_only: is(said, "adm"),
            takes_quiet: is(said, "quiet"),
            takes_to_one: is(said, "one"),
            hosted: is(said, "hosted"),
            asks_pass: is(said, "pass"),
            salt: text(said, "salt").filter(|it| (1..=64).contains(&it.len()) && it.bytes().all(|c| c.is_ascii_digit() || c.is_ascii_lowercase())),
            onion: text(said, "onion"),
            place: said.get("place").and_then(RelayAt::read),
        })
    }

    /// Whether the relay is the one its address names: only that relay's key signs the number and where it was dialled.
    pub fn is_from(&self, named: &Hosted) -> bool {
        let message = [b"ghost-hub relay v1 ", &self.nonce[..], named.signed().as_bytes()].concat();
        let proven = |card: &RelayIs, proof: &String| base64::decode(proof).is_some_and(|proof| verify(&card.key, &message, &proof));
        self.relay.as_ref().filter(|card| card.id == named.relay).zip(self.proof.as_ref()).is_some_and(|(card, proof)| proven(card, proof))
    }

    /// What is signed to sign in: the number, and with it the host it was dialled at where the relay takes that. Bound so,
    /// the signature is good at no other relay.
    pub fn to_sign(&self, host: &str) -> Vec<u8> {
        if !self.bound {
            return [b"ghost-hub v1 ", &self.nonce[..]].concat();
        }
        let host = &host.as_bytes()[..host.len().min(255)];
        [b"ghost-hub v2 ", &[host.len() as u8][..], host, &self.nonce].concat()
    }

    /// Shows the relay that a pass phrase is known, for this connection and this name alone.
    pub fn pass(&self, phrase: &str, id: &str) -> Option<String> {
        const WORDS: &str = "ghost-hub pass v2 ";
        let phrase = Some(units::trim(phrase)).filter(|it| self.asks_pass && !it.is_empty())?;
        let key = pbkdf2(phrase.as_bytes(), format!("{WORDS}{}", self.salt.as_ref()?).as_bytes(), 20_000);
        Some(hex(&hmac(&key, &[WORDS.as_bytes(), &self.nonce, &name(id)?].concat())))
    }
}

wire! {
    /// Who a relay is, as it says itself.
    pub struct RelayIs {
        /// Made from the key, as every name is.
        pub id: String,
        pub key: Vec<u8>,
        /// Its hub as other relays know it, and the one it stays linked to where it has no address of its own.
        pub url: Option<String>,
        pub via: Option<String>,
        /// It passes packets on to other relays, and asks them who someone is.
        pub talks: bool,
    }
    /// Where a relay says it is.
    pub struct RelayAt {
        pub city: String,
        pub lat: f64,
        pub lon: f64,
    }
}

impl RelayIs {
    pub fn read(said: &Json) -> Option<Self> {
        let (id, key) = (text(said, "id")?, base64::exactly::<33>(said.get("key")?.str()?)?);
        let place = |key: &str| text(said, key).filter(|it| it.starts_with("ws") && it.ends_with("/hub") && hub(it).is_some());
        (name_of(&key)? == id).then(|| Self { id, key: key.into(), url: place("url"), via: place("via"), talks: is(said, "fed") })
    }
}

impl RelayAt {
    pub fn read(said: &Json) -> Option<Self> {
        let number = |key| said.get(key).and_then(Json::real);
        let (city, lat, lon) = (text(said, "city")?, number("lat")?, number("lon")?);
        let city = units::cut(units::trim(&city), 60);
        (!city.is_empty() && lat.abs() <= 90.0 && lon.abs() <= 180.0).then(|| Self { city: city.into(), lat, lon })
    }
}

/// Who signs in, and how.
pub struct SignIn<'a> {
    pub id: &'a str,
    pub key: &'a [u8],
    pub signature: &'a [u8],
    /// Where the signature is bound to, if it is.
    pub host: Option<&'a str>,
    /// Which of the account's devices this is; empty where that is not said.
    pub device: &'a str,
    /// `online`, `busy` or `invisible`.
    pub mode: &'a str,
    pub pass: Option<&'a str>,
}

impl SignIn<'_> {
    pub fn said(&self) -> Said {
        let mut said = Map::default();
        said.set("id", self.id);
        said.set("key", base64::encode(self.key));
        said.set("sig", base64::encode(self.signature));
        if let Some(host) = self.host {
            said.set("v", 2i64);
            said.set("host", host);
        }
        if !self.device.is_empty() {
            said.set("device", self.device);
            said.set("stamp", true);
        }
        // It greets a newcomer in a large room alone, and moves a room's place on only when all of it came.
        said.set("one", true);
        said.set("sync", 2i64);
        if self.mode != "online" {
            said.set("mode", self.mode);
        }
        if let Some(pass) = self.pass {
            said.set("pass", pass);
        }
        Json::Map(said).into()
    }
}

/// What a relay says as it lets someone in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Welcome {
    /// How many packets it kept for them, which come first.
    pub held: i64,
    /// How long it has been running, in milliseconds.
    pub up_for: Option<i64>,
    /// It says when all a room kept has been handed over.
    pub ends_rooms: bool,
    /// Its rooms can't be had now.
    pub rooms_away: bool,
    /// Where its rooms are: empty for the relay itself, none where it does not say.
    pub rooms: Option<String>,
    /// Addresses that help two devices find a way to each other.
    pub helpers: Vec<String>,
}

/// Why a pass phrase was not taken.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pass {
    Needed,
    Wrong,
    /// Too many wrong ones came lately.
    Busy,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub pass: Option<Pass>,
    /// How long to wait after `Pass::Busy`, in seconds.
    pub wait: Option<i64>,
    /// The relay's own words.
    pub said: Option<String>,
    /// The statement that this account started over with new keys.
    pub moved: Option<Json>,
}

// All the rest.

/// Why a relay did not take a packet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RelayNo {
    /// Too much is held for them already.
    Full,
    /// Their relay can't be reached from this one.
    Far,
    /// Their relay would not take it.
    Refused,
    /// This relay does not know yet where the sender lives.
    Home,
    /// Too much was sent to other relays lately.
    Busy,
    /// They started over with new keys.
    Moved,
    Other,
}

names! {
    /// Why a room did not let someone in.
    pub enum RoomNo { Full, AdminsOnly, Other }
}

/// The answer to a join.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Joined {
    pub members: Vec<String>,
    /// The relay's time of the join.
    pub at: Option<i64>,
    /// How many of the room's packets come before the end of what it kept.
    pub count: Option<i64>,
    /// A server for calls, with a name and a password for it, as a browser takes one.
    pub ice: Option<Json>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum InRoom {
    /// Who is there, of a room that is only looked at.
    Looked(Vec<String>),
    /// The answer to the join with this number, where it names one; and of a refusal, whether to ask again.
    Answer(Option<i64>, Result<Joined, (RoomNo, bool)>),
    Came(String),
    Went(String),
    Out,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Word {
    Hello(Box<Hello>),
    Welcome(Welcome),
    Refused(Refusal),
    Receipt {
        tag: u32,
        kept: bool,
    },
    Pong(i64),
    /// Of names and accounts, or of where they live: for whoever asked, as it was said.
    Directory,
    Home,
    Moved {
        old: String,
        statement: Json,
    },
    Took {
        number: u32,
        here: bool,
        crossed: bool,
        waiting: bool,
    },
    TookNot {
        number: u32,
        why: RelayNo,
    },
    Room(String, InRoom),
    Here {
        here: Vec<String>,
        away: Vec<String>,
        busy: Vec<String>,
        seen: Vec<(String, i64)>,
    },
    Came(String),
    Went(String, Option<i64>),
    Away(String, bool, Option<i64>),
    Busy(String, bool),
}

fn text(said: &Json, key: &str) -> Option<String> {
    said.get_str(key).map(str::to_owned)
}
fn is(said: &Json, key: &str) -> bool {
    said.get(key) == Some(&Json::Bool(true))
}
fn int(said: &Json, key: &str) -> Option<i64> {
    said.get(key)?.int()
}
fn number(said: &Json, key: &str) -> Option<u32> {
    int(said, key)?.try_into().ok()
}
fn texts(said: &Json, key: &str) -> Vec<String> {
    said.get(key).and_then(Json::list).unwrap_or_default().iter().filter_map(|it| it.str().map(str::to_owned)).collect()
}

/// What a relay said in words, by the first of these keys that is there. A connection that is signed in has no more use
/// for a hello or an answer to one.
pub fn read(words: &str, signed_in: bool) -> Option<Word> {
    let said = Json::read(words)?;
    let has = |key| said.get(key).is_some();
    if !signed_in && has("hello") {
        return Hello::read(&said).map(|it| Word::Hello(Box::new(it)));
    }
    if !signed_in && has("ok") {
        return Some(if is(&said, "ok") { Word::Welcome(welcome(&said)) } else { Word::Refused(refusal(&said)) });
    }
    if let Some(tag) = number(&said, "receipt") {
        return Some(Word::Receipt { tag, kept: is(&said, "kept") });
    }
    if has("pong") {
        return int(&said, "pong").map(Word::Pong);
    }
    if let Some(kind) = text(&said, "dir") {
        let about = if kind == "err" { text(&said, "about") } else { Some(kind) };
        return Some(if matches!(about.as_deref(), Some("home" | "home?")) { Word::Home } else { Word::Directory });
    }
    if let (Some(old), Some(statement)) = (text(&said, "moved"), said.get("move")) {
        return Some(Word::Moved { old, statement: statement.clone() });
    }
    if has("ack") {
        let (here, crossed) = (is(&said, "here"), is(&said, "fed"));
        return number(&said, "ack").map(|number| Word::Took { number, here, crossed, waiting: is(&said, "waiting") });
    }
    if has("nak") {
        return number(&said, "nak").map(|number| Word::TookNot { number, why: why_not(text(&said, "err").as_deref()) });
    }
    if let Some(room) = text(&said, "room") {
        return in_room(&said).map(|it| Word::Room(room, it));
    }
    if said.get("here").and_then(Json::list).is_some() {
        let seen = said.get("seen").and_then(Json::map).map(|it| it.0.iter().filter_map(|(id, at)| Some((id.clone(), at.whole()?))).collect());
        let (here, away, busy) = (texts(&said, "here"), texts(&said, "away"), texts(&said, "busy"));
        return Some(Word::Here { here, away, busy, seen: seen.unwrap_or_default() });
    }
    if let Some(id) = text(&said, "came") {
        return Some(Word::Came(id));
    }
    if let Some(id) = text(&said, "went") {
        return Some(Word::Went(id, said.get("at").and_then(Json::whole)));
    }
    if let Some(id) = text(&said, "away") {
        return Some(Word::Away(id, is(&said, "is"), said.get("at").and_then(Json::whole)));
    }
    text(&said, "busy").map(|id| Word::Busy(id, is(&said, "is")))
}

fn welcome(said: &Json) -> Welcome {
    let helpers = said.get("helpers").and_then(Json::list).unwrap_or_default().iter().take(4 * HELPERS_MOST).filter_map(Json::str);
    Welcome {
        held: int(said, "held").unwrap_or(0).max(0),
        up_for: int(said, "now").zip(int(said, "since")).and_then(|(now, since)| now.checked_sub(since)).filter(|it| *it >= 0),
        ends_rooms: said.get("shared").is_some(),
        rooms_away: said.get("shared") == Some(&Json::Bool(false)),
        rooms: text(said, "rooms").filter(|it| units::length(it) <= ROOMS_AT_MOST),
        helpers: helpers.filter(|it| units::length(it) <= ADDRESS_MOST && it.starts_with("https://")).take(HELPERS_MOST).map(str::to_owned).collect(),
    }
}

fn refusal(said: &Json) -> Refusal {
    let pass = text(said, "pass").map(|it| match &*it {
        "wrong" => Pass::Wrong,
        "busy" => Pass::Busy,
        _ => Pass::Needed,
    });
    let words = text(said, "err");
    let moved = said.get("move").filter(|_| words.as_deref() == Some("moved")).cloned();
    Refusal { pass, wait: int(said, "wait"), said: words.map(|it| units::cut(&it, WORDS_MOST).into()), moved }
}

fn why_not(said: Option<&str>) -> RelayNo {
    match said {
        Some("full") => RelayNo::Full,
        Some("far") => RelayNo::Far,
        Some("refused") => RelayNo::Refused,
        Some("home") => RelayNo::Home,
        Some("busy") => RelayNo::Busy,
        Some("moved" | "retired") => RelayNo::Moved,
        _ => RelayNo::Other,
    }
}

fn in_room(said: &Json) -> Option<InRoom> {
    if said.get("look").and_then(Json::list).is_some() {
        return Some(InRoom::Looked(texts(said, "look")));
    }
    if said.get("ok").is_some() {
        let to = said.get("replay").map(|tag| tag.int().unwrap_or(0));
        let answer = if is(said, "ok") {
            let ice = said.get("ice").filter(|it| it.map().is_some()).cloned();
            Ok(Joined { members: texts(said, "members"), at: int(said, "at"), count: int(said, "count"), ice })
        } else {
            let why = match text(said, "err").as_deref() {
                Some("full") => RoomNo::Full,
                Some("admins only") => RoomNo::AdminsOnly,
                _ => RoomNo::Other,
            };
            Err((why, is(said, "retry")))
        };
        return Some(InRoom::Answer(to, answer));
    }
    let came = text(said, "came").map(InRoom::Came);
    came.or_else(|| text(said, "went").map(InRoom::Went)).or_else(|| text(said, "out").map(|_| InRoom::Out))
}

/// The room a join's mark is kept in: a packet of one byte there comes after everything the join was owed, on a relay that
/// does not say where that ends. It is made from the room's own name and token, so that only who may join the one finds the
/// other; and of a room its owner alone may come into, it is the owner's alone too.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub room: String,
    pub token: String,
    /// What the room was made from, for one that is its owner's.
    pub base: Option<String>,
}

impl Mark {
    pub fn of(room: &str, token: &str, owner: Option<&str>) -> Option<Self> {
        let made = |words: &str| hex(&sha256(format!("{words} {room} {token}").as_bytes()));
        let (mut plain, token) = (made("uplink room mark v1"), made("uplink room mark token v1"));
        plain.truncate(32);
        let Some(owner) = owner else { return Some(Self { room: plain, token, base: None }) };
        let owned = sha256(&[&b"ghost-adm|"[..], &unhex(&plain)?, &unhex(owner)?].concat());
        Some(Self { room: hex(&owned[..16]), token, base: Some(plain) })
    }
}
