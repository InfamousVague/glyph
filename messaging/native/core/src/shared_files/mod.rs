//! The files that a space's people share, and those an account keeps for itself: the list that every device makes alike,
//! what is asked of the relay that has them, files on their way up and down, a folder on a computer kept the same, and what
//! two devices nearby hand each other.
#![allow(dead_code)] // until the app asks it
pub(crate) mod book;
mod client;
pub(crate) mod deals;
pub(crate) mod device;
mod downloads;
mod drop;
pub(crate) mod engine;
pub(crate) mod folder;
pub(crate) mod incoming;
mod inside;
mod kept;
mod kinds;
mod list;
mod log;
pub(crate) mod model;
pub(crate) mod nearby;
pub(crate) mod platform;
pub(crate) mod receive;
pub(crate) mod screen;
pub(crate) mod send;
pub(crate) mod store;
pub(crate) mod stream;
mod sync;
#[cfg(test)]
mod tests;
mod uploads;

use crate::crypto::derive;
use crate::files::hex;
use crate::spaces::unhex;
pub use kinds::Kind;
pub(crate) use kinds::kept_ending;

/// How many bytes of a file each sealed chunk of a new one holds, and how many more it has when it is sealed.
pub const CHUNK: i64 = 256 * 1024;
pub const TAG: i64 = 16;

/// How many chunks a file of `size` is sealed in. An empty one is one chunk with nothing in it.
pub fn chunks(size: i64, chunk: i64) -> i64 {
    (size.max(1) - 1) / chunk + 1
}
pub fn sealed_size(size: i64, chunk: i64) -> i64 {
    size + TAG * chunks(size, chunk)
}

/// What a space's files are known by on the relay and opened with, each made from its seed.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub room: String,
    pub token: String,
    pub key: Vec<u8>,
}

impl Place {
    /// None for what is no seed.
    pub fn of(seed: &str) -> Option<Self> {
        let seed = unhex(seed).filter(|it| it.len() == 32)?;
        let made = |what| derive(&seed, what);
        Some(Self { room: hex(&made("files room")[..16]), token: hex(&made("files token")), key: made("files key").to_vec() })
    }
}

/// The seed of the files an account keeps for itself, from the key its devices share.
pub fn seed_of_own(shared_key: &[u8]) -> String {
    hex(&derive(shared_key, "my files seed"))
}

/// The private key that every device of an account writes to its own files with. One key for all, since the relay lets a
/// file be finished and removed only by whoever began it. Its public key is the owner of those files, which is how they are
/// told from a space's.
pub fn key_of_own(seed: &str) -> Option<Vec<u8>> {
    // One under the curve's order. What is made is brought under it and never refused.
    const MOST: [u128; 2] = [0xffff_ffff_0000_0000_ffff_ffff_ffff_ffff, 0xbce6_faad_a717_9e84_f3b9_cac2_fc63_2550];
    let made: [u8; 32] = derive(&unhex(seed)?, "my files signer").as_slice().try_into().ok()?;
    let [mut high, mut low] = [&made[..16], &made[16..]].map(|it| u128::from_be_bytes(it.try_into().expect("half of it")));
    if [high, low] >= MOST {
        let (rest, less) = low.overflowing_sub(MOST[1]);
        [high, low] = [high - MOST[0] - u128::from(less), rest];
    }
    let (next, more) = low.overflowing_add(1);
    Some([(high + u128::from(more)).to_be_bytes(), next.to_be_bytes()].concat())
}

/// A text for comparing and sorting, one letter for each.
fn lower(text: &str) -> String {
    text.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect()
}

/// Something done at most once in so long, however often it is asked for.
struct Pace {
    every: i64,
    last: i64,
    asked: bool,
}

impl Pace {
    fn new(every: i64) -> Self {
        Self { every, last: 0, asked: false }
    }

    /// Whether to do it now.
    fn due(&mut self, now: i64) -> bool {
        let is_due = self.wake().is_some_and(|it| it <= now);
        if is_due {
            (self.asked, self.last) = (false, now);
        }
        is_due
    }

    fn wake(&self) -> Option<i64> {
        self.asked.then_some(self.last + self.every)
    }
}
