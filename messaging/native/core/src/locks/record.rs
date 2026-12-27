//! What is kept of the app's lock: never the PIN, only a hash of it that is slow to make. It is kept as the text of a
//! JSON map, where the device keeps its secrets.
use super::code::read_base32;
use crate::files::is_hex;
use crate::json;
use crate::json::{Json, Map};
use crate::spaces::put;
use crate::time::MINUTE;
use zeroize::Zeroizing;

/// How long the app may be left before it locks, in seconds, as a person may choose.
pub const AFTER: [i64; 4] = [0, 60, 300, 3600];

#[derive(Clone)]
pub struct Record {
    /// In hex, as the hash is.
    pub salt: String,
    pub hash: Zeroizing<String>,
    /// What the hash cost to make, in KiB of memory and times gone over it.
    pub memory: i64,
    pub passes: i64,
    pub after: i64,
    /// Whether a fingerprint or a face does in the PIN's place.
    pub finger: bool,
    /// Wrong tries in a row, and until when no other is looked at. They are kept, so that starting again gives none anew.
    pub fails: i64,
    pub until: i64,
    /// An authenticator app's secret, in base 32, and the last step a code was taken for.
    pub code: Option<Zeroizing<String>>,
    pub step: i64,
    /// Whom the security keys know the person as, in hex.
    pub user: Option<String>,
    pub keys: Vec<Key>,
    /// What a later version keeps besides.
    pub rest: Map,
}

/// A security key that was added: its id as it said it, its public point in hex, and how often it had signed.
#[derive(Clone)]
pub struct Key {
    pub id: String,
    pub point: String,
    pub name: String,
    pub count: i64,
    rest: Map,
}

impl Record {
    pub fn new(salt: &[u8], hash: &[u8], memory: i64, passes: i64) -> Self {
        let (salt, hash) = (crate::files::hex(salt), crate::files::hex(hash).into());
        let (finger, code, user, keys, rest) = (false, None, None, Vec::new(), Map::default());
        Self { salt, hash, memory, passes, after: 60, finger, fails: 0, until: 0, code, step: 0, user, keys, rest }
    }

    /// None for what no PIN can be checked against. What can't be read of the second step is left out.
    pub fn read(text: &str) -> Option<Self> {
        let it = Zeroizing::new(Json::read(text)?);
        let bytes = |key| it.get_str(key).filter(|hex| !hex.is_empty() && hex.len() % 2 == 0 && is_hex(hex, hex.len()));
        let number = |key| it.get(key).and_then(Json::int);
        let or_none = |key| number(key).unwrap_or(0).max(0);
        Some(Self {
            salt: bytes("salt").filter(|_| it.get_str("kdf") == Some("argon2id"))?.into(),
            hash: bytes("hash")?.to_owned().into(),
            memory: number("m").filter(|m| *m >= 8)?,
            passes: number("t").filter(|t| *t >= 1)?,
            after: number("after").filter(|it| AFTER.contains(it)).unwrap_or(60),
            finger: it.get("bio") == Some(&true.into()),
            fails: or_none("fails"),
            until: or_none("until"),
            code: it.get_str("code").filter(|code| read_base32(code).is_some_and(|it| it.len() >= 10)).map(|it| it.to_owned().into()),
            step: or_none("codeStep"),
            user: it.get_str("keyUser").filter(|it| is_hex(it, 32)).map(Into::into),
            keys: it.get("keys").and_then(Json::list).unwrap_or_default().iter().filter_map(Key::read).collect(),
            rest: it.rest(&["v", "kdf", "salt", "hash", "m", "t", "after", "bio", "fails", "until", "code", "codeStep", "keyUser", "keys"]),
        })
    }

    pub fn text(&self) -> Zeroizing<String> {
        let mut out = json!({
            "v": 2, "kdf": "argon2id", "salt": &*self.salt, "hash": &**self.hash, "m": self.memory, "t": self.passes,
            "after": self.after, "bio": self.finger, "fails": self.fails, "until": self.until,
        })
        .into_map();
        put(&mut out, "code", self.code.as_ref().map(|it| it.as_str()));
        put(&mut out, "codeStep", self.code.as_ref().map(|_| self.step));
        put(&mut out, "keyUser", self.user.as_deref());
        put(&mut out, "keys", (!self.keys.is_empty()).then(|| self.keys.iter().map(Key::json).collect::<Vec<_>>()));
        out.0.extend(self.rest.0.iter().cloned());
        Zeroizing::new(Json::from(out)).secret()
    }

    pub fn has_second(&self) -> bool {
        self.code.is_some() || !self.keys.is_empty()
    }
}

impl Key {
    pub fn new(id: &str, point: &[u8], name: &str, count: i64) -> Self {
        Self { id: id.into(), point: crate::files::hex(point), name: named(name), count, rest: Map::default() }
    }

    fn read(it: &Json) -> Option<Self> {
        Some(Self {
            id: it.get_str("id").filter(|id| !id.is_empty())?.into(),
            point: it.get_str("xy").filter(|xy| is_hex(xy, 128))?.into(),
            name: named(&it.get_text("name").unwrap_or_default()),
            count: it.get("n").and_then(Json::int).unwrap_or(0).max(0),
            rest: it.rest(&["id", "xy", "name", "n"]),
        })
    }

    fn json(&self) -> Json {
        let mut out = json!({"id": &*self.id, "xy": &*self.point, "name": &*self.name, "n": self.count}).into_map();
        out.0.extend(self.rest.0.iter().cloned());
        out.into()
    }
}

fn named(name: &str) -> String {
    if name.is_empty() { "Security key" } else { name }.into()
}

/// How long nothing is taken after so many wrong tries in a row, in milliseconds.
pub fn wait_after(fails: i64) -> i64 {
    match fails {
        ..5 => 0,
        5 => MINUTE / 2,
        6 => MINUTE,
        7 => 5 * MINUTE,
        8 => 15 * MINUTE,
        _ => 60 * MINUTE,
    }
}
