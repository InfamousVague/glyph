//! The devices an account is signed in on, as the relay lists them: taking one off, how a device learns that it was taken
//! off itself or that the account moved on, what it then forgets, and letting a new one in.
//!
//! A relay is believed only as far as it can do no harm. What a device of its own deletes of the account can't be had
//! again, so it wants to see the words the account signed for that: a relay that lost what it kept, or is another one than
//! the account's, has none.
use super::entry::{ADDRESS, Do, MINE, MODE, Me, NO_PASSWORD, PASSWORD, SEALED, WAS, WORDS, code_of};
use super::kept::NOT_FOR;
use super::things::OF;
use super::words::Keys;
use crate::crypto::random;
use crate::files::{hex, unhex};
use crate::json;
use crate::json::{Json, Map};
use crate::money::tx::{signer, text_hash};
use crate::text::base64;
use crate::time::MINUTE;
use zeroize::Zeroizing;

/// How long a sign-in waits for one of the account's devices to answer.
pub const WAITS: i64 = 10 * MINUTE;
/// By how much a relay lets a clock be wrong.
const CLOCKS: i64 = 10 * MINUTE;
/// The most sign-ins that are held at once. The relay has room for fewer.
const MOST: usize = 32;

/// A device, as the relay lists it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub number: String,
    /// What it said of itself.
    pub name: String,
    pub platform: String,
    /// The days it was listed and last seen.
    pub since: String,
    pub seen: String,
    /// Its name for what comes to one device alone, where it had one when it was listed.
    pub hub: String,
}

impl Device {
    /// The devices in an answer.
    pub fn read_list(answer: &Json) -> Vec<Self> {
        let read = |it: &Json| {
            let text = |key: &str| it.get_text(key).unwrap_or_default();
            let [name, platform, since, seen, hub] = ["n", "p", "at", "seen", "h"].map(text);
            Some(Self { number: it.get_text("d")?, name, platform, since, seen, hub })
        };
        answer.get("list").and_then(Json::list).unwrap_or_default().iter().filter_map(read).collect()
    }
}

// --- what a device asks of the relay

/// A number no device had: a removal that was signed for one it had before is never taken for this one's.
pub fn new_number() -> String {
    hex(&random::<16>())
}

/// Asks for a device to be listed, in the place of the one with that number.
pub fn add(keys: &Keys, me: &Me, number: &str, now: i64) -> Json {
    let mut device = json!({"d": number, "n": me.name.as_str(), "p": me.platform.as_str()}).into_map();
    if !me.hub.is_empty() {
        device.set("h", me.hub.as_str());
    }
    keys.ask("acct-devices", "devices", &me.by, json!({"add": device}).into_map(), now)
}

/// Asks for the list.
pub fn list(keys: &Keys, by: &str, now: i64) -> Json {
    keys.ask("acct-devices", "devices", by, Map::default(), now)
}

/// Takes a device off the list, and asks for what is left of it. The relay hands these words to that device.
pub fn remove(keys: &Keys, by: &str, number: &str, now: i64) -> Json {
    keys.ask("acct-devices", "devices", by, json!({"remove": number}).into_map(), now)
}

/// Says, with the keys the account had, that whoever moved it to others was not its person. `number` is this device's in
/// the account as it was.
pub fn was_not_me(keys: &Keys, by: &str, number: &str, now: i64) -> Json {
    keys.ask("acct-wasnt", "wasnt", by, json!({"d": number}).into_map(), now)
}

/// Asks for the account to be deleted, with its backup and its list.
pub fn delete(keys: &Keys, by: &str, now: i64) -> Json {
    keys.ask("acct-delete", "delete", by, Map::default(), now)
}

/// Takes this device off the list where it keeps no words to sign with: its number is known to nobody else but the account's
/// devices and the relay.
pub fn leave(address: &str, number: &str) -> Json {
    json!({"dir": "acct-leave", "a": address, "d": number})
}

/// Asks whether a device is listed, and whether it is the one known as `hub` to who sends to one device alone.
pub fn hello(address: &str, number: &str, hub: &str) -> Json {
    let mut ask = json!({"dir": "acct-hello", "a": address, "d": number}).into_map();
    if !hub.is_empty() {
        ask.set("h", hub);
    }
    ask.into()
}

/// The name on the list of the device a [`hello`] asked after by both its names; none where it isn't that one.
pub fn vouched(answer: &Json) -> Option<String> {
    let is = |key: &str| answer.get(key).and_then(Json::bool) == Some(true);
    (is("known") && is("hm")).then(|| answer.get_text("n").unwrap_or_default())
}

// --- whether this device is still in it

/// What a device keeps of the account, which is what there is to lose.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// A phone with its own texts, or a computer paired with one: its chats are its own.
    Phone,
    /// All of it: a computer, or a phone without texts.
    Own,
    /// A copy, in a page that comes from the account's own relay.
    Browser,
}

/// Where a device stands with its account.
#[derive(Clone, Debug, PartialEq)]
pub enum Standing {
    /// It is in it. With a number it is to be listed once more under that ([`add`]): the relay has another hub name for it.
    In { list: Option<String> },
    /// The account goes on under other keys, by this statement of the old ones ([`crate::signed::Move`]). Nothing is
    /// forgotten, as this is most likely the person's device, and they sign in again with their new words.
    Moved(Json),
    /// The account took it off: everything of the account is to be deleted here.
    Removed,
    /// It isn't on the list, and nothing signed says why: the words and keys go ([`forgotten`]), and the chats stay.
    Off,
    /// The relay has no such account: it is another one, or lost what it kept. Nothing is forgotten for it.
    Unknown,
}

/// A device asks the relay whether it is still in the account.
pub struct Check {
    pub kind: Kind,
    pub address: String,
    /// This device's number in it.
    pub number: String,
    pub hub: String,
    /// When it joined. A removal that was signed before is an old one, said again.
    pub joined: i64,
    /// The number the account had listed it by, where starting over was cut short after the new one was kept.
    pub before: Option<String>,
}

impl Check {
    pub fn ask(&self) -> Json {
        hello(&self.address, &self.number, &self.hub)
    }

    /// What an answer means, or what else to ask. An answer is of no use any more where the device is in another account by
    /// the time it comes.
    pub fn heard(&mut self, answer: &Json) -> Result<Standing, Json> {
        let is = |key: &str, what: bool| answer.get(key).and_then(Json::bool) == Some(what);
        let moved = answer.get("moved").filter(|it| it.map().is_some());
        let is_off = is("known", false);
        if is_off
            && moved.is_none()
            && let Some(before) = self.before.take().filter(|it| *it != self.number)
        {
            self.number = before;
            return Err(self.ask());
        }
        if let Some(moved) = moved {
            return Ok(Standing::Moved(moved.get("move").cloned().unwrap_or(Json::Null)));
        }
        if !is_off {
            let is_other = is("known", true) && is("hm", false) && self.kind != Kind::Browser;
            return Ok(Standing::In { list: is_other.then(|| self.number.clone()) });
        }
        let has_account = is("account", true);
        let proven = || answer.get("removed").is_some_and(|proof| is_removed(proof, &self.address, &self.number, self.joined));
        Ok(match self.kind {
            // A relay from before it said whether it has the account.
            Kind::Phone if has_account || answer.get("account").is_none() => Standing::Off,
            Kind::Phone => Standing::Unknown,
            Kind::Browser if has_account => Standing::Removed,
            _ if proven() => Standing::Removed,
            _ if has_account => Standing::Off,
            _ => Standing::Unknown,
        })
    }
}

/// Whether the account itself signed that this device goes, no earlier than it `joined`.
pub fn is_removed(proof: &Json, address: &str, number: &str, joined: i64) -> bool {
    let signed = || {
        let (text, signature) = (proof.get_str("body")?, unhex(proof.get_str("sig")?)?);
        signer(&text_hash(text), signature[..].try_into().ok()?).filter(|it| it.eq_ignore_ascii_case(address))?;
        Json::read(text)
    };
    signed().is_some_and(|said| {
        said.get_str("op") == Some("devices")
            && said.get_str("a").is_some_and(|it| it.eq_ignore_ascii_case(address))
            && said.get_str("remove") == Some(number)
            && said.get("at").and_then(Json::real).is_some_and(|at| at >= joined.saturating_sub(CLOCKS) as f64)
    })
}

/// What a device keeps no more once it left the account, in this order. The keys that are made from the words and held in
/// memory go before all of it, and what other parts keep of the account is theirs to forget. `me` is the identity the
/// account had, whose lists on the relay are not to be written to under a new key.
pub fn forgotten(address: &str, me: &str) -> Vec<Do> {
    let choices = [ADDRESS, "inbox_links", SEALED, MODE, NO_PASSWORD].map(|name| (name, ""));
    let lists = [(NOT_FOR, me), ("kept_key", ""), ("kept_key_before", "")];
    let choose = |(name, value): (&'static str, &str)| Do::Choose(name, value.into());
    let secrets = [WORDS, PASSWORD, super::afresh::KEPT, MINE, WAS].map(|name| Do::Keep(name, Zeroizing::default()));
    let first = Some((OF, address)).filter(|_| !address.is_empty());
    first.into_iter().chain(choices).chain(lists).map(choose).chain(secrets).collect()
}

// --- letting a new device in

/// Somebody who gave the account's password on a device it doesn't know, and waits for one of its devices to let them in.
#[derive(Clone, Debug, PartialEq)]
pub struct Asking {
    /// The relay's name for it, and for the connection it came by. The answer is signed for both.
    pub request: String,
    pub(super) by: String,
    /// What the device said of itself. Nothing vouches for it.
    pub name: String,
    pub platform: String,
    pub at: i64,
    /// When the password lets it in by itself, unless it is refused before: where the account lists no device to ask.
    pub until: Option<i64>,
}

impl Asking {
    /// The six digits that the other device shows too.
    pub fn code(&self) -> String {
        code_of(&self.request, &self.by)
    }

    #[cfg(test)]
    pub(super) fn by(&self) -> &str {
        &self.by
    }

    fn waits(&self, now: i64) -> bool {
        self.until.map_or(now.saturating_sub(self.at) <= WAITS, |until| now < until)
    }

    /// What the account's identity signs to let it in or refuse it, for this one connection.
    pub fn words_to_answer(&self, address: &str, ok: bool, at: i64) -> String {
        let said = if ok { "yes" } else { "no" };
        format!("ghost-account approve v1|{}|{}|{}|{said}|{at}", address.to_lowercase(), self.request, self.by)
    }

    /// The answer, with what was signed.
    pub fn answer(&self, address: &str, ok: bool, at: i64, signature: &[u8]) -> Json {
        json!({
            "dir": "acct-answer", "a": address.to_lowercase(), "req": self.request.as_str(), "by": self.by.as_str(), "ok": ok, "at": at,
            "sig": base64::encode(signature),
        })
    }
}

/// The sign-ins that wait for this device, and what came of those it asked for itself.
#[derive(Default)]
pub struct SignIns {
    pub(super) asking: Vec<Asking>,
    pub(super) answered: Vec<(String, bool)>,
}

impl SignIns {
    /// What the relay said unasked. `address` is the account this device is in. True where who waits is not who waited.
    pub fn heard(&mut self, said: &Json, address: Option<&str>, now: i64) -> bool {
        let Some(request) = said.get_str("req") else { return false };
        match said.get_str("dir") {
            Some("acct-go") => {
                if let Some(ok) = said.get("ok").and_then(Json::bool) {
                    self.answered.retain(|(it, _)| it != request);
                    self.answered.push((request.into(), ok));
                    let over = self.answered.len().saturating_sub(MOST);
                    self.answered.drain(..over);
                }
                false
            }
            Some("acct-ask") if address.is_some_and(|it| said.get_str("a") == Some(&it.to_lowercase())) => {
                if said.get("done").is_some_and(|it| !it.is_null()) { self.over(request) } else { self.came(request, said, now) }
            }
            _ => false,
        }
    }

    fn came(&mut self, request: &str, said: &Json, now: i64) -> bool {
        let int = |key: &str| said.get(key).and_then(Json::int);
        let (Some(by), Some(at)) = (said.get_str("by"), int("at")) else { return false };
        let text = |key: &str| said.get_text(key).unwrap_or_default();
        let one = Asking { request: request.into(), by: by.into(), name: text("n"), platform: text("p"), at, until: int("until") };
        self.asking.retain(|it| it.waits(now));
        let is_early = one.until.is_none() && at.saturating_sub(now) > CLOCKS;
        if !one.waits(now) || is_early || self.asking.len() >= MOST || self.asking.iter().any(|it| it.request == request) {
            return false;
        }
        self.asking.push(one);
        true
    }

    pub fn waiting(&self, now: i64) -> impl Iterator<Item = &Asking> {
        self.asking.iter().filter(move |it| it.waits(now))
    }

    /// It was answered, here or on another device. Where the relay said nothing to an answer it waits still.
    pub fn over(&mut self, request: &str) -> bool {
        let before = self.asking.len();
        self.asking.retain(|it| it.request != request);
        self.asking.len() != before
    }

    /// Whether the sign-in this device asked for was let in, once: none while nobody answered.
    pub fn answer_to(&mut self, request: &str) -> Option<bool> {
        let at = self.answered.iter().position(|(it, _)| it == request)?;
        Some(self.answered.remove(at).1)
    }
}
