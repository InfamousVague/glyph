//! When a file for an earlier version or a device backup needs replacing.
//! Changes during a delay join the same write. A shutdown never waits out a delay.
use super::chats_keep_old_form;
use crate::linked::linked_keep_old_form;
use crate::running::Core;
use crate::time::{HOUR, MINUTE};

const LARGE: i64 = 1024 * 1024;
const BACKGROUND: &str = "copies/background";
const DEFERRED: &str = "copies/deferred";
const SOON: i64 = 3 * MINUTE;
pub(crate) const SIZE: &str = "old form size";

/// A negative size records pending work in the same transaction as the edits.
/// A missing size on upgrade gets one refresh. Repeated large writes are timed
/// from the last successful export, never from the last arriving message.
#[derive(Default)]
pub(crate) struct CopyPlan {
    pub dirty: bool,
    pub due: Option<i64>,
    last_large: Option<i64>,
}

impl CopyPlan {
    pub fn opened(bytes: Option<i64>, last: Option<i64>) -> Self {
        Self { dirty: bytes.is_none_or(|n| n < 0), due: None, last_large: last.filter(|_| bytes.is_some_and(|n| n >= LARGE)) }
    }

    pub fn write(&mut self, now: i64, after: i64) -> bool {
        if !self.dirty {
            return false;
        }
        if let Some(last) = self.last_large {
            let until = last.saturating_add(after.clamp(0, HOUR));
            if (last..until).contains(&now) {
                self.due = Some(until);
                return false;
            }
        }
        self.due = None;
        true
    }

    pub fn written(&mut self, now: i64, size: i64) {
        *self = Self::opened(Some(size), Some(now));
    }

    pub fn failed(&mut self, now: i64) {
        self.dirty = true;
        self.due = Some(now.saturating_add(SOON));
    }
}

pub(crate) fn save(core: &mut Core, after: i64) {
    linked_keep_old_form(core, after);
    if core.chats.are_open() {
        chats_keep_old_form(core, after);
    }
}

fn due(core: &mut Core) {
    save(core, HOUR);
}

/// Called before the core gives the host its next wake time, including on a
/// device where only linked accounts are open.
pub(crate) fn schedule(core: &mut Core) {
    let (mut pending, mut deadline) = (false, None::<i64>);
    for plan in std::iter::once(&core.chats.shelf.copy).chain(core.linked.copies()) {
        if let Some(at) = plan.due {
            deadline = Some(deadline.map_or(at, |old| old.min(at)));
        } else if plan.dirty {
            pending = true;
        }
    }
    if !pending {
        core.not_later(BACKGROUND);
    } else if core.copies_hidden && !core.is_later(BACKGROUND) {
        core.later(BACKGROUND, SOON, due);
    }
    match deadline {
        Some(at) => core.later(DEFERRED, at.saturating_sub(core.now).clamp(0, HOUR), due),
        None => core.not_later(DEFERRED),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_large_repeated_writes_wait_and_quit_overrides_the_wait() {
        let mut plan = CopyPlan::opened(Some(LARGE), Some(10));
        assert!(!plan.write(50, HOUR));
        plan.dirty = true;
        assert!(!plan.write(51, HOUR));
        assert_eq!(plan.due, Some(10 + HOUR));
        assert!(!plan.write(59, HOUR));
        assert_eq!(plan.due, Some(10 + HOUR));
        assert!(plan.write(60, 0));
        plan.failed(60);
        assert_eq!(plan.due, Some(60 + SOON));
        plan.written(61, LARGE - 1);
        plan.dirty = true;
        assert!(plan.write(61, HOUR));
    }
}
