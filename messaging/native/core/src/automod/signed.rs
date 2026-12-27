//! The automod's two signed pieces in a space of no circle: its rules, and a moderator letting one held message through.
//! They are kept and sent beside the roster. Who may say either is the roster's to know, and is asked for apart from
//! whether it is signed.
use super::Rules;
use crate::crypto::{sha256, signed_by, verify};
use crate::files::{hex, is_hex, unhex};
use crate::json;
use crate::json::{Json, Map};

/// The highest a version, an epoch or a time may be: what every Uplink library reads as it was written.
const MOST: i64 = (1 << 53) - 1;

fn hex_in(from: &Json, name: &str, long: usize) -> Option<String> {
    from.get_str(name).filter(|text| is_hex(text, long)).map(String::from)
}

fn number_in(from: &Json, name: &str, least: i64) -> Option<i64> {
    from.get(name)?.int().filter(|n| (least..=MOST).contains(n))
}

/// Whether `signature` is over `words` by the holder of `key`, all but the words in hexadecimal.
fn is_signed(key: &str, words: &str, signature: &str) -> bool {
    unhex(key).zip(unhex(signature)).is_some_and(|(key, signature)| verify(&key, words.as_bytes(), &signature))
}

/// The same, where whoever holds the key is `by`.
fn is_signed_by(by: &str, key: &str, words: &str, signature: &str) -> bool {
    unhex(key).zip(unhex(signature)).is_some_and(|(key, signature)| signed_by(by, &key, words.as_bytes(), &signature))
}

/// A space's rules as its owner or an admin set them. On the wire: `{r, v, by, k, s}`, and `e` and `es` once the owner has
/// ever set them. Each time they do they begin an epoch, which wins over any version of an earlier one, so that no
/// admin's version can keep them from it.
#[derive(Clone, Debug, PartialEq)]
pub struct SignedRules {
    pub rules: Rules,
    pub version: i64,
    pub by: String,
    /// Their public key, and their signature over [`Self::words_to_sign`], in hexadecimal.
    pub key: String,
    pub signature: String,
    pub epoch: Option<Epoch>,
}

/// An epoch of a space's rules: its number, and the owner's signature over its [`epoch_words`].
#[derive(Clone, Debug, PartialEq)]
pub struct Epoch {
    pub number: i64,
    pub signature: String,
}

/// What the owner of a space, by their public key in hexadecimal, signs to begin an epoch of its rules. `room` is its chat's.
pub fn epoch_words(owner: &str, room: &str, number: i64) -> String {
    format!("ghost-hangout automod epoch|{owner}|{room}|{number}")
}

/// The number of the epoch an owner begins after `before`: by the clock, so that it comes after any they no longer hold.
pub fn next_epoch(before: Option<&SignedRules>, now: i64) -> i64 {
    now.max(before.map_or(0, SignedRules::epoch) + 1)
}

impl SignedRules {
    /// The rules to say after `before`, without the signature they still need. The owner gives the epoch they begin with
    /// them. An admin goes on in the one there is, and can't after the highest version.
    pub fn next(rules: Rules, before: Option<&Self>, by: &str, key: &str, begun: Option<Epoch>) -> Option<Self> {
        let version = if begun.is_some() { 1 } else { before.map_or(0, |it| it.version) + 1 };
        let epoch = begun.or_else(|| before?.epoch.clone());
        (version <= MOST).then(|| Self { rules, version, by: by.into(), key: key.into(), signature: String::new(), epoch })
    }

    /// None where something is missing, or a number is out of its range. Whether it is signed is for [`Self::is_signed`].
    pub fn read(from: &Json) -> Option<Self> {
        let begun = from.get("e").is_some() || from.get("es").is_some();
        let epoch = || Some(Epoch { number: number_in(from, "e", 1)?, signature: hex_in(from, "es", 128)? });
        Some(Self {
            rules: Rules::read(from.get("r").filter(|rules| rules.map().is_some())?),
            version: number_in(from, "v", 1)?,
            by: from.get("by")?.str()?.into(),
            key: hex_in(from, "k", 66)?,
            signature: hex_in(from, "s", 128)?,
            epoch: if begun { Some(epoch()?) } else { None },
        })
    }

    pub fn write(&self) -> Json {
        let to = json!({ "r": self.rules.write(), "v": self.version, "by": &*self.by, "k": &*self.key, "s": &*self.signature });
        self.with_epoch(to)
    }

    /// Of the space whose chat's room is `room`, so that they are no other's.
    pub fn words_to_sign(&self, room: &str) -> String {
        let body = json!({ "c": room, "r": self.rules.write(), "v": self.version, "by": &*self.by, "k": &*self.key });
        format!("ghost-hangout automod|{}", self.with_epoch(body))
    }

    fn with_epoch(&self, to: Json) -> Json {
        match (to, &self.epoch) {
            (Json::Map(Map(mut to)), Some(epoch)) => {
                to.extend([("e".into(), epoch.number.into()), ("es".into(), (&*epoch.signature).into())]);
                Json::Map(Map(to))
            }
            (to, _) => to,
        }
    }

    /// Whether they are signed by whom they say, in `room`, and their epoch by the owner of the space, whose public key is
    /// `owner`. A space with no owner has no rules.
    pub fn is_signed(&self, room: &str, owner: &str) -> bool {
        !owner.is_empty()
            && is_signed_by(&self.by, &self.key, &self.words_to_sign(room), &self.signature)
            && self.epoch.as_ref().is_none_or(|epoch| is_signed(owner, &epoch_words(owner, room, epoch.number), &epoch.signature))
    }

    fn epoch(&self) -> i64 {
        self.epoch.as_ref().map_or(0, |epoch| epoch.number)
    }

    /// Whether they win over `other`: a later epoch, then a later version, then, of two admins' at once, the signature that
    /// sorts last, on every device alike.
    pub fn is_newer(&self, other: &Self) -> bool {
        (self.epoch(), self.version, &self.signature) > (other.epoch(), other.version, &other.signature)
    }
}

/// A moderator letting a held message through, in the words it had: others under its id are not. On the wire:
/// `{m, e, by, k, h, s}`.
#[derive(Clone, Debug, PartialEq)]
pub struct Approval {
    /// The message, and when it was last edited; 0 for never.
    pub message: String,
    pub edited: i64,
    pub by: String,
    pub key: String,
    /// The hash of what the automod read of it.
    pub words: String,
    pub signature: String,
}

/// The hash an approval goes by of what the automod read of a message.
fn hash(text: &str) -> String {
    hex(&sha256(text.as_bytes()))
}

impl Approval {
    /// One without the signature it still needs. `text` is what the automod read of the message.
    pub fn new(message: &str, edited: i64, text: &str, by: &str, key: &str) -> Self {
        Self { message: message.into(), edited, by: by.into(), key: key.into(), words: hash(text), signature: String::new() }
    }

    pub fn read(from: &Json) -> Option<Self> {
        let message = from.get("m")?.str().filter(|id| !id.is_empty() && id.chars().nth(64).is_none())?;
        Some(Self {
            message: message.into(),
            edited: number_in(from, "e", 0)?,
            by: from.get("by")?.str()?.into(),
            key: hex_in(from, "k", 66)?,
            words: hex_in(from, "h", 64)?,
            signature: hex_in(from, "s", 128)?,
        })
    }

    pub fn write(&self) -> Json {
        json!({ "m": &*self.message, "e": self.edited, "by": &*self.by, "k": &*self.key, "h": &*self.words, "s": &*self.signature })
    }

    pub fn words_to_sign(&self, room: &str) -> String {
        let body = json!({ "c": room, "m": &*self.message, "e": self.edited, "by": &*self.by, "k": &*self.key, "h": &*self.words });
        format!("ghost-hangout automod ok|{body}")
    }

    pub fn is_signed(&self, room: &str) -> bool {
        is_signed_by(&self.by, &self.key, &self.words_to_sign(room), &self.signature)
    }

    /// Whether it lets through a message last edited at `edited` of which the automod reads `text`.
    pub fn covers(&self, edited: i64, text: &str) -> bool {
        self.edited >= edited && self.words == hash(text)
    }
}
