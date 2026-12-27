//! Where an account can be reached, as it signed it itself: the addresses of its homes, the first the one it is best
//! asked at. The newest record of an account is believed, for thirty days.
use super::{DAY, Key, MINUTE, Signature, bytes, name, name_bytes, time};
use crate::crypto::signed_by;
use crate::json;
use crate::json::Json;
use crate::relays::address::{canonical, host_of_home};
use crate::text::base64;

/// How far ahead of this device's clock a record may be signed.
const AHEAD: i64 = 5 * MINUTE;
pub const GOOD_FOR: i64 = 30 * DAY;
pub const MOST_HOMES: usize = 3;
const LONGEST: usize = 200;

#[derive(Clone, Debug, PartialEq)]
pub struct HomeRecord {
    pub name: String,
    pub key: Key,
    pub homes: Vec<String>,
    /// One more than the account's record before this one.
    pub count: u32,
    pub at: i64,
    pub signature: Signature,
}

impl HomeRecord {
    /// One still to be signed. None for what no record can say.
    pub fn unsigned(key: Key, homes: Vec<String>, count: u32, at: i64) -> Option<Self> {
        let record = Self { name: name(&key), key, homes, count, at, signature: [0; 64] };
        record.fits().then_some(record)
    }

    /// The record `json` is, whatever is true of it.
    pub fn read(json: &Json) -> Option<Self> {
        let homes = json.get("h")?.list().filter(|homes| homes.len() <= MOST_HOMES)?;
        let record = Self {
            name: json.get_str("a")?.into(),
            key: bytes(json, "k")?,
            homes: homes.iter().map(|home| home.str().map(Into::into)).collect::<Option<_>>()?,
            count: json.get("n")?.int()?.try_into().ok()?,
            at: time(json, "t")?,
            signature: bytes(json, "s")?,
        };
        (json.get("v").is_some_and(Json::is_one) && record.fits()).then_some(record)
    }

    /// The same, where it is signed and good at `now`; of the account `whose` and with this `key` (base64), where they are
    /// known.
    pub fn check(json: &Json, now: i64, whose: Option<&str>, key: Option<&str>) -> Option<Self> {
        let record = Self::read(json)?;
        let theirs = whose.is_none_or(|whose| whose == record.name) && key.is_none_or(|key| key == base64::encode(&record.key));
        let good = theirs && record.at <= now.saturating_add(AHEAD) && now < record.at + GOOD_FOR;
        (good && signed_by(&record.name, &record.key, &record.words_to_sign(), &record.signature)).then_some(record)
    }

    fn fits(&self) -> bool {
        let plain = |home: &String| (1..=LONGEST).contains(&home.len()) && home.bytes().all(|c| c.is_ascii_graphic());
        self.count > 0 && (1..=MOST_HOMES).contains(&self.homes.len()) && self.homes.iter().all(plain)
    }

    pub fn words_to_sign(&self) -> Vec<u8> {
        let mut words = b"ghost-home v1\n".to_vec();
        words.extend(name_bytes(&self.name));
        words.extend(self.count.to_be_bytes());
        words.extend(self.at.to_be_bytes());
        words.push(self.homes.len() as u8);
        for home in &self.homes {
            words.push(home.len() as u8);
            words.extend(home.as_bytes());
        }
        words
    }

    pub fn to_json(&self) -> Json {
        json!({
            "v": 1, "a": self.name.as_str(), "k": base64::encode(&self.key), "h": self.homes.clone(),
            "n": i64::from(self.count), "t": self.at, "s": base64::encode(&self.signature),
        })
    }

    /// Whether this one is believed and not `other`: by the count, then the time, then the signature, so that everyone who
    /// has heard both believes the same one.
    pub fn is_newer_than(&self, other: &Self) -> bool {
        (self.count, self.at, self.signature) > (other.count, other.at, other.signature)
    }

    /// Whether `address` is one of its homes.
    pub fn is_at(&self, address: &str) -> bool {
        self.homes.iter().any(|home| home == address || canonical(home).as_deref() == Some(address))
    }

    /// The host its account is shown at.
    pub fn host(&self) -> Option<String> {
        self.homes.iter().find_map(|home| host_of_home(home))
    }
}
