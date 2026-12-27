//! Safety numbers: sixty digits made of the keys of two accounts. Two people who each see the same ones hold one another's
//! real keys, and nobody is between them.
use super::Key;
use crate::files::unhex;
use crate::json::Json;
use crate::names;
use crate::text::{base64, units};
use sha2::{Digest, Sha512};

/// How often each half is hashed: finding another key with the same half costs as much for every guess.
const ROUNDS: usize = 5200;
const PREFIX: &str = "uplink-safety:1:";

/// The sixty digits two accounts share, the lower half first, so that both see the same. A key is in base64 or in hex; none
/// where one is no key. It takes some milliseconds: it is made once and held.
pub fn safety_number(my_name: &str, my_key: &str, their_name: &str, their_key: &str) -> Option<String> {
    let mut halves = [half(my_name, &read_key(my_key)?), half(their_name, &read_key(their_key)?)];
    halves.sort();
    Some(halves.concat())
}

/// The thirty digits of one side.
fn half(name: &str, key: &Key) -> String {
    let first = Sha512::new().chain_update(b"ghost safety v1").chain_update(key).chain_update(name).finalize();
    let hash = (1..ROUNDS).fold(first, |hash, _| Sha512::new().chain_update(hash).chain_update(key).finalize());
    let five = |bytes: &[u8]| bytes.iter().fold(0, |n, &b| n << 8 | u64::from(b)) % 100_000;
    hash[..30].chunks(5).map(|bytes| format!("{:05}", five(bytes))).collect()
}

pub fn read_key(key: &str) -> Option<Key> {
    let key: Key = if key.len() == 66 { unhex(key)?.try_into().ok()? } else { base64::exactly(key)? };
    matches!(key[0], 2 | 3).then_some(key)
}

/// What the code on the other's screen carries.
pub fn safety_code(digits: &str) -> String {
    format!("{PREFIX}{digits}")
}

names! {
    /// What the code on the other's screen is.
    pub enum Scanned {
        Same,
        /// The safety number of other accounts.
        Other,
        /// No safety number at all.
        NotOne,
    }
}

pub fn compare_safety(scanned: &str, digits: &str) -> Scanned {
    match units::trim(scanned).strip_prefix(PREFIX) {
        Some(theirs) if theirs == digits => Scanned::Same,
        Some(_) => Scanned::Other,
        None => Scanned::NotOne,
    }
}

/// Whether the friend `name` was compared under `key`, the key held for them now. `kept` is every friend who was, as
/// [`mark_compared`] leaves it.
pub fn was_compared(kept: &str, name: &str, key: &str) -> bool {
    Json::read(kept).is_some_and(|kept| kept.get(name).and_then(Json::str) == Some(key))
}

/// The friends who were compared, with this one under `key`, or without them.
pub fn mark_compared(kept: &str, name: &str, key: Option<&str>) -> String {
    let mut all = Json::read(kept).map(Json::into_map).unwrap_or_default();
    all.0.retain(|(_, key)| key.str().is_some());
    match key {
        Some(key) => all.set(name, key),
        None => drop(all.remove(name)),
    }
    Json::Map(all).to_string()
}
