//! What the account's own devices tell each other of the person: their profile, a part at a time, and whom they vouched
//! for. The newer of each stands.
use super::outside::{my_part, my_words_due, send_mine, take_my_part};
use super::{homes, profile};
use crate::json;
use crate::json::{Json, Map};
use crate::net::own;
use crate::running::Core;
use crate::time::MINUTE;
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// The parts a person's own profile is told in, each with a time of its own.
const PARTS: [&str; 4] = ["words", "picture", "banner", "callsign"];
/// The parts no other device was told of yet, by their names with commas between.
const UNTOLD: &str = "me_untold";
/// After a part was changed, it is told once it was left alone this long.
const AFTER_CHANGE: i64 = 2_000;
const TELL: &str = "people: tell of a part";
/// A device that came is asked once the others have been quiet this long, and no oftener than once in a minute.
const QUIET: i64 = 10_000;
const ASK: &str = "people: ask a device that came";
/// How often an answer may be given or asked for again.
const AGAIN: i64 = 30_000;
/// The most pieces a part is told in, and of how many parts pieces are held that lack others.
const PIECES: i64 = 4;
const HELD: usize = 6;

#[derive(Default)]
pub struct Devices {
    untold: BTreeSet<String>,
    /// Whether they were asked in this run what they have, each kind once.
    asked_vouches: bool,
    asked_profile: bool,
    told_vouches: i64,
    asked_back: i64,
    /// When each part was last told.
    told: BTreeMap<&'static str, i64>,
    /// The pieces that came of a part of a time, and what they said.
    pieces: Vec<Pieces>,
    /// The devices that came in this run.
    came: HashSet<String>,
    asked_at: i64,
    /// How often it was put off because messages were being handed over.
    put_off: u32,
    /// What another device asked for meanwhile, which says as much as an answer.
    heard_vouches: bool,
    heard_profile: bool,
}

struct Pieces {
    part: &'static str,
    at: i64,
    came: BTreeSet<i64>,
    said: Map,
}

fn is_past(last: i64, wait: i64, now: i64) -> bool {
    last == 0 || !(0..wait).contains(&(now - last))
}

fn part_at(core: &Core, part: &str) -> i64 {
    let parts = core.people.mine.as_ref().map_or(&[][..], |mine| &mine.parts);
    parts.iter().find(|it| it.part == part).map_or(0, |it| it.at)
}

impl Devices {
    pub fn read(kept: &str) -> Self {
        let untold = kept.split(',').filter(|part| PARTS.contains(part)).map(Into::into).collect();
        Self { untold, ..Self::default() }
    }
}

fn keep_untold(core: &mut Core) {
    let untold = Vec::from_iter(core.people.devices.untold.iter().cloned()).join(",");
    core.keep(UNTOLD, untold);
}

/// The person changed a part of their profile here.
pub fn part_changed(core: &mut Core, part: &str) {
    if PARTS.contains(&part) {
        core.people.devices.untold.insert(part.into());
        keep_untold(core);
        core.later(TELL, AFTER_CHANGE, tell_untold);
    }
}

pub fn tell_untold(core: &mut Core) {
    for part in PARTS {
        if core.people.devices.untold.contains(part) {
            tell_part(core, part, true);
        }
    }
    my_words_due(core);
}

/// Tells the other devices a part of the profile, in its pieces: for those that are away too, where it is to be `kept`.
fn tell_part(core: &mut Core, part: &'static str, kept: bool) {
    let at = part_at(core, part);
    if at == 0 {
        return;
    }
    let now = core.now;
    core.people.devices.told.insert(part, now);
    my_part(core, part, move |core, pieces| {
        let pieces = pieces.unwrap_or_default();
        if !pieces.is_empty() {
            tell_piece(core, part, at, pieces, 0, kept);
        }
    });
}

fn tell_piece(core: &mut Core, part: &'static str, at: i64, pieces: Vec<String>, i: usize, kept: bool) {
    let Some(piece) = pieces.get(i) else {
        if kept && part_at(core, part) == at && core.people.devices.untold.remove(part) {
            keep_untold(core);
        }
        return;
    };
    let mut body = json!({"m": part, "t": at, "i": i as i64, "of": pieces.len() as i64});
    if let (Json::Map(body), Some(Json::Map(piece))) = (&mut body, Json::read(piece)) {
        body.0.extend(piece.0);
    }
    send_mine(core, "profile-mine", body, kept, move |core, sent| {
        if sent {
            tell_piece(core, part, at, pieces, i + 1, kept);
        }
    });
}

/// Asks the other devices for what is newer there. One that is away answers later, where that is to be `kept`.
fn ask_profile(core: &mut Core, kept: bool) {
    let times = Map(PARTS.iter().map(|part| (part.to_string(), part_at(core, part).into())).collect());
    let mut body = Map(vec![("q".into(), times.into())]);
    if kept {
        body.set("k", 1);
    }
    send_mine(core, "profile-mine", body, kept, |core, sent| core.people.devices.asked_profile |= sent);
}

/// Another device told a part of the profile, or asks for what is newer here.
pub fn heard_profile(core: &mut Core, body: &Json) {
    still_quiet(core);
    let int = |name: &str| body.get(name).and_then(Json::int);
    let now = core.now;
    if let Some(theirs) = body.get("q").filter(|it| it.map().is_some()) {
        core.people.devices.heard_profile = true;
        let mut newer_there = false;
        for part in PARTS {
            let (theirs, mine) = (theirs.get(part).and_then(Json::int).unwrap_or(0), part_at(core, part));
            newer_there |= theirs > mine;
            let told = core.people.devices.told.get(part).copied().unwrap_or(0);
            if mine > theirs && is_past(told, AGAIN, now) {
                tell_part(core, part, int("k") == Some(1));
            }
        }
        if newer_there && is_past(core.people.devices.asked_back, AGAIN, now) {
            core.people.devices.asked_back = now;
            ask_profile(core, false);
        }
        return;
    }
    let Some(part) = body.get("m").and_then(Json::str).and_then(|it| PARTS.into_iter().find(|part| *part == it)) else { return };
    let (Some(at), Some(i), Some(of)) = (int("t"), int("i"), int("of")) else { return };
    let mine = part_at(core, part);
    // Two devices may have chosen a callsign at the same moment: whoever keeps it says which stands.
    let news = at > mine || (at == mine && part == "callsign");
    if news && (1..=PIECES).contains(&of) && (0..of).contains(&i) && (part != "callsign" || of == 1) {
        take_piece(core, part, at, i, of, body);
    }
}

fn take_piece(core: &mut Core, part: &'static str, at: i64, i: i64, of: i64, body: &Json) {
    let pieces = &mut core.people.devices.pieces;
    let mut held = match pieces.iter().position(|it| it.part == part && it.at == at) {
        Some(had) => pieces.remove(had),
        None => Pieces { part, at, came: BTreeSet::new(), said: Map::default() },
    };
    held.came.insert(i);
    for (name, it) in body.map().map(|all| &all.0[..]).unwrap_or_default() {
        if !["m", "t", "i", "of"].contains(&&**name) {
            held.said.set(name, it.clone());
        }
    }
    if held.came.len() as i64 == of {
        pieces.retain(|it| it.part != part);
        return take_my_part(core, part, at, &Json::from(held.said).to_string());
    }
    pieces.push(held);
    if pieces.len() > HELD {
        pieces.remove(0);
    }
}

/// Tells the other devices whom this account vouched for, and has them say what they know, where they are asked.
pub fn tell_vouches(core: &mut Core, ask: bool, kept: bool) {
    let own = core.people.vouches.own(core.now);
    if own.is_empty() && !ask {
        return;
    }
    let mut body = Map(vec![("v".into(), own.into())]);
    if ask {
        body.set("q", 1);
    }
    if ask && kept {
        body.set("k", 1);
    }
    send_mine(core, "vouch-mine", body, kept, move |core, sent| core.people.devices.asked_vouches |= ask && sent);
}

pub fn heard_vouches(core: &mut Core, body: &Json) {
    still_quiet(core);
    let (now, said) = (core.now, body.get("v").unwrap_or(&Json::Null));
    let people = &mut *core.people;
    let key_of = |id: &str| people.all.iter().map(|it| &it.friend).find(|it| it.id == id && it.is(super::friend::YES)).map(|it| it.key.clone());
    if people.vouches.heard_own(said, now, key_of) {
        profile::keep_vouches(core);
    }
    if !body.get("q").is_some_and(Json::is_one) {
        return;
    }
    core.people.devices.heard_vouches = true;
    if core.people.vouches.knows_more(said, now) && is_past(core.people.devices.told_vouches, AGAIN, now) {
        core.people.devices.told_vouches = now;
        tell_vouches(core, false, body.get("k").is_some_and(Json::is_one));
    }
}

/// Asks what the other devices have, where they were not asked in this run and are not about to be.
pub fn ask(core: &mut Core) {
    if core.is_later(ASK) || !is_past(core.people.devices.asked_at, MINUTE, core.now) {
        return;
    }
    if !core.people.devices.asked_vouches {
        tell_vouches(core, true, false);
    }
    if !core.people.devices.asked_profile {
        ask_profile(core, false);
    }
}

/// Another device of this account says it is there.
pub fn came(core: &mut Core, device: &str) {
    homes::own_device_is_here(core, device);
    let (now, devices) = (core.now, &mut core.people.devices);
    if !is_past(devices.asked_at, MINUTE, now) || !devices.came.insert(device.into()) {
        return;
    }
    if !core.is_later(ASK) {
        let devices = &mut core.people.devices;
        (devices.heard_vouches, devices.heard_profile, devices.put_off) = (false, false, 0);
    }
    core.later(ASK, QUIET, ask_who_came);
}

/// While the devices tell each other things, the one that came is asked later.
fn still_quiet(core: &mut Core) {
    if core.is_later(ASK) {
        core.later(ASK, QUIET, ask_who_came);
    }
}

fn ask_who_came(core: &mut Core) {
    if own::is_handing(core) && core.people.devices.put_off < 6 {
        core.people.devices.put_off += 1;
        return core.later(ASK, QUIET, ask_who_came);
    }
    core.people.devices.asked_at = core.now;
    if !core.people.devices.heard_vouches {
        tell_vouches(core, true, true);
    }
    if !core.people.devices.heard_profile {
        ask_profile(core, true);
    }
}
