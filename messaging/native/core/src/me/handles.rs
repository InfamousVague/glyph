//! Linked accounts and the people watched for. Only the marks go to the directory.
use super::tasks;
use super::{mine, outside};
use crate::account::profile::accounts::{handle_key, is_handle};
use crate::json::{Json, Map};
use crate::running::Core;
use crate::signed::tidy_username;
use crate::{json, wire};
use std::collections::HashSet;

pub(super) const MOST: usize = 5000;
const BATCH: usize = 400;
pub const KEYS: [&str; 7] = ["me_links", "me_watch", "me_joined", "me_listed", "me_listed_chosen", "me_used", "me_dropped"];

wire! {
    pub struct WatchedHandle {
        pub network: String,
        pub handle: String,
    }
    pub struct JoinedHandle {
        pub who: WatchedHandle,
        pub at: i64,
        pub seen: bool,
    }
    /// A run of rows already shown on this device. End is exclusive.
    pub struct HandleSpan { pub start: u32, pub end: u32, }
    pub struct WatchRows {
        pub front: Vec<WatchedHandle>,
        pub keep: Vec<HandleSpan>,
    }
    pub struct ArrivalRows {
        pub front: Vec<JoinedHandle>,
        pub keep: Vec<HandleSpan>,
        pub mark_seen: bool,
    }
    /// Unchanged lists are absent. Each changed list is the new rows followed
    /// by the indicated runs of old ones, still in their original order.
    pub struct HandleRows {
        pub watch: Option<WatchRows>,
        pub joined: Option<ArrivalRows>,
        pub unseen: u32,
    }
    /// New rows come before the old ones. Removing a handle removes its arrival too.
    pub struct HandleChanges {
        pub whole: bool,
        pub watched: Vec<WatchedHandle>,
        pub arrived: Vec<JoinedHandle>,
        pub removed: Vec<WatchedHandle>,
        pub seen: bool,
        pub unseen: u32,
    }
}

impl WatchedHandle {
    fn id(&self) -> String {
        format!("{}:{}", self.network, self.handle)
    }
    fn hash(&self) -> String {
        handle_key(&self.network, &self.handle)
    }
}

#[derive(Default)]
pub struct Handles {
    pub links: Map,
    pub ways: Map,
    pub listed: bool,
    pub ready: bool,
    watch: Vec<WatchedHandle>,
    joined: Vec<JoinedHandle>,
    told: Option<String>,
    whole: bool,
    new: usize,
    arrivals: usize,
    keep_watch: Option<Vec<HandleSpan>>,
    keep_joined: Option<Vec<HandleSpan>>,
    removed: Vec<WatchedHandle>,
    seen: bool,
}

fn all_rows(count: usize) -> Vec<HandleSpan> {
    if count == 0 { vec![] } else { vec![HandleSpan { start: 0, end: count as u32 }] }
}

/// Only removals need to split a run. Compose successive removals in the
/// coordinate system the observer last saw, even after a prepend this turn.
fn withdraw<T>(rows: &mut Vec<T>, fresh: &mut usize, keep: &mut Option<Vec<HandleSpan>>, remove: impl Fn(&T) -> bool) {
    let (changed, count) = (keep.is_some(), rows.len());
    let before = keep.take().unwrap_or_else(|| all_rows(count - *fresh));
    let mut prior = before.iter().flat_map(|span| span.start..span.end);
    let mut spans: Vec<HandleSpan> = Vec::new();
    let mut front = *fresh;
    rows.retain(|row| {
        let retain = !remove(row);
        if front > 0 {
            front -= 1;
            if !retain {
                *fresh -= 1;
            }
        } else if let Some(index) = prior.next()
            && retain
        {
            match spans.last_mut() {
                Some(span) if span.end == index => span.end += 1,
                _ => spans.push(HandleSpan { start: index, end: index + 1 }),
            }
        }
        retain
    });
    *keep = (changed || rows.len() != count).then_some(spans);
}

impl Handles {
    pub fn read(core: &Core) -> Self {
        let read = |key| Json::read(core.kept(key)).unwrap_or_default();
        let watch = read("me_watch")
            .list()
            .unwrap_or_default()
            .iter()
            .take(MOST)
            .filter_map(|one| {
                let (network, handle) = one.str()?.split_once(':')?;
                Some(WatchedHandle { network: network.into(), handle: handle.into() })
            })
            .collect();
        let joined = read("me_joined")
            .list()
            .unwrap_or_default()
            .iter()
            .take(MOST)
            .filter_map(|one| {
                let who = WatchedHandle { network: one.get_text("p")?, handle: one.get_text("h")? };
                Some(JoinedHandle { who, at: one.get("at")?.int()?, seen: one.get("seen").and_then(Json::bool) == Some(true) })
            })
            .collect();
        Self { watch, joined, links: strings(&read("me_links")), listed: core.kept("me_listed") == "on", whole: true, ..Self::default() }
    }

    pub fn number(&self) -> Option<&str> {
        self.links.get("phone").and_then(Json::str)
    }
    pub fn in_use(&self) -> bool {
        !self.links.0.is_empty() || !self.watch.is_empty() || self.listed
    }
    pub fn changes(&self, first: bool) -> Option<HandleChanges> {
        let whole = first || self.whole;
        if !whole && self.new == 0 && self.arrivals == 0 && self.removed.is_empty() && !self.seen {
            return None;
        }
        Some(HandleChanges {
            whole,
            watched: if whole { self.watch.clone() } else { self.watch[..self.new].to_vec() },
            arrived: if whole { self.joined.clone() } else { self.joined[..self.arrivals].to_vec() },
            removed: if whole { vec![] } else { self.removed.clone() },
            seen: self.seen,
            unseen: self.joined.iter().filter(|j| !j.seen).count() as u32,
        })
    }
    pub fn rows(&self, first: bool) -> Option<HandleRows> {
        let whole = first || self.whole;
        let watch = (whole || self.new > 0 || self.keep_watch.is_some()).then(|| WatchRows {
            front: if whole { self.watch.clone() } else { self.watch[..self.new].to_vec() },
            keep: if whole { vec![] } else { self.keep_watch.clone().unwrap_or_else(|| all_rows(self.watch.len() - self.new)) },
        });
        let joined = (whole || self.arrivals > 0 || self.keep_joined.is_some() || self.seen).then(|| ArrivalRows {
            front: if whole { self.joined.clone() } else { self.joined[..self.arrivals].to_vec() },
            keep: if whole { vec![] } else { self.keep_joined.clone().unwrap_or_else(|| all_rows(self.joined.len() - self.arrivals)) },
            mark_seen: self.seen,
        });
        (watch.is_some() || joined.is_some()).then(|| HandleRows { watch, joined, unseen: self.joined.iter().filter(|j| !j.seen).count() as u32 })
    }
    pub fn settle(&mut self) {
        self.whole = false;
        self.new = 0;
        self.arrivals = 0;
        self.removed.clear();
        self.keep_watch = None;
        self.keep_joined = None;
        self.seen = false;
    }
}

pub fn strings(json: &Json) -> Map {
    Map(json.members().iter().filter(|(_, value)| value.str().is_some()).cloned().collect())
}

pub fn tell_number(core: &mut Core) {
    if core.own_profile.directory.paired {
        return;
    }
    let contacts = &mut core.own_profile.handles;
    let Some(number) = contacts.number().filter(|n| Some(*n) != contacts.told.as_deref()).map(str::to_owned) else { return };
    contacts.told = Some(number.clone());
    tasks::profile_number(core, &number);
}

pub fn keep(core: &mut Core) {
    let h = &core.own_profile.handles;
    let links = Json::Map(h.links.clone()).to_string();
    let listed = h.listed;
    let watch = (h.whole || h.new > 0 || !h.removed.is_empty() || core.kept("me_watch").is_empty())
        .then(|| Json::List(h.watch.iter().map(|w| w.id().into()).collect()).to_string());
    let joined = (h.whole || h.arrivals > 0 || !h.removed.is_empty() || h.seen || core.kept("me_joined").is_empty()).then(|| {
        Json::List(h.joined.iter().map(|j| json!({"p":j.who.network.as_str(),"h":j.who.handle.as_str(),"at":j.at,"seen":j.seen})).collect())
            .to_string()
    });
    let changed = core.kept("me_links") != links;
    core.keep("me_links", links);
    core.keep("me_listed", if listed { "on" } else { "off" }.into());
    if let Some(value) = watch {
        core.keep("me_watch", value)
    }
    if let Some(value) = joined {
        core.keep("me_joined", value)
    }
    tell_number(core);
    if changed {
        mine(core, false)
    }
}

pub fn clear(core: &mut Core) {
    let h = &mut core.own_profile.handles;
    h.links = Map::default();
    h.listed = false;
    h.watch.clear();
    h.joined.clear();
    h.settle();
    h.whole = true;
    core.keep("me_used", "off".into());
    keep(core)
}

pub fn list(core: &mut Core, on: bool) {
    core.own_profile.handles.listed = on;
    core.keep("me_used", "on".into());
    keep(core);
    outside::tell(core, &json!({"dir":"listed","on":on}));
}

pub fn linked(core: &mut Core, network: &str, handle: &str) {
    if network.is_empty() || network.len() > 64 || handle.len() > 2048 {
        return;
    }
    let h = &mut core.own_profile.handles;
    if h.links.get(network).is_none() && h.links.0.len() >= 64 {
        return;
    }
    let fresh = h.links.get(network).is_none();
    h.links.set(network, handle);
    core.keep("me_used", "on".into());
    keep(core);
    if fresh && !core.own_profile.handles.listed && core.kept("me_listed_chosen") != "on" {
        list(core, true)
    }
}

pub fn hello(core: &mut Core, said: &Json) {
    let h = &mut core.own_profile.handles;
    h.ways = said.get("ways").map(strings).unwrap_or_default();
    h.ready = true;
    let there = said.get("links").and_then(Json::list).unwrap_or_default();
    h.links.0.retain(|(network, handle)| {
        let key = handle_key(network, handle.str().unwrap_or_default());
        there.iter().rev().find(|it| it.get_str("p") == Some(network)).and_then(|it| it.get_str("k")) == Some(&key)
    });
    let dropped = core.kept("me_dropped").to_string();
    if said.get("needPhoneRoute").and_then(Json::bool) == Some(true)
        && !dropped.split(',').any(|it| it == "phone")
        && let Some(n) = core.own_profile.handles.number()
    {
        let what = json!({"dir":"phone-route","number":n});
        outside::tell(core, &what);
    }
    for network in dropped.split(',').filter(|it| !it.is_empty()) {
        outside::tell(core, &json!({"dir":"unlink","p":network}));
    }
    core.keep("me_dropped", String::new());
    send(core, core.own_profile.handles.watch.len());
    keep(core);
    let there = said.get("listed").and_then(Json::bool) == Some(true);
    if there != core.own_profile.handles.listed {
        let generation = core.own_profile.generation;
        tasks::profile_shared(core, move |core, read| {
            if read != Some(true) || generation != core.own_profile.generation || there == core.own_profile.handles.listed {
                return;
            }
            if there && core.kept("me_listed_chosen") != "on" {
                core.own_profile.handles.listed = true;
                keep(core);
            } else {
                let on = core.own_profile.handles.listed;
                outside::tell(core, &json!({"dir":"listed","on":on}));
            }
        });
    }
}

fn send(core: &mut Core, count: usize) {
    for i in (0..count).step_by(BATCH) {
        let add = Json::List(core.own_profile.handles.watch[i..count.min(i + BATCH)].iter().map(|w| w.hash().into()).collect());
        outside::tell(core, &json!({"dir":"watch","add":add}));
    }
}

pub fn add<'a>(core: &mut Core, network: &str, handles: impl IntoIterator<Item = &'a str>) -> u32 {
    if network.is_empty() || network.len() > 64 || network.contains(':') {
        return 0;
    }
    let h = &mut core.own_profile.handles;
    let mine = h.links.get(network).and_then(Json::str);
    let mut seen: HashSet<_> = h.watch.iter().filter(|it| it.network == network).map(|w| w.handle.clone()).collect();
    let mut fresh: Vec<_> = handles
        .into_iter()
        .map(tidy_username)
        .filter(|it| it.len() <= 2048 && is_handle(network, it) && Some(it.as_str()) != mine && seen.insert(it.clone()))
        .take(MOST.saturating_sub(h.watch.len()))
        .map(|handle| WatchedHandle { network: network.into(), handle })
        .collect();
    let count = fresh.len();
    if count > 0 {
        h.new += count;
        fresh.append(&mut h.watch);
        h.watch = fresh;
        core.keep("me_used", "on".into());
        keep(core);
        send(core, count);
    }
    count as u32
}

pub fn remove(core: &mut Core, who: WatchedHandle) {
    let h = &mut core.own_profile.handles;
    withdraw(&mut h.watch, &mut h.new, &mut h.keep_watch, |it| *it == who);
    withdraw(&mut h.joined, &mut h.arrivals, &mut h.keep_joined, |it| it.who == who);
    let key = who.hash();
    h.removed.push(who);
    keep(core);
    outside::tell(core, &json!({"dir":"watch","remove":Json::List(vec![key.into()])}));
}

pub fn arrived(core: &mut Core, said: &Json) {
    let keys: HashSet<_> = said.get("list").and_then(Json::list).unwrap_or_default().iter().filter_map(Json::str).collect();
    if keys.is_empty() {
        return;
    }
    let h = &mut core.own_profile.handles;
    let mut seen: HashSet<_> = h.joined.iter().map(|it| it.who.id()).collect();
    let mut fresh: Vec<_> = h
        .watch
        .iter()
        .filter(|it| keys.contains(it.hash().as_str()) && seen.insert(it.id()))
        .take(MOST.saturating_sub(h.joined.len()))
        .map(|it| JoinedHandle { who: it.clone(), at: core.now, seen: false })
        .collect();
    if fresh.is_empty() {
        return;
    }
    h.arrivals += fresh.len();
    fresh.reverse();
    fresh.append(&mut h.joined);
    h.joined = fresh;
    keep(core)
}
pub fn seen(core: &mut Core) {
    let h = &mut core.own_profile.handles;
    if h.joined.iter().any(|it| !it.seen) {
        h.joined.iter_mut().for_each(|it| it.seen = true);
        h.seen = true;
        keep(core);
    }
}
