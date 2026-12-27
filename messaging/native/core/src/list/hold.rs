//! What stays where it is though it was read: a list that is looked at or touched does not jump under the hand.
use crate::time::MINUTE;
use std::collections::{HashMap, HashSet};
use std::mem::take;

/// How long after the list was last touched what is held goes to its place.
const KEPT: i64 = 2 * MINUTE;
/// How long a row that was pressed is waited for to come back read. One read later than this was read by something else.
const AWAITED: i64 = 30 * 1000;

#[derive(Default)]
pub struct Hold {
    /// Whether the list is in front of the person. While it isn't nothing new is held.
    pub watched: bool,
    /// Rows that were up as unread, and were read here.
    held: HashSet<String>,
    /// Rows that took a message while others were held, and were not brought up by it: among those held by their dates, or
    /// an old row that is held would stand over them.
    risen: HashSet<String>,
    /// When a row was pressed here, or marked as read.
    pressed: HashMap<String, i64>,
    touched: i64,
    fingers: u32,
}

impl Hold {
    /// Whether a row stands among the unread whatever is in it.
    pub fn has(&self, key: &str) -> bool {
        self.held.contains(key) || self.risen.contains(key)
    }

    pub fn press(&mut self, key: &str, now: i64) {
        self.press_all(&[key], now);
    }

    pub(super) fn press_all(&mut self, keys: &[impl AsRef<str>], now: i64) {
        if keys.is_empty() {
            return;
        }
        self.pressed.retain(|_, at| now.saturating_sub(*at) <= AWAITED);
        self.pressed.extend(keys.iter().map(|key| (key.as_ref().to_owned(), now)));
        self.touched = now;
    }

    pub fn touch(&mut self, now: i64) {
        self.touched = now;
    }

    /// While a finger is on the list nothing is let go.
    pub fn finger(&mut self, down: bool, now: i64) {
        self.fingers = if down { self.fingers + 1 } else { self.fingers.saturating_sub(1) };
        self.touched = now;
    }

    /// When what is held goes to its place.
    pub fn ends(&self) -> Option<i64> {
        (!self.held.is_empty() && self.fingers == 0).then_some(self.touched.saturating_add(KEPT))
    }

    /// A row that is in the tab being looked at is about to stand anew: whether it was `up` as unread, and its date before;
    /// and both now.
    pub fn follow(&mut self, key: &str, (was_up, was_at): (bool, Option<i64>), (is_up, at): (bool, i64), now: i64) {
        if is_up {
            self.held.remove(key);
        } else if was_up && self.watched && self.pressed.get(key).is_some_and(|pressed| now.saturating_sub(*pressed) <= AWAITED) {
            self.pressed.remove(key);
            self.risen.remove(key);
            self.held.insert(key.into());
        } else if !self.held.is_empty() && !self.held.contains(key) && was_at.is_some_and(|was| at > was) {
            self.risen.insert(key.into());
        }
    }

    pub fn held(&self) -> Vec<String> {
        self.held.union(&self.risen).cloned().collect()
    }

    pub fn forget(&mut self, key: &str) {
        self.held.remove(key);
        self.risen.remove(key);
    }

    /// The rows that are held no longer, to go to their places: all of them once their time is over.
    pub fn let_go(&mut self, now: i64) -> Vec<String> {
        if self.ends().is_some_and(|it| it <= now) {
            return self.settle();
        }
        if self.held.is_empty() { take(&mut self.risen).into_iter().collect() } else { vec![] }
    }

    /// The same at once: the list was looked away from.
    pub fn settle(&mut self) -> Vec<String> {
        self.pressed.clear();
        take(&mut self.held).into_iter().chain(take(&mut self.risen)).collect()
    }
}
