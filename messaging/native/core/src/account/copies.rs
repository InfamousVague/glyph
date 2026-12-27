//! What the relay keeps for the account, read and written while the app runs. A thing is read once for all who ask for it at
//! that moment, and an answer to what was asked over another connection, or as another account, is nobody's.
use super::edge;
use super::kept::{Held, KeptNot, ListsKey, Seen, Thing, seen_name, slot_key};
use super::outside::{AccountHere, account_here, kept_lost, lists_key, relay_ask};
use crate::json::{Json, Map};
use crate::running::Core;

/// How long the relay is given to answer, and a satellite that it asks in turn.
const PATIENCE: i64 = 25_000;
const EDGE_PATIENCE: i64 = 10_000;

/// A thing as it was read.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// Which of its writings it is, by the relay's count.
    pub rev: String,
    /// Which life of the relay's keeping. One of another life has lost what was in the last.
    pub epoch: String,
    /// None where nothing is kept.
    pub whole: Option<Map>,
}
pub type Read = Result<Found, KeptNot>;
type Then<T> = Box<dyn FnOnce(&mut Core, T) + Send>;

/// What something is written over.
#[derive(Clone, PartialEq)]
pub enum Over {
    /// A slot: the one that was read as this.
    Rev(String),
    /// The blob or the lists: the one read last, and no other.
    Read,
    /// Whatever is there, in so far as this device knows of it.
    Any,
}

pub struct Copies {
    lists: Held,
    blob: Held,
    slots: Vec<Held>,
    key: ListsKey,
    /// Counted up with each connection and each account.
    time: u32,
    asked: i64,
    reading: Vec<(Thing, Vec<Then<Read>>)>,
    /// Whether the relay has nothing where this device has seen a blob.
    lost: bool,
}

impl Default for Copies {
    fn default() -> Self {
        let slots = (0..super::parts::RECORDS.len() as u8).map(|slot| Held::new(Thing::Slot(slot))).collect();
        let (lists, blob) = (Held::new(Thing::Lists), Held::new(Thing::Blob));
        Self { lists, blob, slots, key: ListsKey::default(), time: 0, asked: 0, reading: vec![], lost: false }
    }
}

impl Copies {
    fn held(&mut self, thing: Thing) -> &mut Held {
        match thing {
            Thing::Lists => &mut self.lists,
            Thing::Blob => &mut self.blob,
            Thing::Slot(slot) => &mut self.slots[usize::from(slot)],
        }
    }
    /// The number of the next question, where the relay says which one it answers. It is one that no core before this one had.
    fn number(&mut self, here: &AccountHere, now: i64) -> Option<i64> {
        self.asked = now.max(self.asked + 1);
        here.numbers.then_some(self.asked)
    }
}

/// The connection to the relay is another one, or whose account it is asked for: what was read before counts for nothing.
pub fn afresh(core: &mut Core) {
    let copies = &mut core.account.copies;
    let was = std::mem::take(copies);
    copies.time = was.time + 1;
    (copies.asked, copies.key, copies.lost) = (was.asked, was.key, was.lost);
    for then in was.reading.into_iter().flat_map(|(_, waiting)| waiting) {
        then(core, Err(KeptNot::Moved));
    }
}

/// How the account stands here, for asking of `thing` now.
fn here(core: &mut Core, thing: Thing, then: impl FnOnce(&mut Core, Result<AccountHere, KeptNot>) + Send + 'static) {
    let time = core.account.copies.time;
    account_here(core, move |core, here| {
        let here = match here {
            _ if core.account.copies.time != time => Err(KeptNot::Moved),
            None => Err(KeptNot::Away),
            Some(here) if thing == Thing::Lists => {
                let (key, me) = (&mut core.account.copies.key, (&here.me, &here.left, here.lent));
                key.stands(&here.lists, &here.before);
                let ready = key.ready(me.0, me.1, me.2);
                tell_key(core, &here, false);
                if ready { Ok(here) } else { Err(KeptNot::NoAccount) }
            }
            Some(here) if matches!(thing, Thing::Slot(_)) && !here.numbers => Err(KeptNot::OldRelay),
            Some(here) => here.key.is_some().then_some(here).ok_or(KeptNot::NoAccount),
        };
        then(core, here);
    });
}

/// Has the app keep the lists' key, where it is not as it was. `taken`: it is another device's, and may open them at last.
fn tell_key(core: &mut Core, here: &AccountHere, taken: bool) {
    let (own, before) = (core.account.copies.key.own.clone(), core.account.copies.key.before.clone());
    let good = core.account.copies.key.good().is_some();
    if (&own, &before, good) != (&here.lists, &here.before, here.good) {
        lists_key(core, &own, &before, good, taken);
    }
}

fn ask(core: &mut Core, what: &Json, within: i64, then: impl FnOnce(&mut Core, Result<Json, KeptNot>) + Send + 'static) {
    let (time, dir) = (core.account.copies.time, what.get_text("dir"));
    relay_ask(core, &what.to_string(), within, move |core, words| {
        let said = match words {
            _ if core.account.copies.time != time => Err(KeptNot::Moved),
            None => Err(KeptNot::Away),
            Some(words) => match words.said.as_deref().and_then(Json::read) {
                Some(said) if said.get_text("dir") == dir => Ok(said),
                None if words.said.is_none() => Err(match words.code.as_str() {
                    "" => KeptNot::Away,
                    "conflict" => KeptNot::Conflict,
                    "quota" => KeptNot::Full,
                    "noEdge" => KeptNot::NoEdge,
                    _ => KeptNot::Refused,
                }),
                _ => Err(KeptNot::Refused),
            },
        };
        then(core, said);
    });
}

fn seen(core: &Core, key: &[u8]) -> Seen {
    let name = seen_name(key);
    Seen { n: core.kept(&name).parse().unwrap_or(0), at: core.kept(&format!("{name}_at")).into() }
}
fn keep_seen(core: &mut Core, key: &[u8], seen: Seen) {
    let name = seen_name(key);
    if seen.n > 0 {
        core.keep(&name, seen.n.to_string());
        core.keep(&format!("{name}_at"), seen.at);
    }
}

pub fn read(core: &mut Core, thing: Thing, then: impl FnOnce(&mut Core, Read) + Send + 'static) {
    let copies = &mut core.account.copies;
    if let Some((_, waiting)) = copies.reading.iter_mut().find(|(it, _)| *it == thing) {
        return waiting.push(Box::new(then));
    }
    copies.reading.push((thing, vec![Box::new(then)]));
    let time = copies.time;
    here(core, thing, move |core, here| match here {
        Err(not) => done(core, time, thing, Err(not)),
        Ok(here) => {
            let now = core.now;
            let copies = &mut core.account.copies;
            let number = copies.number(&here, now);
            let what = copies.held(thing).ask(number);
            ask(core, &what, PATIENCE, move |core, said| {
                let read = said.and_then(|said| heard(core, thing, &said, &here));
                done(core, time, thing, read);
            });
        }
    });
}

fn done(core: &mut Core, time: u32, thing: Thing, read: Read) {
    let copies = &mut core.account.copies;
    if copies.time != time {
        return;
    }
    let at = copies.reading.iter().position(|(it, _)| *it == thing);
    for then in at.map(|at| copies.reading.swap_remove(at).1).into_iter().flatten() {
        then(core, read.clone());
    }
}

fn heard(core: &mut Core, thing: Thing, said: &Json, here: &AccountHere) -> Read {
    let now = core.now;
    let key = here.key.as_deref().unwrap_or_default();
    let whole = match thing {
        Thing::Lists => {
            let copies = &mut core.account.copies;
            let lists = copies.lists.lists(said, &mut copies.key);
            tell_key(core, here, false);
            lists?
        }
        Thing::Blob => {
            let mut seen = seen(core, key);
            let blob = core.account.copies.blob.blob(said, key, &mut seen, &here.relay, now);
            keep_seen(core, key, seen);
            if blob != Err(KeptNot::Gap) {
                lose(core, blob == Err(KeptNot::Lost));
            }
            blob?
        }
        Thing::Slot(slot) => Some(core.account.copies.held(thing).slot(said, &slot_key(key, slot))?),
    };
    let held = core.account.copies.held(thing);
    Ok(Found { rev: held.rev().into(), epoch: held.epoch().into(), whole })
}

fn lose(core: &mut Core, lost: bool) {
    if std::mem::replace(&mut core.account.copies.lost, lost) != lost {
        kept_lost(core, lost);
    }
}

pub fn write(core: &mut Core, thing: Thing, whole: Map, over: Over, then: impl FnOnce(&mut Core, Result<(), KeptNot>) + Send + 'static) {
    here(core, thing, move |core, here| {
        let here = match here {
            Err(not) => return then(core, Err(not)),
            Ok(here) => here,
        };
        let (now, key) = (core.now, here.key.clone().unwrap_or_default());
        let seen = seen(core, &key);
        let copies = &mut core.account.copies;
        let number = copies.number(&here, now);
        let (what, n) = match thing {
            Thing::Lists => (copies.key.seal(&whole.into()).map(|sealed| copies.lists.write(None, sealed, number)), 0),
            Thing::Slot(slot) => {
                let Over::Rev(rev) = over else { return then(core, Err(KeptNot::Unread)) };
                let sealed = super::kept::sealed(&slot_key(&key, slot), &whole.into());
                (Some(copies.held(thing).write(Some(&rev), sealed, number)), 0)
            }
            Thing::Blob => match copies.blob.write_blob(&whole, over == Over::Read, &key, &seen, number) {
                Err(KeptNot::Unread) => {
                    return read(core, thing, move |core, read| match read {
                        Err(not) => then(core, Err(not)),
                        Ok(_) => write(core, thing, whole, over, then),
                    });
                }
                Err(not) => return then(core, Err(not)),
                Ok((what, n)) => (Some(what), n),
            },
        };
        let Some(what) = what else { return then(core, Err(KeptNot::NoAccount)) };
        ask(core, &what, PATIENCE, move |core, said| {
            let written = said.and_then(|said| took(core, thing, &said, n, &here));
            then(core, written);
        });
    });
}

fn took(core: &mut Core, thing: Thing, said: &Json, n: i64, here: &AccountHere) -> Result<(), KeptNot> {
    match thing {
        Thing::Blob => {
            let key = here.key.as_deref().unwrap_or_default();
            let mut seen = seen(core, key);
            core.account.copies.blob.blob_written(said, n, &mut seen, &here.relay)?;
            keep_seen(core, key, seen);
        }
        Thing::Lists => {
            core.account.copies.lists.written(said)?;
            core.account.copies.key.right();
            tell_key(core, here, false);
        }
        Thing::Slot(_) => core.account.copies.held(thing).written(said)?,
    }
    Ok(())
}

/// The copy a satellite has of a thing, and which it is; none where it has none.
pub fn read_edge(core: &mut Core, thing: Thing, then: impl FnOnce(&mut Core, Result<Option<(String, Map)>, KeptNot>) + Send + 'static) {
    here(core, thing, move |core, here| {
        let key = |here: &AccountHere, core: &Core| match (thing, here.key.as_deref()) {
            _ if !here.numbers => Err(KeptNot::OldRelay),
            (Thing::Lists, _) => super::kept::lists_key(&core.account.copies.key.own).ok_or(KeptNot::NoAccount),
            (Thing::Slot(slot), Some(key)) => Ok(slot_key(key, slot)),
            (_, key) => key.map(<[u8]>::to_vec).ok_or(KeptNot::NoAccount),
        };
        let (here, key) = match here.and_then(|here| key(&here, core).map(|key| (here, key))) {
            Err(not) => return then(core, Err(not)),
            Ok(it) => it,
        };
        let now = core.now;
        let Some(number) = core.account.copies.number(&here, now) else { return then(core, Err(KeptNot::OldRelay)) };
        ask(core, &edge::ask(thing, number), EDGE_PATIENCE, move |core, said| {
            let copy = said.and_then(|said| match said.get("index").and_then(Json::int) == Some(thing.index()) {
                true => edge::copy(&said, thing, &key),
                false => Err(KeptNot::Refused),
            });
            then(core, copy);
        });
    });
}

/// Another device of the account opens the lists with this key.
pub fn take_lists_key(core: &mut Core, key: String) {
    account_here(core, move |core, here| {
        let Some(here) = here else { return };
        let copies = &mut core.account.copies;
        copies.key.stands(&here.lists, &here.before);
        if copies.key.take(&key) {
            tell_key(core, &here, true);
        }
    });
}
