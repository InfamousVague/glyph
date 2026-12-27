//! That an account goes on under another key: signed by the old key, and by the new one over what the old one signed. It
//! never runs out.
use super::{Key, MINUTE, NAME, Signature, bytes, is_hex, name, name_bytes, time};
use crate::crypto::signed_by;
use crate::json;
use crate::json::Json;
use crate::text::base64;

/// How far ahead of this device's clock a move may be signed.
const AHEAD: i64 = 10 * MINUTE;

#[derive(Clone, Debug, PartialEq)]
pub struct Move {
    pub old: String,
    pub old_key: Key,
    pub new: String,
    pub new_key: Key,
    pub at: i64,
    /// The device it was made on, if the account lists it.
    pub device: String,
    pub old_signature: Signature,
    pub new_signature: Signature,
}

impl Move {
    /// One still to be signed, by the old key and then by the new. None for what no move can say.
    pub fn unsigned(old_key: Key, new_key: Key, device: &str, at: i64) -> Option<Self> {
        let (old, new, device) = (name(&old_key), name(&new_key), device.into());
        let it = Self { old, old_key, new, new_key, at, device, old_signature: [0; 64], new_signature: [0; 64] };
        it.fits().then_some(it)
    }

    /// The move `json` is, where both keys signed it; from the account `old`, where that is known.
    pub fn check(json: &Json, now: i64, old: Option<&str>) -> Option<Self> {
        let it = Self {
            old: json.get_str("o")?.into(),
            old_key: bytes(json, "ok")?,
            new: json.get_str("n")?.into(),
            new_key: bytes(json, "nk")?,
            at: time(json, "t")?,
            device: json.get_str("d")?.into(),
            old_signature: bytes(json, "so")?,
            new_signature: bytes(json, "sn")?,
        };
        let theirs = old.is_none_or(|old| old == it.old);
        let good = json.get("v").is_some_and(Json::is_one) && theirs && it.fits() && it.at <= now.saturating_add(AHEAD);
        let signed = || {
            signed_by(&it.old, &it.old_key, &it.words_to_sign(), &it.old_signature)
                && signed_by(&it.new, &it.new_key, &it.words_to_countersign(), &it.new_signature)
        };
        (good && signed()).then_some(it)
    }

    fn fits(&self) -> bool {
        self.old != self.new && (self.device.is_empty() || is_hex(&self.device, NAME))
    }

    /// What the old key signs.
    pub fn words_to_sign(&self) -> Vec<u8> {
        let mut words = b"ghost-move v1\n".to_vec();
        for (name, key) in [(&self.old, &self.old_key), (&self.new, &self.new_key)] {
            words.extend(name_bytes(name));
            words.extend(key);
        }
        words.extend(self.at.to_be_bytes());
        words.push(self.device.len() as u8);
        words.extend(self.device.as_bytes());
        words
    }

    /// What the new key signs, once the old one has.
    pub fn words_to_countersign(&self) -> Vec<u8> {
        [&self.words_to_sign()[..], &self.old_signature].concat()
    }

    pub fn to_json(&self) -> Json {
        json!({
            "v": 1, "o": self.old.as_str(), "ok": base64::encode(&self.old_key), "n": self.new.as_str(), "nk": base64::encode(&self.new_key),
            "t": self.at, "d": self.device.as_str(), "so": base64::encode(&self.old_signature), "sn": base64::encode(&self.new_signature),
        })
    }
}
