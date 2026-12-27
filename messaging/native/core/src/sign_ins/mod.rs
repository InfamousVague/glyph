//! What a person has signed in to and switched on, the same on each of their devices.
//!
//! The account keeps one record for all of them, which its relay can't read: `{"v": 1, "entries": {…}, "plugins": {…}}`.
//! The first are the sign-ins to other networks ([`kept`]), by [`rules`] of their own, and the second what is switched on
//! ([`switches`]). The record comes here opened and goes back to be sealed. Where a sign-in can't be handed over, two
//! devices see to it between them ([`exchanges`]). Once signed in, each network is asked whether it still answers
//! ([`checks`]).
//!
//! Each is told what happened and when, and queues what is to be done about it. Whoever runs it starts programs, asks the
//! services and draws the screens.
#[allow(dead_code)] // until the app asks it
pub mod checks;
pub mod connections;
pub mod discord;
#[allow(dead_code)] // until the app asks it
pub mod exchanges;
pub mod help;
pub mod kept;
pub mod page;
pub mod rules;
pub mod screens;
pub mod switches;
#[cfg(test)]
mod tests;
pub mod turns;
#[cfg(test)]
mod turns_tests;

pub use turns::{CALLS, Elsewhere};

use crate::json::{Json, Map};

const SECOND: i64 = 1_000;
const MINUTE: i64 = 60 * SECOND;

/// How often the account's record is read while nothing says that it changed. A relay from before it said so is asked more.
fn every(told: bool) -> i64 {
    if told { 10 * MINUTE } else { 2 * MINUTE }
}

/// How often a record is written before another device's writing is let go first, until the next reading.
const TRIES: u32 = 4;

/// Why the account's record was not read or not written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum No {
    /// Another device wrote since it was read.
    Changed,
    /// No relay, no account, or a record that does not open.
    Away,
}

/// The record as it was read. None for one of a version this app does not know, which is left as it is. An account that has
/// none yet starts with this.
fn known(record: Option<Json>) -> Option<Map> {
    let Some(record) = record else { return Some(Map(vec![("v".into(), 1.into())])) };
    let Json::Map(record) = record else { return None };
    record.get("v").and_then(Json::real).filter(|v| *v == 1.0).map(|_| record)
}

/// The last moment a date can be of, in milliseconds. A time past it could never be followed by a later one.
const LAST: i64 = 8_640_000_000_000_000;

/// Any number that can be a time, without what comes after its point.
fn whole(number: &Json) -> Option<i64> {
    number.int().or_else(|| number.real().map(|it| it as i64)).filter(|it| (-LAST..LAST).contains(it))
}
