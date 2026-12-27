//! Deleting the selected groups of texts. Confirmation covers the list that was shown and each thread is requested once.
use crate::running::{Core, Engine};
use crate::{calls, wire};
use std::collections::{HashMap, VecDeque};

wire! {
    pub struct CleanGroup {
        pub id: String,
        pub threads: Vec<i64>,
    }
    pub struct CleanThread {
        pub thread: i64,
        pub group: u32,
    }
    pub struct CleanProgress {
        pub job: u32,
        pub total: u32,
        pub done: u32,
        pub failed: u32,
        pub next: Option<CleanThread>,
        pub reload: bool,
    }
}

#[derive(Default)]
pub struct Cleaner {
    job: u32,
    owner: String,
    waiting: VecDeque<CleanThread>,
    done: u32,
    failed: u32,
    total: u32,
}

impl Engine for Cleaner {}

impl Cleaner {
    fn progress(&self) -> CleanProgress {
        let taken = self.done + self.failed;
        CleanProgress {
            job: self.job,
            total: self.total,
            done: self.done,
            failed: self.failed,
            next: self.waiting.front().cloned(),
            reload: self.waiting.is_empty() || taken > 0 && taken.is_multiple_of(10),
        }
    }
}

calls! {
    now {
        /// Personal conversations alone never offer a bulk clean-up.
        pub fn cleaner_offered(groups: Vec<String>, in_section: bool, can_delete: bool) -> bool {
            can_delete && !in_section && groups.iter().any(|it| it != "*other")
        }
        /// The selection to confirm, in the order shown, with one entry per conversation.
        pub fn cleaner_selection(groups: Vec<CleanGroup>, selected: Vec<String>) -> Vec<CleanThread> {
            let mut owner = HashMap::new();
            for (group, at) in groups.iter().zip(0_u32..) {
                for thread in &group.threads {
                    owner.insert(*thread, at);
                }
            }
            let mut result = Vec::new();
            for group in groups.iter().filter(|it| selected.contains(&it.id)) {
                for &thread in &group.threads {
                    if let Some(group) = owner.remove(&thread) {
                        result.push(CleanThread { thread, group });
                    }
                }
            }
            result
        }
    }
    turn {
        /// A confirmation starts a single pass. No part of a pass is carried across a restart.
        pub fn cleaner_start(core: &mut Core, selection: Vec<CleanThread>, confirmed: bool) -> Option<CleanProgress> {
            let clean = &mut *core.cleaner;
            if !confirmed || selection.is_empty() || (!clean.waiting.is_empty() && clean.owner == core.me) {
                return None;
            }
            let mut seen = std::collections::HashSet::new();
            let waiting: VecDeque<_> = selection.into_iter().filter(|it| seen.insert(it.thread)).collect();
            *clean = Cleaner { job: clean.job.wrapping_add(1), owner: core.me.clone(), total: waiting.len() as u32, waiting, done: 0, failed: 0 };
            Some(clean.progress())
        }
        /// The device tried one deletion. A stopped pass cannot start the next one.
        pub fn cleaner_tried(core: &mut Core, job: u32, thread: i64, success: bool) -> Option<CleanProgress> {
            let clean = &mut *core.cleaner;
            if clean.job != job || clean.owner != core.me || clean.waiting.front()?.thread != thread {
                return None;
            }
            clean.waiting.pop_front();
            if success {
                clean.done += 1;
            } else {
                clean.failed += 1;
            }
            Some(clean.progress())
        }
        /// End a pass on Stop or if the sheet goes away.
        pub fn cleaner_stop(core: &mut Core, job: u32) -> Option<CleanProgress> {
            let clean = &mut *core.cleaner;
            if clean.job != job || clean.owner != core.me { return None }
            clean.waiting.clear();
            Some(clean.progress())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_confirmed_list_runs_once_and_stops() {
        let mut core = Core::default();
        let group = |id: &str, threads| CleanGroup { id: id.into(), threads };
        let all = vec![group("a", vec![9, 1]), group("b", vec![1, 3]), group("c", vec![8])];
        let chosen = cleaner_selection(all, vec!["a".into(), "b".into()]);
        assert_eq!(chosen.iter().map(|it| it.thread).collect::<Vec<_>>(), [9, 1, 3]);
        assert!(cleaner_start(&mut core, chosen.clone(), false).is_none());
        let job = cleaner_start(&mut core, chosen, true).unwrap().job;
        assert!(cleaner_tried(&mut core, job, 3, true).is_none());
        assert_eq!(cleaner_tried(&mut core, job, 9, false).unwrap().failed, 1);
        let next = cleaner_tried(&mut core, job, 1, true).unwrap();
        assert_eq!(next.done, 1);
        assert_eq!(next.next.unwrap().thread, 3);
        assert!(cleaner_stop(&mut core, job).unwrap().reload);
        assert!(cleaner_tried(&mut core, job, 3, true).is_none());
    }
}
