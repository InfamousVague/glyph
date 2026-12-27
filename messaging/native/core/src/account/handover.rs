//! Signing in on a new device by the picture code it shows. A device already signed in reads the code, both show six digits
//! for the person to compare, and once they allowed it the account's words go over, sealed.
//!
//! The code holds a key and a secret that were made for this one time, and the relay the new device is on. Both devices
//! meet in a room of the relay's whose name, token and key are made from the secret, so the relay carries what it can't
//! read. Then the phone says a key of its own, and what the two keys come to is what the digits are made of and the words
//! are sealed with: whoever put themselves between the two would show in the digits.
//!
//! Each side is good for two minutes and for one answer. Then its keys and the secret are wiped, and whoever finds the code
//! later opens nothing with it, nor anything that was said. The words are asked for only as they go over.
use super::words::Words;
use crate::crypto::{BOUND, derive, hkdf, hmac, new_key, p256, public_key, random, same, seal, unseal};
use crate::files::hex;
use crate::json;
use crate::json::Json;
use crate::text::{base64, units};
use crate::time::MINUTE;
use std::mem::take;
use zeroize::Zeroizing;

/// How long each side waits from when it began.
const LIFETIME: i64 = 2 * MINUTE;
/// How often the phone says who it is, until the new device answers: that may have been between two connections.
const HELLO_AGAIN: i64 = 3000;
/// What a code starts with. It is no link, so that a phone's own camera opens nothing with it.
const TAG: &str = "GHOSTSIGNIN1:";
/// The most letters of a relay's address in a code, and of any one thing that is said.
const MOST_RELAY: usize = 200;
const MOST: usize = 4096;

/// What whoever runs either side is to do.
pub enum Do {
    /// Join this room at the relay, and say whether it went (`joined`).
    Join {
        room: String,
        token: Zeroizing<String>,
    },
    /// Say this to whoever else is in the room. Nothing is to be kept of it.
    Say(Vec<u8>),
    Leave,
}

/// Where a side stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Starting,
    /// In the room, and the other isn't yet.
    Waiting,
    /// Both have the key, and the digits are to be compared.
    Compare,
    /// The phone sent the words, and has not heard that they came.
    Sent,
    /// The new device has them.
    Done,
    Expired,
    /// The other side said no, or left.
    Refused,
    /// Something came that should not have, as a second phone. Nothing is taken.
    Failed,
    /// The relay could not be reached, or it is not the one the new device is on.
    Unreachable,
}

/// What a new device shows as a picture.
pub struct Code {
    key: Vec<u8>,
    secret: Zeroizing<Vec<u8>>,
    /// The address of the relay it is on.
    pub relay: String,
}

impl Code {
    /// Whether a text is meant as one, though it may not be good.
    pub fn is_one(text: &str) -> bool {
        units::trim(text).starts_with(TAG)
    }

    pub fn read(text: &str) -> Option<Self> {
        let (both, relay) = units::trim(text).strip_prefix(TAG)?.split_once(':')?;
        let relay = Some(units::trim(relay)).filter(|it| !it.is_empty() && units::length(it) <= MOST_RELAY)?;
        let both = Zeroizing::new(base64::from_link(both.trim_end_matches('=')).filter(|it| it.len() == 65)?);
        let (key, secret) = both.split_at(33);
        p256::public_point(key)?;
        Some(Self { key: key.into(), secret: secret.to_vec().into(), relay: relay.into() })
    }

    pub fn text(&self) -> Zeroizing<String> {
        let both = Zeroizing::new([&self.key[..], &self.secret].concat());
        Zeroizing::new(format!("{TAG}{}:{}", *Zeroizing::new(base64::for_link(&both)), self.relay))
    }

    fn room(&self) -> String {
        hex(&derive(&self.secret, "signin room")[..16])
    }
    fn token(&self) -> Zeroizing<String> {
        hex(&derive(&self.secret, "signin token")).into()
    }
    /// What everything said in the room is sealed with.
    fn room_key(&self) -> Zeroizing<Vec<u8>> {
        derive(&self.secret, "signin room key")
    }

    /// What both sides come to, each by its own private key and the other's public one; none for what is no public key.
    fn shared(&self, own: &[u8], theirs: &[u8], phone: &[u8]) -> Option<Shared> {
        let both = Zeroizing::new(p256::agree(own, theirs)?);
        let about = [b"ghost signin v1", &self.key[..], phone].concat();
        Some(Shared(hkdf(&both, &self.secret, &about, 32).into()))
    }
}

/// Whether two addresses are the same relay's, however they were typed.
fn same_relay(a: &str, b: &str) -> bool {
    let [a, b] = [a, b].map(|it| units::trim(it).to_lowercase().trim_end_matches('/').to_owned());
    a == b
}

struct Shared(Zeroizing<Vec<u8>>);

impl Shared {
    fn digits(&self) -> String {
        let four = derive(&self.0, "signin digits");
        format!("{:06}", u32::from_be_bytes([four[0], four[1], four[2], four[3]]) % 1_000_000)
    }
    fn words_key(&self) -> Zeroizing<Vec<u8>> {
        derive(&self.0, "signin words")
    }
    /// That who says `what` has this key.
    fn proof(&self, what: &str) -> Vec<u8> {
        hmac(&derive(&self.0, "signin proof"), what.as_bytes())
    }
}

fn read_bytes(said: &Json, key: &str) -> Option<Vec<u8>> {
    base64::decode(said.get_str(key).filter(|it| it.len() <= MOST)?)
}

/// What the two sides have in common: the room, how long it is good for, and its end.
struct Meeting {
    /// None once it is over.
    code: Option<Code>,
    own: Zeroizing<Vec<u8>>,
    shared: Option<Shared>,
    phase: Phase,
    since: i64,
    out: Vec<Do>,
}

impl Meeting {
    fn new(code: Code, own: Zeroizing<Vec<u8>>, now: i64) -> Self {
        let out = vec![Do::Join { room: code.room(), token: code.token() }];
        Self { code: Some(code), own, shared: None, phase: Phase::Starting, since: now, out }
    }

    /// Whether it still goes on. Out of its time, by a clock that was set back too, it ends here.
    fn is_on(&mut self, now: i64) -> bool {
        if self.code.is_some() && !(self.since..self.since + LIFETIME).contains(&now) {
            self.end(Phase::Expired);
        }
        self.code.is_some()
    }

    /// What someone in the room said who read the code. Anything else is passed over.
    fn read(&mut self, packet: &[u8], now: i64) -> Option<Json> {
        self.is_on(now).then_some(())?;
        let clear = unseal(&self.code.as_ref()?.room_key(), BOUND, packet)?;
        Json::read(str::from_utf8(&clear).ok()?)
    }

    fn say(&mut self, said: &Json) {
        if let Some(code) = &self.code {
            self.out.push(Do::Say(seal(&code.room_key(), BOUND, said.to_string().as_bytes())));
        }
    }
    fn prove(&mut self, what: &str) {
        if let Some(shared) = &self.shared {
            self.say(&json!({"t": what, "m": base64::encode(&shared.proof(what))}));
        }
    }
    fn is_proven(&self, said: &Json, what: &str) -> bool {
        let said = read_bytes(said, "m");
        self.shared.as_ref().zip(said).is_some_and(|(shared, said)| same(&said, &shared.proof(what)))
    }

    fn end(&mut self, phase: Phase) {
        if self.code.take().is_some() {
            (self.phase, self.shared) = (phase, None);
            self.own = Zeroizing::default();
            self.out.push(Do::Leave);
        }
    }

    fn wake(&self) -> Option<i64> {
        self.code.as_ref().map(|_| self.since + LIFETIME)
    }
}

/// The device that shows the code, and is given the words.
pub struct NewDevice {
    it: Meeting,
    /// The key of the phone that answered.
    phone: Vec<u8>,
    words: Option<Words>,
}

impl NewDevice {
    /// `relay`: the address of the one this device is on.
    pub fn new(relay: &str, now: i64) -> Self {
        let own = Zeroizing::new(new_key());
        let key = public_key(&own).expect("a key's own");
        let code = Code { key, secret: random::<32>().to_vec().into(), relay: relay.into() };
        Self { it: Meeting::new(code, own, now), phone: vec![], words: None }
    }

    pub fn todo(&mut self) -> Vec<Do> {
        take(&mut self.it.out)
    }
    pub fn phase(&self) -> Phase {
        self.it.phase
    }
    /// What to show as a picture, while it is good for anything.
    pub fn code(&self) -> Option<Zeroizing<String>> {
        self.it.code.as_ref().map(Code::text)
    }
    /// The six digits to compare, once a phone answered.
    pub fn digits(&self) -> Option<String> {
        self.it.shared.as_ref().map(Shared::digits)
    }
    /// The words that came: once, and only to who asks first.
    pub fn words(&mut self) -> Option<Words> {
        self.words.take()
    }
    /// When to come back (`tick`).
    pub fn wake(&self) -> Option<i64> {
        self.it.wake()
    }

    pub fn joined(&mut self, went: bool, now: i64) {
        if !went {
            self.it.end(Phase::Unreachable);
        } else if self.it.is_on(now) {
            self.it.phase = Phase::Waiting;
        }
    }

    pub fn tick(&mut self, now: i64) {
        self.it.is_on(now);
    }

    pub fn heard(&mut self, packet: &[u8], now: i64) {
        let Some(said) = self.it.read(packet, now) else { return };
        match said.get_str("t") {
            Some("hello") => self.answer(&said),
            Some("words") if self.it.shared.is_some() => {
                self.words = self.opened(&said);
                // What doesn't open was changed on the way, or is somebody else's.
                let done = self.words.is_some();
                if done {
                    self.it.prove("done");
                }
                self.it.end(if done { Phase::Done } else { Phase::Failed });
            }
            Some("no") if self.it.is_proven(&said, "no") => self.it.end(Phase::Refused),
            _ => {}
        }
    }

    fn answer(&mut self, said: &Json) {
        let Some((code, theirs)) = self.it.code.as_ref().zip(read_bytes(said, "k").filter(|it| it.len() == 33)) else { return };
        if self.it.shared.is_none() {
            let Some(shared) = code.shared(&self.it.own, &theirs, &theirs) else { return };
            (self.it.shared, self.it.phase, self.phone) = (Some(shared), Phase::Compare, theirs);
        } else if theirs != self.phone {
            // Two phones read the code, and nothing here says which is the person's.
            return self.it.end(Phase::Failed);
        }
        self.it.prove("ready");
    }

    fn opened(&self, said: &Json) -> Option<Words> {
        let clear = unseal(&self.it.shared.as_ref()?.words_key(), BOUND, &read_bytes(said, "c")?)?;
        Words::read(str::from_utf8(&Zeroizing::new(clear)).ok()?)
    }

    /// The person left.
    pub fn close(&mut self) {
        self.it.prove("gone");
        self.it.end(self.it.phase);
    }
}

/// The device that is signed in: it reads the code, and hands the words over once the person allowed it.
pub struct Phone {
    it: Meeting,
    public: Vec<u8>,
    /// The relay the new device is on, where this phone is on another.
    pub other_relay: Option<String>,
    /// The new device showed that it has the key.
    ready: bool,
    said_hello: Option<i64>,
}

impl Phone {
    /// `relay`: the address of the one this phone is on, where that is known.
    pub fn new(code: Code, relay: Option<&str>, now: i64) -> Self {
        let own = Zeroizing::new(new_key());
        let public = public_key(&own).expect("a key's own");
        let shared = code.shared(&own, &code.key, &public);
        let other_relay = relay.is_some_and(|it| !same_relay(it, &code.relay)).then(|| code.relay.clone());
        let mut it = Meeting::new(code, own, now);
        it.shared = shared;
        if other_relay.is_some() {
            it.out.clear();
            it.end(Phase::Unreachable);
        }
        Self { it, public, other_relay, ready: false, said_hello: None }
    }

    pub fn todo(&mut self) -> Vec<Do> {
        take(&mut self.it.out)
    }
    pub fn phase(&self) -> Phase {
        self.it.phase
    }
    pub fn digits(&self) -> Option<String> {
        self.it.shared.as_ref().map(Shared::digits)
    }
    /// When to come back (`tick`).
    pub fn wake(&self) -> Option<i64> {
        let hello = self.said_hello.filter(|_| !self.ready).map(|at| at + HELLO_AGAIN);
        self.it.wake().map(|end| hello.map_or(end, |at| at.min(end)))
    }

    pub fn joined(&mut self, went: bool, now: i64) {
        if !went {
            self.it.end(Phase::Unreachable);
        } else if self.it.is_on(now) {
            self.hello(now);
            self.it.phase = Phase::Waiting;
        }
    }

    fn hello(&mut self, now: i64) {
        self.said_hello = Some(now);
        self.it.say(&json!({"t": "hello", "k": base64::encode(&self.public)}));
    }

    pub fn tick(&mut self, now: i64) {
        if self.it.is_on(now) && !self.ready && self.said_hello.is_some_and(|at| now >= at + HELLO_AGAIN) {
            self.hello(now);
        }
    }

    pub fn heard(&mut self, packet: &[u8], now: i64) {
        let Some(said) = self.it.read(packet, now) else { return };
        let proven = |what| self.it.is_proven(&said, what);
        match said.get_str("t") {
            Some("ready") if !self.ready && proven("ready") => (self.ready, self.it.phase) = (true, Phase::Compare),
            Some("done") if self.it.phase == Phase::Sent && proven("done") => self.it.end(Phase::Done),
            Some("gone") if proven("gone") => self.it.end(Phase::Refused),
            _ => {}
        }
    }

    /// Whether the words may go over now: the digits are there to compare, and it was not done yet.
    pub fn can_approve(&mut self, now: i64) -> bool {
        self.it.is_on(now) && self.it.phase == Phase::Compare
    }

    /// Hands the words over, once the person said the digits are the same and passed this phone's own lock. False where
    /// nothing went.
    pub fn approve(&mut self, words: &Words, now: i64) -> bool {
        let Some(shared) = self.can_approve(now).then_some(self.it.shared.as_ref()).flatten() else { return false };
        let sealed = seal(&shared.words_key(), BOUND, words.text().as_bytes());
        self.it.say(&json!({"t": "words", "c": base64::encode(&sealed)}));
        self.it.phase = Phase::Sent;
        true
    }

    /// The digits were not the same, or the person left. Once the words went nothing more is said of it.
    pub fn close(&mut self) {
        if self.it.phase != Phase::Sent {
            self.it.prove("no");
            self.it.end(Phase::Refused);
        }
        self.it.end(self.it.phase);
    }
}
