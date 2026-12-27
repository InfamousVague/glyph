//! Tips on messages. A chat only says that a tip was made: a line in a chat by username, a packet in a space. It counts
//! once the relay says that it was paid, by the one who says so, to the one who wrote the message, for that message.
use super::relay::TIPS;
use crate::crypto::sha256;
use crate::files::{hex, is_hex};
use crate::json::Json;
use crate::text::units;
use crate::time::MINUTE;
use crate::wire;
use std::collections::{BTreeMap, HashMap};

/// How long what is to be asked about is gathered, and how often a tip is asked about that isn't known: a minute later,
/// two after that, and so on. And how many are asked about at the most.
const GATHER: i64 = 400;
const TRIES: u32 = 8;
const MOST: usize = 4000;

/// What the relay keeps a tip's receipt under, so that it learns nothing of the message: for one in a space, by its room
/// and id.
pub fn hash_in_space(room: &str, message: &str) -> String {
    hex(&sha256(format!("uplink-tip v1\nspace\n{room}\n{message}").as_bytes()))
}
/// For one in a chat of two, whichever of them asks. The two have no name for a message that is the same to both, so the
/// tip's stands in its place.
pub fn hash_in_chat(one: &str, other: &str, tip: &str) -> String {
    let (first, second) = if units::order(one, other).is_gt() { (other, one) } else { (one, other) };
    hex(&sha256(format!("uplink-tip v1\nchat\n{first}\n{second}\n{tip}").as_bytes()))
}

wire! {
    /// A tip that the relay says was paid.
    pub struct Paid {
        pub id: String,
        pub from: String,
        pub to: String,
        pub count: i64,
        /// The hash of what it is for.
        pub of: Option<String>,
    }
}

/// The tips that are known to be paid, while the app runs.
#[derive(Default)]
pub struct Book {
    paid: HashMap<String, Paid>,
    new: Vec<String>,
    /// When the relay is to be asked about each of the others, and how often it was.
    wanted: BTreeMap<String, (i64, u32)>,
}

impl Book {
    /// This account's own, once it is final.
    pub fn made(&mut self, tip: Paid) {
        self.new.push(tip.id.clone());
        self.paid.insert(tip.id.clone(), tip);
    }
    /// Those that are known, or only what is new since [`Self::seen`].
    pub fn paid(&self, all: bool) -> Vec<Paid> {
        if all { self.paid.values().cloned().collect() } else { self.new.iter().filter_map(|id| self.paid.get(id).cloned()).collect() }
    }
    pub fn seen(&mut self) {
        self.new.clear();
    }

    /// A chat shows that this tip was made: the relay is asked about it until it knows it, or was asked often enough.
    pub fn want(&mut self, id: &str, now: i64) {
        if is_hex(id, 32) && !self.paid.contains_key(id) && self.wanted.len() < MOST {
            self.wanted.entry(id.into()).or_insert((now.saturating_add(GATHER), 0));
        }
    }
    pub(super) fn next(&self) -> Option<i64> {
        self.wanted.values().filter(|it| it.1 < TRIES).map(|it| it.0).min()
    }
    /// What the relay is to be asked about now.
    pub(super) fn take_wanted(&mut self, now: i64) -> Vec<String> {
        let due = self.wanted.iter_mut().filter(|(_, (at, tries))| *tries < TRIES && *at <= now.saturating_add(GATHER));
        let ask = |(id, it): (&String, &mut (i64, u32))| {
            *it = (now.saturating_add(MINUTE << it.1), it.1 + 1);
            id.clone()
        };
        due.take(TIPS).map(ask).collect()
    }
    /// What it said of those.
    pub(super) fn hear(&mut self, ids: &[String], said: &Json) {
        for id in ids {
            let paid = said.get("byId").and_then(|all| {
                let one = all.get(id)?;
                let text = |key| Some(one.get_str(key)?.to_owned());
                Some(Paid { id: id.clone(), from: text("from")?, to: text("to")?, count: one.get("n")?.int()?, of: text("m") })
            });
            if let Some(paid) = paid {
                self.wanted.remove(id);
                self.made(paid);
            }
        }
    }
}
