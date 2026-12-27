//! An account's recovery words, and everything that is made from them. They are BIP-39's: twelve words of a list of 2048,
//! which are 128 random bits and a checksum. The same words come to the same keys for ever. Down the path Ethereum's
//! wallets take they come to the account's own key, whose address is the account's; and by HKDF, each under a name of its
//! own, to the identity the account is known by and the keys its devices share.
//!
//! Whoever has the words is the account. So words and keys are wiped once they were used, nothing that holds one can be
//! printed, and no error says one.
use crate::crypto::{chain_key, chain_sign, checksummed, hkdf, keccak256, key_fits, random, sha256, sign, words_seed};
use crate::files::hex;
use crate::json;
use crate::json::{Json, Map};
use crate::money::tx::text_hash;
use crate::text::{base64, fold, is_gap};
use std::sync::LazyLock;
use zeroize::Zeroizing;

/// The list, in its order: a word's place in it is its number.
static LIST: LazyLock<Vec<&str>> = LazyLock::new(|| include_str!("words.txt").lines().collect());

/// m/44'/60'/0'/0/0, the first account of a wallet.
const PATH: [u32; 5] = [(1 << 31) + 44, (1 << 31) + 60, 1 << 31, 0, 0];

/// Under what HKDF makes the keys of an account.
pub(super) const SALT: &[u8] = b"ghost-account v1";

/// Recovery words that add up, with one space between them.
#[derive(Clone)]
pub struct Words(Zeroizing<String>);

impl Words {
    /// Twelve that were never anyone's.
    pub fn new() -> Self {
        Self::of(&*Zeroizing::new(random::<16>()))
    }

    /// The words 16 to 32 bytes are written in, by eleven bits each.
    fn of(bytes: &[u8]) -> Self {
        let bits = Zeroizing::new([bytes, &sha256(bytes)[..1], &[0; 2]].concat());
        let number = |at: usize| u32::from_be_bytes([0, bits[at / 8], bits[at / 8 + 1], bits[at / 8 + 2]]) >> (13 - at % 8) & 2047;
        let words = (0..bytes.len() / 4 * 3).map(|i| LIST[number(i * 11) as usize]);
        Self(Zeroizing::new(words.collect::<Vec<_>>().join(" ")))
    }

    /// Those that were typed or kept: 12, 15, 18, 21 or 24 of the list, whatever is between them. None where the checksum
    /// says that one was copied wrong, or two changed places.
    pub fn read(typed: &str) -> Option<Self> {
        let small = Zeroizing::new(fold(typed).collect::<String>());
        let words: Vec<_> = split(&small).take(25).collect();
        let (count, thirds) = (words.len(), words.len() / 3);
        ((12..=24).contains(&count) && count % 3 == 0).then_some(())?;
        let mut bits = Zeroizing::new([0_u8; 35]);
        for (i, word) in words.iter().enumerate() {
            let (at, number) = (i * 11, LIST.binary_search(word).ok()? as u32);
            let three = Zeroizing::new((number << (13 - at % 8)).to_be_bytes());
            bits[at / 8..].iter_mut().zip(&three[1..]).for_each(|(to, from)| *to |= from);
        }
        let (bytes, check) = bits.split_at(thirds * 4);
        (sha256(bytes)[0] >> (8 - thirds) == check[0] >> (8 - thirds)).then(|| Self(Zeroizing::new(words.join(" "))))
    }

    /// As they are kept, shown and sealed.
    pub fn text(&self) -> &str {
        &self.0
    }

    pub fn keys(&self) -> Keys {
        let seed = Zeroizing::new(words_seed(&self.0, ""));
        let key = Zeroizing::new(chain_key(&seed, PATH.into()).expect("a key, as all words but one in 2^127 have"));
        let address = address_of(&key);
        Keys { seed, key, address }
    }
}

/// Those of the words that were typed that are none of the list's.
pub fn strange(typed: &str) -> Vec<String> {
    split(&fold(typed).collect::<String>()).filter(|word| LIST.binary_search(word).is_err()).map(str::to_owned).collect()
}

fn split(typed: &str) -> impl Iterator<Item = &str> {
    typed.split(|c| c == ',' || is_gap(c)).filter(|word| !word.is_empty())
}

fn address_of(key: &[u8]) -> String {
    let public = crate::crypto::chain_public(key).expect("a private key");
    checksummed(&hex(&keccak256(&public[1..])[12..]))
}

/// What an account's words come to. Held for as long as something is signed or opened with it, and no longer.
#[derive(Clone)]
pub struct Keys {
    seed: Zeroizing<Vec<u8>>,
    key: Zeroizing<Vec<u8>>,
    address: String,
}

impl Keys {
    /// The account's address, with its checksum.
    pub fn address(&self) -> &str {
        &self.address
    }

    /// What the keys its devices share are made from ([`super::kept`]).
    pub fn seed(&self) -> &[u8] {
        &self.seed
    }

    /// The private key of the identity that the words make, for an account that began with them.
    pub fn identity(&self) -> Zeroizing<Vec<u8>> {
        let nth = |i: u32| self.derived(&format!("ghost identity p256 v1|{i}"));
        (0..).map(nth).find(|key| key_fits(key)).expect("a key")
    }

    /// The key for one use, by its name.
    pub(super) fn derived(&self, name: &str) -> Zeroizing<Vec<u8>> {
        Zeroizing::new(hkdf(&self.seed, SALT, name.as_bytes(), 32))
    }

    /// The account's signature under a text, as a wallet signs one.
    pub fn sign(&self, text: &str) -> String {
        hex(&chain_sign(&self.key, &text_hash(text)).expect("a private key"))
    }

    /// Something asked of the relay in the account's name: `op`, and what goes with it. `by` is the name the relay knows
    /// this connection by, so that nobody can say it again from another.
    pub fn ask(&self, dir: &str, op: &str, by: &str, with: Map, now: i64) -> Json {
        let mut body = json!({"op": op, "a": self.address(), "by": by, "at": now}).into_map();
        body.0.extend(with.0);
        let body = Json::from(body).to_string();
        let sig = self.sign(&body);
        json!({"dir": dir, "body": body, "sig": sig})
    }
}

/// The word of the identity whose private key is `identity` that it belongs to the account at `address`.
pub(super) fn bound(identity: &[u8], address: &str) -> Option<String> {
    Some(base64::encode(&sign(identity, format!("ghost-account bind v1|{}", address.to_lowercase()).as_bytes())?))
}
