//! An account's backup: who it is, its words and what a new device begins with, packed and sealed twice, once with a key its
//! password makes and once with one of its words. The relay keeps both copies and can open neither. What each copy says of
//! how it was sealed goes with it, so an old one opens after the settings were raised.
use super::words::{Keys, SALT, Words};
use crate::crypto::{argon2id, hkdf, key_fits, random, seal, sha256, unseal};
use crate::files::{gunzip, gzip, hex, unhex};
use crate::json;
use crate::json::Json;
use crate::text::{base64, units};
use std::collections::HashSet;
use zeroize::{Zeroize, Zeroizing};

/// What a password is stretched with: 64 MiB of memory gone over three times, a tenth of a second or two. Less is taken from
/// nobody: a relay that asked for it would be after a proof that it could try passwords against cheaply.
const MEMORY: i64 = 64 * 1024;
const PASSES: i64 = 3;
/// The most a copy may ask for, in KiB and in passes.
const MOST_MEMORY: i64 = 256 * 1024;
const MOST_PASSES: i64 = 10;
const MOST_LANES: i64 = 4;

/// How a password is made into a key, slowly on purpose.
#[derive(Clone, Debug, PartialEq)]
pub struct Stretch {
    salt: Vec<u8>,
    memory: u32,
    passes: u32,
    lanes: u32,
}

impl Stretch {
    /// For a new password.
    pub fn new() -> Self {
        Self { salt: random::<16>().into(), memory: MEMORY as u32, passes: PASSES as u32, lanes: 1 }
    }

    /// As a sealed copy says it, or the relay before it gives one.
    pub fn read(said: &Json) -> Option<Self> {
        (is_first(said) && said.get_str("k") == Some("argon2id")).then_some(())?;
        Self::settings(said, MEMORY, PASSES).filter(|it| it.salt.len() >= 16)
    }

    fn settings(said: &Json, memory: i64, passes: i64) -> Option<Self> {
        let number = |key, least, most| said.get(key)?.whole().filter(|it| (least..=most).contains(it)).map(|it| it as u32);
        let (memory, passes) = (number("m", memory, MOST_MEMORY)?, number("t", passes, MOST_PASSES)?);
        Some(Self { salt: base64::decode(said.get_str("s")?)?, memory, passes, lanes: number("p", 1, MOST_LANES)? })
    }

    pub(super) fn settings_text(&self) -> String {
        json!({"v": 1, "k": "argon2id", "s": base64::encode(&self.salt), "m": self.memory as i64, "t": self.passes as i64, "p": self.lanes as i64})
            .to_string()
    }

    /// Slow: to be done aside.
    pub fn work(self, password: &str) -> PasswordKey {
        let key = argon2id(password.as_bytes(), &self.salt, self.memory, self.passes, self.lanes);
        PasswordKey { key: key.into(), by: self }
    }

    #[cfg(test)]
    pub(super) fn work_quickly(self) -> PasswordKey {
        PasswordKey { key: random::<32>().to_vec().into(), by: self }
    }
}

/// The key a password made. A device keeps it beside the words, so that the backup can be sealed again without the person
/// typing the password each time. It opens no more than the words do.
#[derive(Clone)]
pub struct PasswordKey {
    key: Zeroizing<Vec<u8>>,
    by: Stretch,
}

impl PasswordKey {
    pub fn read(kept: &str) -> Option<Self> {
        let it = Zeroizing::new(Json::read(kept)?);
        let key = Zeroizing::new(base64::decode(it.get_str("k")?)?);
        Some(Self { key, by: Stretch::settings(&it, 1, 1)? }).filter(|it| it.key.len() == 32)
    }

    pub fn text(&self) -> Zeroizing<String> {
        let Stretch { salt, memory, passes, lanes } = &self.by;
        let [memory, passes, lanes] = [memory, passes, lanes].map(|it| i64::from(*it));
        let key = base64::encode(&self.key);
        Zeroizing::new(json!({"k": key, "s": base64::encode(salt), "m": memory, "t": passes, "p": lanes})).secret()
    }

    /// What the relay is shown before it gives the password's copy, in hex. Nothing opens with it.
    pub fn proof(&self) -> String {
        hex(&self.proof_bytes())
    }
    fn proof_bytes(&self) -> Vec<u8> {
        hkdf(&self.key, SALT, b"password auth v1", 32)
    }
    /// What the relay keeps to hold that to.
    pub(super) fn verifier(&self) -> String {
        hex(&sha256(&self.proof_bytes()))
    }
}

/// Whether it says that it is of the first version, the only one there is.
fn is_first(said: &Json) -> bool {
    said.get("v").is_some_and(Json::is_one)
}

/// What a sealed copy is bound to, so that none opens as another account's, or as the other copy.
fn about(address: &str, copy: &str) -> Vec<u8> {
    format!("ghost-account v1|{}|{copy}", address.to_lowercase()).into()
}

/// What a backup has besides who the account is: the profile, the key of the account's lists on the relay, and its friends
/// and circles as each keeps itself.
#[derive(Clone)]
pub struct Carried {
    pub username: String,
    pub name: Json,
    pub bio: Json,
    pub lists_key: Zeroizing<String>,
    pub friends: Zeroizing<Json>,
    pub circles: Zeroizing<Json>,
}

/// What a line of the kept copy is of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Line {
    Friend,
    Circle,
}

/// What both sealed copies hold, as it is written: what a later version adds to it stays in it.
#[derive(Clone)]
pub struct Backup(Zeroizing<Json>);

impl Backup {
    /// Of the account of `words`, whose identity has the private key `identity`: the one its words make, or the one the
    /// device had before it made the account.
    pub fn new(words: &Words, identity: &[u8], with: Carried, now: i64) -> Self {
        let mode = if *words.keys().identity() == identity { "seed" } else { "bound" };
        let Carried { username, name, bio, lists_key, friends, circles } = with;
        Self(Zeroizing::new(json!({
            "v": 1, "w": words.text(), "i": hex(identity), "m": mode, "u": username, "n": name, "b": bio, "k": lists_key.as_str(),
            "f": (*friends).clone(), "c": (*circles).clone(), "at": now,
        })))
    }

    /// None for what is no backup, or one that no account can be made of.
    pub(super) fn read(text: &str) -> Option<Self> {
        let it = Self(Zeroizing::new(Json::read(text)?));
        let is = |key, fits: fn(&Json) -> bool| it.0.get(key).is_none_or(|one| one.is_null() || fits(one));
        let texts = ["m", "u", "n", "b", "k"].iter().all(|key| is(key, |one| one.text().is_some()));
        let fits = is_first(&it.0) && texts && is("f", |one| one.list().is_some()) && is("c", |one| one.list().is_some());
        (fits && Words::read(it.0.get_str("w")?).is_some() && unhex(it.0.get_str("i")?).is_some_and(|key| key_fits(&key))).then_some(it)
    }

    pub(super) fn json(&self) -> &Json {
        &self.0
    }

    pub fn words(&self) -> Words {
        self.0.get_str("w").and_then(Words::read).expect("words that were read")
    }
    pub fn identity(&self) -> Zeroizing<Vec<u8>> {
        Zeroizing::new(self.0.get_str("i").and_then(unhex).expect("a key that was read"))
    }
    /// `seed` where the identity is the one the words make, and `bound` where it is another.
    pub fn mode(&self) -> &str {
        self.0.get_str("m").unwrap_or("seed")
    }
    pub fn carried(&self) -> Carried {
        let text = |key| self.0.get(key).filter(|it| !it.is_null()).cloned().unwrap_or_else(|| "".into());
        let list = |key| Zeroizing::new(self.0.get(key).filter(|it| !it.is_null()).cloned().unwrap_or_else(|| Json::List(vec![])));
        let plain = |key| self.0.get_text(key).unwrap_or_default();
        Carried { username: plain("u"), name: text("n"), bio: text("b"), lists_key: plain("k").into(), friends: list("f"), circles: list("c") }
    }

    fn set(&mut self, key: &str, one: Json) {
        if let Json::Map(it) = &mut *self.0 {
            it.0.iter_mut().filter(|(name, _)| name == key).for_each(|(_, had)| had.zeroize());
            it.set(key, one);
        }
    }

    fn pack(&self) -> Vec<u8> {
        gzip(self.0.secret().as_bytes())
    }
    fn unpack(bytes: &[u8]) -> Option<Self> {
        Self::read(str::from_utf8(&Zeroizing::new(gunzip(bytes)?)).ok()?)
    }

    /// The copy that the password opens.
    pub fn for_password(&self, key: &PasswordKey, address: &str) -> String {
        let Stretch { salt, memory, passes, lanes } = &key.by;
        let [memory, passes, lanes] = [memory, passes, lanes].map(|it| i64::from(*it));
        let sealed = seal(&key.key, &about(address, "password"), &Zeroizing::new(self.pack()));
        let (salt, sealed) = (base64::encode(salt), base64::encode(&sealed));
        json!({"v": 1, "k": "argon2id", "m": memory, "t": passes, "p": lanes, "s": salt, "c": sealed}).to_string()
    }
    /// The copy that the words open.
    pub fn for_words(&self, keys: &Keys) -> String {
        let sealed = seal(&keys.derived(SEAL), &about(keys.address(), "seed"), &Zeroizing::new(self.pack()));
        json!({"v": 1, "k": "seed", "c": base64::encode(&sealed)}).to_string()
    }

    /// None where the password was another, and for a copy that is not this account's own.
    pub fn open_with_password(copy: &str, key: &PasswordKey, address: &str) -> Option<Self> {
        Self::open(copy, "argon2id", &key.key, &about(address, "password"), address)
    }
    pub fn open_with_words(copy: &str, keys: &Keys) -> Option<Self> {
        Self::open(copy, "seed", &keys.derived(SEAL), &about(keys.address(), "seed"), keys.address())
    }
    fn open(copy: &str, kind: &str, key: &[u8], about: &[u8], address: &str) -> Option<Self> {
        let copy = Json::read(copy).filter(|it| is_first(it) && it.get_str("k") == Some(kind))?;
        let clear = Zeroizing::new(unseal(key, about, &base64::decode(copy.get_str("c")?)?)?);
        Self::unpack(&clear).filter(|it| it.words().keys().address().eq_ignore_ascii_case(address))
    }

    /// This device's own, with what the account's other devices added to the `kept` copy and what `stays` of it: a circle
    /// left here stays left, and a friend taken away.
    pub fn joined(&self, kept: &Self, stays: impl Fn(Line, &Json) -> bool, now: i64) -> Self {
        let (own, theirs) = (self.carried(), kept.carried());
        let union = |own: &Json, theirs: &Json, key: &str, line| {
            let own = own.list().unwrap_or_default();
            let have: HashSet<_> = own.iter().filter_map(|one| one.get_str(key)).collect();
            let more = theirs.list().unwrap_or_default().iter();
            let more = more.filter(|one| one.get_str(key).is_some_and(|it| !have.contains(it)) && stays(line, one));
            Json::List(own.iter().chain(more).cloned().collect())
        };
        let mut it = self.clone();
        it.set("f", union(&own.friends, &theirs.friends, "i", Line::Friend));
        it.set("c", union(&own.circles, &theirs.circles, "s", Line::Circle));
        it.set("at", now.into());
        // What a later version keeps in it.
        for (key, one) in kept.0.members() {
            if it.0.get(key).is_none() {
                it.set(key, one.clone());
            }
        }
        it
    }

    /// With the lists' key of the `kept` copy, if that has one: for a device whose own is not known to open them.
    pub(super) fn with_lists_key_of(mut self, kept: &Self) -> Self {
        let key = kept.carried().lists_key;
        if key.len() == 64 {
            self.set("k", key.as_str().into());
        }
        self
    }

    /// Without its friends' pictures and banners, which they say again themselves: for a relay that finds it too big.
    pub fn lighter(&self) -> Self {
        let mut friends = self.carried().friends;
        if let Json::List(all) = &mut *friends {
            for one in all {
                if let Json::Map(one) = one {
                    one.0.retain(|(key, _)| key != "p" && key != "bp");
                }
            }
        }
        let mut it = self.clone();
        it.set("f", (*friends).clone());
        it
    }

    /// Which friends and circles it has, as one short word: whether this device has others than it sealed last.
    pub fn holds(&self) -> String {
        self.carried().holds()
    }
}

impl Carried {
    pub(super) fn holds(&self) -> String {
        let own = self;
        let ids = |all: &Json, key: &str| {
            let said = |one: &Json| one.map().map(|it| it.get(key).map_or("null".into(), |id| id.text().map_or_else(|| id.to_string(), Into::into)));
            let mut ids: Vec<String> = all.list().unwrap_or_default().iter().filter_map(said).collect();
            ids.sort_by(|a, b| units::order(a, b));
            ids.join(",")
        };
        hex(&sha256(format!("{}|{}", ids(&own.friends, "i"), ids(&own.circles, "s")).as_bytes()))
    }
}

/// The name of the key that the words' copy is sealed with.
const SEAL: &str = "ghost backup seal v1";
