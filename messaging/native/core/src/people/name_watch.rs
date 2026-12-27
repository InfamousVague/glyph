//! The watch on names: whether a friend's username still leads to the friend, and this account's own to this account. A
//! directory may be asked only so often, so each name is asked about once a day, by one of the account's devices, and a
//! friend whose name leads to someone else is told.
use super::outside::{AccountKey, Way, WhoIs, held_name, name_notice, say};
use super::requests::{is_key_of, look_up};
use super::{People, listed, numbers, under, write_numbers};
use crate::crypto::sha256;
use crate::files::hex;
use crate::files::is_hex;
use crate::json;
use crate::json::{Json, Map};
use crate::running::Core;
use crate::signed::{split_username, tidy_username};
use crate::time::{DAY, HOUR, MINUTE};
use crate::{names, wire};
use std::collections::BTreeMap;

const KEPT: &str = "name_watch";
const ASK: &str = "people: ask about a name";

/// The time between two lookups of the watch, and after one that failed.
const APART: i64 = MINUTE;
const AFTER_FAILURE: i64 = 10 * MINUTE;
const OWN_APART: i64 = 10 * MINUTE;
/// How long what a friend said of this account's own name is shown, how long a notice is not given again, and how long a
/// name that led to someone who is no friend is remembered.
const TOLD_FOR: i64 = 7 * DAY;
const SAID_FOR: i64 = 30 * DAY;
const CONFIRMED_FOR: i64 = 30 * DAY;
const TOLD_MOST: usize = 8;
const SAID_MOST: usize = 64;
const RELAYS_MOST: usize = 4;
const HELD_MOST: usize = 16;
const RENAMED_MOST: usize = 16;

names! {
    /// Why a name is not as it was.
    pub enum NameKind {
        /// A friend's leads to someone else.
        Friend,
        /// This account's own leads to someone else, and the relay says the account holds none.
        None,
        /// The account holds another name there.
        Changed,
        /// The name leads to the keys this account had before.
        Old,
        /// The relay says the account holds it, and that it leads to someone else.
        Contradicts,
        /// A friend says it leads to someone else for them.
        Told,
    }
}
wire! {
    pub struct NameChange {
        pub username: String,
        /// The account it leads to.
        pub other: String,
        pub at: i64,
        pub kind: NameKind,
        /// The friend who said so.
        pub by: Option<String>,
    }
    pub struct FriendsName {
        pub friend: String,
        pub change: NameChange,
    }
    /// What the watch on names found.
    pub struct NamesWatched {
        /// This account's own name, where something is wrong with it.
        pub own: Option<NameChange>,
        /// What friends say of it.
        pub told: Vec<NameChange>,
        pub friends: Vec<FriendsName>,
        /// When a name was last asked about, 0 where none was, and how many are watched.
        pub asked: i64,
        pub watched: u32,
    }
}

impl NameChange {
    fn read(kept: &Json) -> Option<Self> {
        let all = kept.list()?;
        let kind = all.get(3).and_then(Json::str).and_then(NameKind::named).unwrap_or(NameKind::Friend);
        let by = all.get(4).and_then(Json::str).map(Into::into);
        Some(Self { username: all.first()?.str()?.into(), other: all.get(1)?.str()?.into(), at: all.get(2)?.int()?, kind, by })
    }

    fn write(&self) -> Json {
        let kind = format!("{:?}", self.kind).to_ascii_lowercase();
        json!([&*self.username, &*self.other, self.at, kind, self.by.clone().map_or(Json::Null, Json::from)])
    }
}

/// How many lookups this device may still make: a relay answers an account only so many in an hour, and all its devices
/// share them. A third is left to the watch.
#[derive(Default)]
pub struct Lookups {
    made: Vec<i64>,
    refused_at: i64,
    /// How many devices share them.
    devices: usize,
}

impl Lookups {
    const AN_HOUR: usize = 30;

    fn most(&self, for_watch: bool) -> usize {
        let mine = (Self::AN_HOUR / self.devices.max(1)).max(2);
        if for_watch { mine } else { mine - (mine / 3).max(1) }
    }

    /// When the next may be made.
    fn free_at(&mut self, for_watch: bool, now: i64) -> i64 {
        self.made.retain(|at| (0..HOUR).contains(&(now - at)));
        self.refused_at = self.refused_at.min(now);
        let most = self.most(for_watch);
        let room = if self.made.len() >= most { self.made[self.made.len() - most] + HOUR } else { now };
        if self.is_refused(now) { room.max(self.refused_at + HOUR) } else { room }
    }

    /// Whether one may be made now: then it is counted.
    pub fn take(&mut self, now: i64) -> bool {
        let free = self.free_at(false, now) <= now;
        if free {
            self.made.push(now);
        }
        free
    }

    /// Among how many devices they are shared.
    pub fn share(&mut self, devices: u32) {
        self.devices = devices as usize;
    }

    pub fn refused(&mut self, now: i64) {
        self.refused_at = now;
    }

    pub fn is_refused(&self, now: i64) -> bool {
        self.refused_at > 0 && self.refused_at + HOUR > now
    }

    /// In how many minutes one is free again after a refusal, 60 at most.
    pub fn frees_in(&self, now: i64) -> u32 {
        if !self.is_refused(now) {
            return 60;
        }
        let shut = self.refused_at + HOUR;
        let first = self.made.iter().filter(|&&at| at > self.refused_at - HOUR && at <= self.refused_at).min();
        let free = first.map_or(shut, |at| shut.min(at + HOUR));
        ((free - now) as f64 / MINUTE as f64).ceil().clamp(0.0, 60.0) as u32
    }
}

/// What is known of names at one relay.
#[derive(Default)]
struct Relay {
    checked: Times,
    seen: Times,
    /// When a name last led to the friend. Only one that did is told of when it leads elsewhere.
    confirmed: Times,
    changes: BTreeMap<String, NameChange>,
    told: Times,
    /// The newer names of friends, as they said and the relay agreed.
    renamed: BTreeMap<String, String>,
    own: Option<NameChange>,
}
type Times = BTreeMap<String, i64>;

/// A name this account held, and where.
#[derive(PartialEq)]
struct HeldName {
    username: String,
    id: String,
    relay: String,
}

#[derive(Default)]
pub struct Names {
    pub lookups: Lookups,
    /// Requests whose usernames were looked up lately, and when.
    pub looked_up: Vec<(String, i64)>,
    relays: Vec<(String, Relay)>,
    told_me: Vec<NameChange>,
    /// The notices given.
    said: Times,
    held: Vec<(HeldName, i64)>,
    /// When a friend last said something of this account's name, and of their own.
    heard: Times,
    renamed_at: Times,
    /// The names friends say they have now, still to be asked about.
    renames: Vec<(String, String)>,
    /// When something was last asked, this account's own name was, and until when nothing is after a failure.
    asked: i64,
    own_asked: i64,
    wait_until: i64,
    asking: bool,
    own_due: bool,
}

fn times(all: &[(String, Json)], now: i64) -> Times {
    numbers(all).map(|(id, at)| (id, at.min(now))).collect()
}

impl Relay {
    fn read(kept: &Json, now: i64) -> Self {
        Self {
            checked: times(under(kept, "c"), now),
            seen: times(under(kept, "s"), now),
            confirmed: times(under(kept, "b"), now),
            told: times(under(kept, "t"), now),
            changes: under(kept, "x").iter().filter_map(|(id, it)| Some((id.clone(), NameChange::read(it)?))).collect(),
            renamed: under(kept, "n").iter().filter_map(|(id, it)| Some((id.clone(), it.str()?.into()))).collect(),
            own: kept.get("o").and_then(NameChange::read),
        }
    }

    fn write(&self) -> Json {
        json!({
            "c": write_numbers(&self.checked), "s": write_numbers(&self.seen), "b": write_numbers(&self.confirmed),
            "x": Map(self.changes.iter().map(|(id, it)| (id.clone(), it.write())).collect()), "t": write_numbers(&self.told),
            "n": Map(self.renamed.iter().map(|(id, it)| (id.clone(), it.clone().into())).collect()),
            "o": self.own.as_ref().map_or(Json::Null, NameChange::write),
        })
    }

    /// Lets go of what is about nobody who is a friend.
    fn tidy(&mut self, friends: &BTreeMap<String, String>, now: i64) {
        self.confirmed.retain(|id, at| friends.contains_key(id) || now - *at < CONFIRMED_FOR);
        let confirmed = &self.confirmed;
        let known = |id: &String| friends.contains_key(id) || confirmed.contains_key(id);
        for times in [&mut self.checked, &mut self.seen, &mut self.told] {
            times.retain(|id, _| known(id));
        }
        self.renamed.retain(|id, _| known(id));
        self.changes.retain(|id, _| friends.contains_key(id));
    }

    /// A name led to the friend it is of.
    fn confirm(&mut self, id: &str, now: i64) {
        self.confirmed.insert(id.into(), now);
        self.checked.insert(id.into(), now);
        self.settle(id);
    }

    /// Nothing is wrong with a friend's name any more.
    fn settle(&mut self, id: &str) {
        self.changes.remove(id);
        self.told.remove(id);
    }
}

impl Names {
    pub fn read(kept: &str, me: &str, now: i64) -> Self {
        let kept = Json::read(kept).unwrap_or(Json::Null);
        let list = |name: &str| listed(&kept, name).iter();
        let held = |it: &Json| match it.list()? {
            [username, id, relay, at, ..] => {
                Some((HeldName { username: username.str()?.into(), id: id.str()?.into(), relay: relay.str()?.into() }, at.int()?.min(now)))
            }
            _ => None,
        };
        let mut names = Self { held: list("h").filter_map(held).collect(), ..Self::default() };
        // What another account found out is not this one's. The names that were held say which keys were its own before.
        if kept.get("me").and_then(Json::str).is_none_or(|whose| whose == me) {
            let relays = under(&kept, "r");
            names.relays = relays.iter().map(|(relay, it)| (relay.clone(), Relay::read(it, now))).collect();
            names.told_me = list("m").filter_map(NameChange::read).filter(|it| it.by.is_some()).collect();
            names.said = times(under(&kept, "s"), now);
        }
        names
    }

    fn at(&self, relay: &str) -> Option<&Relay> {
        self.relays.iter().find(|(name, _)| name == relay).map(|(_, it)| it)
    }

    fn at_mut(&mut self, relay: &str) -> &mut Relay {
        let at = self.relays.iter().position(|(name, _)| name == relay).unwrap_or_else(|| {
            self.relays.push((relay.into(), Relay::default()));
            self.relays.len() - 1
        });
        &mut self.relays[at].1
    }

    /// Notes that this account holds a name.
    fn hold(&mut self, username: &str, id: &str, relay: &str, now: i64) {
        let held = HeldName { username: username.into(), id: id.into(), relay: relay.into() };
        if !self.held.iter().any(|(had, _)| *had == held) {
            self.held.push((held, now));
            if self.held.len() > HELD_MOST {
                self.held.remove(0);
            }
        }
    }

    /// Whether the person is to be told of a change, which they were not lately.
    fn is_news(&mut self, change: &NameChange, now: i64) -> bool {
        let (what, within) = if change.kind == NameKind::Told { ('t', TOLD_FOR) } else { ('o', SAID_FOR) };
        let what = format!("{}|{}|{what}", change.username, change.other);
        self.said.retain(|_, at| (0..SAID_FOR).contains(&(now - *at)));
        if self.said.get(&what).is_some_and(|at| now - at < within) {
            return false;
        }
        self.said.insert(what, now);
        if self.said.len() > SAID_MOST {
            let oldest = self.said.iter().min_by_key(|(_, at)| **at).map(|(what, _)| what.clone()).unwrap_or_default();
            self.said.remove(&oldest);
        }
        true
    }

    fn write(&self, me: &str) -> String {
        let held = self.held.iter().map(|(it, at)| json!([&*it.username, &*it.id, &*it.relay, *at]));
        json!({
            "me": me,
            "r": Map(self.relays.iter().map(|(name, it)| (name.clone(), it.write())).collect()),
            "m": self.told_me.iter().map(NameChange::write).collect::<Vec<_>>(),
            "s": write_numbers(&self.said),
            "h": held.collect::<Vec<_>>(),
        })
        .to_string()
    }
}

/// What is asked about names of the list of friends.
impl People {
    fn here(&self) -> &str {
        self.relay.as_ref().map_or("", |it| &it.dialled)
    }

    /// The friends whose names are of this account's own network, each with the name to ask about.
    fn watched(&self) -> BTreeMap<String, String> {
        let renamed = self.names.at(self.here()).map(|it| &it.renamed);
        let here = self.friends().filter(|it| it.place == super::list::Place::Here && split_username(&it.friend.username).1.is_none());
        here.map(|it| &it.friend)
            .map(|it| {
                let name = renamed.and_then(|all| all.get(&it.id)).cloned().unwrap_or_else(|| tidy_username(&it.username));
                (it.id.clone(), name)
            })
            .collect()
    }

    /// Whether a friend's name leads to someone else now.
    pub fn is_name_changed(&self, id: &str) -> bool {
        self.names.at(self.here()).is_some_and(|it| it.changes.contains_key(id))
    }

    /// What is wrong with this account's own name.
    pub fn own_change(&self) -> Option<&NameChange> {
        self.names.at(self.here())?.own.as_ref().filter(|it| it.username == self.my_name())
    }

    pub fn names_watched(&self) -> NamesWatched {
        let now = self.minute;
        let here = self.names.at(self.here());
        let changes = here.map(|it| &it.changes).into_iter().flatten();
        let told = self.names.told_me.iter().filter(|it| now - it.at < TOLD_FOR && it.username == self.my_name());
        NamesWatched {
            own: self.own_change().cloned(),
            told: told.cloned().collect(),
            friends: changes.map(|(id, it)| FriendsName { friend: id.clone(), change: it.clone() }).collect(),
            asked: here.and_then(|it| it.checked.values().max().copied()).unwrap_or(0),
            watched: self.watched().len() as u32,
        }
    }

    /// When a name is asked about next. It is a moment of the day that the friend's name makes, so that they are spread over
    /// it, and with several devices a day that is this one's.
    fn due_at(&self, id: &str, now: i64) -> i64 {
        let hash = sha256(format!("ghost name watch {} {id}", self.me.id).as_bytes());
        let number = |i: usize| i64::from(u32::from_be_bytes([hash[i], hash[i + 1], hash[i + 2], hash[i + 3]]) & 0x7fff_ffff);
        let (device, devices) = self.mine.as_ref().map_or((0, 1), |it| (i64::from(it.device), i64::from(it.devices)));
        let (device, devices) = if device < devices { (device, devices) } else { (0, 1) };
        let turn_after = |at: i64| {
            let (every, phase) = (DAY * devices, number(0) % DAY + (number(4) + device) % devices * DAY);
            at - (at - phase).rem_euclid(every) + every
        };
        let here = self.names.at(self.here());
        match here.and_then(|it| it.checked.get(id)) {
            Some(&checked) if self.is_name_changed(id) => checked.min(now) + DAY,
            Some(&checked) => turn_after(checked.min(now)).max(checked.min(now) + DAY),
            None => turn_after(here.and_then(|it| it.seen.get(id)).map_or(now, |&seen| seen.min(now))),
        }
    }
}

fn keep(core: &mut Core) {
    if core.people.nobodys {
        return;
    }
    let (now, friends) = (core.now, core.people.watched());
    let here = core.people.here().to_owned();
    let names = &mut core.people.names;
    names.relays.iter_mut().for_each(|(_, it)| it.tidy(&friends, now));
    while names.relays.len() > RELAYS_MOST {
        let quiet = names.relays.iter().enumerate().filter(|(_, (name, _))| *name != here);
        let quiet = quiet.min_by_key(|(_, (_, it))| it.checked.values().max().copied().unwrap_or(0)).map(|(i, _)| i);
        names.relays.remove(quiet.unwrap_or(0));
    }
    names.told_me.retain(|it| now - it.at < TOLD_FOR);
    let kept = core.people.names.write(&core.people.me.id);
    core.keep(KEPT, kept);
}

/// Has the watch wake when the next name is due, and there is a lookup for it.
pub fn plan(core: &mut Core) {
    core.not_later(ASK);
    if core.people.nobodys {
        return;
    }
    let (now, here) = (core.now, core.people.here().to_owned());
    let friends = core.people.watched();
    let names = &mut core.people.names;
    if names.asking || here.is_empty() || (friends.is_empty() && names.renames.is_empty() && !names.own_due) {
        return;
    }
    let relay = names.at_mut(&here);
    let unseen = friends.keys().filter(|id| !relay.checked.contains_key(*id) && relay.seen.get(*id).is_none_or(|at| *at > now));
    let unseen = Vec::from_iter(unseen.cloned());
    if !unseen.is_empty() {
        relay.seen.extend(unseen.into_iter().map(|id| (id, now)));
        keep(core);
    }
    let names = &core.people.names;
    let due =
        if names.own_due || !names.renames.is_empty() { now } else { friends.keys().map(|id| core.people.due_at(id, now)).min().unwrap_or(now) };
    let free = free_at(core);
    core.later(ASK, due.max(free) - now, ask);
}

/// When the watch may ask again.
fn free_at(core: &mut Core) -> i64 {
    let (now, names) = (core.now, &mut core.people.names);
    names.asked = names.asked.min(now);
    names.wait_until = names.wait_until.min(now + AFTER_FAILURE);
    let next = if names.asked == 0 { now } else { names.asked + APART };
    next.max(names.lookups.free_at(true, now)).max(names.wait_until)
}

fn ask(core: &mut Core) {
    let now = core.now;
    if core.people.names.asking {
        return;
    }
    if free_at(core) > now {
        return plan(core);
    }
    if std::mem::take(&mut core.people.names.own_due) {
        return ask_own(core);
    }
    if !core.people.names.renames.is_empty() {
        let (id, name) = core.people.names.renames.remove(0);
        return look(core, name, move |core, name, here, who| heard_renamed(core, &id, name, here, who));
    }
    let friends = core.people.watched();
    let due = friends.into_iter().map(|(id, name)| (core.people.due_at(&id, now), id, name)).filter(|(at, ..)| *at <= now).min();
    match due {
        Some((_, id, name)) => look(core, name, move |core, name, here, who| heard_friends(core, &id, name, here, who)),
        None => plan(core),
    }
}

/// Asks who has `name`, counts it, and goes on once it is known what came of it.
fn look(core: &mut Core, name: String, then: impl FnOnce(&mut Core, &str, &str, Option<AccountKey>) + Send + 'static) {
    let (now, here) = (core.now, core.people.here().to_owned());
    let names = &mut core.people.names;
    names.lookups.made.push(now);
    (names.asked, names.asking) = (now, true);
    look_up(core, &name.clone(), "", false, move |core, found| {
        core.people.names.asking = false;
        match found.filter(|it| it.trouble.is_empty() || it.too_many) {
            // That it was asked too often is noted, and says itself when it may be again.
            Some(WhoIs { too_many: true, .. }) => {}
            Some(found) => {
                core.people.names.wait_until = 0;
                then(core, &name, &here, found.who);
            }
            None => core.people.names.wait_until = core.now + AFTER_FAILURE,
        }
        keep(core);
        plan(core);
    });
}

fn heard_friends(core: &mut Core, id: &str, name: &str, here: &str, who: Option<AccountKey>) {
    let now = core.now;
    let relay = core.people.names.at_mut(here);
    relay.checked.insert(id.into(), now);
    let Some(who) = who else { return relay.settle(id) };
    if who.id == id && is_key_of(&who.key, id) {
        return relay.confirm(id, now);
    }
    // One that never led to the friend here says nothing new.
    if !relay.confirmed.contains_key(id) {
        return;
    }
    let had = relay.changes.get(id).filter(|had| had.other == who.id && had.username == name).map(|had| had.at);
    let at = had.unwrap_or(now);
    relay.changes.insert(id.into(), NameChange { username: name.into(), other: who.id.clone(), at, kind: NameKind::Friend, by: None });
    if now - relay.told.get(id).copied().unwrap_or(0) >= DAY {
        relay.told.insert(id.into(), now);
        let body = json!({"u": name, "i": who.id, "at": at});
        // By every way there is: a relay that gives the name to someone else may not want them to know.
        say(core, id, "name", body, Way::Every, |_, _| {});
    }
}

/// A name led to the friend it is of, as somebody found out who looked them up.
pub fn confirmed(core: &mut Core, id: &str) {
    let (now, here) = (core.now, core.people.here().to_owned());
    core.people.names.at_mut(&here).confirm(id, now);
    keep(core);
    plan(core);
}

/// A friend says they go by another name now. That is asked about, once in an hour.
pub fn said_name(core: &mut Core, id: &str, username: &str) {
    let (now, name) = (core.now, tidy_username(username));
    let friends = core.people.watched();
    let names = &mut core.people.names;
    names.renamed_at.retain(|_, at| (0..HOUR).contains(&(now - *at)));
    if friends.get(id).is_none_or(|had| *had == name) || names.renamed_at.contains_key(id) {
        return;
    }
    names.renamed_at.insert(id.into(), now);
    names.renames.retain(|(had, _)| had != id);
    names.renames.push((id.into(), name));
    if names.renames.len() > RENAMED_MOST {
        names.renames.remove(0);
    }
    plan(core);
}

fn heard_renamed(core: &mut Core, id: &str, name: &str, here: &str, who: Option<AccountKey>) {
    if who.is_some_and(|who| who.id == id && is_key_of(&who.key, id)) {
        let now = core.now;
        let relay = core.people.names.at_mut(here);
        relay.renamed.insert(id.into(), name.into());
        relay.confirm(id, now);
    }
}

/// The account signed in to its relay: whether its own name still leads to it is asked first.
pub fn signed_in(core: &mut Core) {
    let names = &mut core.people.names;
    (names.wait_until, names.own_due) = (0, true);
    plan(core);
}

/// This account goes by another name, or by none.
pub fn renamed(core: &mut Core) {
    let (now, me, here) = (core.now, core.people.me.id.clone(), core.people.here().to_owned());
    let name = tidy_username(core.people.my_name());
    let names = &mut core.people.names;
    if !name.is_empty() {
        names.hold(&name, &me, &here, now);
    }
    names.relays.iter_mut().for_each(|(_, it)| it.own = it.own.take().filter(|own| own.username == name));
    keep(core);
}

/// Asks what name the relay has for this account, and then whom that leads to.
fn ask_own(core: &mut Core) {
    let (now, here) = (core.now, core.people.here().to_owned());
    let name = tidy_username(core.people.my_name());
    let names = &mut core.people.names;
    let relay = names.at_mut(&here);
    relay.own = relay.own.take().filter(|own| own.username == name);
    if name.is_empty() || (names.own_asked > 0 && (0..OWN_APART).contains(&(now - names.own_asked))) {
        return plan(core);
    }
    (names.own_asked, names.asking) = (now, true);
    held_name(core, move |core, holds| {
        core.people.names.asking = false;
        let ours = holds.as_ref().is_some_and(|it| *it == hex(&sha256(format!("ghost-name v1|{name}").as_bytes())));
        if !ours && !core.people.names.held.iter().any(|(it, _)| it.username == name && it.relay == here) {
            // It was never this account's here, so that somebody has it is no news.
            core.people.names.at_mut(&here).own = None;
            keep(core);
            return plan(core);
        }
        look(core, name, move |core, name, here, who| heard_own(core, name, here, who, ours, holds.is_some_and(|it| !it.is_empty())));
    });
}

fn heard_own(core: &mut Core, name: &str, here: &str, who: Option<AccountKey>, ours: bool, holds: bool) {
    let (now, me) = (core.now, core.people.me.id.clone());
    let names = &mut core.people.names;
    let Some(who) = who else {
        names.at_mut(here).own = None;
        return;
    };
    if who.id == me && is_key_of(&who.key, &me) {
        names.hold(name, &me, here, now);
        names.at_mut(here).own = None;
        return;
    }
    let before = names.held.iter().any(|(it, _)| it.username == name && it.relay == here && it.id == who.id);
    let kind = match (before, ours, holds) {
        (true, ..) => NameKind::Old,
        (_, true, _) => NameKind::Contradicts,
        (.., true) => NameKind::Changed,
        _ => NameKind::None,
    };
    let own = &mut names.at_mut(here).own;
    let at = own.as_ref().filter(|had| had.other == who.id && had.kind == kind).map_or(now, |had| had.at);
    let change = NameChange { username: name.into(), other: who.id, at, kind, by: None };
    *own = Some(change.clone());
    if names.is_news(&change, now) {
        name_notice(core, change);
    }
}

/// A friend says that this account's name leads to someone else for them.
pub fn heard(core: &mut Core, from: &str, body: &Json) {
    let (now, name) = (core.now, tidy_username(core.people.my_name()));
    let text = |field: &str| body.get_str(field).unwrap_or_default();
    let (username, other) = (tidy_username(text("u")), text("i"));
    let of_us = !name.is_empty() && username == name && is_hex(other, 32) && other != core.people.me.id;
    if !of_us || !core.people.watched().contains_key(from) {
        return;
    }
    let names = &mut core.people.names;
    names.heard.retain(|_, at| (0..HOUR).contains(&(now - *at)));
    if names.heard.contains_key(from) {
        return;
    }
    names.heard.insert(from.into(), now);
    let change = NameChange { username, other: other.into(), at: now, kind: NameKind::Told, by: Some(from.into()) };
    names.told_me.retain(|it| it.by.as_deref() != Some(from));
    names.told_me.push(change.clone());
    if names.told_me.len() > TOLD_MOST {
        names.told_me.remove(0);
    }
    if names.is_news(&change, now) {
        name_notice(core, change);
    }
    keep(core);
}

/// The list of friends changed.
pub fn friends_changed(core: &mut Core) {
    let friends = core.people.watched();
    if core.people.names.relays.iter().any(|(_, it)| it.changes.keys().any(|id| !friends.contains_key(id))) {
        keep(core);
    }
    plan(core);
}

pub fn read(core: &Core, me: &str) -> Names {
    Names::read(core.kept(KEPT), me, core.now)
}

/// Lets go of all that was found, with the account.
pub fn forget(core: &mut Core) {
    core.people.names = Names::default();
    core.not_later(ASK);
    core.keep(KEPT, String::new());
}
