//! One thing one device says to another. It is the same whichever way it goes, and written as JSON.
use crate::crypto::random;
use crate::files::hex;
use crate::json::{Json, Map};
use crate::text::units;

/// What an answer says: which envelope came.
pub const ANSWER: &str = "ack";
/// Said by a device that could not open something: here is my prekey, say it again.
pub const ASK: &str = "fsk";

#[derive(Clone, Debug, PartialEq)]
pub struct Envelope {
    /// Made by the sender. By it a second copy, come another way, is known for one.
    pub id: String,
    /// What it is. One that this version does not know is no fault: a newer one may say more.
    pub kind: String,
    pub body: Map,
    /// When it was made, by the sender's clock.
    pub at: i64,
    /// Whether its sender wants to be told that it came.
    pub ack: bool,
    /// The sending device's prekey, as it offers it (prekeys.rs).
    pub fs: Option<Map>,
}

impl Envelope {
    /// One that no answer is asked for.
    pub fn new(kind: &str, body: Map, now: i64) -> Self {
        Self { id: hex(&random::<8>()), kind: kind.into(), body, at: now, ack: false, fs: None }
    }

    /// What tells its sender that it came, where they want to be told.
    pub fn answer(&self, now: i64) -> Option<Self> {
        let mut body = Map::default();
        body.set("i", self.id.as_str());
        self.ack.then(|| Self::new(ANSWER, body, now))
    }

    pub fn read(bytes: &[u8]) -> Option<Self> {
        let Json::Map(mut all) = Json::read(str::from_utf8(bytes).ok()?)? else { return None };
        let id = all.get("i")?.str().filter(|id| (1..=64).contains(&units::length(id)))?.into();
        let kind = all.get("k")?.str()?.into();
        let at = match all.get("a") {
            None | Some(Json::Null) => 0,
            Some(at) => at.whole()?,
        };
        let ack = !all.get("n").is_some_and(Json::is_one);
        let body = match all.remove("b") {
            None | Some(Json::Null) => Map::default(),
            Some(Json::Map(body)) => body,
            Some(_) => return None,
        };
        let fs = if let Some(Json::Map(fs)) = all.remove("f") { Some(fs) } else { None };
        Some(Self { id, kind, body, at, ack, fs })
    }

    pub fn write(&self) -> Vec<u8> {
        let mut all = Map::default();
        all.set("i", self.id.as_str());
        all.set("k", self.kind.as_str());
        all.set("a", self.at);
        if !self.body.0.is_empty() {
            all.set("b", self.body.clone());
        }
        if !self.ack {
            all.set("n", 1);
        }
        if let Some(fs) = &self.fs {
            all.set("f", fs.clone());
        }
        Json::Map(all).to_string().into_bytes()
    }

    /// What its body has under `key`, where that is a text.
    pub fn says(&self, key: &str) -> Option<&str> {
        self.body.get(key)?.str()
    }

    /// Whether it is nothing anyone wrote: a profile, a receipt, that someone is typing. A route that keeps packets for a
    /// closed app says so of it, and the app doesn't take it for a new message.
    pub fn nobody_wrote(&self) -> bool {
        match self.kind.as_str() {
            "buddy" => matches!(self.says("s"), Some("me" | "bn" | "vo" | "ga")),
            "vouch" | "home" | "typing" | ANSWER | "ping" => true,
            _ => false,
        }
    }

    /// Whether it says only how something stands this moment, and is said again or lapses by itself: that it came may be
    /// written minutes later. What has something done is none of these.
    pub fn passing(&self) -> bool {
        match self.kind.as_str() {
            "typing" | ANSWER | "ping" => true,
            "voice" => matches!(self.says("t"), Some("rcs" | "rcq")),
            kind => kind.ends_with("-dm-live") || kind.ends_with("-dm") && self.body.0.len() == 1 && self.body.get("here").is_some(),
        }
    }
}
