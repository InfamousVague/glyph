//! What sets one part of a record apart from another, by its name in the record: whether its lines are the person's own
//! business, whether one that is missing was taken away, and which of two values is the newer by their own word.
use super::rows::{Row, same};
use crate::json::Json;
use crate::rail;
use std::cmp::Ordering;

/// The records an account's devices share, by the number of the slot the relay keeps each in. The numbers are every
/// version's: none is ever moved or used again, and a new record goes at the end.
pub const RECORDS: [&str; 6] = ["connections", "preferences", "reminders", "filters", "drafts", "packs"];

/// Whether its lines say who or what is in the person's life. Where another account was signed in to here before, such
/// lines may be that one's, and are not given to this one.
pub fn personal(part: &str) -> bool {
    !matches!(part, "look" | "css" | "set" | "keys")
}

/// Whether each device keeps its own value until someone changes it after the devices met, so that nothing about the app
/// changes by itself that day.
pub fn waits(part: &str) -> bool {
    matches!(part, "look" | "css" | "set" | "keys" | "front" | "channels")
}

/// Whether its lines are what the person is in or has, each with when they came to it, and each they left with when: one
/// that is only missing says nothing.
pub fn standing(part: &str) -> bool {
    matches!(part, "chats" | "friends" | "circles" | "spaces_own")
}

/// Whether a line that is no longer here was taken away by the person.
pub fn removes(part: &str) -> bool {
    !(waits(part) || standing(part) || matches!(part, "rail" | "audience" | "vouches" | "lists" | "assistant_read"))
}

/// Whether two values of one line say the same, so that what else is in them is no change made by the person.
pub fn alike(part: &str, a: &Json, b: &Json) -> bool {
    if standing(part) { said(part, a) == said(part, b) } else { same(a, b) }
}

/// Which of two rows of one line is kept, `mine` where it is greater, by what their values say. Equal where they say
/// nothing of it, and their counts have to.
pub fn newer(part: &str, line: &str, mine: &Row, theirs: &Row) -> Ordering {
    let (a, b) = (mine.value(), theirs.value());
    match part {
        _ if a.is_null() || b.is_null() => Ordering::Equal,
        "assistant_read" => a.int().unwrap_or(0).cmp(&b.int().unwrap_or(0)),
        "rail" => match (order(a), order(b)) {
            (Some((at, order)), Some((other_at, other))) => rail::newer((at, order), (other_at, other)),
            (a, b) => a.is_some().cmp(&b.is_some()),
        },
        _ if standing(part) => said(part, a).cmp(&said(part, b)),
        // Two devices that meet, neither changed since: the one that shows less of the person.
        "audience" | "vouches" if mine.n() == 0 && theirs.n() == 0 && !same(a, b) => match line {
            "presence" => shown(a).cmp(&shown(b)),
            _ if a.bool() == Some(false) => Ordering::Greater,
            _ => Ordering::Less,
        },
        _ => Ordering::Equal,
    }
}

/// When a line was taken away, left or switched off, 0 where nobody wrote it down; none for one that is there.
pub fn gone_at(row: &Row) -> Option<i64> {
    let (value, time) = (row.value(), |name| row.value().get(name).and_then(Json::int));
    if value.is_null() {
        return Some(row.at().unwrap_or(0));
    }
    time("gone").or_else(|| time("at").filter(|_| value.get("on").and_then(Json::bool) == Some(false)))
}

/// When a standing was said, and how much it weighs against another of the same moment; none for what is no standing.
fn said(part: &str, value: &Json) -> Option<(i64, u8)> {
    let gone = value.get("gone").and_then(Json::int);
    let weight = match part {
        "chats" => u8::from(value.get("on").and_then(Json::bool) == Some(true)),
        "friends" if value.get("s").and_then(Json::str) == Some("blocked") => 2,
        _ => u8::from(gone.is_some()),
    };
    Some((gone.or_else(|| value.get("at")?.int())?, weight))
}

fn order(value: &Json) -> Option<(i64, &str)> {
    Some((value.get("at")?.int()?, value.get("order")?.str()?))
}

/// How little a presence shows of the person.
fn shown(value: &Json) -> Option<usize> {
    ["online", "away", "busy", "invisible"].iter().position(|one| value.str() == Some(one))
}
