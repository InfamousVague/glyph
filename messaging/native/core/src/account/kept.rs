//! The things the relay keeps for an account and cannot read: its lists, its blob (the sign-ins, the plugins and the
//! profile's words) and a numbered slot for each record its devices share. Each is JSON sealed with a key that every
//! device of the account has. The relay counts how often one was written, and takes a write only over the count it was
//! made from. The browser extension reads and writes the blob too.
use super::parts::RECORDS;
use crate::crypto::{BOUND, derive, hkdf, random, seal, unseal};
use crate::files::{hex, unhex};
use crate::json::{Json, Map};
use crate::names;
use crate::text::base64;

/// From when a blob with no number is refused by a device that has seen one with it: 1 February 2027.
pub const NEEDED_FROM: i64 = 1_801_440_000_000;

/// Under which name the choices keep whose name this device spoke under as it left an account.
pub const NOT_FOR: &str = "kept_not_for";

/// The blob's key, of the seed of the account's words.
pub fn blob_key(seed: &[u8]) -> Vec<u8> {
    hkdf(seed, b"ghost-account v1", b"ghost curl v1", 32)
}
/// The key the account's devices seal the copies of their conversations to each other with.
pub fn mine_key(seed: &[u8]) -> Vec<u8> {
    hkdf(seed, b"ghost-account v1", b"ghost mine v1", 32)
}
/// Under which name this device keeps the highest number it saw of the blob sealed with `blob_key`. The name says nothing of
/// the key. Under the same with `_at` behind it is the relay it saw it at.
pub fn seen_name(blob_key: &[u8]) -> String {
    format!("curl_n_{}", &hex(&derive(blob_key, "curl counter"))[..16])
}

names! {
    /// Why something the relay keeps for the account was not read or written.
    pub enum KeptNot {
        /// It is there, and can't be opened or read. It is never to be taken for empty and written over.
        Unreadable,
        /// It is of a later version.
        Newer,
        /// The relay says it is as it was, and this device doesn't have that.
        Gap,
        /// The relay didn't take the write, or said no.
        Refused,
        /// The relay has no room for more of the account's.
        Full,
        /// The relay keeps it only for as long as it runs.
        Passing,
        /// It is older than what this device has seen.
        Old,
        /// The relay has nothing, where this device has seen something.
        Lost,
        /// It was written meanwhile, and what is to be written was made of what was there before.
        Conflict,
        /// It has to be read before it can be written.
        Unread,
        /// The relay can't be asked, or didn't answer.
        Away,
        /// The relay is of a version that can't.
        OldRelay,
        /// The relay has no satellite with a copy.
        NoEdge,
        /// This device has no key for it: no account is signed in to here.
        NoAccount,
        /// The connection or the account is another one by now.
        Moved,
    }
}

/// One of the things kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Thing {
    Lists,
    Blob,
    Slot(u8),
}

impl Thing {
    /// Which one the relay means by a number, as it says that it was written.
    pub fn numbered(index: i64) -> Option<Self> {
        let slot = |at| RECORDS.get(at).map(|_| Self::Slot(at as u8));
        [Some(Self::Lists), Some(Self::Blob)].get(usize::try_from(index).ok()?).copied().unwrap_or_else(|| slot(index as usize - 2))
    }
    pub fn index(self) -> i64 {
        match self {
            Self::Lists => 0,
            Self::Blob => 1,
            Self::Slot(slot) => 2 + i64::from(slot),
        }
    }
    /// The words of asking for it and of writing it.
    fn words(self) -> [&'static str; 2] {
        match self {
            Self::Lists => ["kept", "keep"],
            Self::Blob => ["curl-kept", "curl-keep"],
            Self::Slot(_) => ["sync-read", "sync-write"],
        }
    }
}

/// The key of a slot, of the blob's.
pub fn slot_key(blob_key: &[u8], slot: u8) -> Vec<u8> {
    derive(blob_key, &format!("uplink sync slot v1 {slot}")).to_vec()
}

/// Something as the relay is given it.
pub fn sealed(key: &[u8], what: &Json) -> String {
    base64::encode(&seal(key, BOUND, what.to_string().as_bytes()))
}
pub(super) fn opened(key: &[u8], text: &str) -> Option<Vec<u8>> {
    unseal(key, BOUND, &base64::decode(text)?)
}
pub(super) fn read(clear: Option<Vec<u8>>) -> Result<Map, KeptNot> {
    match clear.and_then(|clear| String::from_utf8(clear).ok()).and_then(|text| Json::read(&text)) {
        Some(Json::Map(it)) => Ok(it),
        _ => Err(KeptNot::Unreadable),
    }
}
/// The same for what says which version it is of.
pub(super) fn read_first(clear: Option<Vec<u8>>) -> Result<Map, KeptNot> {
    read(clear).and_then(|it| if it.get("v").and_then(Json::int) == Some(1) { Ok(it) } else { Err(KeptNot::Newer) })
}

/// What the relay said of a thing.
#[derive(Clone, Debug, Default)]
struct Said {
    rev: Option<String>,
    epoch: Option<String>,
    blob: Option<String>,
    durable: bool,
    /// Which blob it is, 0 for one that doesn't say; none where it could not be opened.
    number: Option<i64>,
    /// Whether it is what this device wrote last, and not something it read.
    written: bool,
}

impl Said {
    fn read(answer: &Json) -> Self {
        let text = |name| answer.get(name).and_then(Json::str).map(str::to_owned);
        let durable = answer.get("durable").and_then(Json::bool) == Some(true);
        Self { rev: text("rev"), epoch: text("epoch"), blob: text("blob").filter(|blob| !blob.is_empty()), durable, ..Self::default() }
    }
}

/// A thing as this device last had it from the relay, for as long as the connection lasts.
#[derive(Clone, Debug)]
pub struct Held {
    thing: Thing,
    said: Option<Said>,
}

impl Held {
    pub fn new(thing: Thing) -> Self {
        Self { thing, said: None }
    }

    /// Which life of the relay's keeping it was read in.
    pub fn epoch(&self) -> &str {
        self.said.as_ref().and_then(|said| said.epoch.as_deref()).unwrap_or_default()
    }
    /// Which of its writings it was, by the relay's count.
    pub fn rev(&self) -> &str {
        self.said.as_ref().and_then(|said| said.rev.as_deref()).unwrap_or("0")
    }
    fn words(&self, word: &str, rid: Option<i64>) -> Map {
        let mut ask = Map(vec![("dir".into(), word.into()), ("v".into(), Json::Int(2))]);
        if let Thing::Slot(slot) = self.thing {
            ask.set("slot", i64::from(slot));
        }
        if let Some(rid) = rid {
            ask.set("rid", rid);
        }
        ask
    }
    /// What to ask the relay to read it. It is told what this device has, so as not to say that again.
    pub fn ask(&self, rid: Option<i64>) -> Json {
        let mut ask = self.words(self.thing.words()[0], rid);
        if let Some(rev) = self.said.as_ref().filter(|said| !said.written).and_then(|said| said.rev.clone()) {
            ask.set("known", rev);
        }
        ask.into()
    }
    fn heard(&mut self, answer: &Json) -> Result<&mut Said, KeptNot> {
        let now = Said::read(answer);
        if answer.get("unchanged").and_then(Json::bool) != Some(true) {
            return Ok(self.said.insert(now));
        }
        self.said = self.said.take().filter(|had| (&had.rev, &had.epoch) == (&now.rev, &now.epoch));
        self.said.as_mut().ok_or(KeptNot::Gap)
    }

    /// The lists, of the relay's answer; none where nothing is kept.
    pub fn lists(&mut self, answer: &Json, key: &mut ListsKey) -> Result<Option<Map>, KeptNot> {
        let Some(blob) = &self.heard(answer)?.blob else { return Ok(None) };
        read(key.open(blob)).map(Some)
    }
    /// The blob, of the answer of the relay at `relay`; none where nothing is kept.
    pub fn blob(&mut self, answer: &Json, key: &[u8], seen: &mut Seen, relay: &str, now: i64) -> Result<Option<Map>, KeptNot> {
        let said = self.heard(answer)?;
        let Some(blob) = &said.blob else {
            // Nothing is kept yet at a relay moved to. Where a blob was seen it is not believed: the next to write would put
            // nothing in the place of everything.
            return if seen.n > 0 && !relay.is_empty() && seen.at == relay { Err(KeptNot::Lost) } else { Ok(None) };
        };
        let whole = read(opened(key, blob))?;
        let n = number(&whole);
        said.number = Some(n);
        if n > 0 && n < seen.n || n == 0 && seen.n > 0 && now >= NEEDED_FROM {
            return Err(KeptNot::Old);
        }
        if n > 0 {
            seen.saw(n, relay);
        }
        Ok(Some(whole))
    }
    /// A slot's record, of the relay's answer; an empty one where nothing is kept.
    pub fn slot(&mut self, answer: &Json, slot_key: &[u8]) -> Result<Map, KeptNot> {
        let said = self.heard(answer)?;
        match &said.blob {
            _ if !said.durable => Err(KeptNot::Passing),
            None if said.rev.as_deref() == Some("0") => Ok(Map::default()),
            blob => read_first(blob.as_ref().and_then(|blob| opened(slot_key, blob))),
        }
    }

    /// What to ask the relay to write it `sealed`, over the one it counts as `base`: for a slot the one it was read as.
    pub fn write(&self, base: Option<&str>, sealed: String, rid: Option<i64>) -> Json {
        let had = self.said.as_ref();
        let mut ask = self.words(self.thing.words()[1], rid);
        ask.set("blob", sealed);
        ask.set("base", base.or_else(|| had?.rev.as_deref()).unwrap_or("0"));
        if let Some(epoch) = had.and_then(|had| had.epoch.clone()) {
            ask.set("epoch", epoch);
        }
        ask.into()
    }
    /// The relay's answer to that. What this device had is out of date then.
    pub fn written(&mut self, answer: &Json) -> Result<(), KeptNot> {
        if answer.get("ok").and_then(Json::bool) != Some(true) {
            return Err(KeptNot::Refused);
        }
        self.said = None;
        let passing = matches!(self.thing, Thing::Slot(_)) && !Said::read(answer).durable;
        if passing { Err(KeptNot::Passing) } else { Ok(()) }
    }
    /// What to ask the relay to write `whole` as the blob, and the number it has then: one above any this device knows of.
    /// `from_read` says that it was made of what was read last, and goes over nothing else.
    pub fn write_blob(&self, whole: &Map, from_read: bool, key: &[u8], seen: &Seen, rid: Option<i64>) -> Result<(Json, i64), KeptNot> {
        let own = number(whole);
        match &self.said {
            None if from_read => return Err(KeptNot::Conflict),
            None if own > 0 => return Err(KeptNot::Unread),
            Some(had) if from_read && (had.written || own != had.number.unwrap_or(0)) => return Err(KeptNot::Conflict),
            Some(had) if own > 0 && had.number.is_some_and(|had| own < had) => return Err(KeptNot::Conflict),
            _ => {}
        }
        let n = own.max(seen.n).saturating_add(1);
        let mut whole = whole.clone();
        whole.set("n", n);
        Ok((self.write(None, sealed(key, &whole.into()), rid), n))
    }
    /// The relay's answer to that, of the one at `relay`. Only now is the number one that this device has seen: a write that
    /// never arrived must not make it refuse the blob that is still there.
    pub fn blob_written(&mut self, answer: &Json, n: i64, seen: &mut Seen, relay: &str) -> Result<(), KeptNot> {
        self.written(answer)?;
        let now = Said::read(answer);
        self.said = now.rev.is_some().then_some(Said { blob: None, number: Some(n), written: true, ..now });
        seen.saw(n, relay);
        Ok(())
    }
}

/// Which blob this is: every one written has a higher number than those its writer has seen, so that a relay can't pass off
/// an older one. 0 where it doesn't say.
fn number(whole: &Map) -> i64 {
    whole.get("n").and_then(Json::int).unwrap_or(0).max(0)
}

/// The highest number of the blob that this device has seen, and the relay it saw one at last.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    pub n: i64,
    pub at: String,
}

impl Seen {
    fn saw(&mut self, n: i64, relay: &str) {
        self.n = self.n.max(n);
        if !relay.is_empty() {
            self.at = relay.into();
        }
    }
}

/// The key the lists are sealed with, each as 64 hex digits. A device makes its own, so two of one account could hold
/// different ones: the one whose key opens the lists gives it to the others.
#[derive(Clone, Default, PartialEq)]
pub struct ListsKey {
    pub own: String,
    /// The one this device had before it took another's, for if that opens nothing.
    pub before: String,
    /// The one known to open what the relay keeps.
    good: String,
}

impl ListsKey {
    pub fn new(own: &str, before: &str) -> Self {
        Self { own: own.into(), before: before.into(), good: String::new() }
    }
    /// The device has these by now.
    pub fn stands(&mut self, own: &str, before: &str) {
        (self.own, self.before) = (own.into(), before.into());
    }
    /// Makes one where there is none yet; false where there is to be none. `me` is the name the relay knows this device by.
    /// What is kept under it is an account's this device has left if `not_for` is the same, or its phone's if it is `lent`,
    /// and a new key would put lists the others can't open in their place.
    pub fn ready(&mut self, me: &str, not_for: &str, lent: bool) -> bool {
        if self.own.len() != 64 && (me.is_empty() || not_for != me) && !lent {
            self.own = hex(&random::<32>());
        }
        self.own.len() == 64
    }
    /// The one to give the account's other devices: none where it isn't known to open the lists.
    pub fn good(&self) -> Option<&str> {
        (!self.good.is_empty() && self.good == self.own).then_some(&self.good)
    }
    /// Takes one that opens the lists on another device; false where it is no key, or none is needed.
    pub fn take(&mut self, other: &str) -> bool {
        let is_key = other.len() == 64 && other.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
        let takes = is_key && self.good().is_none() && self.own != other;
        if takes {
            self.before = std::mem::replace(&mut self.own, other.into());
        }
        takes
    }
    /// The lists sealed, for the relay. Once it has taken them the key is `right`.
    pub fn seal(&self, lists: &Json) -> Option<String> {
        Some(sealed(&lists_key(&self.own)?, lists))
    }
    pub fn right(&mut self) {
        self.good = self.own.clone();
    }
    fn open(&mut self, blob: &str) -> Option<Vec<u8>> {
        let blob = base64::decode(blob)?;
        let open = |own: &str| unseal(&lists_key(own)?, BOUND, &blob);
        let clear = open(&self.own).or_else(|| {
            let clear = open(&self.before)?;
            self.own = self.before.clone();
            Some(clear)
        });
        self.good = if clear.is_some() { self.own.clone() } else { String::new() };
        clear
    }
}

pub(super) fn lists_key(own: &str) -> Option<Vec<u8>> {
    Some(derive(&unhex(own).filter(|key| key.len() == 32)?, "kept lists").to_vec())
}
