//! Reads are shared by cards for the same item. A refresh leaves the last picture up until the new answer arrives.
use super::answers::Trouble;
use crate::time::{MINUTE, SECOND};
use std::collections::VecDeque;

const LIMIT: usize = 160;

struct Entry<T> {
    key: String,
    request: u64,
    until: i64,
    shown: Option<T>,
    failure: Option<Trouble>,
}

pub(super) struct Reads<T> {
    next: u64,
    entries: VecDeque<Entry<T>>,
}

pub(super) enum Read {
    Start(u64),
    Reuse(u64, Option<Trouble>),
}

impl<T> Reads<T> {
    pub(super) fn new() -> Self {
        Self { next: 0, entries: VecDeque::new() }
    }

    pub(super) fn shown(&self, key: &str) -> Option<&T> {
        self.entries.iter().find(|e| e.key == key)?.shown.as_ref()
    }

    pub(super) fn forget(&mut self, key: &str) {
        self.entries.retain(|e| e.key != key);
    }

    pub(super) fn evicted(&self, key: &str) -> Option<String> {
        (self.entries.len() == LIMIT && self.entries.iter().all(|r| r.key != key)).then(|| self.entries[0].key.clone())
    }

    pub(super) fn begin(&mut self, key: &str, now: i64, fresh: bool) -> Read {
        let mut shown = None;
        if let Some(i) = self.entries.iter().position(|e| e.key == key) {
            let had = &self.entries[i];
            if !fresh && now < had.until {
                return Read::Reuse(had.request, had.failure);
            }
            shown = self.entries.remove(i).and_then(|e| e.shown);
        }
        if self.entries.len() == LIMIT {
            self.entries.pop_front();
        }
        self.next = self.next.wrapping_add(1);
        self.entries.push_back(Entry { key: key.into(), request: self.next, until: now.saturating_add(3 * MINUTE), shown, failure: None });
        Read::Start(self.next)
    }

    pub(super) fn finish(&mut self, request: u64, now: i64, answer: Result<(T, bool), Trouble>) {
        let Some(entry) = self.entries.iter_mut().find(|e| e.request == request) else { return };
        match answer {
            Ok((item, moving)) => {
                entry.shown = Some(item);
                if moving {
                    entry.until = now.saturating_add(19 * SECOND);
                }
            }
            Err(error) => {
                entry.shown = None;
                entry.failure = Some(error);
                if matches!(error, Trouble::Busy | Trouble::Offline | Trouble::Cancelled) {
                    entry.until = now.saturating_add(15 * SECOND);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_reply_does_not_overwrite_a_refresh() {
        let mut reads = Reads::new();
        let Read::Start(first) = reads.begin("x", 0, false) else { panic!() };
        assert!(matches!(reads.begin("x", 10, false), Read::Reuse(id, None) if id == first));
        reads.finish(first, 20, Ok(("initial", false)));
        assert!(matches!(reads.begin("x", 3 * MINUTE - 1, false), Read::Reuse(_, None)));
        let Read::Start(old) = reads.begin("x", 3 * MINUTE, false) else { panic!() };
        let Read::Start(new) = reads.begin("x", 3 * MINUTE + 1, true) else { panic!() };
        reads.finish(old, 200_000, Err(Trouble::Busy));
        assert_eq!(reads.shown("x"), Some(&"initial"));
        reads.finish(new, 210_000, Ok(("deploying", true)));
        assert_eq!(reads.shown("x"), Some(&"deploying"));
        assert!(matches!(reads.begin("x", 228_999, false), Read::Reuse(_, None)));
        let Read::Start(next) = reads.begin("x", 229_000, false) else { panic!() };
        reads.finish(next, 230_000, Err(Trouble::Offline));
        assert_eq!(reads.shown("x"), None);
        assert!(matches!(reads.begin("x", 244_999, false), Read::Reuse(_, Some(Trouble::Offline))));
        assert!(matches!(reads.begin("x", 245_000, false), Read::Start(_)));
    }

    #[test]
    fn removes_oldest_read_and_ignores_forgotten_answers() {
        let mut reads = Reads::new();
        for i in 0..=160 {
            let Read::Start(id) = reads.begin(&i.to_string(), 0, false) else { panic!() };
            reads.finish(id, 1, Ok((i, false)));
        }
        assert_eq!(reads.shown("0"), None);
        assert_eq!(reads.shown("1"), Some(&1));
        let Read::Start(id) = reads.begin("1", 2, true) else { panic!() };
        reads.forget("1");
        reads.finish(id, 3, Ok((0, false)));
        assert_eq!(reads.shown("1"), None);
    }
}
