//! Which envelopes came before, kept across restarts, so that one sent again by whoever carried it is known for a second
//! copy however long ago the first came.
//!
//! The rule has two halves, and neither holds without the other. Every envelope taken is remembered for forty days. What
//! could still be opened after that is not taken at all: the key a packet for devices was sealed to is deleted before then,
//! and one sealed any other way, which opens for ever, is held to its date ([`outside`]).
//!
//! They are kept by the day they came, each day under a name of its own, as sixteen hex digits for each. The newest of
//! today's stand in a short list of their own, so that a day's whole list isn't written with every envelope. They go into
//! it when the short list is full or the day is over: the day is written first and the short list emptied after, so that an
//! app that stops between the two has them twice, never not at all.
use super::{DAY, LATER, SOON, sooner, tag};
use crate::json::Json;
use std::collections::BTreeMap;

/// What the list of days is kept under, and with a day behind it that day.
const DAYS: &str = "seen_env";
const TAIL: &str = "seen_env_tail";
/// The most the short list holds.
const MOST_TAIL: usize = 256;

/// The longest a relay keeps anything, and a day.
const OLDEST: i64 = 31 * DAY;
const AHEAD: i64 = DAY;
/// How many days are kept: longer than [`OLDEST`], and than a device keeps the keys it is sealed to (prekeys.rs).
const KEPT: i64 = 40;

/// Whether an envelope is dated outside what is taken of one that opens for ever: longer ago than is remembered, when it
/// can't be told from a second copy, or further ahead than a clock may be wrong, when it would outlast what is remembered.
pub fn outside(at: i64, now: i64) -> bool {
    !(-AHEAD..=OLDEST).contains(&now.saturating_sub(at))
}

#[derive(Default)]
pub struct Seen {
    days: BTreeMap<i64, Day>,
    /// The list of days and the short list as they are kept.
    index: String,
    tail: String,
    /// When what is new here is to be written.
    pub save_at: Option<i64>,
}

/// One day's, those its kept list has first.
#[derive(Default)]
struct Day {
    tags: Vec<u64>,
    kept: usize,
}

fn tags(text: &str) -> Vec<u64> {
    text.as_bytes().chunks_exact(16).filter_map(|tag| u64::from_str_radix(str::from_utf8(tag).ok()?, 16).ok()).collect()
}

fn text(tags: &[u64]) -> String {
    tags.iter().map(|tag| format!("{tag:016x}")).collect()
}

fn day_name(day: i64) -> String {
    format!("{DAYS}_{day}")
}

impl Seen {
    pub fn read<'a>(now: i64, kept: impl Fn(&str) -> &'a str) -> Self {
        let mut seen = Self { index: kept(DAYS).into(), tail: kept(TAIL).into(), ..Self::default() };
        let past = |day: i64| (now / DAY).saturating_sub(day) > KEPT;
        // A day ahead of today is kept, however far: a start with the clock set back must not lose the days since.
        for day in Json::read(&seen.index).iter().filter_map(Json::list).flatten().filter_map(Json::int) {
            let tags = if past(day) { Vec::new() } else { tags(kept(&day_name(day))) };
            seen.days.insert(day, Day { kept: tags.len(), tags });
        }
        let mut left = seen.days.keys().any(|day| past(*day));
        let (day, rest) = seen.tail.split_once(':').unwrap_or_default();
        match day.parse() {
            Ok(day) if !past(day) => {
                let had = &mut seen.days.entry(day).or_default().tags;
                tags(rest).into_iter().for_each(|tag| {
                    if !had.contains(&tag) {
                        had.push(tag)
                    }
                });
            }
            _ => left |= !seen.tail.is_empty(),
        }
        // What is past is still to be emptied.
        seen.save_at = left.then_some(now + SOON);
        seen
    }

    /// Whether the envelope of this name was taken before.
    pub fn had(&self, name: &str) -> bool {
        let tag = tag(name.as_bytes());
        self.days.values().any(|day| day.tags.contains(&tag))
    }

    /// Remembers the envelope of this name from now on. Whether it is new. That one came which is only `passing` may be
    /// written minutes later.
    pub fn note(&mut self, name: &str, now: i64, passing: bool) -> bool {
        let new = !self.had(name);
        if new {
            self.days.entry(now / DAY).or_default().tags.push(tag(name.as_bytes()));
            sooner(&mut self.save_at, now + if passing { LATER } else { SOON });
        }
        new
    }

    /// Takes back the last that was noted, where it is this one.
    pub fn unnote(&mut self, tag: u64) {
        if let Some(day) = self.days.values_mut().find(|day| day.tags.last() == Some(&tag)) {
            day.tags.pop();
        }
    }

    /// What isn't kept yet, by name, in the order it is to be written: of today the short list alone while that has room.
    pub fn save(&mut self, now: i64) -> Vec<(String, String)> {
        if self.save_at.take().is_none() {
            return Vec::new();
        }
        let today = now / DAY;
        let mut out: Vec<_> =
            self.days.extract_if(.., |day, _| today.saturating_sub(*day) > KEPT).map(|(day, _)| (day_name(day), String::new())).collect();
        let due = |day: i64, it: &Day| it.tags.len() - it.kept > if day == today { MOST_TAIL } else { 0 };
        // A day is on the list before its own is written, and off the short list after.
        let listed: Vec<_> = self.days.iter().filter(|(day, it)| it.kept > 0 || due(**day, it)).map(|(day, _)| *day).collect();
        let index = if listed.is_empty() { String::new() } else { Json::from(listed).to_string() };
        keep(&mut out, DAYS, &mut self.index, index);
        for (day, it) in self.days.iter_mut().filter(|(day, it)| due(**day, it)) {
            it.kept = it.tags.len();
            out.push((day_name(*day), text(&it.tags)));
        }
        let left = self.days.get(&today).map(|it| text(&it.tags[it.kept..])).filter(|left| !left.is_empty());
        keep(&mut out, TAIL, &mut self.tail, left.map(|left| format!("{today}:{left}")).unwrap_or_default());
        out
    }

    /// Forgets everything.
    pub fn forget(&mut self) -> Vec<(String, String)> {
        let days = std::mem::take(self).days;
        days.into_keys().map(day_name).chain([DAYS.into(), TAIL.into()]).map(|name| (name, String::new())).collect()
    }
}

fn keep(out: &mut Vec<(String, String)>, name: &str, had: &mut String, now: String) {
    if *had != now {
        out.push((name.into(), now.clone()));
        *had = now;
    }
}
