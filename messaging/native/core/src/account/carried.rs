//! What the devices of an account carry to each other for whoever asks for it on each of them, while the app runs: chats of
//! other apps, choices, reminders, filters, unfinished messages and the settings of packs. What each is and how two are joined
//! is in [`crate::packs::portable`]. They are in the same records as the account's own lines ([`super::shared`]).
use super::copies::{self, Found, Over};
use super::edge;
use super::kept::{KeptNot, Thing};
use super::outside::{RecordHere, RecordLines, lists_recover, object, own_words_at, record_here, record_put};
use super::parts::RECORDS;
use crate::crypto::random;
use crate::files::hex;
use crate::json::{Json, Map};
use crate::packs::portable::{DRAFT, Document, Draft, Not, Topic};
use crate::running::Core;
use crate::sign_ins::switches::Switches;
use crate::time::{MINUTE, SECOND};
use crate::{names, wire};
use std::collections::BTreeMap;

const LOOK_AFTER: i64 = 350;
const SEND_AFTER: i64 = 2000;
const DRAFT_AFTER: i64 = 750;
const READ_EVERY: i64 = 10 * MINUTE;
const TRIES: u32 = 3;

const LOOK: &str = "carried: look";
const NEXT: &str = "carried: next";
const AGAIN: &str = "carried: again";

const TOPICS: [Topic; RECORDS.len()] = [Topic::Connections, Topic::Preferences, Topic::Reminders, Topic::Filters, Topic::Drafts, Topic::Packs];

names! {
    /// Why something is not carried now.
    pub enum CarryNot {
        /// What this device kept of it can't be read.
        Damaged,
        /// The relay's record can't be read, or has lost what was in it. Nothing is written.
        Review,
        /// The relay knows no such records.
        OldRelay,
        Passing,
        Full,
        /// The unfinished message is too long, and stays on this device alone.
        LongDraft,
        /// The relay can't be asked now.
        Waiting,
    }
}
wire! {
    /// How carrying goes.
    pub struct CarriedNow {
        pub account: String,
        /// The numbers of what is.
        pub on: Vec<i64>,
        /// Whether something is still to be sent.
        pub pending: bool,
        pub not: Option<CarryNot>,
        /// Whether what was lost is being mended, and how many records were mended last and how many couldn't be.
        pub mending: bool,
        pub mended: Option<CarryMended>,
    }
    pub struct CarryMended {
        pub went: i64,
        pub failed: i64,
    }
    /// An account at another app, or a workspace of one, on any of the devices.
    pub struct CarriedConnection {
        pub name: String,
        pub network: String,
        pub label: Option<String>,
        /// Where the person put it, below others with a higher number.
        pub place: Option<i64>,
        pub hidden: bool,
        /// Whether it was forgotten on the others.
        pub forgotten: bool,
    }
    pub struct CarriedDraft {
        pub id: String,
        pub text: String,
        pub until: i64,
        /// Which change of it this is, and the device that made it.
        pub n: i64,
        pub device: String,
    }
}

#[derive(Default)]
pub struct Carried {
    account: String,
    device: String,
    docs: BTreeMap<u8, Document>,
    /// The connections of this device as they were last seen.
    connections: Map,
    /// Those the person doesn't want to see on this device.
    hidden: Vec<String>,
    not: Option<CarryNot>,
    /// Counted up as it begins anew: what was asked before is nobody's then.
    time: u32,
    runs: bool,
    again: bool,
    failures: u32,
    mending: bool,
    /// Whether to begin with that once what runs is done.
    mends_next: bool,
    mended: Option<CarryMended>,
}

fn thing(slot: u8) -> Thing {
    Thing::Slot(slot)
}
fn topic(slot: u8) -> Topic {
    TOPICS[usize::from(slot)]
}
const CONNECTIONS: u8 = Topic::Connections as u8;
const DRAFTS: u8 = Topic::Drafts as u8;

impl Carried {
    fn name(&self, slot: u8) -> String {
        format!("portable_{}_{slot}", self.account)
    }
}

fn hidden_kept(account: &str) -> String {
    format!("portable_hidden_{account}")
}

/// Begins, for the account signed in to; an empty one is none.
pub fn begin(core: &mut Core, account: &str) {
    let time = core.account.carried.time + 1;
    core.none_later("carried: ");
    let hidden = core.kept(&hidden_kept(account)).split(',').filter(|one| !one.is_empty()).map(Into::into).collect();
    let mut it = Carried { time, account: account.into(), device: core.kept("portable_device").into(), hidden, ..Carried::default() };
    for slot in (0..RECORDS.len() as u8).filter(|_| !account.is_empty()) {
        let name = it.name(slot);
        if core.kept(&name) == "on" {
            match Document::read(core.kept(&format!("{name}_state"))) {
                Some(doc) => drop(it.docs.insert(slot, doc)),
                None => it.not = Some(CarryNot::Damaged),
            }
        }
    }
    let carries = !it.docs.is_empty();
    if carries && it.device.is_empty() {
        it.device = hex(&random::<16>());
        core.keep("portable_device", it.device.clone());
    }
    core.account.carried = it;
    if carries {
        core.later(AGAIN, READ_EVERY, every);
        look_now(core);
        soon(core);
    }
}
fn every(core: &mut Core) {
    core.later(AGAIN, READ_EVERY, every);
    soon(core);
}
/// The person wants it carried, or no more.
pub fn set(core: &mut Core, slot: u8, on: bool) {
    let it = &core.account.carried;
    if !it.account.is_empty() && usize::from(slot) < RECORDS.len() {
        let (name, account) = (it.name(slot), it.account.clone());
        core.keep(&name, if on { "on" } else { "off" }.into());
        begin(core, &account);
    }
}

/// Something may have changed here.
pub fn touched(core: &mut Core) {
    if !core.account.carried.docs.is_empty() && !core.is_later(LOOK) {
        core.later(LOOK, LOOK_AFTER, look_now);
    }
}
fn look_now(core: &mut Core) {
    for slot in slots(core) {
        here(core, slot, move |core, here| {
            if here.is_some_and(|here| look(core, slot, &here)) {
                send(core, SEND_AFTER);
            }
        });
    }
}
/// The records may have changed at the relay.
pub fn soon(core: &mut Core) {
    send(core, 0);
}
fn send(core: &mut Core, ms: i64) {
    let it = &mut core.account.carried;
    if it.docs.is_empty() {
        return;
    }
    if it.runs {
        it.again = true;
    } else if ms == 0 || !core.is_later(NEXT) {
        core.later(NEXT, ms, sync);
    }
}
fn slots(core: &Core) -> Vec<u8> {
    core.account.carried.docs.keys().copied().collect()
}
fn doc(core: &mut Core, slot: u8) -> Option<&mut Document> {
    core.account.carried.docs.get_mut(&slot)
}
fn keep(core: &mut Core, slot: u8) {
    let it = &core.account.carried;
    if let Some(kept) = it.docs.get(&slot).map(Document::to_keep) {
        let name = format!("{}_state", it.name(slot));
        core.keep(&name, kept);
    }
}

/// What the app has of a topic: which look at it this is, its lines, and which of them are another device's.
struct Here {
    look: u32,
    lines: Map,
    others: Vec<String>,
}

/// Asks the app how a topic stands here. None where it can't be told yet, or it began anew meanwhile.
fn here(core: &mut Core, slot: u8, then: impl FnOnce(&mut Core, Option<Here>) + Send + 'static) {
    if slot == DRAFTS {
        return then(core, Some(Here { look: 0, lines: Map::default(), others: vec![] }));
    }
    let time = core.account.carried.time;
    record_here(core, slot, true, move |core, here| {
        let here = here.and_then(|here| of_app(core, time, here));
        then(core, here);
    });
}
fn of_app(core: &Core, time: u32, here: RecordHere) -> Option<Here> {
    let it = &core.account.carried;
    let part = here.parts.into_iter().next().filter(|part| part.ready && it.time == time && it.account == here.account)?;
    Some(Here { look: here.look, lines: object(&part.lines), others: part.others })
}
/// Finds what the person changed, and keeps it. Whether there was anything.
fn look(core: &mut Core, slot: u8, here: &Here) -> bool {
    if slot == CONNECTIONS && core.account.carried.connections != here.lines {
        core.account.carried.connections = here.lines.clone();
    }
    let device = core.account.carried.device.clone();
    let changed = doc(core, slot).is_some_and(|doc| doc.look(topic(slot), &here.lines, &device, |name| here.others.iter().any(|one| one == name)));
    if changed {
        keep(core, slot);
    }
    changed
}

/// What is to be another here than it is, by the lines of the account.
fn to_follow(core: &Core, slot: u8, here: &Map) -> Map {
    let it = &core.account.carried;
    let Some(doc) = it.docs.get(&slot) else { return Map::default() };
    let topic = topic(slot);
    let lines: Vec<(String, Json)> = match topic {
        Topic::Drafts => vec![],
        Topic::Preferences | Topic::Filters => doc.choices(topic).into_iter().map(|(name, value)| (name.into(), value.into())).collect(),
        Topic::Packs => doc.names().filter_map(|name| Some((name.to_owned(), doc.value(name)?.str()?.into()))).collect(),
        Topic::Reminders => {
            let (over, others) = doc.reminders(&it.device, core.now);
            let over = over.into_iter().map(|name| (name.to_owned(), Json::Null));
            return Map(over.chain(others.into_iter().map(|(name, until)| (name.to_owned(), until.into()))).collect());
        }
        Topic::Connections => here
            .0
            .iter()
            .filter(|(_, one)| one.get("enabled").is_some())
            .filter_map(|(name, one)| {
                let (enabled, hidden) = doc.workspace(name, one.get_str("network")?, one.get_str("parent")?);
                let mut next = one.clone().into_map();
                enabled.into_iter().for_each(|on| next.set("enabled", on));
                hidden.into_iter().for_each(|on| next.set("hidden", on));
                Some((name.clone(), next.into()))
            })
            .collect(),
    };
    Map(lines.into_iter().filter(|(name, value)| here.get(name) != Some(value)).collect())
}
/// Puts the account's lines there; `then` with how it stands after, or where the person changed something meanwhile, with that
/// and false.
fn follow(core: &mut Core, slot: u8, here: Here, then: impl FnOnce(&mut Core, Option<Here>, bool) + Send + 'static) {
    let lines = to_follow(core, slot, &here.lines);
    if lines.0.is_empty() && topic(slot) != Topic::Reminders {
        return then(core, Some(here), true);
    }
    let time = core.account.carried.time;
    let put_there = vec![RecordLines { id: String::new(), lines: Json::from(lines.clone()).to_string() }];
    record_put(core, slot, true, here.look, put_there, move |core, here| {
        let put = here.as_ref().is_some_and(|here| here.put);
        let mut here = here.and_then(|here| of_app(core, time, here));
        // Reminders take a moment to be put there. One that the person set meanwhile is news to the other devices.
        if let Some(here) = here.as_mut().filter(|_| put && topic(slot) == Topic::Reminders) {
            here.lines.0.retain(|(name, until)| lines.get(name) == Some(until));
        }
        then(core, here, put);
    });
}

/// Reads each of the records in turn, joins it with what is here, and writes it back where this device has something newer.
fn sync(core: &mut Core) {
    let it = &mut core.account.carried;
    if it.runs || it.mending || it.docs.is_empty() {
        return;
    }
    (it.runs, it.not) = (true, None);
    let (time, slots) = (it.time, slots(core));
    next(core, time, slots, 0);
}
/// Goes on with the first of `slots`, the `tries`th time.
fn next(core: &mut Core, time: u32, slots: Vec<u8>, tries: u32) {
    if core.account.carried.time != time {
        return;
    }
    let Some(&slot) = slots.first() else { return rest(core) };
    here(core, slot, move |core, here| {
        let Some(here) = here else { return gone_on(core, time, slots, Ok(())) };
        look(core, slot, &here);
        copies::read(core, thing(slot), move |core, found| match found {
            _ if core.account.carried.time != time => {}
            Err(not) => failed(core, time, slots, not),
            Ok(found) => self::here(core, slot, move |core, here| match here {
                Some(here) => join(core, time, slots, tries, found, here),
                None => gone_on(core, time, slots, Ok(())),
            }),
        });
    });
}
fn gone_on(core: &mut Core, time: u32, mut slots: Vec<u8>, went: Result<(), CarryNot>) {
    if core.account.carried.time == time {
        slots.remove(0);
        if let Err(not) = went {
            core.account.carried.not = Some(not);
        }
        next(core, time, slots, 0);
    }
}
fn failed(core: &mut Core, time: u32, slots: Vec<u8>, not: KeptNot) {
    if core.account.carried.time != time {
        return;
    }
    let not = match not {
        // The connection is another one by now, which is asked in a moment.
        KeptNot::Moved => {
            core.account.carried.again = true;
            return gone_on(core, time, slots, Ok(()));
        }
        KeptNot::OldRelay => CarryNot::OldRelay,
        KeptNot::Passing => CarryNot::Passing,
        KeptNot::Full => CarryNot::Full,
        _ => CarryNot::Waiting,
    };
    gone_on(core, time, slots, Err(not));
}

fn join(core: &mut Core, time: u32, slots: Vec<u8>, tries: u32, found: Found, here: Here) {
    if core.account.carried.time != time {
        return;
    }
    let (slot, now) = (slots[0], core.now);
    look(core, slot, &here);
    let read = found.whole.clone().unwrap_or_default();
    let Some(doc) = doc(core, slot) else { return gone_on(core, time, slots, Ok(())) };
    let next = match doc.meet(topic(slot), &read, &found.rev, &found.epoch, now) {
        Err(Not::Lost | Not::Unreadable) => return gone_on(core, time, slots, Err(CarryNot::Review)),
        met => met,
    };
    follow(core, slot, here, move |core, here, put| {
        if core.account.carried.time != time {
            return;
        }
        let Some(here) = here else { return gone_on(core, time, slots, Ok(())) };
        if !put {
            // The person changed something meanwhile, which counts first.
            return match tries + 1 < TRIES {
                true => join(core, time, slots, tries + 1, found, here),
                false => gone_on(core, time, slots, Err(CarryNot::Waiting)),
            };
        }
        if let Some(doc) = self::doc(core, slot) {
            doc.followed(&here.lines);
        }
        keep(core, slot);
        match next {
            Err(_) => gone_on(core, time, slots, Err(CarryNot::Full)),
            Ok(None) => gone_on(core, time, slots, Ok(())),
            Ok(Some(next)) => copies::write(core, thing(slot), next.clone(), Over::Rev(found.rev), move |core, went| match went {
                _ if core.account.carried.time != time => {}
                Err(KeptNot::Conflict) if tries + 1 < TRIES => self::next(core, time, slots, tries + 1),
                Err(not) => failed(core, time, slots, not),
                Ok(()) => {
                    if let Some(doc) = self::doc(core, slot) {
                        doc.written(&next, &found.epoch);
                    }
                    keep(core, slot);
                    gone_on(core, time, slots, Ok(()));
                }
            }),
        }
    });
}
/// All were read.
fn rest(core: &mut Core) {
    let it = &mut core.account.carried;
    it.runs = false;
    let again = std::mem::take(&mut it.again);
    if std::mem::take(&mut it.mends_next) {
        mend_now(core);
    } else if again {
        send(core, 1000);
    } else if it.not.is_some() {
        // Portable choices start at two seconds and double to 512.
        // Each retry adds a whole number of seconds below that delay.
        let delay = 2_i64 << it.failures.min(8);
        let jitter = i64::from(u16::from_le_bytes(random())) % delay;
        it.failures = it.failures.saturating_add(1);
        core.later(NEXT, (delay + jitter) * SECOND, sync);
    } else {
        it.failures = 0;
    }
}

// --- mending

/// The person asks for what a relay lost to be mended, from the copies that satellites have.
pub fn mend(core: &mut Core) {
    let it = &mut core.account.carried;
    if it.mending || it.account.is_empty() {
        return;
    }
    (it.mending, it.mended) = (true, None);
    if it.runs {
        it.mends_next = true;
    } else {
        mend_now(core);
    }
}
struct Mending {
    time: u32,
    things: Vec<Thing>,
    /// Whether satellites can be asked at all.
    asks: bool,
    went: i64,
    failed: i64,
}
fn mend_now(core: &mut Core) {
    look_now(core);
    let mut things: Vec<_> = slots(core).into_iter().rev().map(thing).collect();
    things.extend([Thing::Blob, Thing::Lists]);
    let time = core.account.carried.time;
    mend_next(core, Mending { time, things, asks: true, went: 0, failed: 0 });
}
fn mend_next(core: &mut Core, mut it: Mending) {
    if core.account.carried.time != it.time {
        return;
    }
    let Some(thing) = it.things.pop() else {
        let carried = &mut core.account.carried;
        (carried.mending, carried.mended) = (false, Some(CarryMended { went: it.went, failed: it.failed }));
        return soon(core);
    };
    if !it.asks {
        return mend_one(core, it, thing, None);
    }
    copies::read_edge(core, thing, move |core, copy| match copy {
        Ok(copy) => mend_one(core, it, thing, copy),
        Err(KeptNot::NoEdge) => {
            it.asks = false;
            mend_one(core, it, thing, None);
        }
        Err(_) => mended(core, it, None, Err(())),
    });
}
/// Goes on once one was mended, or had nothing to be mended (None).
fn mended(core: &mut Core, mut it: Mending, copy: Option<(String, String)>, went: Result<Option<()>, ()>) {
    if core.account.carried.time != it.time {
        return;
    }
    match went {
        Err(()) => it.failed += 1,
        Ok(None) => {}
        Ok(Some(())) => {
            it.went += 1;
            if let Some((name, source)) = copy {
                core.keep(&name, source);
            }
        }
    }
    mend_next(core, it);
}
fn mend_one(core: &mut Core, it: Mending, thing: Thing, copy: Option<(String, Map)>) {
    if core.account.carried.time != it.time {
        return;
    }
    // Under which name it is kept that a copy was taken in, and which it was.
    let mark = copy.as_ref().map(|(source, _)| {
        let life = source.split(':').next().unwrap_or_default();
        (format!("portable_recovered_{}_{}_{life}", core.account.carried.account, thing.index()), source.clone())
    });
    let is_new = mark.as_ref().is_some_and(|(name, source)| core.kept(name) != source);
    let copy = copy.map(|(_, copy)| copy);
    match (thing, copy) {
        (Thing::Slot(slot), copy) => copies::read(core, thing, move |core, found| match found {
            _ if core.account.carried.time != it.time => {}
            Err(_) => mended(core, it, None, Err(())),
            Ok(found) => here(core, slot, move |core, here| {
                if core.account.carried.time != it.time {
                    return;
                }
                if let Some(here) = &here {
                    look(core, slot, here);
                }
                let (read, now) = (found.whole.clone().unwrap_or_default(), core.now);
                let Some(doc) = doc(core, slot) else { return mended(core, it, None, Err(())) };
                if !doc.has_lost(&found.rev, &found.epoch) && !is_new {
                    return mended(core, it, None, Ok(None));
                }
                let next = doc.mend(topic(slot), copy.as_ref(), &read, now);
                let Ok(next) = next else { return mended(core, it, None, Err(())) };
                if next.get("items") == read.get("items") {
                    return mended_record(core, it, slot, next, &found.epoch, mark);
                }
                copies::write(core, thing, next.clone(), Over::Rev(found.rev), move |core, went| match went {
                    Ok(()) => mended_record(core, it, slot, next, &found.epoch, mark),
                    Err(_) => mended(core, it, None, Err(())),
                });
            }),
        }),
        (Thing::Lists, Some(copy)) if is_new => lists_recover(core, &Json::from(copy).to_string(), move |core, went| {
            mended(core, it, mark, went.filter(|went| *went).map(|_| Some(())).ok_or(()));
        }),
        (Thing::Blob, Some(copy)) if is_new => own_words_at(core, move |core, at| {
            if core.account.carried.time != it.time {
                return;
            }
            let Some(at) = at else { return mended(core, it, None, Err(())) };
            copies::read(core, thing, move |core, home| {
                if core.account.carried.time != it.time {
                    return;
                }
                let plugins = core.kept(Switches::ON) != "off";
                let changed = |part: &str| if part == "words" { at.words } else { at.call_sign };
                let next = home.and_then(|home| edge::recovered(home.whole.as_ref(), &copy, plugins, changed));
                match next {
                    Err(_) => mended(core, it, None, Err(())),
                    Ok(None) => mended(core, it, mark, Ok(Some(()))),
                    Ok(Some(next)) => copies::write(core, thing, next, Over::Read, move |core, went| {
                        mended(core, it, mark, went.map(Some).map_err(drop));
                    }),
                }
            });
        }),
        _ => mended(core, it, None, Ok(None)),
    }
}
fn mended_record(core: &mut Core, it: Mending, slot: u8, next: Map, epoch: &str, mark: Option<(String, String)>) {
    if core.account.carried.time != it.time {
        return;
    }
    let epoch = epoch.to_owned();
    here(core, slot, move |core, here| {
        if core.account.carried.time != it.time {
            return;
        }
        if let Some(here) = &here {
            look(core, slot, here);
        }
        if doc(core, slot).is_none_or(|doc| doc.mended(&next, &epoch).is_err()) {
            return mended(core, it, None, Err(()));
        }
        keep(core, slot);
        // What it says is followed as the record is read next, which is at once.
        mended(core, it, mark, Ok(Some(())));
    });
}

// --- what the person does

/// Changes a topic by hand, keeps it, and sends it in a moment.
fn change<T: Default>(core: &mut Core, topic: Topic, ms: i64, change: impl FnOnce(&mut Document, &str) -> T) -> T {
    let (slot, device) = (topic as u8, core.account.carried.device.clone());
    let Some(doc) = doc(core, slot) else { return T::default() };
    let before = doc.clone();
    let done = change(doc, &device);
    if *doc != before {
        keep(core, slot);
        send(core, ms);
    }
    done
}
pub fn move_first(core: &mut Core, name: &str) {
    change(core, Topic::Connections, 0, |doc, device| doc.move_first(name, device));
}
pub fn rename(core: &mut Core, name: &str, label: &str) {
    change(core, Topic::Connections, 0, |doc, device| doc.rename(name, label, device));
}
/// Has a connection forgotten on every device, or told of again where it is here.
pub fn list(core: &mut Core, name: &str, on: bool) {
    let here = core.account.carried.connections.get(name).cloned().filter(|_| on);
    if here.is_some() || !on {
        change(core, Topic::Connections, 0, |doc, device| doc.list(name, here.as_ref(), device));
    }
}
/// Hides a connection on this device, or shows it again.
pub fn hide(core: &mut Core, name: &str, yes: bool) {
    let it = &mut core.account.carried;
    if yes {
        if !it.hidden.iter().any(|one| one == name) {
            it.hidden.push(name.to_owned());
        }
    } else {
        it.hidden.retain(|one| one != name);
    }
    let (kept, hidden) = (hidden_kept(&it.account), it.hidden.join(","));
    core.keep(&kept, hidden);
}
/// Keeps what is being written in a chat, or that it was sent or emptied; what is kept now.
pub fn write_draft(core: &mut Core, chat: &str, text: &str, from: Option<CarriedDraft>) -> Option<CarriedDraft> {
    let (now, account) = (core.now, core.account.carried.account.clone());
    let from = from.map(|it| Draft { id: it.id, text: it.text, until: it.until, n: it.n, device: it.device });
    if text.len() > DRAFT && core.account.carried.docs.contains_key(&DRAFTS) {
        core.account.carried.not = Some(CarryNot::LongDraft);
    }
    let new = hex(&random::<12>());
    let name = change(core, Topic::Drafts, DRAFT_AFTER, |doc, device| doc.write((&account, chat), text, from.as_ref(), &new, device, now))?;
    drafts(core).into_iter().find(|draft| draft.id == name)
}

// --- what the app shows of it

pub fn now(core: &Core) -> CarriedNow {
    let it = &core.account.carried;
    let on = (0..RECORDS.len() as u8).filter(|slot| !it.account.is_empty() && core.kept(&it.name(*slot)) == "on").map(i64::from).collect();
    CarriedNow {
        account: it.account.clone(),
        on,
        pending: it.docs.values().any(|doc| doc.is_pending),
        not: it.not,
        mending: it.mending,
        mended: it.mended.clone(),
    }
}
/// With those whose time is over since they were read last.
pub fn drafts(core: &Core) -> Vec<CarriedDraft> {
    let all = core.account.carried.docs.get(&DRAFTS).map(|doc| doc.drafts(0)).unwrap_or_default();
    all.into_iter().map(|it| CarriedDraft { id: it.id, text: it.text, until: it.until, n: it.n, device: it.device }).collect()
}
pub fn connections(core: &Core) -> Vec<CarriedConnection> {
    let it = &core.account.carried;
    let Some(doc) = it.docs.get(&CONNECTIONS) else { return vec![] };
    let order = doc.order();
    let one = |name: &str| {
        let row = doc.value(name).or_else(|| it.connections.get(name))?;
        let label = row.get_str("alias").or_else(|| row.get_str("label")).filter(|label| !label.is_empty());
        Some(CarriedConnection {
            name: name.into(),
            network: row.get_str("network")?.into(),
            label: label.map(Into::into),
            place: order.iter().position(|one| *one == name).map(|at| at as i64),
            hidden: it.hidden.iter().any(|one| one == name),
            forgotten: doc.value(name).is_none(),
        })
    };
    doc.names().filter_map(one).collect()
}

#[cfg(test)]
mod release {
    use super::*;
    use crate::running::tests::Device;

    // PortableSync in 0.16.6, including both endpoints of each retry window.
    fn observed() -> Json {
        Json::read(include_str!("../../vectors/carried_timing_v1.json")).unwrap()
    }

    #[test]
    fn repeated_sync_delays_use_the_full_window_in_whole_seconds() {
        let mut phone = Device::new([]);
        for bounds in observed().get("windows").unwrap().list().unwrap() {
            let [failures, first, last] = bounds.list().unwrap() else { panic!() };
            phone.turn(|core| {
                core.none_later("");
                core.account.carried.failures = failures.int().unwrap() as u32;
                core.account.carried.not = Some(CarryNot::Waiting);
                rest(core);
            });
            let delay = phone.wake.unwrap() - phone.now;
            assert!((first.int().unwrap()..=last.int().unwrap()).contains(&delay), "{failures}: {delay}");
            assert_eq!(delay % 1000, 0);
        }
    }

    #[test]
    fn a_queued_turn_keeps_the_failure_count_until_the_scan_finishes() {
        let mut core = Core::default();
        core.account.carried.failures = 2;
        core.account.carried.again = true;
        rest(&mut core);
        assert_eq!(core.account.carried.failures, 2);
        rest(&mut core);
        assert_eq!(core.account.carried.failures, 0);
    }

    #[test]
    fn repeating_hide_preserves_the_order_of_saved_connections() {
        let mut core = Core::default();
        begin(&mut core, "one");
        let changes = [("b", true), ("a", true), ("b", true), ("b", false), ("b", true)];
        let saved = changes.map(|(name, yes)| {
            hide(&mut core, name, yes);
            core.kept("portable_hidden_one").to_owned()
        });
        assert_eq!(Json::from(saved.to_vec()), *observed().get("hidden").unwrap());
    }

    fn restart() -> (Core, u32) {
        let mut core = Core::default();
        begin(&mut core, "one");
        set(&mut core, DRAFTS, true);
        let previous = core.account.carried.time;
        begin(&mut core, "one");
        (core, previous)
    }

    fn accepted(core: &Core, current: bool) {
        let data = Json::read(&core.account.carried.docs[&DRAFTS].to_keep()).unwrap();
        let state = data.get_str("accepted").unwrap_or_default();
        assert_eq!(Some(state), observed().get_str(if current { "accepted1" } else { "accepted0" }));
    }

    #[test]
    fn only_the_current_scan_advances_the_saved_revision() {
        let (mut core, before) = restart();
        for time in [before, core.account.carried.time] {
            let found = Found { rev: "1".into(), epoch: "home".into(), whole: Some(object(r#"{"v":1,"items":{}}"#)) };
            let local = Here { look: 0, lines: Map::default(), others: vec![] };
            join(&mut core, time, vec![DRAFTS], 0, found, local);
            accepted(&core, time != before);
        }
    }

    #[test]
    fn only_the_current_reconciliation_advances_the_saved_revision() {
        let (mut core, before) = restart();
        for time in [before, core.account.carried.time] {
            let task = Mending { time, things: vec![], asks: false, went: 0, failed: 0 };
            mended_record(&mut core, task, DRAFTS, object(r#"{"v":1,"items":{}}"#), "home", None);
            accepted(&core, time != before);
        }
    }

    #[test]
    fn an_earlier_scan_cannot_reschedule_the_next_one() {
        let (mut core, before) = restart();
        failed(&mut core, before, vec![DRAFTS], KeptNot::Moved);
        assert!(!core.account.carried.again);
    }
}
