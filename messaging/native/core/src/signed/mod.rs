//! What an account signs for others to believe, and the small rules about people: where an account lives and that it
//! moved, whom it vouches for, which wallet is its own; usernames, links that add someone, safety numbers and
//! cards of files.
//!
//! These are rules: nothing here knows the time or keeps anything. What an account signs is made here with no
//! signature on it, `words_to_sign` gives the bytes, and whoever holds the key puts the signature in. What others signed
//! is believed only after it is read and checked here, and none of its letters are ever mended.
mod add_link;
mod file_card;
mod home;
mod moves;
mod names;
mod safety;
#[cfg(test)]
mod tests;
mod vouches;
mod wallet;

pub use file_card::{FileCard, preview, size};
pub use home::{GOOD_FOR, HomeRecord, MOST_HOMES};
pub use moves::Move;
pub use names::{is_username, split_username, tidy_username};
pub use vouches::{Vouch, Vouches};
pub use wallet::{WalletWord, newer_wallet, read_wallet};

use crate::crypto::name_of;
use crate::files::{is_hex, unhex};
use crate::json::Json;
use crate::text::base64;
use crate::time::{DAY, MINUTE};
use crate::{calls, wire};
use add_link::AddLink;
use file_card::Card;
use safety::Scanned;

/// A key, as an account is known by, and what it signs with.
type Key = [u8; 33];
type Signature = [u8; 64];

wire! {
    /// Where an account lives, as it signed it.
    pub struct HomeIs {
        pub name: String,
        pub key: Vec<u8>,
        pub homes: Vec<String>,
        pub count: u32,
        pub at: i64,
        /// As it goes to others, and the host the account is shown at; empty where it has none.
        pub json: String,
        pub host: String,
    }
    /// That an account goes on under another key, as both keys signed it.
    pub struct MoveIs {
        pub old: String,
        pub old_key: Vec<u8>,
        pub to: String,
        pub to_key: Vec<u8>,
        pub at: i64,
        /// The device it was made on, if the account lists it.
        pub device: String,
        pub json: String,
    }
    /// Files on the card a friend sent.
    pub struct FilesSent {
        /// What the space they are kept in is made of: 64 hex digits.
        pub seed: String,
        /// Each of them as the files' own rules read it, a JSON list.
        pub files: String,
    }
    /// A username as it is typed, and the relay it is on, where one is typed after it.
    pub struct Username {
        pub name: String,
        pub relay: Option<String>,
    }
}

calls! {
    now {
        /// The record this is, as JSON, where it is signed and good at `now`: of the account `whose` and with this key in
        /// base64, where they are known.
        pub fn home_check(json: &str, now: i64, whose: Option<&str>, key: Option<&str>) -> Option<HomeIs> {
            HomeRecord::check(&Json::read(json)?, now, whose, key).map(Into::into)
        }
        /// Whether the first of two records of an account is believed, and not the other.
        pub fn home_is_newer(one: &str, other: &str) -> bool {
            let read = |json| HomeRecord::read(&Json::read(json)?);
            read(one).zip(read(other)).is_some_and(|(one, other)| one.is_newer_than(&other))
        }
        /// The move this is, as JSON, where both keys signed it: from the account `old`, where that is known.
        pub fn move_check(json: &str, now: i64, old: Option<&str>) -> Option<MoveIs> {
            Move::check(&Json::read(json)?, now, old).map(Into::into)
        }
        /// What the old key signs for a move to the new one; or with its signature, what the new key signs. None for what no
        /// move can say.
        pub fn move_to_sign(old: &[u8], to: &[u8], device: &str, at: i64, signed: Option<&[u8]>) -> Option<Vec<u8>> {
            let it = Move::unsigned(old.try_into().ok()?, to.try_into().ok()?, device, at)?;
            let Some(signed) = signed else { return Some(it.words_to_sign()) };
            Some(Move { old_signature: signed.try_into().ok()?, ..it }.words_to_countersign())
        }
        /// The move with both signatures.
        pub fn move_signed(old: &[u8], to: &[u8], device: &str, at: i64, by_old: &[u8], by_to: &[u8]) -> Option<MoveIs> {
            let it = Move::unsigned(old.try_into().ok()?, to.try_into().ok()?, device, at)?;
            Some(Move { old_signature: by_old.try_into().ok()?, new_signature: by_to.try_into().ok()?, ..it }.into())
        }
        /// What a link says that adds someone. None for any other text.
        pub fn add_link_read(text: &str) -> Option<AddLink> {
            AddLink::read(text)
        }
        /// The link that adds the account `id` by its `username`. The relay it is on is said only with the account, which holds
        /// what that relay answers to it.
        pub fn add_link(username: &str, id: Option<&str>, relay: Option<&str>, referral: Option<&str>) -> String {
            add_link::add_link(username, id, relay, referral)
        }
        /// Whether it can be a username.
        pub fn username_fits(typed: &str) -> bool {
            is_username(typed)
        }
        pub fn username_split(typed: &str) -> Username {
            let (name, relay) = split_username(typed);
            Username { name, relay }
        }
        /// The sixty digits two accounts share, by their names and keys. None where one is no key.
        pub fn safety_number(my_id: &str, my_key: &str, their_id: &str, their_key: &str) -> Option<String> {
            safety::safety_number(my_id, my_key, their_id, their_key)
        }
        /// The complete groups read aloud, including any leading zeroes.
        pub fn safety_groups(digits: &str) -> Vec<String> {
            let units = digits.encode_utf16().collect::<Vec<_>>();
            units.chunks_exact(5).map(String::from_utf16_lossy).collect()
        }
        pub fn safety_kept_name() -> String {
            "safety_verified".into()
        }
        /// What the code on the other's screen carries.
        pub fn safety_code(digits: &str) -> String {
            safety::safety_code(digits)
        }
        pub fn safety_compare(scanned: &str, digits: &str) -> Scanned {
            safety::compare_safety(scanned, digits)
        }
        /// Whether a friend was compared under the key held for them now. `kept` is every friend who was.
        pub fn safety_was_compared(kept: &str, id: &str, key: &str) -> bool {
            safety::was_compared(kept, id, key)
        }
        /// The friends who were compared, with this one under `key`, or without them.
        pub fn safety_mark(kept: &str, id: &str, key: Option<&str>) -> String {
            safety::mark_compared(kept, id, key)
        }
        /// The 33 bytes of an account's key, in base64 or in hex.
        pub fn account_key(key: &str) -> Option<Vec<u8>> {
            safety::read_key(key).map(Vec::from)
        }
        /// The files that some words from a friend are the card of. None for any other words.
        pub fn files_sent_read(words: &str) -> Option<FilesSent> {
            FileCard::read(words).map(FilesSent::from)
        }
        /// The files of a card that came without its words, as JSON.
        pub fn files_sent_of(card: &str) -> Option<FilesSent> {
            FileCard::from_json(&Json::read(card)?).map(FilesSent::from)
        }
        /// The card of some files, the JSON of `s`, their seed, and `a`, a list of them. None where they are too many.
        pub fn files_sent_card(card: &str) -> Option<Card> {
            FileCard::from_json(&Json::read(card)?).map(|card| card.said())
        }
        /// What a list shows of a message: a card's line, or the message as it is.
        pub fn files_sent_preview(words: &str) -> &str {
            file_card::preview(words)
        }
        /// How many bytes the small picture of each may have where so many files go together.
        pub fn files_sent_picture_room(files: u32) -> u32 {
            file_card::picture_room(files as usize) as u32
        }
        /// The seed of the space an account keeps the files it sends friends in, from the key its devices share.
        pub fn files_sent_seed(shared_key: &[u8]) -> String {
            file_card::seed_of_sent(shared_key)
        }
    }
}

impl From<HomeRecord> for HomeIs {
    fn from(it: HomeRecord) -> Self {
        let (json, host) = (it.to_json().to_string(), it.host().unwrap_or_default());
        Self { name: it.name, key: it.key.into(), homes: it.homes, count: it.count, at: it.at, json, host }
    }
}

impl From<Move> for MoveIs {
    fn from(it: Move) -> Self {
        let json = it.to_json().to_string();
        Self { old: it.old, old_key: it.old_key.into(), to: it.new, to_key: it.new_key.into(), at: it.at, device: it.device, json }
    }
}
impl From<FileCard> for FilesSent {
    fn from(card: FileCard) -> Self {
        Self { seed: card.seed, files: Json::List(card.files).to_string() }
    }
}

/// The hex digits in the name of an account.
const NAME: usize = 32;

fn name(key: &Key) -> String {
    name_of(key).expect("a key of its length")
}

/// The sixteen bytes a name stands for.
fn name_bytes(name: &str) -> Vec<u8> {
    unhex(name).unwrap_or_default()
}

/// Whether the account `name`, whose key is `key` in base64, signed `words`.
fn signed_by(name: &str, key: &str, words: &[u8], signature: &Signature) -> bool {
    base64::decode(key).is_some_and(|key| crate::crypto::signed_by(name, &key, words, signature))
}

/// A field that is `N` bytes in base64.
fn bytes<const N: usize>(json: &Json, field: &str) -> Option<[u8; N]> {
    base64::exactly(json.get_str(field)?)
}

/// A time that is signed: no later than any number every reader of it holds exactly.
fn time(json: &Json, field: &str) -> Option<i64> {
    json.get(field)?.int().filter(|at| (0..1 << 53).contains(at))
}
