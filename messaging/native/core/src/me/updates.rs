//! Replies to a request for the account's sealed records carry the relay's request
//! number when it supports them. Other replies name only a verb and sometimes a
//! network. A notification about a record is a hint to read it, never its value.
use super::{save, tasks};
use crate::account::{
    KeptNot, Thing,
    copies::{self, Over},
};
use crate::json::Json;
use crate::running::Core;

pub(super) const TIMER: &str = "profile: account changes";

#[derive(Default)]
pub(super) struct Changes {
    pub numbers: bool,
    hints: u8,
    opening: Option<usize>,
    pass: u64,
    waiting: Vec<u32>,
}

pub(super) fn afresh(core: &mut Core) {
    core.not_later(TIMER);
    let changes = &mut core.own_profile.changes;
    changes.pass = changes.pass.wrapping_add(1);
    changes.numbers = false;
    changes.hints = 0;
    answer_computers(core);
    copies::afresh(core)
}

pub(super) fn signal(core: &mut Core, frame: &Json) {
    if frame.get("rid").and_then(Json::int).is_some() {
        return;
    }
    match frame.get_str("dir") {
        Some("hello") => {
            let numbers = frame.get("sync").and_then(Json::int) == Some(2);
            core.own_profile.changes.numbers = numbers;
            if numbers {
                records(core)
            }
            tasks::notify(core, "shop", &frame.to_string());
            opening(core);
        }
        Some("souls" | "souls-gifts") => tasks::notify(core, "shop", &frame.to_string()),
        Some("stardust-spent") => tasks::notify(core, "spent", &frame.to_string()),
        Some("sync-changed") => {
            let Some(index @ 0..=7) = frame.get("index").and_then(Json::int) else { return };
            let was = core.own_profile.changes.hints;
            core.own_profile.changes.hints |= 1 << index;
            if was == 0 {
                core.later(TIMER, 300, refresh)
            }
        }
        _ => {}
    }
}

fn records(core: &mut Core) {
    tasks::notify(core, "portable", "");
    tasks::notify(core, "choices", "");
}

/// Start all four reads on every greeting. The opening screen waits only
/// for the first set. An error in one read must not cancel the others.
fn opening(core: &mut Core) {
    const JOBS: [&str; 4] = ["links", "lists", "curl", "plugins"];
    let first = core.own_profile.changes.opening.is_none();
    if first {
        core.own_profile.changes.opening = Some(JOBS.len());
    }
    for kind in JOBS {
        pull(core, kind, first)
    }
}

fn pull(core: &mut Core, kind: &'static str, first: bool) {
    if !first && kind != "plugins" {
        return tasks::notify(core, kind, "");
    }
    let pass = core.own_profile.changes.pass;
    tasks::profile_pull(core, kind, move |core, success| {
        // Telegram can become enabled by the answer about plugins.
        if kind == "plugins" && success == Some(true) && pass == core.own_profile.changes.pass {
            return pull(core, "telegram", first);
        }
        if first && let Some(left) = &mut core.own_profile.changes.opening {
            *left -= 1;
            if *left == 0 {
                tasks::notify(core, "initial", "")
            }
        }
    })
}

fn refresh(core: &mut Core) {
    let hints = std::mem::take(&mut core.own_profile.changes.hints);
    if hints & 1 != 0 {
        tasks::notify(core, "lists", "")
    }
    if hints & 2 != 0 {
        tasks::notify(core, "links", "");
        pull(core, "plugins", false);
        tasks::notify(core, "curl", "");
        sync(core, None, 3)
    }
    if hints & !3 != 0 {
        records(core)
    }
}

const COMPUTER: &str = "profile: paired computer";
pub(super) fn for_computer(core: &mut Core, n: u32) {
    if !core.own_profile.handles.ready {
        super::profile_wake(core)
    }
    core.own_profile.changes.waiting.push(n);
    if core.own_profile.handles.ready || !core.own_profile.directory.up {
        answer_computers(core)
    } else if !core.is_later(COMPUTER) {
        core.later(COMPUTER, 5000, answer_computers)
    }
}
pub(super) fn answer_computers(core: &mut Core) {
    core.not_later(COMPUTER);
    for n in std::mem::take(&mut core.own_profile.changes.waiting) {
        tasks::profile_done(core, n, None, "")
    }
}

/// Merge only into a record we can open and understand. A writer that lost a
/// race reads again. A different account or connection cancels every attempt.
pub(super) fn sync(core: &mut Core, number: Option<u32>, tries: u8) {
    let pass = core.own_profile.changes.pass;
    let generation = core.own_profile.generation;
    let current = move |core: &Core| pass == core.own_profile.changes.pass && generation == core.own_profile.generation;
    let done = move |core: &mut Core| {
        if let Some(n) = number {
            tasks::profile_done(core, n, None, "")
        }
    };
    copies::read(core, Thing::Blob, move |core, found| {
        let Ok(found) = found else { return done(core) };
        if !current(core) {
            return done(core);
        }
        let before = found.whole.map(Json::Map);
        let next = core.own_profile.profile.as_mut().and_then(|it| it.with_record(before.as_ref()));
        save(core, false, &[]);
        let Some(Json::Map(whole)) = next else { return done(core) };
        copies::write(core, Thing::Blob, whole, Over::Read, move |core, written| {
            if current(core) && tries > 1 && matches!(written, Err(KeptNot::Conflict | KeptNot::Unread)) {
                sync(core, number, tries - 1)
            } else {
                done(core)
            }
        })
    });
}
