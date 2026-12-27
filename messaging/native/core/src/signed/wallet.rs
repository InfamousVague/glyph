//! An account's signed word that a wallet is its own, so that what friends send goes there and nowhere else. The newest
//! word stands.
use super::{DAY, Signature, bytes, signed_by};
use crate::crypto::checksummed;
use crate::json;
use crate::json::Json;
use crate::text::{base64, units};

#[derive(Clone, Debug, PartialEq)]
pub struct WalletWord {
    pub chain: i64,
    /// With its checksum.
    pub address: String,
    pub at: i64,
    pub signature: Signature,
}

impl WalletWord {
    /// One still to be signed, later than the account's word before it, whatever the clock says.
    pub fn unsigned(chain: i64, address: &str, before: Option<&Self>, now: i64) -> Option<Self> {
        let at = before.map_or(now, |before| now.max(before.at.saturating_add(1)));
        Some(Self { chain, address: read_wallet(address)?, at, signature: [0; 64] })
    }

    /// The word `json` is; whose it is [`Self::is_from`] says.
    pub fn read(json: &Json) -> Option<Self> {
        let at = json.get("t")?.int().filter(|&at| at > 0)?;
        Some(Self { chain: json.get("c")?.int()?, address: read_wallet(json.get_str("a")?)?, at, signature: bytes(json, "s")? })
    }

    pub fn words_to_sign(&self, name: &str) -> Vec<u8> {
        format!("ghost-wallet v1\n{name}\n{}\n{}\n{}", self.chain, self.address.to_ascii_lowercase(), self.at).into()
    }

    /// Whether the account `name`, whose key is `key`, signed it.
    pub fn is_from(&self, name: &str, key: &str) -> bool {
        signed_by(name, key, &self.words_to_sign(name), &self.signature)
    }

    pub fn to_json(&self) -> Json {
        json!({"c": self.chain, "a": self.address.as_str(), "t": self.at, "s": base64::encode(&self.signature)})
    }
}

/// The word a friend said, where it is theirs and newer than the one `held` of theirs, if that is theirs too.
pub fn newer_wallet(held: Option<&WalletWord>, said: &Json, name: &str, key: &str, now: i64) -> Option<WalletWord> {
    let word = WalletWord::read(said).filter(|word| word.at <= now.saturating_add(DAY))?;
    let stands = held.is_some_and(|held| held.at >= word.at && held.is_from(name, key));
    (!stands && word.is_from(name, key)).then_some(word)
}

/// A wallet's address with its checksum: `0x` and forty hex digits. One in capitals and small letters mixed must have the
/// checksum's own.
pub fn read_wallet(typed: &str) -> Option<String> {
    let typed = units::trim(typed);
    let digits = typed.strip_prefix("0x").filter(|digits| digits.len() == 40 && digits.bytes().all(|c| c.is_ascii_hexdigit()))?;
    let small = digits.to_ascii_lowercase();
    let address = checksummed(&small);
    (typed == address || digits == small || digits == small.to_ascii_uppercase()).then_some(address)
}
