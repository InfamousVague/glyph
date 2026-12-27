//! The records an account's devices share, kept the same while the app runs. What the person changed is looked for a moment
//! after something did, and sent a little later; what the others wrote is read as the relay says that they did, and every
//! ten minutes whatever it says. What a record is and how two are joined is in [`super::record`].
use super::copies::{self, Found, Over};
use super::kept::{KeptNot, Thing};
use super::outside::{RecordHere, RecordLines, RecordPart, account_said, object, record_here, record_put};
use super::own_parts;
use super::parts::RECORDS;
use super::record::{Part, Record, signed_out};
use crate::crypto::random;
use crate::files::hex;
use crate::json::Json;
use crate::running::Core;
use crate::time::MINUTE;
use std::collections::BTreeMap;

/// How long after something changed it is looked for, and then until it is sent, so that a run of changes goes once.
const LOOK_AFTER: i64 = 350;
const SEND_AFTER: i64 = 2000;
const READ_EVERY: i64 = 10 * MINUTE;
/// How often in a row it is read again because another device wrote meanwhile.
const TRIES: u32 = 4;

const LOOK: &str = "records: look";
const NEXT: &str = "records: next";
const AGAIN: &str = "records: again";

#[derive(Default)]
pub struct Shared {
    slots: BTreeMap<u8, One>,
    device: String,
    /// Who waits until all of them were read.
    waiting: Vec<u32>,
}

/// One record. It is none before it is known whose.
#[derive(Default)]
struct One {
    who: Option<String>,
    record: Record,
    /// When it is to be read next.
    due: Option<i64>,
    runs: bool,
    /// Whether it is to be read once more after that.
    again: bool,
    tries: u32,
    failures: u32,
    problem: Option<KeptNot>,
}

fn one(core: &mut Core, slot: u8) -> Option<&mut One> {
    core.account.shared.slots.get_mut(&slot)
}

/// Under which name this device keeps a record.
pub fn kept_as(slot: u8) -> String {
    format!("shared_{}", RECORDS[usize::from(slot)])
}

pub fn begin(core: &mut Core, slots: Vec<u8>) {
    core.account.shared.slots = slots.into_iter().filter(|slot| usize::from(*slot) < RECORDS.len()).map(|slot| (slot, One::default())).collect();
    core.later(AGAIN, READ_EVERY, every);
    soon(core);
}
/// Nothing more is looked at or sent.
pub fn end(core: &mut Core) {
    core.account.shared = Shared::default();
    core.none_later("records: ");
}
fn all(core: &Core) -> Vec<u8> {
    core.account.shared.slots.keys().copied().collect()
}
fn every(core: &mut Core) {
    core.later(AGAIN, READ_EVERY, every);
    soon(core);
}

/// Something may have changed here.
pub fn touched(core: &mut Core) {
    if !core.account.shared.slots.is_empty() && !core.is_later(LOOK) {
        core.later(LOOK, LOOK_AFTER, look_now);
    }
}
fn look_now(core: &mut Core) {
    all(core).into_iter().for_each(|slot| look(core, slot));
}
/// They may have changed at the relay.
pub fn soon(core: &mut Core) {
    all(core).into_iter().for_each(|slot| due(core, slot, 0));
}
/// Reads them all now, and says once that is done whether they are the account's as it stands.
pub fn read_all(core: &mut Core, work: u32) {
    core.account.shared.waiting.push(work);
    all(core).into_iter().for_each(|slot| sync(core, slot));
    say_done(core);
}
fn say_done(core: &mut Core) {
    let shared = &mut core.account.shared;
    if shared.slots.values().any(|one| one.runs) {
        return;
    }
    let problem = shared.slots.values().find_map(|one| one.problem);
    for work in std::mem::take(&mut shared.waiting) {
        account_said(core, work, None, problem);
    }
}

fn due(core: &mut Core, slot: u8, ms: i64) {
    let at = core.now + ms;
    if let Some(one) = one(core, slot) {
        one.due = Some(at);
    }
    wait(core);
}
fn wait(core: &mut Core) {
    match core.account.shared.slots.values().filter_map(|one| one.due).min() {
        Some(at) => core.later(NEXT, at - core.now, |core| {
            let now = core.now;
            for slot in all(core) {
                if one(core, slot).is_some_and(|one| one.due.is_some_and(|at| at <= now)) {
                    sync(core, slot);
                }
            }
            wait(core);
        }),
        None => core.not_later(NEXT),
    }
}

/// The parts that the app keeps itself.
fn from_app(here: Vec<RecordPart>) -> impl Iterator<Item = Part> {
    here.into_iter().map(|it| Part { id: it.id, ready: it.ready, damaged: it.damaged, covers: it.covers, lines: object(&it.lines) })
}

/// All parts as they stand here, once the record is that of whose they are.
fn parts(core: &mut Core, slot: u8, here: RecordHere) -> Vec<Part> {
    let parts: Vec<_> = own_parts::parts(core, slot).into_iter().chain(from_app(here.parts)).collect();
    if core.account.shared.device.is_empty() && !here.account.is_empty() {
        let kept = core.kept("shared_device").to_owned();
        core.account.shared.device = if kept.is_empty() { hex(&random::<4>()) } else { kept };
        core.keep("shared_device", core.account.shared.device.clone());
    }
    let name = kept_as(slot);
    let kept = core.kept(&name).to_owned();
    let Some(one) = one(core, slot) else { return vec![] };
    if one.who.as_ref() != Some(&here.account) {
        one.record = Record::open(&kept, &here.account, &here.after);
        one.problem = None;
        one.who = Some(here.account);
        if one.who.as_deref() == Some("") && !kept.is_empty() {
            core.keep(&name, signed_out(&kept));
        }
    }
    parts
}

fn look(core: &mut Core, slot: u8) {
    record_here(core, slot, false, move |core, here| {
        let Some(here) = here.filter(|_| one(core, slot).is_some()) else { return };
        let parts = parts(core, slot, here);
        if looked(core, slot, &parts) {
            due(core, slot, SEND_AFTER);
        }
    });
}
/// Finds what the person changed, and keeps it. Whether there was anything.
fn looked(core: &mut Core, slot: u8, parts: &[Part]) -> bool {
    let (now, device) = (core.now, core.account.shared.device.clone());
    let Some(one) = one(core, slot).filter(|one| one.who.as_ref().is_some_and(|who| !who.is_empty())) else { return false };
    let changed = one.record.look(parts, &device, now);
    if changed || parts.iter().any(|part| part.ready && part.damaged) {
        keep(core, slot);
    }
    changed
}
fn keep(core: &mut Core, slot: u8) {
    if let Some(kept) = one(core, slot).map(|one| one.record.to_keep()) {
        core.keep(&kept_as(slot), kept);
    }
}

/// Reads a record, joins it with what is here, and writes it back where this device has something newer. One at a time: asked
/// for while it runs, it runs once more after.
fn sync(core: &mut Core, slot: u8) {
    let Some(one) = one(core, slot) else { return };
    one.due = None;
    if std::mem::replace(&mut one.runs, true) {
        one.again = true;
        return;
    }
    one.tries = 0;
    record_here(core, slot, false, move |core, here| {
        let Some(here) = here else { return done(core, slot, Err(KeptNot::Away)) };
        let parts = parts(core, slot, here);
        looked(core, slot, &parts);
        match who(core, slot) {
            Some(who) if !who.is_empty() => read_again(core, slot, who),
            _ => done(core, slot, Ok(())),
        }
    });
}
fn who(core: &mut Core, slot: u8) -> Option<String> {
    one(core, slot)?.who.clone()
}

fn read_again(core: &mut Core, slot: u8, who: String) {
    copies::read(core, Thing::Slot(slot), move |core, found| match found {
        Err(not) => done(core, slot, Err(not)),
        Ok(found) => record_here(core, slot, false, move |core, here| join(core, slot, who, found, here)),
    });
}

/// Joins the record as it was `found` with the parts as they are `here`, and puts what came of it there.
fn join(core: &mut Core, slot: u8, whose: String, found: Found, here: Option<RecordHere>) {
    let Some(here) = here else { return done(core, slot, Err(KeptNot::Away)) };
    let look = here.look;
    let parts = parts(core, slot, here);
    if who(core, slot).as_ref() != Some(&whose) {
        return done(core, slot, Ok(()));
    }
    let (now, device) = (core.now, core.account.shared.device.clone());
    let read = Json::from(found.whole.clone().unwrap_or_default());
    let Some(one) = one(core, slot) else { return };
    let (own, theirs): (Vec<_>, Vec<_>) = one.record.join(&read, &parts, &device, now).into_iter().partition(|(id, _)| own_parts::is_own(slot, id));
    for (id, lines) in &own {
        own_parts::put(core, id, lines);
    }
    let after = own_parts::parts(core, slot);
    note(core, slot, &after);
    if theirs.is_empty() {
        note(core, slot, &parts.into_iter().filter(|part| !own_parts::is_own(slot, &part.id)).collect::<Vec<_>>());
        return write(core, slot, whose, found);
    }
    let lines = theirs.into_iter().map(|(id, lines)| RecordLines { id, lines: Json::from(lines).to_string() }).collect();
    record_put(core, slot, false, look, lines, move |core, here| match here {
        // The person changed one of them meanwhile, which counts first.
        Some(here) if !here.put => join(core, slot, whose, found, Some(here)),
        None => done(core, slot, Err(KeptNot::Away)),
        Some(here) => {
            note(core, slot, &from_app(here.parts).collect::<Vec<_>>());
            write(core, slot, whose, found);
        }
    });
}
fn note(core: &mut Core, slot: u8, parts: &[Part]) {
    if let Some(one) = one(core, slot) {
        one.record.note(parts);
    }
}

fn write(core: &mut Core, slot: u8, whose: String, found: Found) {
    keep(core, slot);
    let read = found.whole.unwrap_or_default().into();
    let Some(next) = one(core, slot).and_then(|one| one.record.write(&read)) else { return done(core, slot, Ok(())) };
    copies::write(core, Thing::Slot(slot), next.clone().into_map(), Over::Rev(found.rev), move |core, went| {
        let Some(one) = one(core, slot).filter(|one| one.who.as_ref() == Some(&whose)) else { return done(core, slot, Ok(())) };
        match went {
            Ok(()) => {
                one.record.written(&next);
                keep(core, slot);
                done(core, slot, Ok(()));
            }
            Err(KeptNot::Conflict) if one.tries + 1 < TRIES => {
                one.tries += 1;
                read_again(core, slot, whose);
            }
            Err(not) => done(core, slot, Err(not)),
        }
    });
}

fn done(core: &mut Core, slot: u8, went: Result<(), KeptNot>) {
    let Some(one) = one(core, slot) else { return };
    one.runs = false;
    let mut next = std::mem::take(&mut one.again).then_some(0);
    match went {
        // Nobody can be asked yet: the relay is told of once it can.
        Err(KeptNot::NoAccount | KeptNot::OldRelay) => {}
        Err(not) => {
            one.problem = Some(not);
            next = next.or(Some(retry_after(one.failures)));
            one.failures += 1;
        }
        Ok(()) => (one.problem, one.failures) = (None, 0),
    }
    if let Some(ms) = next {
        due(core, slot, ms);
    }
    say_done(core);
}

/// How long until something is tried again that failed that often before: longer each time, and by chance, so that not all
/// devices come at once.
pub fn retry_after(failures: u32) -> i64 {
    let wait = 4 << failures.min(7);
    let [a, b] = random::<2>();
    1000 * (wait + i64::from(u16::from_le_bytes([a, b])) % wait)
}
