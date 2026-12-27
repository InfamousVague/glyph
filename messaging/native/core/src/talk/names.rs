//! What a call is known by: a space's seed, from which come the names of its rooms and the keys to them, and the forms a
//! space goes from hand to hand in.
use crate::circles::keys::{BlendKeys, CircleKeys, Purpose};
use crate::circles::links::{SITE, after_hash, is_code, marked};
use crate::circles::record::{SpaceKind as Kind, derived};
use crate::circles::welcome::guarded_name;
use crate::crypto::is_key;
use crate::crypto::{BOUND, random, seal, sha256, unseal};
use crate::files::hex;
use crate::files::is_hex;
use crate::json;
use crate::json::Json;
use crate::text::base64;

/// What a call between two friends has in place of a group. It is nobody's space, and stands in no list.
const FRIENDS: &str = "call";

crate::wire! {
    /// A space, a group's call or a friend's, as whoever comes into it has to know it.
    pub struct CallChannel {
        /// 32 bytes in hex.
        pub seed: String,
        pub name: String,
        pub group: Option<String>,
        /// It was made on this device.
        pub mine: bool,
        /// The public key of whoever made it, who decides on its roles. Empty where that is not known.
        pub owner: String,
        pub kind: Kind,
        /// The circle it is one of, and whether other circles share it.
        pub circle: Option<String>,
        pub blend: bool,
        /// The owner whose signed list of admins the relay lets into the call.
        pub admins_only_by: Option<String>,
    }
}
pub use CallChannel as Channel;

/// What came in a call's room.
#[derive(Debug, PartialEq)]
pub enum Opened {
    Said(Vec<u8>),
    /// It is under a key this device has not got yet.
    KeyWanted,
    /// Nothing to go by: broken, or under a key someone put out of the circle has.
    Nothing,
}

impl Channel {
    pub fn new(name: &str, owner: &str, kind: Kind) -> Self {
        Self { mine: true, owner: owner.into(), kind, ..Self::of(hex(&random::<32>()), name, None) }
    }
    pub fn of_group(id: &str, name: &str) -> Self {
        Self::of(hex(&sha256(format!("ghost-voice group|{id}").as_bytes())), name, Some(id))
    }
    /// The call between two people: the same whoever calls.
    pub fn of_friends(me: &str, other: &str, name: &str) -> Self {
        let (a, b) = if me < other { (me, other) } else { (other, me) };
        Self::of(hex(&sha256(format!("ghost-voice call|{a}|{b}").as_bytes())), name, Some(FRIENDS))
    }
    fn of(seed: String, name: &str, group: Option<&str>) -> Self {
        let (group, owner) = (group.map(Into::into), String::new());
        Self { seed, name: name.into(), group, mine: false, owner, kind: Kind::Voice, circle: None, blend: false, admins_only_by: None }
    }
    #[cfg(test)]
    pub fn is_friends(&self) -> bool {
        self.group.as_deref() == Some(FRIENDS)
    }

    // The rooms at the relay: a call's, and the one its chat is in.

    pub fn room(&self) -> String {
        let bound = self.admins_only_by.as_ref().and_then(|by| guarded_name("ghost-adm|", &self.derived("admins-only room")[..16], by));
        bound.unwrap_or_else(|| self.name_of("voice room"))
    }
    /// What the relay is told beside the owner's key, to see that the room is that owner's.
    pub fn admins_only_base(&self) -> String {
        self.name_of("admins-only room")
    }
    pub fn token(&self) -> String {
        hex(&self.derived("voice token"))
    }
    pub fn key(&self) -> Vec<u8> {
        self.derived("voice key")
    }
    pub fn chat_room(&self) -> String {
        self.name_of("hangout room")
    }
    pub fn chat_token(&self) -> String {
        hex(&self.derived("hangout token"))
    }
    fn derived(&self, what: &str) -> Vec<u8> {
        derived(&self.seed, what)
    }
    fn name_of(&self, what: &str) -> String {
        hex(&self.derived(what)[..16])
    }

    /// `clear` sealed for the call: under the blend's or the circle's newest key where it has one, or whoever was put out
    /// could set up a call there and hear what is offered. None while that key is wanted.
    pub fn seal<'a>(&self, circles: impl Into<Option<&'a CircleKeys>>, blends: &BlendKeys, clear: &[u8]) -> Option<Vec<u8>> {
        match &self.circle {
            _ if self.blend => blends.seal(&self.seed, &self.key(), Purpose::Call, clear),
            Some(circle) => circles.into()?.seal(circle, &self.key(), Purpose::Call, clear),
            None => Some(seal(&self.key(), BOUND, clear)),
        }
    }
    pub fn open<'a>(&self, circles: impl Into<Option<&'a CircleKeys>>, blends: &BlendKeys, bytes: &[u8], now: i64) -> Opened {
        let it = match &self.circle {
            _ if self.blend => blends.open(&self.seed, &self.key(), Purpose::Call, bytes, now),
            Some(circle) => match circles.into() {
                Some(keys) => keys.open(circle, &self.key(), Purpose::Call, bytes, now),
                None => return Opened::KeyWanted,
            },
            None => return unseal(&self.key(), BOUND, bytes).map_or(Opened::Nothing, Opened::Said),
        };
        match it.clear {
            None if it.unknown => Opened::KeyWanted,
            // A circle that was taken out of a blend still has the space's own key.
            Some(clear) if !(it.stale || self.blend && it.plain) => Opened::Said(clear),
            _ => Opened::Nothing,
        }
    }

    /// As it is kept.
    pub fn json(&self) -> Json {
        let mut out = json!({"s": self.seed.as_str(), "n": self.name.as_str()});
        let Json::Map(to) = &mut out else { return out };
        if self.mine {
            to.set("m", 1);
        }
        if !self.owner.is_empty() {
            to.set("o", self.owner.as_str());
        }
        if self.kind != Kind::Voice {
            to.set("k", self.kind.word());
        }
        out
    }
    pub fn read(j: &Json) -> Option<Self> {
        let seed = j.get("s")?.str().filter(|seed| is_hex(seed, 64))?.to_owned();
        let owner = j.get("o").and_then(Json::str).filter(|owner| is_key(owner)).unwrap_or_default().into();
        let kind = j.get("k").and_then(Json::str).map_or(Kind::Voice, Kind::of);
        Some(Self { owner, kind, mine: j.get("m").is_some_and(Json::is_one), ..Self::of(seed, &j.get_text("n")?, None) })
    }

    /// As this account's other devices are told of it: with all they need to come into the call.
    pub fn whole_json(&self) -> Json {
        let mut out = self.json();
        let Json::Map(to) = &mut out else { return out };
        for (key, one) in [("g", &self.group), ("c", &self.circle)] {
            if let Some(one) = one {
                to.set(key, one.as_str());
            }
        }
        if self.blend {
            to.set("b", 1);
        }
        if let Some(by) = &self.admins_only_by {
            to.set("a", by.as_str());
        }
        out
    }
    pub fn read_whole(j: &Json) -> Option<Self> {
        let admins_only_by = j.get_text("a").filter(|by| is_key(by));
        Some(Self { group: j.get_text("g"), circle: j.get_text("c"), blend: j.get("b").is_some_and(Json::is_one), admins_only_by, ..Self::read(j)? })
    }

    /// A link that lets anyone in, from a browser too. All that counts stands after its `#`. The relay is named where it is
    /// not one of Uplink's own.
    pub fn link(&self, relay: Option<&str>) -> String {
        let mut link = format!("{SITE}/join/#{}.{}", self.seed, base64::for_link(self.name.as_bytes()));
        for more in [self.owner.as_str(), if self.kind == Kind::Voice { "" } else { self.kind.word() }] {
            if !more.is_empty() {
                link = link + "." + more;
            }
        }
        marked(link, relay)
    }
    /// The space a link, or what stands after its `#`, is of.
    pub fn from_link(link: &str) -> Option<Self> {
        let mut parts = after_hash(link).split('.').peekable();
        let seed = parts.next().filter(|seed| is_hex(seed, 64))?;
        let name = parts.next().unwrap_or_default();
        let owner = parts.next_if(|part| is_key(part)).unwrap_or_default();
        let kind = parts.next().map(|word| Some(Kind::of(word)).filter(|kind| kind.word() == word));
        (name.bytes().all(is_code) && kind != Some(None) && parts.next().is_none()).then_some(())?;
        let name = base64::from_link(name).and_then(|name| String::from_utf8(name).ok()).filter(|name| !name.is_empty());
        let it = Self::of(seed.into(), name.as_deref().unwrap_or("Space"), None);
        Some(Self { owner: owner.into(), kind: kind.flatten().unwrap_or(Kind::Voice), ..it })
    }
}
