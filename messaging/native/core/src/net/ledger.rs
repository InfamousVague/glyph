//! A week's list of what went to and came from a friend, compared on a proved direct connection.
//! The lists, and the relay's record, stay on the device that made them.
use super::board::{self, Logged, RELAY, Way};
use super::{direct, outside};
use crate::files::{hex, is_hex};
use crate::json::{Json, Map};
use crate::packets::{Name, digits, envelope::Envelope};
use crate::relays::choice::is_home;
use crate::running::{Core, Kept, net_write};
use crate::time::{DAY, HOUR, MINUTE, SECOND, day};
use crate::{calls, friends, json, wire};
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

const INDEX: &str = "ldg";
const RELAY_FILE: &str = "ldg_relay";
pub(super) const ROUTE_FILE: &str = "used";

const WEEK: i64 = 7 * DAY;
const MOST: usize = 500;
const WANT: usize = 64;
const SAVE: &str = "ledger save";
const ROUND: &str = "ledger round";
const AGAIN: &str = "ledger again";
const EVERY: i64 = 15 * MINUTE;

wire! {
    pub struct NetworkFolder<'a> {
        pub os: &'a str,
        pub base: Option<&'a str>,
        pub local: Option<&'a str>,
        pub cache: Option<&'a str>,
        pub home: Option<&'a str>,
        pub mode: &'a str,
        pub name: &'a str,
    }
    pub struct NetworkFiles {
        pub index: String,
        pub relay: String,
        pub routes: String,
    }

    /// What checking this relay over direct links showed.
    pub struct RelayRecord {
        pub url: String,
        pub checked: i64,
        pub devices: u32,
        pub matched: i64,
        pub made_up: i64,
        pub restarts: i64,
        pub wrong: Vec<LedgerWrong>,
    }
    pub struct LedgerWrong {
        pub kind: String,
        pub at: i64,
        pub friend: String,
    }
    pub struct LedgerNow {
        pub relays: Vec<RelayRecord>,
        pub checked: i64,
        pub can_check: bool,
        pub refused: u32,
    }
}

calls! {
    now {
        pub fn network_files() -> NetworkFiles {
            NetworkFiles { index: INDEX.into(), relay: RELAY_FILE.into(), routes: ROUTE_FILE.into() }
        }
        pub fn ledger_book(id: &str) -> String { format!("{INDEX}.{id}") }
        pub fn network_folder(host: NetworkFolder) -> Option<String> {
            let name = if host.mode == "release" || matches!(host.os, "android" | "ios") {
                host.name.into()
            } else {
                format!("{}-{}", host.name, host.mode)
            };
            match host.os {
                "android" | "ios" | "macos" => host.base.filter(|p| !p.is_empty()).map(|p| format!("{p}/{name}")),
                "windows" => host.local.filter(|p| !p.is_empty()).map(|p| format!(r"{p}\Ghost Messaging\{name}")),
                "linux" => host.cache.map(str::to_owned).or_else(|| host.home.map(|p| format!("{p}/.cache")))
                    .filter(|p| !p.is_empty()).map(|p| format!("{p}/ghost-messaging/{name}")),
                _ => None,
            }
        }
        /// Each unmatched UTF-16 unit was replaced separately by the mobile app's old regular expression.
        pub fn network_filename(name: &str) -> String {
            let safe: String = name.encode_utf16().map(|u| {
                u8::try_from(u).ok().filter(|c| c.is_ascii_alphanumeric() || b"._-".contains(c)).map_or('_', char::from)
            }).collect();
            if safe.bytes().all(|c| c == b'.') { format!("_{safe}") } else { safe }
        }
        /// Empty writes remove the old file. Other writes are first flushed next to it.
        pub fn network_write_path(path: &str, length: i64, sequence: i64) -> Option<String> {
            (length > 0).then(|| format!("{path}.{sequence}.next"))
        }

        /// The files outside backups named by the ledger's index.
        pub fn ledger_files(index: &str) -> Vec<String> {
            let mut files: Vec<_> = accounts(&read(index)).map(ledger_book).collect();
            files.extend([INDEX.into(), RELAY_FILE.into()]);
            files
        }
    }
    turn {
        /// Begins with the contents of the files on this device.
        pub fn ledger_begin(core: &mut Core, device: &str, files: Vec<Kept>) {
            if !is_hex(device, 32) {
                return;
            }
            let mut ledger = Ledger::open(device, core.now, &files);
            ledger.round = if core.net.direct.computer { HOUR } else { 6 * HOUR };
            let delay = ledger.round;
            core.net.ledger = ledger;
            core.later(ROUND, delay, round);
            soon(core);
            note(core);
            links(core);
        }
        /// Ends the comparison. While paused the app goes on without keeping a list.
        pub fn ledger_end(core: &mut Core, paused: bool) {
            if core.net.ledger.active() {
                core.net.ledger.paused = if paused { core.now } else { 0 };
                save(core);
            }
            reset(core);
        }
        /// Tries a comparison now. How many friends it dials.
        pub fn ledger_check(core: &mut Core) -> u32 {
            if !core.net.ledger.active() || !core.net.direct.on() || core.now - core.net.ledger.checked < MINUTE {
                return 0;
            }
            core.net.ledger.checked = core.now;
            core.later("ledger check", MINUTE, |core| core.net.ledger.today = core.now);
            dial(core, true)
        }
    }
    watch {
        pub fn ledger_now(core: &Core) -> LedgerNow {
            let l = &core.net.ledger;
            LedgerNow {
                can_check: l.active() && core.net.direct.on() && core.now.saturating_sub(l.checked) >= MINUTE,
                relays: l.relays.iter().map(|(url, record)| record.show(url, l.today)).collect(),
                checked: l.checked,
                refused: l.refused,
            }
        }
    }
}

fn read(s: &str) -> Json {
    Json::read(s).unwrap_or(Json::Null)
}
fn list<'a>(j: &'a Json, k: &str) -> &'a [Json] {
    j.get(k).and_then(Json::list).unwrap_or_default()
}
fn accounts(j: &Json) -> impl Iterator<Item = &str> {
    list(j, "f").iter().filter_map(Json::str).filter(|s| is_hex(s, 32))
}
fn number(j: &Json, k: &str) -> i64 {
    j.get(k).and_then(Json::int).unwrap_or_default()
}
fn cap<T>(v: &mut Vec<T>, n: usize) {
    v.drain(..v.len().saturating_sub(n));
}

struct Item {
    id: String,
    at: i64,
    via: String,
    flags: i64,
}
const KEPT: i64 = 1;
const ANSWERED: i64 = 2;
const MATCHED: i64 = 4;

impl Item {
    fn read(j: &Json) -> Option<Self> {
        let [id, at, via, f, ..] = j.list()? else { return None };
        Some(Self { id: id.str()?.into(), at: at.int()?, via: via.str()?.into(), flags: f.int()? & 7 })
    }
    fn write(&self) -> Json {
        json!([self.id.as_str(), self.at, self.via.as_str(), self.flags])
    }
    fn said(&self) -> &'static str {
        if self.via != RELAY {
            "o"
        } else if self.flags & KEPT != 0 {
            "k"
        } else {
            "p"
        }
    }
}

struct Missing {
    id: String,
    at: i64,
    kind: String,
    relay: String,
    came: bool,
}
impl Missing {
    fn read(j: &Json) -> Option<Self> {
        let [id, at, kind, rest @ ..] = j.list()? else { return None };
        Some(Self {
            id: id.str()?.into(),
            at: at.int()?,
            kind: kind.str()?.into(),
            relay: rest.first().and_then(Json::str).unwrap_or_default().into(),
            came: rest.get(1).and_then(Json::int) == Some(1),
        })
    }
    fn write(&self) -> Json {
        json!([self.id.as_str(), self.at, self.kind.as_str(), self.relay.as_str(), i64::from(self.came)])
    }
}

#[derive(Default)]
struct Book {
    cut: i64,
    sent: Vec<Item>,
    got: Vec<Item>,
    missing: Vec<Missing>,
    unopened: Vec<i64>,
}
impl Book {
    fn read(j: &Json) -> Self {
        let items = |k| list(j, k).iter().filter_map(Item::read).take(MOST).collect();
        Self {
            cut: number(j, "x"),
            sent: items("s"),
            got: items("g"),
            missing: list(j, "m").iter().filter_map(Missing::read).take(MOST).collect(),
            unopened: list(j, "u").iter().filter_map(Json::int).take(32).collect(),
        }
    }
    fn write(&self) -> Json {
        let mut j = Map::default();
        if self.cut > 0 {
            j.set("x", self.cut);
        }
        j.set("s", self.sent.iter().map(Item::write).collect::<Vec<_>>());
        j.set("g", self.got.iter().map(Item::write).collect::<Vec<_>>());
        if !self.missing.is_empty() {
            j.set("m", self.missing.iter().map(Missing::write).collect::<Vec<_>>());
        }
        if !self.unopened.is_empty() {
            j.set("u", self.unopened.clone());
        }
        Json::Map(j)
    }
    fn empty(&self) -> bool {
        self.sent.is_empty() && self.got.is_empty() && self.missing.is_empty() && self.unopened.is_empty()
    }
    fn trim(&mut self, now: i64) {
        let old = now - WEEK;
        self.sent.retain(|it| it.at >= old);
        self.got.retain(|it| it.at >= old);
        self.missing.retain(|it| it.at >= old);
        self.unopened.retain(|at| *at >= old);
        for item in self.got.drain(..self.got.len().saturating_sub(MOST)) {
            self.cut = self.cut.max(item.at);
        }
        cap(&mut self.sent, MOST);
        cap(&mut self.missing, MOST);
        cap(&mut self.unopened, 32);
    }
}

struct Session {
    url: String,
    signed: i64,
    heard: i64,
    started: i64,
}
impl Session {
    fn read(j: &Json) -> Option<Self> {
        let [u, s, h, rest @ ..] = j.list()? else { return None };
        Some(Self { url: u.str()?.into(), signed: s.int()?, heard: h.int()?, started: rest.first().and_then(Json::int).unwrap_or(0) })
    }
    fn write(&self) -> Json {
        if self.started > 0 {
            json!([self.url.as_str(), self.signed, self.heard, self.started])
        } else {
            json!([self.url.as_str(), self.signed, self.heard])
        }
    }
}

#[derive(Default)]
struct Record {
    checks: Vec<(i64, String, String)>,
    days: BTreeMap<String, [i64; 3]>,
    wrong: Vec<LedgerWrong>,
}
fn wrong(kind: &str) -> bool {
    matches!(kind, "passed" | "kept" | "away" | "gone")
}
impl Record {
    fn read(j: &Json) -> Self {
        let checks = list(j, "c")
            .iter()
            .filter_map(|x| {
                let [at, who, node, ..] = x.list()? else { return None };
                Some((at.int()?, who.str()?.into(), node.str()?.into()))
            })
            .take(64)
            .collect();
        let days = j
            .get("d")
            .into_iter()
            .flat_map(Json::members)
            .filter_map(|(day, x)| {
                let [a, b, rest @ ..] = x.list()? else { return None };
                Some((day.clone(), [a.int()?, b.int()?, rest.first().and_then(Json::int).unwrap_or(0)]))
            })
            .collect();
        let wrong = list(j, "w")
            .iter()
            .filter_map(|x| {
                let [kind, at, who, ..] = x.list()? else { return None };
                Some(LedgerWrong { kind: kind.str().filter(|k| wrong(k))?.into(), at: at.int()?, friend: who.str()?.into() })
            })
            .take(50)
            .collect();
        Self { checks, days, wrong }
    }
    fn write(&self) -> Json {
        let c = self.checks.iter().map(|(at, id, node)| json!([*at, id.as_str(), node.as_str()])).collect::<Vec<_>>();
        let d = Map(self.days.iter().map(|(day, n)| (day.clone(), Json::from(n.to_vec()))).collect());
        let w = self.wrong.iter().map(|it| json!([it.kind.as_str(), it.at, it.friend.as_str()])).collect::<Vec<_>>();
        json!({"c":c,"d":d,"w":w})
    }
    fn last(&self) -> i64 {
        self.checks.last().map_or(0, |c| c.0)
    }
    fn show(&self, url: &str, now: i64) -> RelayRecord {
        let checked = self.last();
        let devices = self.checks.iter().filter(|c| checked.saturating_sub(c.0) <= DAY).map(|c| &c.2).collect::<HashSet<_>>().len() as u32;
        let mut totals = [0i64; 3];
        for (_, counts) in self.days.range(day(now - 6 * DAY)..) {
            for (sum, n) in totals.iter_mut().zip(counts) {
                *sum = sum.saturating_add(*n);
            }
        }
        let [matched, made_up, restarts] = totals;
        RelayRecord { url: url.into(), checked, devices, matched, made_up, restarts, wrong: self.wrong.clone() }
    }
}

#[derive(Default)]
struct Limits {
    sums: Vec<i64>,
    difs: Vec<i64>,
    repeated: Vec<i64>,
    gone: u32,
    last_gone: i64,
}

#[derive(Default)]
pub struct Ledger {
    device: String,
    since: BTreeMap<String, i64>,
    books: BTreeMap<String, Book>,
    paused: i64,
    sessions: Vec<Session>,
    relays: BTreeMap<String, Record>,
    dirty: BTreeSet<String>,
    saved: BTreeSet<String>,
    relay_dirty: bool,
    checked: i64,
    today: i64,
    refused: u32,
    limits: BTreeMap<String, Limits>,
    received: BTreeMap<String, i64>,
    sent: BTreeMap<String, i64>,
    links: BTreeMap<(String, String), i64>,
    round: i64,
}
impl Ledger {
    pub(super) fn active(&self) -> bool {
        !self.device.is_empty()
    }
    fn open(device: &str, now: i64, files: &[Kept]) -> Self {
        let files: BTreeMap<_, _> = files.iter().map(|f| (f.name.as_str(), f.value.as_str())).collect();
        let get = |name: &str| read(files.get(name).copied().unwrap_or_default());
        let index = get(INDEX);
        let saved = accounts(&index).map(String::from).collect();
        let mut l = Self { device: device.into(), today: now, saved, ..Self::default() };
        if index.get_str("d") != Some(device) {
            l.relay_dirty = index.map().is_some();
            return l;
        }
        let floor = if number(&index, "p") > 0 { now } else { i64::MIN };
        for (id, at) in index.get("k").into_iter().flat_map(Json::members) {
            if let Some(at) = at.int().filter(|_| is_hex(id, 32)) {
                l.since.insert(id.clone(), at.max(floor));
            }
        }
        for id in &l.saved {
            let mut b = Book::read(&get(&ledger_book(id)));
            b.trim(now);
            l.books.insert(id.clone(), b);
            l.dirty.insert(id.clone());
        }
        let relay = get(RELAY_FILE);
        l.sessions = list(&relay, "s").iter().filter_map(Session::read).take(300).collect();
        l.relays = relay.get("r").into_iter().flat_map(Json::members).take(4).map(|(url, r)| (url.clone(), Record::read(r))).collect();
        l
    }
    fn files(&mut self) -> Vec<Kept> {
        let mut files = Vec::new();
        self.books.retain(|_, b| !b.empty());
        let books = self.books.keys().cloned().collect();
        for who in self.dirty.union(&self.saved) {
            let value = match self.books.get(who) {
                Some(b) if self.dirty.contains(who) => b.write().to_string(),
                None if self.saved.contains(who) => String::new(),
                _ => continue,
            };
            files.push(Kept { name: ledger_book(who), value });
        }
        self.saved = books;
        self.dirty.clear();
        let since = Map(self.since.iter().map(|(id, at)| (id.clone(), Json::Int(*at))).collect());
        let index = json!({"d":self.device.as_str(),"f":self.saved.iter().cloned().collect::<Vec<_>>(),"k":since})
            .and("p", (self.paused > 0).then_some(self.paused));
        files.push(Kept { name: INDEX.into(), value: index.to_string() });
        if self.relay_dirty {
            let relay = json!({"s":self.sessions.iter().map(Session::write).collect::<Vec<_>>(),"r":Map(self.relays.iter().map(|(u,r)|(u.clone(),r.write())).collect())});
            files.push(Kept { name: RELAY_FILE.into(), value: relay.to_string() });
            self.relay_dirty = false;
        }
        files
    }
    fn log(&mut self, now: i64, what: Logged, who: &str, id: &str, via: &str) {
        self.today = now;
        self.since.entry(who.into()).or_insert(now);
        let book = self.books.entry(who.into()).or_default();
        let item = Item { id: id.into(), at: now, via: via.into(), flags: 0 };
        match what {
            Logged::Unopened => book.unopened.push(now),
            Logged::Answered => {
                let Some(x) = book.sent.iter_mut().find(|x| x.id == id && x.flags & ANSWERED == 0) else { return };
                x.flags |= ANSWERED;
            }
            Logged::Passed | Logged::Held => {
                let mut x = book.sent.iter().position(|x| x.id == id).map(|i| book.sent.remove(i)).unwrap_or(item);
                if via == RELAY || x.via != RELAY {
                    x.at = now;
                    x.via = via.into();
                    x.flags = (x.flags & !KEPT) | i64::from(what == Logged::Held);
                }
                book.sent.push(x);
            }
            Logged::Came => {
                if book.got.iter().any(|x| x.id == id) {
                    return;
                }
                book.got.push(item);
                if let Some(m) = book.missing.iter_mut().find(|m| m.id == id && !m.came) {
                    m.came = true;
                    if !m.relay.is_empty() {
                        let r = self.relays.entry(m.relay.clone()).or_default();
                        let n = r.days.entry(day(now)).or_default();
                        n[1] = n[1].saturating_add(1);
                        if m.kind == "restart" {
                            n[2] = n[2].saturating_add(1);
                        }
                        if wrong(&m.kind) {
                            r.wrong.push(LedgerWrong { kind: m.kind.clone(), at: now, friend: who.into() });
                            cap(&mut r.wrong, 50);
                        }
                        self.relay_dirty = true;
                    }
                }
            }
        }
        book.trim(now);
        self.dirty.insert(who.into());
    }
    fn horizon(&self, who: &str, now: i64) -> Option<i64> {
        let cut = self.books.get(who).map_or(0, |b| b.cut);
        Some((*self.since.get(who)?).max(now - WEEK).max(cut.saturating_add(1)))
    }
    fn summary(&self, who: &str, now: i64) -> Json {
        let book = self.books.get(who);
        let s =
            book.into_iter().flat_map(|b| &b.sent).filter(|x| x.at >= now - WEEK).map(|x| json!([x.id.as_str(), x.at, x.said()])).collect::<Vec<_>>();
        let g = book.into_iter().flat_map(|b| &b.got).filter(|x| x.at >= now - WEEK).map(|x| x.id.as_str()).collect::<Vec<_>>();
        json!({"w":json!([self.horizon(who,now).unwrap_or(now),now]),"s":s,"g":g})
    }
    fn session(&mut self, now: i64, s: Session) -> bool {
        if s.signed <= 0 {
            return false;
        }
        if let Some(old) = self.sessions.iter_mut().rev().find(|old| old.url == s.url && old.signed == s.signed) {
            if old.heard >= s.heard {
                return false;
            }
            old.heard = s.heard;
            if old.started <= 0 {
                old.started = s.started;
            }
        } else {
            self.sessions.push(Session { heard: s.heard.max(s.signed), ..s });
        }
        self.sessions.retain(|s| s.heard >= now - WEEK);
        cap(&mut self.sessions, 300);
        self.relay_dirty = true;
        true
    }
}

pub fn reset(core: &mut Core) {
    core.not_later("ledger check");
    core.net.ledger = Ledger::default();
    for timer in [SAVE, ROUND, AGAIN] {
        core.not_later(timer);
    }
}

pub fn log(core: &mut Core, what: Logged, who: &Name, id: &str, route: &str) {
    if !core.net.ledger.active() || *who == core.net.board.me() {
        return;
    }
    let who = hex(who);
    if !direct::friend(core, &who) {
        return;
    }
    core.net.ledger.log(core.now, what, &who, id, route);
    soon(core);
}

pub fn met(core: &mut Core, id: &str) {
    if core.net.ledger.active() && direct::friend(core, id) && !core.net.ledger.since.contains_key(id) {
        core.net.ledger.since.insert(id.into(), core.now);
        soon(core);
    }
}

fn soon(core: &mut Core) {
    if !core.is_later(SAVE) {
        core.later(SAVE, 20 * SECOND, save);
    }
}
pub fn save(core: &mut Core) {
    core.not_later(SAVE);
    if !core.net.ledger.active() {
        return;
    }
    if core.people.ready && core.friends.knows_people() {
        let gone: Vec<_> = core.net.ledger.since.keys().chain(core.net.ledger.books.keys()).filter(|id| !direct::friend(core, id)).cloned().collect();
        for id in gone {
            core.net.ledger.since.remove(&id);
            core.net.ledger.books.remove(&id);
        }
    }
    let files = core.net.ledger.files();
    net_write(core, files);
}

pub fn note(core: &mut Core) {
    if !core.net.ledger.active() {
        return;
    }
    if let Some(hub) = direct::hub(core) {
        let s = Session { url: hub.url.clone(), signed: hub.signed_in_at, heard: hub.heard_at, started: hub.started_at };
        if core.net.ledger.session(core.now, s) {
            soon(core);
        }
    }
}

pub fn links(core: &mut Core) {
    if !core.net.ledger.active() {
        return;
    }
    let me = hex(&core.net.board.me());
    let linked = direct::proved(core);
    core.net.ledger.links.retain(|k, _| linked.contains_key(k));
    for ((who, node), _) in linked {
        if who != me && !core.net.ledger.links.contains_key(&(who.clone(), node.clone())) {
            compare(core, &who, &node);
        }
    }
    schedule(core);
}

fn schedule(core: &mut Core) {
    if let Some(at) = core.net.ledger.links.values().min().copied() {
        core.later(AGAIN, at - core.now, again);
    } else {
        core.not_later(AGAIN);
    }
}
fn again(core: &mut Core) {
    let due: Vec<_> = core.net.ledger.links.iter().filter(|(_, at)| **at <= core.now).map(|(k, _)| k.clone()).collect();
    for (who, node) in due {
        compare(core, &who, &node);
    }
    schedule(core);
}

fn compare(core: &mut Core, who: &str, node: &str) {
    let now = core.now;
    let key = (who.to_string(), node.to_string());
    let Some(&line) = direct::proved(core).get(&key) else {
        core.net.ledger.links.remove(&key);
        return;
    };
    core.net.ledger.links.insert(key, now + EVERY);
    schedule(core);
    if !direct::may_link(core, who) || !direct::friend(core, who) || !once(&mut core.net.ledger.sent, node, now) {
        return;
    }
    note(core);
    let mut body = json!({"t":"sum"}).into_map();
    body.0.extend(core.net.ledger.summary(who, now).into_map().0);
    if let Some(hub) = direct::hub(core) {
        let mut h = json!({"u":hub.url.as_str()}).into_map();
        if !core.net.direct.invisible {
            h.set("up", direct::relay_up(core));
        }
        h.set("t", hub.signed_in_at);
        h.set("heard", hub.heard_at);
        body.set("h", h);
    }
    outside::on_line(core, who, line, Envelope::new("ldg", body, now), |_| {});
}

fn once(times: &mut BTreeMap<String, i64>, node: &str, now: i64) -> bool {
    times.retain(|_, at| *at > now - HOUR);
    if times.get(node).is_some_and(|at| *at > now - 10 * MINUTE) {
        return false;
    }
    times.insert(node.into(), now);
    true
}

pub fn hear(core: &mut Core, who: &str, way: &Way, e: &Envelope) {
    if !core.net.ledger.active() || way.route != direct::ID || !direct::friend(core, who) || !direct::may_link(core, who) {
        return;
    }
    let Some(node) = direct::proved_node(core, who, way.line) else { return };
    let body = Json::Map(e.body.clone());
    let taken = match e.says("t") {
        Some("sum") => sum(core, who, &node, way.line, &body),
        Some("dif") => dif(core, who, way.line, &body),
        _ => return,
    };
    if taken.is_none() {
        core.net.ledger.refused = core.net.ledger.refused.saturating_add(1);
    }
}

fn id(it: &Json) -> Option<&str> {
    it.str().filter(|s| !s.is_empty() && crate::text::units::length(s) <= 32)
}
fn same(a: &str, b: &str) -> bool {
    a.trim().trim_end_matches('/').eq_ignore_ascii_case(b.trim().trim_end_matches('/')) || is_home(a) && is_home(b)
}

fn missing(sessions: &[Session], b: &Book, url: &str, at: i64, said: &str) -> &'static str {
    if url.is_empty() || said == "o" || b.unopened.iter().any(|t| t.abs_diff(at) <= 30_000) {
        return "made";
    }
    let before = at.saturating_sub(10 * SECOND);
    let after = at.saturating_add(10 * SECOND);
    let here = sessions.iter().any(|s| s.url == url && s.signed <= before && s.heard >= after);
    if here {
        return if said == "p" { "passed" } else { "away" };
    }
    let first = sessions.iter().filter(|s| s.url == url && s.signed >= after).min_by_key(|s| s.signed);
    if said == "k" && first.is_some_and(|s| s.started > after) { "restart" } else { "made" }
}

fn sum(core: &mut Core, who: &str, node: &str, line: u32, body: &Json) -> Option<()> {
    let [start, end] = body.get("w")?.list()? else { return None };
    start.int()?;
    let their_now = end.int()?;
    let (s, g, h) = (body.get("s")?.list()?, body.get("g")?.list()?, body.get("h"));
    if s.len() > MOST || g.len() > MOST || h.is_some_and(|h| !h.is_null() && h.map().is_none()) {
        return None;
    }
    let mut sent = Vec::new();
    for item in s {
        let [i, at, said] = item.list()? else { return None };
        sent.push((id(i)?, at.int()?, said.str().filter(|x| matches!(*x, "p" | "k" | "o"))?));
    }
    let got = g.iter().map(id).collect::<Option<Vec<_>>>()?;
    let now = core.now;
    let l = &mut core.net.ledger;
    if l.received.get(node).is_some_and(|at| *at > now - 10 * MINUTE) || !direct::take(&mut l.limits.entry(who.into()).or_default().sums, now, 12) {
        return None;
    }
    once(&mut l.received, node, now);
    if now.abs_diff(their_now) > DAY as u64 {
        return Some(());
    }
    note(core);
    let skew = now - their_now;
    let hub = direct::hub(core);
    let relay = hub.map(|it| it.url.clone()).unwrap_or_default();
    let both = !relay.is_empty() && h.and_then(|it| it.get_str("u")).is_some_and(|u| same(u, &relay));
    let gone = both
        && direct::relay_up(core)
        && hub.is_some_and(|it| it.watches(who) && !it.person(who).is_some_and(|p| p.here) && it.signed_in_at <= now - MINUTE)
        && h.is_some_and(|h| {
            h.get("up").and_then(Json::bool) == Some(true)
                && h.get("t").and_then(Json::int).and_then(|t| t.checked_add(skew)).is_some_and(|t| t > 0 && t <= now - MINUTE)
                && h.get("heard").and_then(Json::int).is_some_and(|t| t <= their_now && t >= their_now - 2 * MINUTE)
        });
    let l = &mut core.net.ledger;
    l.today = now;
    let horizon = l.horizon(who, now);
    let mut matched = 0i64;
    let (mut want, mut answered) = (vec![], vec![]);
    let b = l.books.entry(who.into()).or_default();
    b.trim(now);
    for (name, at, said) in sent {
        if at > their_now - 2 * MINUTE {
            continue;
        }
        let Some(at) = at.checked_add(skew) else { continue };
        if horizon.is_none_or(|since| at < since) || b.missing.iter().any(|x| x.id == name) {
            continue;
        }
        if let Some(x) = b.got.iter_mut().find(|x| x.id == name) {
            matched += i64::from(x.flags & MATCHED == 0);
            x.flags |= MATCHED;
        } else {
            let kind = missing(&l.sessions, b, if both { &relay } else { "" }, at, said);
            b.missing.push(Missing { id: name.into(), at: now, kind: kind.into(), relay: relay.clone(), came: false });
            if want.len() < WANT {
                want.push(name);
            }
        }
    }
    cap(&mut b.missing, MOST);
    for name in got {
        if let Some(x) = b.sent.iter_mut().find(|x| x.id == name) {
            matched += i64::from(x.flags & MATCHED == 0);
            if x.flags & ANSWERED == 0 {
                answered.push(name);
            }
            x.flags |= ANSWERED | MATCHED;
        }
    }
    l.dirty.insert(who.into());
    let limits = l.limits.entry(who.into()).or_default();
    limits.gone = if gone { limits.gone.saturating_add(1) } else { 0 };
    if !relay.is_empty() {
        let r = l.relays.entry(relay).or_default();
        if limits.gone >= 2 && limits.last_gone <= now - 6 * HOUR {
            limits.gone = 0;
            limits.last_gone = now;
            r.wrong.push(LedgerWrong { kind: "gone".into(), at: now, friend: who.into() });
        }
        r.checks.push((now, who.into(), node.chars().take(16).collect()));
        r.checks.retain(|x| x.0 >= now - WEEK);
        cap(&mut r.checks, 64);
        r.wrong.retain(|x| x.at >= now - 30 * DAY);
        cap(&mut r.wrong, 50);
        let n = r.days.entry(day(now)).or_default();
        n[0] = n[0].saturating_add(matched);
        let oldest = day(now - 8 * DAY);
        r.days.retain(|date, _| date >= &oldest);
        if l.relays.len() > 4
            && let Some((key, _)) = l.relays.iter().min_by_key(|(_, r)| r.last())
        {
            l.relays.remove(&key.clone());
        }
        l.relay_dirty = true;
    }
    soon(core);
    if let Some(to) = digits(who) {
        for name in answered {
            board::answered(core, &to, name);
        }
    }
    if !want.is_empty() {
        let reply = Envelope::new("ldg", json!({"t":"dif","want":want}).into_map(), now);
        outside::on_line(core, who, line, reply, |_| {});
    }
    compare(core, who, node);
    Some(())
}

fn dif(core: &mut Core, who: &str, line: u32, body: &Json) -> Option<()> {
    let want = body.get("want")?.list()?;
    if want.len() > WANT {
        return None;
    }
    let ids = want.iter().map(id).collect::<Option<Vec<_>>>()?;
    let now = core.now;
    if !direct::take(&mut core.net.ledger.limits.entry(who.into()).or_default().difs, now, 6) {
        return None;
    }
    let mut seen = HashSet::new();
    let mut replies = VecDeque::new();
    let to = digits(who)?;
    for id in ids {
        if !seen.insert(id) || !core.net.ledger.books.get(who).is_some_and(|b| b.sent.iter().any(|x| x.at >= now - WEEK && x.id == id)) {
            continue;
        }
        let held = core.net.board.unanswered(now, &to, id).cloned().or_else(|| Envelope::read(&friends::friends_held_for(core, who, id)?));
        if let Some(e) = held.filter(|e| e.id == id) {
            if !direct::take(&mut core.net.ledger.limits.entry(who.into()).or_default().repeated, now, 200) {
                break;
            }
            replies.push_back(e);
        }
    }
    repeat(core, who.to_string(), line, replies);
    Some(())
}

fn repeat(core: &mut Core, who: String, line: u32, mut replies: VecDeque<Envelope>) {
    let Some(e) = replies.pop_front() else { return };
    outside::on_line(core, &who.clone(), line, e, move |core| repeat(core, who, line, replies));
}

fn round(core: &mut Core) {
    if !core.net.ledger.active() {
        return;
    }
    let delay = core.net.ledger.round;
    core.later(ROUND, delay, round);
    if !core.net.direct.away && core.net.direct.on() && !direct::proved(core).keys().any(|(id, _)| *id != hex(&core.net.board.me())) {
        dial(core, false);
    }
}

fn dial(core: &mut Core, manual: bool) -> u32 {
    let Some(hub) = direct::hub(core).filter(|_| direct::relay_up(core)) else { return 0 };
    let linked = direct::proved(core);
    let due =
        |id: &String| manual || !core.net.ledger.relays.values().flat_map(|r| &r.checks).any(|(at, friend, _)| friend == id && *at > core.now - DAY);
    let here = hub
        .people()
        .filter(|id| hub.person(id).is_some_and(|p| p.here) && due(id) && direct::friend(core, id) && direct::reaches(core, id))
        .take(if manual { 12 } else { 5 })
        .cloned()
        .collect::<Vec<_>>();
    let mut count = 0;
    for who in here {
        let mut open = false;
        for (id, node) in linked.keys().filter(|(id, _)| *id == who) {
            compare(core, id, node);
            open = true;
        }
        if !open {
            direct::reach(core, &who);
            count += 1;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_week_of_lists_and_a_pause() {
        let device = "34".repeat(16);
        let who = "12".repeat(16);
        let mut l = Ledger { device: device.clone(), ..Ledger::default() };
        let mut files = vec![];
        let mut i = 0;
        let events = Json::read(include_str!("../../vectors/ledger_v1.json")).unwrap();
        for row in events.list().unwrap() {
            if let Some(pause) = row.get_str("pause") {
                l.paused = l.today + DAY;
                let index = l.files().into_iter().find(|f| f.name == "ldg").unwrap();
                assert_eq!(index.value, pause);
                files.retain(|f: &Kept| f.name != "ldg");
                files.push(index);
                l = Ledger::open(&device, l.paused, &files);
                continue;
            }
            let now = number(row, "now");
            let id = format!("out{i}");
            l.log(now, if i % 2 == 1 { Logged::Held } else { Logged::Passed }, &who, &id, RELAY);
            l.log(now, Logged::Passed, &who, &id, "p2p");
            if i % 2 == 1 {
                l.log(now, Logged::Answered, &who, &id, "");
            }
            l.log(now, Logged::Came, &who, &format!("in{i}"), RELAY);
            l.log(now, Logged::Unopened, &who, "", RELAY);
            l.session(now, Session { url: "wss://example.test".into(), signed: now - 20000, heard: now, started: now - 999999 });
            assert_eq!(l.summary(&who, now).to_string(), row.get_str("sum").unwrap());
            files = l.files();
            assert_eq!(files.len(), 3);
            for f in &files {
                assert_eq!(f.value, row.get("files").unwrap().get_str(&f.name).unwrap());
            }
            i += 1;
        }
        assert_eq!(i, 10);
    }
    #[test]
    fn a_kept_ledger_problem_is_read_as_before() {
        let data = Json::read(include_str!("../../vectors/relay_handover_v1.json")).unwrap();
        for row in data.get("ledger").unwrap().list().unwrap() {
            let [before, after] = row.list().unwrap() else { panic!() };
            let record = Record::read(&json!({"w": vec![before.clone()]})).write();
            let written = record.get("w").unwrap().list().unwrap();
            assert_eq!(written.first().unwrap_or(&Json::Null), after);
        }
    }

    #[test]
    fn amounts_and_clock_limits() {
        let mut c = Core::default();
        c.now = 10 * DAY;
        let id = "12".repeat(16);
        let mut j = json!({"w":json!([0,c.now]),"s":vec![Json::Null;501],"g":Vec::<String>::new()});
        assert!(sum(&mut c, &id, "a", 1, &j).is_none());
        j = json!({"w":json!([0,c.now]),"s":Vec::<String>::new(),"g":Vec::<String>::new()});
        assert!(sum(&mut c, &id, "a", 1, &j).is_some());
        assert!(sum(&mut c, &id, "a", 1, &j).is_none());
        for i in 1..12 {
            assert!(sum(&mut c, &id, &i.to_string(), 1, &j).is_some());
        }
        assert!(sum(&mut c, &id, "z", 1, &j).is_none());
        assert!(dif(&mut c, &id, 1, &json!({"want":vec!["x";65]})).is_none());
        for _ in 0..6 {
            assert!(dif(&mut c, &id, 1, &json!({"want":vec!["x";64]})).is_some());
        }
        assert!(dif(&mut c, &id, 1, &json!({"want":vec!["x"]})).is_none());
    }
}

#[cfg(test)]
mod file_tests {
    use super::*;
    #[test]
    fn legacy_locations_and_sanitization_are_stable() {
        let host = |os| NetworkFolder { os, base: Some("/a"), local: Some("C:"), cache: None, home: Some("/user"), mode: "debug", name: "ledger" };
        assert_eq!(network_folder(host("ios")).as_deref(), Some("/a/ledger"));
        assert_eq!(network_folder(host("windows")).as_deref(), Some(r"C:\Ghost Messaging\ledger-debug"));
        assert_eq!(network_folder(host("linux")).as_deref(), Some("/user/.cache/ghost-messaging/ledger-debug"));
        assert_eq!(network_folder(NetworkFolder { cache: Some(""), ..host("linux") }), None);
        assert_eq!(network_filename(""), "_");
        assert_eq!(network_filename(".."), "_..");
        assert_eq!(network_filename("a/b 🔑"), "a_b___");
        assert_eq!(network_write_path("a", 0, 1), None);
        assert_eq!(network_write_path("a", 4, 1).as_deref(), Some("a.1.next"));
    }
}
