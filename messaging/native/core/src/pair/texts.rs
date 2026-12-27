//! The computer's copy of the phone's texts. Only a complete list replaces an older complete list.
use super::desktop::PairHosts;
use super::mirror::PairRowEvent;
use super::services::{PairThreadGroup, pair_delete_groups, pair_own_page};
use crate::json::{Json, Map};
use crate::running::Core;
use crate::{calls, json, names, wire};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

const WINDOW: usize = 40;
const OPEN: usize = 120;
const AHEAD: usize = 8;

#[derive(Default)]
pub struct Texts {
    list: HashMap<i64, Json>,
    order: Vec<i64>,
    whole: bool,
    pub(super) loaded: bool,
    current: bool,
    list_revision: u32,
    page_revision: u32,
    pages: Vec<Json>,
    clock: u32,
    changed: HashMap<i64, u32>,
    holds: HashSet<i64>,
    dirty: BTreeSet<i64>,
    removed: BTreeSet<i64>,
    pub(super) read: Receipts,
    messages: HashMap<i64, Messages>,
    // A full fetch this session still counts after its rows leave RAM.
    // None means those rows were already stale when they left.
    cold: HashMap<i64, Option<u32>>,
    saved: VecDeque<i64>,
    waiting: VecDeque<Waiting>,
    number: i64,
    since: i64,
    sounded: HashMap<i64, i64>,
    drafts: HashMap<i64, String>,
}

#[derive(Default)]
struct Messages {
    items: Vec<Json>,
    limit: usize,
    ended: bool,
    whole: bool,
    current: bool,
    revision: u32,
}

/// The order in read_waiting is the order of the offline reads. A connection
/// lost halfway through replay must leave the same tail as the desktop did.
#[derive(Default)]
pub(super) struct Receipts {
    through: HashMap<i64, i64>,
    order: Vec<i64>,
}

impl Receipts {
    pub(super) fn get(&self, thread: &i64) -> Option<&i64> {
        self.through.get(thread)
    }

    pub(super) fn insert(&mut self, thread: i64, at: i64) {
        if self.through.insert(thread, at).is_none() {
            self.order.push(thread);
        }
    }

    pub(super) fn remove(&mut self, thread: &i64) {
        if self.through.remove(thread).is_some() {
            self.order.retain(|id| id != thread);
        }
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&i64, &i64)> {
        self.order.iter().map(|id| (id, &self.through[id]))
    }
}

struct Waiting {
    key: String,
    thread: i64,
    addresses: Vec<String>,
    body: String,
    id: i64,
    date: i64,
    failed: bool,
}

impl Waiting {
    fn message(&self) -> Json {
        json!({"id":self.id,"kind":"waiting","address":"","body":self.body.as_str(),"date":self.date,"outgoing":true,"state":if self.failed{"failed"}else{"waiting"},"parts":json!([])})
    }
}

names! {
    pub enum PairDeskStep {
        Phone, StrictPhone, Own, SelectPeers, AppendOwn, CopyPage, AddPage, AddCount, Delete, NotifyPhone, MergeStatus, Value
    }
    pub enum PairDeskSource { Phone, Own, Skip, StrictPhone }
    pub enum PairDeskFinish { Append, AppendPeers, Page, Count, Divide, AlsoPhone, Status, Answer, Direct }
    pub enum PairReconnect { Capabilities, Sends, Reads, Invalidate, Notify }
    pub enum PairReplayStatus { Accepted, Offline, Refused }
}

wire! {
    pub struct PairDeskPlan {
        pub first: PairDeskSource,
        pub finish: PairDeskFinish,
        pub value: String,
    }
    pub struct PairDeskCall {
        pub steps: Vec<PairDeskStep>,
        pub plan: PairDeskPlan,
        pub groups: Vec<PairThreadGroup>,
        pub local_page: bool,
        pub archived: bool,
    }
    pub struct PairReplayPlan {
        pub advance: bool,
        pub failed: bool,
    }
    pub struct PairFetched {
        pub retry_limit: Option<u32>,
        pub accepted: bool,
        pub notify: bool,
        pub record: Option<String>,
        pub revision: u32,
    }
    /// Connection progress in milliseconds for the single-step route lookup.
    pub struct PairSearch<'a> {
        pub ready: bool,
        pub live: &'a str,
        pub elapsed: i64,
        pub since_upgrade: i64,
        pub failures: u32,
    }
    /// The next provider page to ask for, or the effects of the completed list.
    pub struct PairTextPage {
        pub ask: Option<String>,
        pub changed: bool,
        pub gone: Vec<i64>,
    }
    pub struct PairReadMark {
        pub changed: bool,
        pub record: String,
    }
    pub struct PairLookup {
        pub answer: Option<String>,
        pub offline: String,
        pub remember: bool,
        pub no_args: bool,
    }
    pub struct PairOpenRead {
        pub wait_for: Option<u32>,
        pub refresh: bool,
        pub local_limit: Option<u32>,
    }
    pub struct PairIndex {
        pub loaded: bool,
        pub whole: bool,
        pub current: bool,
        pub archived: u32,
    }
    /// A save completion is valid only for the exact version that reached disk.
    pub struct PairArrival {
        pub retry: bool,
        pub record: Option<String>,
        pub revision: u32,
    }
    /// Which messages to ask for and whether to wait before showing what is here.
    pub struct PairRead {
        pub limit: u32,
        pub wait: bool,
        pub window: bool,
        pub want: u32,
        pub revision: u32,
    }
}

fn number(m: &Json, key: &str) -> Option<i64> {
    m.get(key)?.whole()
}
fn date(m: &Json) -> i64 {
    number(m, "date").unwrap_or(0)
}
fn yes(m: &Json, key: &str) -> bool {
    m.get(key).and_then(Json::bool) == Some(true)
}

pub(crate) fn stamp(value: &Json) -> String {
    fn add(h: &mut u32, b: u8) {
        *h = (*h ^ b as u32).wrapping_mul(0x01000193)
    }
    fn text(h: &mut u32, letters: impl Iterator<Item = u16>, end: u8) {
        for c in letters {
            add(h, c as u8);
            if c > 255 {
                add(h, (c >> 8) as u8)
            }
        }
        add(h, end)
    }
    fn walk(h: &mut u32, m: &Json) {
        match m {
            Json::Map(m) => {
                add(h, b'{');
                for (k, v) in &m.0 {
                    text(h, k.encode_utf16(), b'"');
                    walk(h, v)
                }
                add(h, b'}')
            }
            Json::List(list) => {
                add(h, b'[');
                for v in list {
                    walk(h, v)
                }
                add(h, b']')
            }
            Json::Text(s) => text(h, s.encode_utf16(), b'"'),
            Json::Halves(s) => text(h, s.iter().copied(), b'"'),
            _ => text(h, m.to_string().encode_utf16(), b','),
        }
    }
    let mut h = 0x811c9dc5;
    walk(&mut h, value);
    format!("{h:08x}")
}

fn same(a: &Json, b: &Json) -> bool {
    match (a, b) {
        (Json::List(x), Json::List(y)) => x.len() == y.len() && x.iter().zip(y).all(|(v, w)| same(v, w)),
        (Json::Map(x), Json::Map(y)) => x.0.len() == y.0.len() && x.0.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w))),
        (Json::Real(_), Json::Int(_)) | (Json::Int(_), Json::Real(_)) => a.real() == b.real(),
        _ => a == b,
    }
}

fn merged(had: &[Json], mut recent: Vec<Json>, window: usize) -> Option<Vec<Json>> {
    let Some(oldest) = recent.iter().map(date).min() else { return Some(vec![]) };
    let key = |m: &Json| (m.get_text("kind"), number(m, "id"));
    let keys = recent.iter().map(key).collect::<HashSet<_>>();
    if recent.len() >= window && !had.is_empty() && !had.iter().any(|m| keys.contains(&key(m))) {
        return None;
    }
    recent.extend(had.iter().filter(|m| date(m) <= oldest && !keys.contains(&key(m))).cloned());
    Some(recent)
}

fn digits(address: &str) -> String {
    let address = address.trim();
    let lower = address.to_lowercase();
    if lower.ends_with("@rcs.google.com") {
        return address.into();
    }
    let digits = address.bytes().filter(u8::is_ascii_digit).map(char::from).collect::<String>();
    if digits.len() < 7 { lower } else { digits[digits.len().saturating_sub(10)..].into() }
}

fn is_group(row: &Json) -> bool {
    row.get("people").and_then(Json::list).unwrap_or_default().iter().any(|p| p.get("gmGroup").is_some_and(|it| !it.is_null()))
}

impl Texts {
    pub fn settle(&mut self) {
        self.dirty.clear();
        self.removed.clear();
    }

    fn thread(&self, addresses: &[String]) -> Option<i64> {
        let want = addresses.iter().map(|s| digits(s)).collect::<HashSet<_>>();
        if want.is_empty() {
            return None;
        }
        self.order.iter().copied().find(|id| {
            let row = &self.list[id];
            !is_group(row)
                && row
                    .get("people")
                    .and_then(Json::list)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|p| p.get_str("address").map(digits))
                    .collect::<HashSet<_>>()
                    == want
        })
    }

    fn remove(&mut self, id: i64) {
        self.list.remove(&id);
        self.messages.remove(&id);
        self.cold.remove(&id);
        self.holds.remove(&id);
        self.changed.remove(&id);
        self.saved.retain(|v| *v != id);
        self.dirty.remove(&id);
        self.removed.insert(id);
    }

    fn tick(&mut self) -> u32 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    fn revision(&self, id: i64) -> u32 {
        self.changed.get(&id).copied().unwrap_or(self.list_revision)
    }

    fn invalidate(&mut self, id: Option<i64>, wait: bool) {
        let revision = self.tick();
        if let Some(id) = id {
            self.changed.insert(id, revision);
            if wait {
                self.holds.insert(id);
            }
        } else {
            self.current = false;
            self.list_revision = revision;
            self.changed.clear();
            if wait {
                self.holds.extend(self.cold.keys().copied());
            }
        }
        for (thread, rows) in &mut self.messages {
            if id.is_none_or(|id| id == *thread) {
                rows.current = false;
                if wait {
                    self.holds.insert(*thread);
                }
            }
        }
    }

    fn touch(&mut self, thread: i64) {
        if let Some(i) = self.saved.iter().position(|id| *id == thread) {
            self.saved.remove(i);
            self.saved.push_back(thread);
        }
    }

    fn remember(&mut self, rows: Vec<Json>, whole: bool) {
        self.loaded = true;
        let mut included = HashSet::new();
        let mut order = vec![];
        for mut row in rows {
            let Some(id) = number(&row, "id") else { continue };
            let first = included.insert(id);
            let had = self.list.get(&id);
            if whole {
                if first {
                    order.push(id)
                } else if had.is_some_and(|m| date(m) > date(&row)) {
                    continue;
                }
            } else if had.is_none() {
                self.order.push(id)
            }
            if yes(&row, "unread") && self.read.get(&id).is_some_and(|&at| date(&row) <= at) {
                row = row.and("unread", Some(false))
            }
            if !had.is_some_and(|m| same(m, &row)) {
                self.dirty.insert(id);
                self.list.insert(id, row);
            }
        }
        if whole {
            for id in std::mem::replace(&mut self.order, order) {
                if !included.contains(&id) {
                    self.remove(id)
                }
            }
            self.whole = true;
        }
        self.order.sort_by_key(|id| std::cmp::Reverse(date(&self.list[id])));
    }

    pub(super) fn read_waiting(&self) -> String {
        Json::Map(Map(self.read.iter().map(|(id, at)| (id.to_string(), (*at).into())).collect())).to_string()
    }

    fn ask(&self, id: i64, limit: u32, local: bool) -> PairRead {
        let had = self.messages.get(&id);
        let want = limit.max(had.map_or(OPEN, |m| m.limit) as u32);
        let wait = !local && had.is_none_or(|m| self.holds.contains(&id) || (!m.ended && limit as usize > m.limit));
        let current = had.is_some_and(|m| m.current && !wait);
        let window = !local && !current && had.is_some_and(|m| m.whole && want as usize <= m.limit && m.items.len() > WINDOW);
        PairRead {
            limit: if local || current {
                0
            } else if window {
                WINDOW as u32
            } else {
                want
            },
            wait,
            window,
            want,
            revision: self.revision(id),
        }
    }
}

pub(super) fn changed_row(core: &mut Core, thread: i64, row: Option<&str>) -> PairRowEvent {
    let it = &mut core.pair.texts;
    if thread < 0 {
        it.invalidate(None, false);
        return PairRowEvent::All;
    }
    let Some(row) = row else {
        // A missing row is only evidence of deletion once the list is loaded.
        if !it.loaded {
            return PairRowEvent::Silent;
        }
        it.remove(thread);
        it.order.retain(|v| *v != thread);
        return PairRowEvent::Gone;
    };
    let Some(m) = Json::read(row).filter(|v| number(v, "id") == Some(thread)) else { return PairRowEvent::Silent };
    let action = if !yes(&m, "unread") {
        PairRowEvent::Read
    } else if !yes(&m, "muted") && !yes(&m, "archived") && date(&m) > *it.sounded.get(&thread).unwrap_or(&it.since) {
        it.sounded.insert(thread, date(&m));
        PairRowEvent::Notify
    } else {
        PairRowEvent::Silent
    };
    it.remember(vec![m], false);
    action
}

// A list may hold opaque platform values. Send the order of operations
// instead of copying rows into the core merely to attach a local suffix.
fn desk_steps(plan: &PairDeskPlan, local_page: bool) -> Vec<PairDeskStep> {
    use PairDeskStep::*;
    let mut steps = match plan.first {
        PairDeskSource::Phone => vec![Phone],
        PairDeskSource::StrictPhone => vec![StrictPhone],
        PairDeskSource::Own => vec![Own],
        PairDeskSource::Skip => vec![],
    };
    match plan.finish {
        PairDeskFinish::Direct => {}
        PairDeskFinish::Append => steps.push(AppendOwn),
        PairDeskFinish::AppendPeers => steps.extend([SelectPeers, AppendOwn]),
        PairDeskFinish::Page => {
            steps.push(CopyPage);
            if local_page {
                steps.push(AddPage);
            }
        }
        PairDeskFinish::Count => steps.push(AddCount),
        PairDeskFinish::Divide => steps.push(Delete),
        PairDeskFinish::AlsoPhone => steps.push(NotifyPhone),
        PairDeskFinish::Status => steps.push(MergeStatus),
        PairDeskFinish::Answer => steps.push(Value),
    }
    steps
}

fn route(core: &mut Core, method: &str, a: &Json) -> PairDeskPlan {
    if let Some(plan) = pair_desk_plan(method) {
        return plan;
    }

    let own = matches!(
        method,
        "archive"
            | "buddiesKeep"
            | "buddiesKept"
            | "callNote"
            | "contact"
            | "conversation"
            | "deleteMessage"
            | "deleteThread"
            | "deskList"
            | "draft"
            | "friendSet"
            | "identityExport"
            | "identityImport"
            | "identityForget"
            | "markRead"
            | "messages"
            | "netIdentity"
            | "netPeers"
            | "netSign"
            | "openLink"
            | "people"
            | "photo"
            | "pickImages"
            | "prefs"
            | "restartApp"
            | "secretKeep"
            | "secretRead"
            | "send"
            | "setDraft"
            | "setPref"
            | "threadFlag"
            | "threadFor"
            | "voiceCancel"
            | "voiceFinish"
            | "voiceLength"
            | "voiceLevel"
            | "voiceStart"
            | "wipeHere"
    );
    let first = match method {
        "groups" | "blockedNumbers" | "ownNumber" => PairDeskSource::StrictPhone,
        _ => {
            let name = |it: &str| it.starts_with('@');
            let here = if own {
                if let Some(id) = number(a, "thread") {
                    core.chats.address_of(id).is_some()
                } else if method == "deleteMessage" {
                    // A message id belongs to whichever store actually holds the
                    // row. Its displayed address can be missing or stale.
                    number(a, "id").is_none_or(|id| core.chats.are_open() && core.chats.row(id).is_some())
                } else if let Some(address) = a.get_str("address") {
                    name(address)
                } else {
                    a.get("addresses").and_then(Json::list).is_none_or(|list| list.iter().all(|v| v.str().is_some_and(name)))
                }
            } else {
                number(a, "thread").is_some_and(|thread| core.chats.address_of(thread).is_some()) || a.get_str("address").is_some_and(name)
            };
            if here { PairDeskSource::Own } else { PairDeskSource::StrictPhone }
        }
    };
    PairDeskPlan { first, finish: PairDeskFinish::Direct, value: String::new() }
}

pub(super) fn next_send(core: &mut Core, key: Option<&str>, failed: bool) -> Option<(String, i64, String)> {
    let it = &mut core.pair.texts;
    if let Some(key) = key
        && let Some(i) = it.waiting.iter().position(|w| w.key == key)
    {
        if failed {
            it.waiting[i].failed = true
        } else {
            let w = it.waiting.remove(i)?;
            it.invalidate(Some(w.thread), true);
        }
    }
    let next = it.waiting.iter().find(|w| !w.failed)?;
    Some((next.key.clone(), next.thread, super::services::text_request(&next.key, next.addresses.clone(), &next.body, Some(Json::Int(next.thread)))))
}

calls! {
    now {
        /// Composite calls for a computer with its own account and a phone
        /// linked just for texts. Only the name enters this decision, never
        /// keys or attachments. A missing phone contributes the empty value.
        pub fn pair_desk_plan(method: &str) -> Option<PairDeskPlan> {
            use PairDeskFinish::*;
            use PairDeskSource::*;
            let (first, finish, value) = match method {
                "conversations" | "searchContacts" => (Phone, Append, "[]"),
                "e2eList" => (Phone, AppendPeers, "[]"),
                "conversationsPage" => (Phone, Page, r#"{"items":[],"next":null}"#),
                "archivedCount" => (Phone, Count, "0"),
                "deleteThreads" => (Skip, Divide, "null"),
                "setOpenThread" => (Own, AlsoPhone, "null"),
                "status" => (Own, Status, r#"{"phone":true,"sms":true}"#),
                // A phone linked this way cannot take over username delivery.
                "netSmsAvailable" => (Skip, Answer, "false"),
                "netSmsDrain" => (Skip, Answer, "[]"),
                _ => return None,
            };
            Some(PairDeskPlan { first, finish, value: value.into() })
        }
        /// Replay pending work before asking screens to refresh from the mirror.
        pub fn pair_reconnect() -> Vec<PairReconnect> {
            use PairReconnect::*;
            vec![Capabilities, Sends, Reads, Invalidate, Notify]
        }
        /// An interrupted replay keeps the same key or receipt for next time.
        /// A refusal settles a receipt and leaves a failed send visible.
        pub fn pair_replay(status: PairReplayStatus) -> PairReplayPlan {
            use PairReplayStatus::*;
            PairReplayPlan { advance: status != Offline, failed: status == Refused }
        }
        /// Equality ignores map insertion order while retaining list order.
        pub fn pair_same(left: &str, right: &str) -> bool {
            match (Json::read(left), Json::read(right)) {
                (Some(a), Some(b)) => same(&a, &b),
                _ => false,
            }
        }
        /// Join a short reading to an older one. None requires a full read.
        pub fn pair_join(had: &str, recent: &str, window: u32) -> Option<String> {
            let Json::List(old) = Json::read(had)? else { return None };
            let Json::List(new) = Json::read(recent)? else { return None };
            Some(Json::List(merged(&old, new, window as usize)?).to_string())
        }
        /// The stamp of an answer as written by either device.
        pub fn pair_stamp(answer: &str) -> Option<String> {
            Some(stamp(&Json::read(answer)?))
        }
        /// Sends just the stamp if the other end already has this answer.
        pub fn pair_stamped(has: Option<&str>, answer: &str) -> Option<String> {
            let m = Json::read(answer)?;
            let s = stamp(&m);
            Some(if has == Some(&s) { json!({"same":1,"stamp":s}) } else { m.and("stamp", Some(s)) }.to_string())
        }
        /// The next connection to try. Local candidates are in the order given, remembered, discovered.
        pub fn pair_find(how: &str, relay: &str, hosts: PairHosts<'_>, search: PairSearch<'_>) -> String {
            let PairSearch { ready, live, elapsed, since_upgrade, failures } = search;
            let timers=super::desktop::pair_timers();
            let local = how != "relay" && (live.is_empty() || (live == "relay" && since_upgrade >= timers.upgrade));
            let fallback = ready && live.is_empty();
            let budget = if fallback { timers.connect - elapsed.clamp(0, timers.connect) } else { timers.connect };
            let peers = if local && budget > 0 {
                super::desktop::peers(hosts).into_iter().map(|p|json!({"host":p.host,"port":p.port as i64})).collect::<Vec<_>>()
            } else { vec![] };
            let retry = super::desktop::retry_millis(failures);
            json!({"local":peers,"connect":budget,"hello":if fallback{timers.connect}else{timers.hello},"relay":how!="local" && !relay.trim().is_empty(),"retry":retry})
                .to_string()
        }
    }
    turn {
        /// Begins the paired computer's cache, with any reads it still owes this phone.
        pub fn pair_texts(core: &mut Core, read_waiting: &str) {
            let mut read = Receipts::default();
            for (key, value) in Json::read(read_waiting).unwrap_or_default().members() {
                if let (Ok(thread), Some(at)) = (key.parse(), value.whole()) {
                    read.insert(thread, at);
                }
            }
            core.pair.texts = Texts { since: core.now, read, ..Texts::default() };
        }
        /// Which device answers a call when this computer has its own account.
        pub fn pair_route(core: &mut Core, method: &str, args: &str) -> String {
            let plan = route(core, method, &Json::read(args).unwrap_or_default());
            match plan.finish {
                PairDeskFinish::Direct if plan.first == PairDeskSource::StrictPhone => "phone",
                PairDeskFinish::Direct | PairDeskFinish::Status | PairDeskFinish::Answer => "own",
                _ => "both",
            }.into()
        }
        /// Determine the owners in one turn, before the local deletion can
        /// change membership. Only routing fields cross from the device.
        pub fn pair_desk_call(core: &mut Core, method: &str, args: &str) -> Option<PairDeskCall> {
            let args = Json::read(args)?;
            let plan = route(core, method, &args);
            let mut groups = vec![];
            let mut local_page = false;
            if plan.finish == PairDeskFinish::Divide {
                let threads = match args.get("threads") {
                    None | Some(Json::Null) => vec![],
                    Some(list) => list.list()?.iter().map(Json::whole).collect::<Option<Vec<_>>>()?,
                };
                let local = threads.iter().copied().filter(|&id| core.chats.address_of(id).is_some()).collect();
                groups = pair_delete_groups(threads, local);
            } else if plan.finish == PairDeskFinish::Page {
                local_page = pair_own_page(match args.get("offset") {
                    None | Some(Json::Null) => None,
                    Some(offset) => Some(offset.whole()?),
                });
            }
            let steps = desk_steps(&plan, local_page);
            Some(PairDeskCall { steps, plan, groups, local_page, archived: yes(&args, "archived") })
        }
        /// Phone notices use a negative thread for an unknown conversation.
        pub fn pair_refresh_target(core:&mut Core, thread:i64) -> Option<i64> {
            let target=(thread>=0).then_some(thread);
            pair_stale(core,target);
            target
        }
        /// A conversation is no longer current, or all of them after reconnecting.
        pub fn pair_stale(core: &mut Core, thread: Option<i64>) {
            core.pair.texts.invalidate(thread, false)
        }
        /// A local edit must be visible on the next read, even when old rows are resident.
        pub fn pair_edited(core: &mut Core, thread: Option<i64>) {
            core.pair.texts.invalidate(thread, true)
        }
        /// A disk read is necessary only for missing conversations. Hits update disk-backed recency.
        pub fn pair_resident(core: &mut Core, thread: i64) -> bool {
            let it = &mut core.pair.texts;
            it.touch(thread);
            it.messages.contains_key(&thread)
        }
        pub fn pair_index(core: &mut Core) -> PairIndex {
            let it = &core.pair.texts;
            PairIndex { loaded:it.loaded, whole:it.whole, current:it.current,
                archived:it.list.values().filter(|row|yes(row,"archived")).count() as u32 }
        }
        pub fn pair_visible(core: &mut Core, archived: bool, offset: i64) -> String {
            let it = &core.pair.texts;
            if offset > 0 { return "[]".into() }
            Json::List(it.order.iter().map(|id|&it.list[id]).filter(|row|!archived || yes(row,"archived")).cloned().collect()).to_string()
        }
        pub fn pair_cached(core: &mut Core, thread: i64) -> Option<String> {
            core.pair.texts.list.get(&thread).map(Json::to_string)
        }
        /// A local-only conversation can be absent. Missing people must
        /// still be requested, and an empty people list is a cache hit.
        pub fn pair_lookup(core:&mut Core,method:&str,thread:Option<i64>,local:bool) -> PairLookup {
            let row=thread.and_then(|id|core.pair.texts.list.get(&id));
            let (answer,offline)=match method {
                "people"=>(row.and_then(|r|r.get("people")).filter(|v|!v.is_null()).map(Json::to_string),"[]"),
                "archivedCount"=>{
                    let index=pair_index(core);
                    (index.loaded.then(||index.archived.to_string()),"0")
                },
                _=>(row.map(Json::to_string).or_else(||local.then(||"null".into())),"null"),
            };
            PairLookup {answer,offline:offline.into(),remember:method=="conversation",no_args:method=="archivedCount"}
        }
        /// Start a whole-list refresh with None. Do not publish a partial list as a complete one.
        pub fn pair_page(core: &mut Core, response: Option<&str>) -> Option<PairTextPage> {
            let it = &mut core.pair.texts;
            let next = if let Some(response) = response {
                let page = Json::read(response)?;
                // Only a missing or null cursor means the phone sent its last page.
                // A malformed cursor must never replace the mirror with a partial list.
                let next = match page.get("next") {
                    None | Some(Json::Null) => None,
                    Some(cursor) => Some(cursor.whole()?),
                };
                let Json::List(mut rows) = page.into_map().remove("items")? else { return None };
                it.pages.append(&mut rows);
                next
            } else {
                it.page_revision = it.list_revision;
                it.pages.clear();
                Some(0)
            };
            if let Some(offset) = next {
                let ask = json!({"limit":250,"offset":offset,"pinned":offset == 0}).to_string();
                return Some(PairTextPage {ask:Some(ask), changed:false, gone:vec![]});
            }
            let was = it.loaded;
            let old = it.order.clone();
            let all = std::mem::take(&mut it.pages);
            it.remember(all,true);
            it.current = it.list_revision == it.page_revision;
            Some(PairTextPage { ask:None, changed:!was || !it.dirty.is_empty() || old != it.order, gone:it.removed.iter().copied().collect() })
        }
        /// Optimistically clear unread while a receipt is in flight. Keep the original message date.
        pub fn pair_mark_here(core: &mut Core, thread: i64) -> PairReadMark {
            let changed = core.pair.texts.list.get(&thread).is_some_and(|row|yes(row,"unread"));
            PairReadMark {changed,record:pair_mark(core,thread,false)}
        }
        /// Settling an old read must never clear the unread bit of a newer message.
        pub fn pair_receipted(core: &mut Core, thread: i64) -> String {
            let it = &mut core.pair.texts;
            it.read.remove(&thread);
            it.read_waiting()
        }
        pub fn pair_read_debts(core: &mut Core) -> Vec<i64> {
            core.pair.texts.read.order.clone()
        }
        /// Empty the disk mirror without losing live drafts, pending sends or reads.
        pub fn pair_clear_cache(core: &mut Core) {
            let it = &mut core.pair.texts;
            for id in std::mem::take(&mut it.order) {
                it.remove(id)
            }
            it.messages.clear();
            it.cold.clear();
            it.holds.clear();
            it.saved.clear();
            it.whole = false;
            it.loaded = false;
            it.pages.clear();
            it.invalidate(None,false);
        }
        /// Current order of the mirror. A partial list is for display only.
        pub fn pair_order(core: &mut Core) -> Vec<i64> {
            core.pair.texts.order.clone()
        }
        /// Pending messages only. The host already has the provider's rows.
        pub fn pair_waiting(core: &mut Core, thread: i64) -> String {
            Json::List(core.pair.texts.waiting.iter().rev().filter(|w| w.thread == thread).map(Waiting::message).collect()).to_string()
        }
        pub fn pair_wait_count(core: &mut Core) -> u32 {
            core.pair.texts.waiting.iter().filter(|w| !w.failed).count() as u32
        }
        /// A full list, or part of one. Only a full replacement removes missing conversations.
        pub fn pair_list(core: &mut Core, items: &str, whole: bool) -> Vec<i64> {
            let Some(Json::List(rows)) = Json::read(items) else { return vec![] };
            let it = &mut core.pair.texts;
            it.remember(rows, whole);
            it.removed.iter().copied().collect()
        }
        /// A single changed conversation. The answer is whether to signal a new message or clear its notice.
        pub fn pair_changed(core: &mut Core, thread: i64, row: Option<&str>) -> String {
            match changed_row(core, thread, row) {
                PairRowEvent::All => "all",
                PairRowEvent::Gone => "gone",
                PairRowEvent::Read => "read",
                PairRowEvent::Notify => "notify",
                PairRowEvent::Silent => "",
            }.into()
        }
        /// The computer can keep this list without replacing a full one by one page.
        pub fn pair_keep_list(core: &mut Core) -> Option<String> {
            let it = &core.pair.texts;
            it.whole.then(|| json!({"v":1,"items":it.order.iter().map(|id|it.list[id].clone()).collect::<Vec<_>>()}).to_string())
        }
        /// The newest conversations to read ahead.
        pub fn pair_ahead(core: &mut Core) -> Vec<i64> {
            core.pair.texts.order.iter().take(AHEAD).copied().collect()
        }
        /// A local-only read omits pending sends. A missing or held conversation
        /// waits even while offline. A stale existing one refreshes in the background.
        pub fn pair_open_read(core:&mut Core,thread:i64,limit:Option<u32>,local:bool,online:bool) -> PairOpenRead {
            let limit=limit.unwrap_or(300);
            let plan=core.pair.texts.ask(thread,limit,local);
            PairOpenRead {
                wait_for:plan.wait.then_some(limit),
                refresh:!plan.wait && plan.limit!=0 && online,
                local_limit:local.then_some(limit),
            }
        }
        /// What to fetch on opening a conversation, if anything.
        pub fn pair_read(core: &mut Core, thread: i64, limit: u32, local: bool) -> PairRead {
            core.pair.texts.ask(thread, limit, local)
        }
        /// Messages from the phone or its cache. False for a window with no overlap means ask for all wanted.
        pub fn pair_rows(core: &mut Core, thread: i64, items: &str, want: u32, window: bool, kept: Option<bool>) -> bool {
            let Some(Json::List(mut rows)) = Json::read(items) else { return false };
            let it = &mut core.pair.texts;
            if kept.is_some() && it.messages.contains_key(&thread) {
                return true;
            }
            let revision = it.revision(thread);
            let m = it.messages.entry(thread).or_default();
            if window {
                let Some(joined) = merged(&m.items, rows, WINDOW) else { return false };
                rows = joined;
            } else {
                m.ended = kept.unwrap_or(rows.len() < want as usize)
            }
            rows.truncate(want as usize);
            let changed = m.revision == 0 || m.items.len() != rows.len() || !m.items.iter().zip(&rows).all(|(a,b)|same(a,b));
            m.items = rows;
            m.limit = want as usize;
            let cold = it.cold.remove(&thread);
            m.current = kept.is_none() || cold.flatten() == Some(revision);
            m.whole = kept.is_none() || cold.is_some();
            if kept.is_none() { it.holds.remove(&thread); }
            if changed {
                it.clock = it.clock.wrapping_add(1);
                m.revision = it.clock;
                it.saved.retain(|v| *v != thread);
            } else {
                it.touch(thread);
            }
            if kept.is_some() {
                it.saved.push_back(thread)
            }
            true
        }
        /// Fold a response against the revision asked for. An intervening notification stays pending.
        pub fn pair_arrival(core: &mut Core, thread: i64, items: &str, want: u32, window: bool, revision: u32) -> PairArrival {
            let before = core.pair.texts.messages.get(&thread).map(|m|m.revision);
            let hold = core.pair.texts.holds.contains(&thread);
            if !pair_rows(core,thread,items,want,window,None) {
                return PairArrival {retry:true, record:None, revision:0}
            }
            let it = &mut core.pair.texts;
            let current = revision == it.revision(thread);
            if hold && !current { it.holds.insert(thread); }
            let m = it.messages.get_mut(&thread).expect("just read");
            m.current = current;
            let revision = m.revision;
            let record = if before == Some(revision) { None } else { pair_keep_rows(core,thread) };
            PairArrival {retry:false, record, revision}
        }
        /// Fall back once to the full requested history. Keep the original
        /// request revision so a newer notification stays pending across retries.
        pub fn pair_fetched(core: &mut Core, thread: i64, read: PairRead, items: &str, retried: bool, quiet: bool) -> PairFetched {
            let got = pair_arrival(core, thread, items, read.want, read.window && !retried, read.revision);
            PairFetched {
                retry_limit: (got.retry && !retried).then_some(read.want),
                accepted: !got.retry,
                notify: !quiet && got.record.is_some(),
                record: got.record,
                revision: got.revision,
            }
        }
        /// Ignore a stale disk acknowledgement when a later response replaced those rows.
        pub fn pair_saved(core: &mut Core, thread: i64, revision: u32) -> bool {
            let it = &mut core.pair.texts;
            if it.messages.get(&thread).is_none_or(|m| m.revision != revision) { return false }
            it.saved.retain(|id|*id != thread);
            it.saved.push_back(thread);
            true
        }
        /// The record for t<thread>.bin. Pending sends never go into this record.
        pub fn pair_keep_rows(core: &mut Core, thread: i64) -> Option<String> {
            let m = core.pair.texts.messages.get(&thread)?;
            Some(json!({"v":1,"limit":m.limit as i64,"ended":m.ended,"items":m.items.clone()}).to_string())
        }
        /// What is available now. Topic discovery reads kept rows alone.
        pub fn pair_messages(core: &mut Core, thread: i64, local_limit: Option<u32>) -> String {
            let it = &core.pair.texts;
            let mut rows = vec![];
            if local_limit.is_none() {
                rows.extend(it.waiting.iter().rev().filter(|w| w.thread == thread).map(Waiting::message))
            }
            if let Some(m) = it.messages.get(&thread) {
                rows.extend(m.items.iter().take(local_limit.unwrap_or(u32::MAX) as usize).cloned())
            }
            Json::List(rows).to_string()
        }
        /// Evicts only rows already safe on disk and not open or being read.
        pub fn pair_trim(core: &mut Core, saved: Option<i64>, busy: Vec<i64>, constrained: bool) -> Vec<i64> {
            let it = &mut core.pair.texts;
            if let Some(thread) = saved.filter(|v| it.messages.contains_key(v)) {
                it.saved.retain(|v| *v != thread);
                it.saved.push_back(thread);
            }
            let mut gone = vec![];
            let limit = if constrained { AHEAD } else { 2 * AHEAD };
            while it.messages.len() > limit {
                let Some(index) = it.saved.iter().position(|id| !busy.contains(id) && it.messages.contains_key(id) && !it.holds.contains(id)) else { break };
                let id = it.saved.remove(index).expect("found");
                let rows = it.messages.remove(&id).expect("resident");
                if rows.whole {
                    let revision = rows.current.then(|| it.revision(id));
                    it.cold.insert(id, revision);
                }
                gone.push(id);
            }
            gone
        }
        /// Marks a conversation read here and returns the pending reads to keep as read_waiting.
        pub fn pair_mark(core: &mut Core, thread: i64, told: bool) -> String {
            let it = &mut core.pair.texts;
            if told {
                it.read.remove(&thread);
            }
            if let Some(m) = it.list.get_mut(&thread) {
                if yes(m, "unread") {
                    if !told {
                        it.read.insert(thread, number(m, "date").unwrap_or(core.now));
                    }
                    *m = std::mem::take(m).and("unread", Some(false));
                    it.dirty.insert(thread);
                }
            } else if !told {
                it.read.insert(thread, core.now);
            }
            it.read_waiting()
        }
        /// Whether the phone still needs an old mark. A newer unread message is left alone.
        pub fn pair_owe_read(core: &mut Core, thread: i64, row: &str) -> bool {
            let Some(&until) = core.pair.texts.read.get(&thread) else { return false };
            Json::read(row).is_some_and(|m| yes(&m, "unread") && match m.get("date") {
                None | Some(Json::Null) => 0 <= until,
                Some(value) => value.whole().is_some_and(|at| at <= until),
            })
        }
        /// A draft is available even while the phone is away.
        pub fn pair_draft(core: &mut Core, thread: i64, text: Option<&str>) -> Option<String> {
            let it = &mut core.pair.texts;
            if let Some(text) = text {
                it.drafts.insert(thread, text.into());
            }
            it.drafts.get(&thread).cloned()
        }
        /// Holds a send under its original name when the phone disappears. It must be an existing conversation.
        pub fn pair_queue(core: &mut Core, key: &str, addresses: Vec<String>, body: &str) -> Option<i64> {
            let it = &mut core.pair.texts;
            if let Some(w) = it.waiting.iter().find(|w| w.key == key) {
                return Some(w.thread);
            }
            let thread = it.thread(&addresses).filter(|&id| id >= 0)?;
            it.number = it.number.checked_sub(1)?;
            it.waiting.push_back(Waiting { key: key.into(), thread, addresses, body: body.into(), id: it.number, date: core.now, failed: false });
            Some(thread)
        }
        /// The oldest send not yet taken, or the next one after the named send went or failed.
        pub fn pair_flush(core: &mut Core, key: Option<&str>, failed: bool) -> Option<String> {
            next_send(core, key, failed).map(|(_, _, request)| request)
        }
    }
}
