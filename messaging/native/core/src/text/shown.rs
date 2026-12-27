//! The most recent translated bubbles. Answers are tied to the words and choices they were requested for.
//! The face mirrors rendered text by id and receives the ids to forget or ask for again.
use crate::running::{Core, Engine};
use crate::{calls, wire};
use std::collections::{HashMap, VecDeque};

pub(crate) const MOST: usize = 600;
const TIMER: &str = "translation";

#[derive(Default)]
struct Held {
    text: String,
    mark: String,
    ticket: u32,
    asking: bool,
    stale: bool,
    due: Option<i64>,
    flipped: bool,
}

#[derive(Default)]
pub struct Shown {
    owner: String,
    next: u32,
    order: VecDeque<String>,
    held: HashMap<String, Held>,
    changes: Vec<ShownChange>,
}

impl Engine for Shown {
    fn settle(&mut self) {
        self.changes.clear();
    }
}

wire! {
    pub struct ShownRule {
        pub use_answer: bool,
        pub again: Option<i64>,
    }
    pub struct ShownChange {
        pub id: String,
        pub forget: bool,
        pub stale: bool,
        pub flipped: bool,
    }
    pub struct ShownRequest {
        pub ticket: u32,
        pub keep: bool,
    }
}

impl Shown {
    fn changed(&mut self, key: &str) {
        let row = self.held.get(key);
        self.changes.push(ShownChange {
            id: key.to_owned(),
            forget: row.is_none(),
            stale: row.is_some_and(|it| it.stale),
            flipped: row.is_some_and(|it| it.flipped),
        });
    }

    fn forget(&mut self) {
        self.held.clear();
        while let Some(key) = self.order.pop_front() {
            self.changed(&key);
        }
    }

    fn request(&mut self, key: &str, text: &str, mark: &str, enabled: bool, most: u32) -> Option<ShownRequest> {
        self.order.retain(|it| it != key);
        if !enabled || most == 0 {
            if self.held.remove(key).is_some() {
                self.changed(key);
            }
            return None;
        }
        self.order.push_back(key.into());
        while self.order.len() > MOST.min(most as usize) {
            if let Some(id) = self.order.pop_front() {
                self.held.remove(&id);
                self.changed(&id);
            }
        }
        let old = self.held.get(key);
        let keep = shown_preview(enabled, old.map(|it| it.text.as_str()), text) == Some(true);
        if keep && old.is_some_and(|it| !it.stale && (it.mark == mark || it.asking)) {
            return None;
        }
        self.next = self.next.wrapping_add(1).max(1);
        let ticket = self.next;
        let flipped = old.is_some_and(|it| it.flipped);
        self.held.insert(key.into(), Held { text: text.into(), mark: mark.into(), ticket, asking: true, flipped, ..Held::default() });
        self.changed(key);
        Some(ShownRequest { ticket, keep })
    }

    fn stale(&mut self, key: &str) {
        if let Some(row) = self.held.get_mut(key) {
            row.due = None;
            row.asking = false;
            row.stale = true;
            self.changed(key);
        }
    }
}

fn schedule(core: &mut Core) {
    core.not_later(TIMER);
    if let Some(due) = core.shown.held.values().filter_map(|it| it.due).min() {
        core.later(TIMER, due.saturating_sub(core.now).max(0), wake);
    }
}

fn wake(core: &mut Core) {
    let now = core.now;
    let due = core.shown.order.iter().filter(|id| core.shown.held[*id].due.is_some_and(|at| at <= now)).cloned().collect::<Vec<_>>();
    for id in due {
        core.shown.stale(&id);
    }
    schedule(core);
}

calls! {
    now {
        pub fn shown_key(id: Option<&str>, thread: i64, text: &str) -> String {
            id.map(str::to_owned).unwrap_or_else(|| format!("{thread}|{text}"))
        }
        pub fn shown_incoming(outgoing: Option<bool>, text: &str) -> bool {
            outgoing == Some(false) && !crate::text::units::trim(text).is_empty()
        }
        /// None means no request, false clears an earlier rendering, true
        /// keeps an exact text match while a replacement is requested.
        pub fn shown_preview(enabled: bool, previous: Option<&str>, text: &str) -> Option<bool> {
            (enabled || previous.is_some()).then_some(enabled && previous == Some(text))
        }
        /// A deferral lets the next rule try, keeping the shortest requested delay.
        /// A displayed answer takes priority and can set a delay of its own.
        pub fn shown_rule(present: bool, later: bool, again: Option<i64>, previous: Option<i64>) -> ShownRule {
            let delay = if later { again.into_iter().chain(previous).min() } else { again.or(previous) };
            ShownRule { use_answer: present && !later, again: delay }
        }
    }
    turn {
        /// Begins or ends the current account's cache.
        pub fn shown_begin(core: &mut Core) {
            core.shown.forget();
            core.shown.owner = core.me.clone();
            core.not_later(TIMER);
        }
        /// A changed or newly visible bubble. None if no rule should run.
        pub fn shown_request(core: &mut Core, id: &str, text: &str, mark: &str, enabled: bool, most: u32) -> Option<ShownRequest> {
            if core.me != core.shown.owner { shown_begin(core); }
            let ask = core.shown.request(id, text, mark, enabled, most);
            schedule(core);
            ask
        }
        /// Whether the answer still belongs to this bubble. Retry delays are in milliseconds.
        pub fn shown_answer(core: &mut Core, id: &str, ticket: u32, again: Option<i64>) -> bool {
            if core.me != core.shown.owner { return false; }
            let Some(row) = core.shown.held.get_mut(id) else { return false };
            if !row.asking || row.ticket != ticket { return false; }
            row.asking = false;
            row.due = again.map(|ms| core.now.saturating_add(ms.max(1)));
            schedule(core);
            true
        }
        /// Ask again when drawn. None invalidates every answer, as when the paired device becomes available.
        pub fn shown_again(core: &mut Core, id: Option<&str>) {
            if let Some(id) = id {
                core.shown.stale(id);
            } else {
                for id in core.shown.order.clone() { core.shown.stale(&id); }
            }
            schedule(core);
        }
        /// Swap the translated and original text.
        pub fn shown_flip(core: &mut Core, id: &str) {
            if let Some(row) = core.shown.held.get_mut(id) {
                row.flipped = !row.flipped;
                core.shown.changed(id);
            }
        }
    }
    feed {
        /// Changes to visible translations.
        pub fn shown_changes(core: &Core, first: bool) -> Option<Vec<ShownChange>> {
            if first {
                return Some(core.shown.order.iter().map(|id| {
                    let row = &core.shown.held[id];
                    ShownChange { id: id.clone(), forget: false, stale: row.stale, flipped: row.flipped }
                }).collect());
            }
            (!core.shown.changes.is_empty()).then(|| core.shown.changes.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirrored_words_are_only_used_while_enabled_and_unchanged() {
        let data = crate::json::Json::read(include_str!("../../vectors/plugin_inputs_v3.json")).unwrap();
        for (i, row) in data.get("shown").unwrap().list().unwrap().iter().enumerate() {
            let previous = (i & 2 != 0).then_some(if i & 4 != 0 { "old" } else { "t" });
            assert_eq!(shown_preview(i & 1 != 0, previous, "t"), row.bool());
        }
    }

    #[test]
    fn the_first_answer_or_the_shortest_wait_replays() {
        let data = crate::json::Json::read(include_str!("../../vectors/plugin_dispatch_v1.json")).unwrap();
        for row in data.get("timings").unwrap().list().unwrap() {
            let [codes, want] = row.list().unwrap() else { panic!() };
            let [at, delay, held] = want.list().unwrap() else { panic!() };
            let mut retry = None;
            for (i, value) in codes.list().unwrap().iter().enumerate() {
                let code = value.int().unwrap();
                let next = shown_rule(code != 0, code > 0, (!matches!(code, -1 | 0)).then_some(code.abs()), retry);
                retry = next.again;
                if next.use_answer || i == 2 {
                    assert_eq!(i as i64, at.int().unwrap());
                    assert_eq!(retry, delay.int());
                    assert_eq!(i64::from(next.use_answer), held.int().unwrap());
                    break;
                }
            }
        }
    }

    #[test]
    fn only_the_current_words_can_finish_and_the_oldest_are_forgotten() {
        let mut core = Core::default();
        let ask = |core: &mut Core, id, text| shown_request(core, id, text, "en", true, 2).unwrap().ticket;
        let old = ask(&mut core, "a", "one");
        let now = ask(&mut core, "a", "two");
        assert!(!shown_answer(&mut core, "a", old, None));
        assert!(shown_answer(&mut core, "a", now, Some(4000)));
        core.now = 4000;
        wake(&mut core);
        assert!(core.shown.held["a"].stale);
        ask(&mut core, "b", "three");
        ask(&mut core, "c", "four");
        assert!(!core.shown.held.contains_key("a"));
        core.me = "other".into();
        ask(&mut core, "b", "three");
        assert_eq!(core.shown.held.len(), 1);
    }
}
