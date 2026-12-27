//! The chat lists a device shares with the account. A write is conditional on the relay revision.
//! Only after it succeeds may the device advance its saved base and forget a pending edit.
use crate::json::{Json, Map};
use crate::linked::shared::{linked_join_list, linked_recover_list, linked_shared};
use crate::{calls, json, names, wire};
use std::collections::HashSet;

const LINKS: &str = "inbox_links";
names! {
    pub enum ListFault {
        Lost,
        Version,
        Recovery,
        Malformed,
    }
    pub enum ListEvent {
        Edited,
        Pulled,
        Pushed,
        Failed,
        LinksChanged,
        LinksBegin,
        LinksDone,
        LinksFailed,
        LinksSkipped,
    }
}
wire! {
    pub struct KeptMerge<'a> {
        pub account: &'a str,
        pub remote: Option<&'a str>,
        pub local: &'a str,
        pub base: &'a str,
        pub held: &'a str,
        pub writing: bool,
        pub keys: Vec<String>,
        pub phone: &'a str,
    }
    pub struct KeptChange<'a> {
        pub clock: Option<ListClock>,
        pub event: ListEvent,
        pub account: &'a str,
        pub active: bool,
        pub linking: bool,
        pub pending: &'a str,
        pub before: u32,
        pub random: u32,
    }
    pub struct KeptStart {
        pub names: ListKeys,
        pub before: u32,
        pub phone: bool,
        pub completed: ListEvent,
    }
    pub struct KeptCheck {
        pub valid: bool,
        pub link_failure: ListEvent,
    }
    pub struct ListKeys {
        pub base: String,
        pub held: String,
        pub pending: String,
    }
    pub struct SavedList {
        pub key: String,
        pub value: String,
    }
    pub struct ListEdit {
        pub key: String,
        pub before: String,
        pub value: String,
        pub links: bool,
    }
    pub struct ListExchange {
        pub fault: Option<ListFault>,
        pub remote: Option<String>,
        pub saving: Vec<SavedList>,
        pub edits: Vec<ListEdit>,
        pub phones: Option<String>,
    }
    pub struct HiddenThread {
        pub key: String,
        pub at: i64,
    }
    pub struct HiddenOnPhone {
        pub threads: Vec<HiddenThread>,
        pub msgs: Vec<String>,
    }
    pub struct ListClock {
        pub scheduled: Option<String>,
        pub failures: u32,
        pub edits: u32,
        pub again: bool,
        pub link_failures: u32,
    }
    pub struct ListWork {
        pub clock: ListClock,
        pub push_ms: Option<u32>,
        pub links_ms: Option<u32>,
        pub start_links: bool,
        pub saving: Option<SavedList>,
    }
}

calls! {
    now {
        /// Names of the observations for this account, shared across releases.
        pub fn kept_names(account: &str) -> ListKeys {
            ListKeys { base: format!("kept_base_{account}"), held: format!("kept_held_{account}"), pending: format!("kept_pending_{account}") }
        }
        /// Snapshot the edit number before any read. Only a push publishes this
        /// phone's hidden rows. A pull can still restore rows for this phone.
        pub fn kept_start(account: &str, writing: bool, edits: Option<u32>) -> KeptStart {
            KeptStart {
                names: kept_names(account), before: edits.unwrap_or_default(), phone: writing,
                completed: if writing { ListEvent::Pushed } else { ListEvent::Pulled },
            }
        }
        /// Queued writes belong to an address, an active exchange also to its
        /// preference store, and signed-in links to this particular sign-in.
        pub fn kept_check(account: &str, current: &str, same: Option<bool>, joined: Option<&str>, now: Option<&str>, ready: bool) -> KeptCheck {
            let valid = ready && account == current && same != Some(false) && joined.is_none_or(|was| Some(was) == now);
            KeptCheck { valid, link_failure: if valid { ListEvent::LinksFailed } else { ListEvent::LinksSkipped } }
        }
        /// Check each edit immediately before applying it. Even a preference
        /// listener from the preceding edit may have changed the next one.
        pub fn kept_apply(before: &str, current: &str) -> bool {
            current == before
        }
        pub fn kept_problem(fault: ListFault) -> String {
            match fault {
                ListFault::Lost => "The relay has lost the saved lists.",
                ListFault::Version => "Unsupported list version.",
                ListFault::Recovery => "List recovery context changed.",
                ListFault::Malformed => "Could not read the saved lists.",
            }.into()
        }
        /// A paired computer may share only a subset. Ask it only about eligible lists.
        pub fn kept_candidates(remote: Option<&str>, local: &str, base: &str) -> Vec<String> {
            let doc = remote.and_then(Json::read).unwrap_or_default();
            let local = Json::read(local).unwrap_or_default();
            let base = Json::read(base).unwrap_or_default();
            let keys = |key| doc.get(key).map_or(&[][..], Json::members);
            distinct(keys("inbox").iter().chain(keys("removed")).chain(local.members()).chain(base.members()))
        }
        /// Hold the device's own entries apart on a change of account.
        pub fn kept_hold(account: &str, local: &str) -> Option<Vec<SavedList>> {
            let mut lists = object(local).ok()?;
            lists.0.retain(|(key, value)| linked_shared(key) && value.str().is_some_and(|text| !text.is_empty()));
            let names = kept_names(account);
            Some(vec![saved(names.base, Map::default()), saved(names.held, lists)])
        }
        pub fn kept_recover(home: Option<&str>, edge: &str, keys: Vec<String>) -> ListExchange {
            plan(recover(home, edge, &keys))
        }
        pub fn kept_merge(input: KeptMerge<'_>) -> ListExchange {
            plan(merge(input))
        }
        /// Only this phone's identifiers refer to conversations and messages in its own store.
        pub fn kept_restore(phones: &str, phone: Option<&str>) -> Option<HiddenOnPhone> {
            let all = Json::read(phones)?;
            let mine = all.get(phone.filter(|s| !s.is_empty())?)?.map()?;
            let threads = child(mine, "threads")
                .ok()?
                .0
                .into_iter()
                .map(|(key, time)| Some(HiddenThread { key, at: time.whole()? }))
                .collect::<Option<Vec<_>>>()?;
            let msgs = messages(mine).ok()?.iter().map(crate::linked::said).collect::<Vec<_>>();
            (!threads.is_empty() || !msgs.is_empty()).then_some(HiddenOnPhone { threads, msgs })
        }
        /// Mirror links alone to the document that every signed-in device can open.
        pub fn kept_links(remote: Option<&str>, local: &str) -> ListExchange {
            let mut out = empty();
            let Ok(doc) = versioned(remote) else { return out };
            let Some(there) = value(&doc, "chatLinks").map_or(Some(""), Json::str) else { return out };
            let joined = linked_join_list(LINKS, local, there, None, "", "").there;
            if joined != local {
                out.edits.push(edit(LINKS, local, joined.clone()));
            }
            if joined != there {
                let mut next = json!({"v":1,"entries":Map::default()}).into_map();
                for (k, v) in doc.0 {
                    next.set(&k, v);
                }
                next.set("chatLinks", joined);
                out.remote = Some(Json::from(next).to_string());
            }
            out
        }
        /// On a revision conflict, re-read the whole document, at most twice.
        pub fn kept_retry(attempt: u32, code: Option<&str>) -> bool {
            attempt < 3 && code == Some("conflict")
        }
        pub fn kept_next(change: KeptChange<'_>) -> ListWork {
            next(change)
        }
    }
}

fn empty() -> ListExchange {
    ListExchange { fault: None, remote: None, saving: vec![], edits: vec![], phones: None }
}
fn plan(result: Result<ListExchange, ListFault>) -> ListExchange {
    result.unwrap_or_else(|fault| ListExchange { fault: Some(fault), ..empty() })
}
fn object(text: &str) -> Result<Map, ListFault> {
    match Json::read(text) {
        Some(Json::Map(map)) => Ok(map),
        _ => Err(ListFault::Malformed),
    }
}
fn versioned(doc: Option<&str>) -> Result<Map, ListFault> {
    let Some(text) = doc else { return Ok(Map::default()) };
    let map = object(text)?;
    if !map.get("v").is_some_and(Json::is_one) {
        return Err(ListFault::Version);
    }
    Ok(map)
}
fn value<'a>(doc: &'a Map, key: &str) -> Option<&'a Json> {
    doc.get(key).filter(|j| !j.is_null())
}
fn text<'a>(doc: &'a Map, key: &str) -> &'a str {
    doc.get(key).and_then(Json::str).unwrap_or_default()
}
fn child(doc: &Map, key: &str) -> Result<Map, ListFault> {
    match value(doc, key) {
        None => Ok(Map::default()),
        Some(Json::Map(map)) => Ok(map.clone()),
        _ => Err(ListFault::Malformed),
    }
}
fn messages(doc: &Map) -> Result<&[Json], ListFault> {
    match value(doc, "msgs") {
        None => Ok(&[]),
        Some(Json::List(list)) => Ok(list),
        _ => Err(ListFault::Malformed),
    }
}
fn distinct<'a>(keys: impl Iterator<Item = &'a (String, Json)>) -> Vec<String> {
    let mut seen = HashSet::new();
    keys.filter(|(k, _)| (k == LINKS || linked_shared(k)) && seen.insert(k.as_str())).map(|(k, _)| k.clone()).collect()
}
fn saved(key: String, map: Map) -> SavedList {
    SavedList { key, value: Json::from(map).to_string() }
}
fn edit(key: &str, before: &str, value: String) -> ListEdit {
    ListEdit { key: key.into(), before: before.into(), value, links: key == LINKS }
}

fn recover(home: Option<&str>, edge: &str, keys: &[String]) -> Result<ListExchange, ListFault> {
    let mut home = versioned(home).map_err(|_| ListFault::Recovery)?;
    let edge = versioned(Some(edge)).map_err(|_| ListFault::Recovery)?;
    let mut inbox = child(&home, "inbox")?;
    let mut removed = child(&home, "removed")?;
    let old = child(&edge, "inbox")?;
    let gone = child(&edge, "removed")?;
    let mut changed = false;
    for key in distinct(old.0.iter().chain(&gone.0)).iter().filter(|k| keys.contains(k)) {
        let next = linked_recover_list(text(&inbox, key), text(&removed, key), text(&old, key), text(&gone, key));
        let matches = |map: &Map, s: &String| value(map, key).map_or(s.is_empty(), |v| v.str() == Some(s));
        if !matches(&inbox, &next.live) || !matches(&removed, &next.dead) {
            inbox.set(key, next.live);
            removed.set(key, next.dead);
            changed = true;
        }
    }
    let mut out = empty();
    if changed {
        home.set("v", 1);
        home.set("inbox", inbox);
        home.set("removed", removed);
        out.remote = Some(Json::from(home).to_string());
    }
    Ok(out)
}

// The relay echoes old devices' top-level threads and msgs. Never apply those to any phone.
fn remember_phone(doc: &mut Map, phone: Map) -> Result<(), ListFault> {
    let mut phones = child(doc, "phones")?;
    let key = text(&phone, "phone");
    if !key.is_empty() {
        let had = child(&phones, key)?;
        let mut threads = child(&had, "threads")?;
        for (id, at) in child(&phone, "threads")?.0 {
            threads.set(&id, at);
        }
        let mut seen = HashSet::new();
        let msgs: Vec<_> = messages(&had)?.iter().chain(messages(&phone)?).filter(|m| seen.insert(m.to_string())).cloned().collect();
        phones.set(key, json!({"threads":threads,"msgs":msgs}));
    }
    if !phones.0.is_empty() {
        doc.set("phones", phones);
    }
    Ok(())
}

fn merge(input: KeptMerge<'_>) -> Result<ListExchange, ListFault> {
    let KeptMerge { account, remote, local, base, held, writing, keys, phone } = input;
    let names = kept_names(account);
    let base = object(base)?;
    if remote.is_none() && !base.0.is_empty() {
        return Err(ListFault::Lost);
    }
    let mut doc = versioned(remote)?;
    let held = object(held)?;
    let local = object(local)?;
    let mut out = empty();
    out.phones = doc.get("phones").filter(|p| p.map().is_some()).map(ToString::to_string);
    let mut inbox = child(&doc, "inbox")?;
    let mut removed = child(&doc, "removed")?;
    let mut holding = Map::default();
    let keys: HashSet<_> = keys.iter().collect();
    let shared = |doc: &Map| Map(doc.0.iter().filter(|(key, _)| keys.contains(key) && (key == LINKS || linked_shared(key))).cloned().collect());
    let before = shared(&inbox);
    for key in distinct(before.0.iter().chain(&local.0).chain(&base.0)).iter().filter(|k| keys.contains(k)) {
        let here = text(&local, key);
        let old = base.get(key).map(|_| text(&base, key));
        let next = linked_join_list(key, here, text(&inbox, key), old, text(&held, key), text(&removed, key));
        if !next.held.is_empty() {
            holding.set(key, next.held);
        }
        if next.here != here {
            out.edits.push(edit(key, here, next.here));
        }
        inbox.set(key, next.there);
        if !next.removed.is_empty() || removed.get(key).is_some() {
            removed.set(key, next.removed);
        }
    }
    if !held.0.is_empty() {
        out.saving.push(saved(names.held, holding));
    }
    out.saving.push(saved(names.base, if writing { shared(&inbox) } else { before }));
    if writing {
        doc.set("v", 1);
        doc.set("inbox", inbox);
        doc.set("removed", removed);
        remember_phone(&mut doc, object(phone)?)?;
        out.remote = Some(Json::from(doc).to_string());
    }
    Ok(out)
}

fn next(change: KeptChange<'_>) -> ListWork {
    use ListEvent::*;
    let KeptChange { clock, event, account, active, linking, pending, before, random } = change;
    let clock = clock.unwrap_or(ListClock { scheduled: None, failures: 0, edits: 0, again: false, link_failures: 0 });
    let mut work = ListWork { clock, push_ms: None, links_ms: None, start_links: false, saving: None };
    let c = &mut work.clock;
    let mark = |value: &str| Some(SavedList { key: kept_names(account).pending, value: value.into() });
    match event {
        Edited => {
            c.edits = c.edits.wrapping_add(1);
            work.saving = mark("yes");
        }
        Pulled | Failed if pending == "yes" => {}
        Pushed => {
            c.failures = 0;
            if c.edits == before {
                work.saving = mark("");
            }
            return work;
        }
        LinksChanged | LinksBegin if account.is_empty() => return work,
        LinksChanged => {
            work.links_ms = Some(350);
            return work;
        }
        LinksBegin => {
            c.again = linking;
            work.start_links = !linking;
            return work;
        }
        LinksDone | LinksFailed | LinksSkipped => {
            if event == LinksDone {
                c.link_failures = 0;
            }
            if event == LinksFailed {
                work.links_ms = Some(2_000 << c.link_failures.min(7));
                c.link_failures = (c.link_failures + 1).min(7);
            }
            if std::mem::take(&mut c.again) && !account.is_empty() {
                work.links_ms = Some(350);
            }
            return work;
        }
        _ => return work,
    }
    let retry = event == Failed;
    let same = c.scheduled.as_deref() == Some(account);
    if !same {
        c.failures = 0;
    }
    if active && same && (retry || c.failures == 0) {
        return work;
    }
    c.scheduled = Some(account.into());
    let delay = if retry {
        let seconds = 5 << c.failures.min(6);
        c.failures = (c.failures + 1).min(6);
        seconds + random % seconds
    } else {
        c.failures = 0;
        5
    };
    work.push_ms = Some(delay * 1000);
    work
}

#[cfg(test)]
#[path = "kept_tests.rs"]
mod tests;
