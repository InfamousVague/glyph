//! What the launcher is permitted to see. Only the written sheet leaves the app. Its destinations
//! are resolved afresh from the current account's current cards when a row is tapped.
use super::super::{
    layout::Layout,
    widgets::{self, Around, Call, Changed, Draft, Later, Room, Space},
};
use super::view::{cards, count, number, pair, rows, words};
use crate::json::{Json, Map};
use crate::linked::{flag, whole};
use crate::time::{DAY, MINUTE};
use crate::{calls, wire};
use std::collections::{BTreeMap, HashMap, HashSet};

const LIMIT: usize = 600_000;
wire! {
    pub struct HomeAccess {
        pub owner: Option<String>,
        pub generation: i64,
        pub locked: bool,
        pub previews: bool,
    }
    pub struct HomeSheet {
        /// Only this field is for the OS.
        pub payload: String,
        /// Private to Uplink. Never pass to the launcher, an intent or the widget cache.
        pub destinations: String,
    }
    pub struct HomeChoice {
        pub show: bool,
        pub multiple: bool,
        pub checked: Vec<String>,
    }
    pub struct HomePick {
        pub save: bool,
        pub selection: Option<String>,
    }
    pub struct HomeLocal {
        pub thread: i64,
        pub unread: bool,
        pub archived: bool,
        pub blocked: bool,
    }
}

impl HomeAccess {
    fn permits(&self) -> bool {
        !self.locked && self.previews
    }
}

fn current(payload: &str, now: i64) -> Option<Json> {
    if payload.encode_utf16().take(LIMIT + 1).count() > LIMIT {
        return None;
    }
    let snapshot = Json::read(payload)?;
    let stamp = whole(snapshot.get("generatedAt"))?;
    (0..DAY).contains(&now.saturating_sub(stamp)).then_some(snapshot)
}

/// Keep the already admitted set of rows. The phone can refresh their unread counts, never add a new conversation.
fn local(sheet: &mut Map, live: Vec<HomeLocal>) {
    if live.is_empty() {
        return;
    }
    let live: HashMap<_, _> = live.into_iter().map(|item| (item.thread, item.unread && !item.archived && !item.blocked)).collect();
    let mut deltas = HashMap::<String, i64>::new();
    if let Some(tracked) = sheet.get("localUnread").and_then(Json::list) {
        for it in tracked {
            if let Some(unread) = whole(it.get("thread")).and_then(|t| live.get(&t)) {
                let delta = deltas.entry(words(it, "name")).or_default();
                *delta = delta.saturating_add(i64::from(*unread).saturating_sub(number(it, "count")));
            }
        }
    }
    for (key, group) in &mut sheet.0 {
        let Json::List(all) = group else { continue };
        for one in all {
            let Json::Map(it) = one else { continue };
            match key.as_str() {
                "chats" | "people" => {
                    if whole(it.get("thread")).and_then(|t| live.get(&t)) == Some(&false) {
                        it.remove("count");
                    }
                }
                "unread" => {
                    let delta = it.get("name").and_then(Json::str).and_then(|name| deltas.get(name)).copied().unwrap_or_default();
                    it.set("count", whole(it.get("count")).unwrap_or_default().saturating_add(delta).max(0));
                }
                _ => break,
            }
        }
    }
}

fn select(snapshot: &Json, kind: &str, selected: Option<&str>, now: i64) -> Vec<Json> {
    let rows: Vec<_> = rows(snapshot, kind)
        .iter()
        .filter(|it| {
            it.map().is_some()
                && match kind {
                    "next" => number(it, "at") > now,
                    "lounge" => number(it, "count") > 0 && now.saturating_sub(number(snapshot, "generatedAt")) < 30 * MINUTE,
                    _ => true,
                }
        })
        .cloned()
        .collect();
    let Some(selection) = selected.filter(|s| !s.is_empty()) else { return rows };
    let tap = |row: &Json, chosen: &str| row.get_str("tap").unwrap_or("dashboard") == chosen;
    if kind != "networks" {
        return rows.into_iter().filter(|it| tap(it, selection)).collect();
    }
    let mut used = HashSet::new();
    let mut chosen: Vec<_> = selection
        .split(',')
        .filter_map(|token| rows.iter().position(|it| tap(it, token)))
        .filter(|i| used.insert(*i))
        .map(|i| rows[i].clone())
        .collect();
    chosen.extend(rows.into_iter().enumerate().filter(|(i, _)| !used.contains(i)).map(|(_, row)| row));
    chosen
}

fn sheet(owner: Option<&str>, now: i64, data: &Json, installed: Vec<String>) -> Option<HomeSheet> {
    let kinds = installed.into_iter().collect();
    let day = cards(rows(data, "day"));
    let quiet = cards(rows(data, "quiet"));
    let layout = data.get_str("layout").and_then(Layout::read);
    let offsets: BTreeMap<_, _> = rows(data, "offsets").iter().map(|p| (number(p, "at"), number(p, "offset").clamp(-DAY, DAY))).collect();
    let here = |at| offsets.range(..=at).next_back().map(|(_, offset)| *offset).unwrap_or_default();
    let around = Around {
        owner,
        now,
        here: &here,
        layout: layout.as_ref(),
        day: &day,
        quiet: &quiet,
        said: data.get("said").unwrap_or(&Json::Null).members().iter().filter_map(|(k, v)| Some((k.clone(), v.str()?.into()))).collect(),
        drafts: rows(data, "drafts")
            .iter()
            .map(|it| Draft {
                source: words(it, "source"),
                space: it.get_text("space"),
                text: words(it, "text"),
                copy: it.get("copy").and_then(pair),
            })
            .collect(),
        rooms: rows(data, "rooms")
            .iter()
            .map(|it| Room {
                id: words(it, "id"),
                name: words(it, "name"),
                people: rows(it, "people").iter().filter_map(Json::str).map(String::from).collect(),
            })
            .collect(),
        spaces: rows(data, "spaces")
            .iter()
            .map(|it| Space {
                room: words(it, "room"),
                name: words(it, "name"),
                unread: count(it, "unread"),
                source: words(it, "source"),
                place: words(it, "place"),
            })
            .collect(),
        later: rows(data, "later")
            .iter()
            .map(|it| Later { id: words(it, "id"), who: words(it, "who"), text: words(it, "text"), at: number(it, "at") })
            .collect(),
        follow_ups: rows(data, "followUps").iter().map(|it| (words(it, "chat"), words(it, "id"), number(it, "at"))).collect(),
        changed: rows(data, "changed")
            .iter()
            .filter_map(|it| {
                Some(Changed {
                    topic: words(it, "topic"),
                    version: words(it, "version"),
                    before: pair(it.get("before")?)?,
                    after: pair(it.get("after")?)?,
                })
            })
            .collect(),
        calls: rows(data, "calls")
            .iter()
            .map(|it| Call {
                id: words(it, "id"),
                name: words(it, "name"),
                at: number(it, "at"),
                seconds: number(it, "seconds").clamp(0, 31_536_000),
                mark: whole(it.get("mark")),
                lines: rows(it, "lines").iter().map(|l| (number(l, "start"), number(l, "end"), words(l, "who"), words(l, "text"))).collect(),
            })
            .collect(),
        networks: rows(data, "networks").iter().filter_map(pair).collect(),
        words: (data.get_str("scheduled").unwrap_or_default(), data.get_str("missing").unwrap_or_default()),
    };
    let sheet = widgets::sheet(&around, &kinds);
    if sheet.is.0.is_empty() {
        return None;
    }
    let payload = sheet.written(now);
    if payload.encode_utf16().count() > LIMIT {
        return None;
    }
    let destinations = Json::Map(Map(sheet.opens.into_iter().collect())).to_string();
    Some(HomeSheet { payload, destinations })
}

calls! {
    now {
        /// Recheck the generation and access after collection, immediately before publishing or following a tap.
        pub fn home_current(start: HomeAccess, now: HomeAccess) -> bool {
            start == now && now.permits()
        }
        /// Reject an old, future, unreadable or oversized cached snapshot before it is handed to the OS.
        pub fn home_valid(payload: &str, now: i64, permitted: bool, installed: bool) -> bool {
            permitted && installed && current(payload, now).is_some()
        }
        /// A provider lookup can only affect one of these widgets, and only a fresh, admitted row.
        pub fn home_local_limit(payload: &str, installed: Vec<&str>, permitted: bool, now: i64) -> Option<i32> {
            if !permitted || !installed.iter().any(|kind| matches!(*kind, "unread" | "chats" | "people")) { return None; }
            let snapshot = current(payload, now)?;
            let tracked = rows(&snapshot, "localUnread").iter().any(|it| it.map().is_some());
            let threads = ["chats", "people"].iter().any(|kind| rows(&snapshot, kind).iter().any(|it| it.get("thread").is_some()));
            (tracked || threads).then_some(80)
        }
        /// The launcher cannot prompt for unlock. Even during the grace period, finish without showing choices.
        pub fn home_choice(kind: &str, pin: bool, previews: bool, selection: &str) -> Option<HomeChoice> {
            if !matches!(kind, "space" | "map" | "networks" | "lounge") { return None; }
            let show = !pin && previews;
            let checked = selection.split(',').filter(|s| show && !s.is_empty()).map(String::from).collect();
            Some(HomeChoice { show, multiple: kind == "networks", checked })
        }
        /// A network tap toggles a token. The first row confirms that order or restores automatic selection.
        pub fn home_pick(kind: &str, selection: &str, token: Option<&str>) -> Option<HomePick> {
            let menu = home_choice(kind, false, true, selection)?;
            if !menu.multiple { return Some(HomePick { save: true, selection: token.map(String::from) }); }
            let mut checked = menu.checked;
            if let Some(token) = token {
                if let Some(i) = checked.iter().position(|it| it == token) {
                    checked.remove(i);
                } else {
                    checked.push(token.into());
                }
            }
            Some(HomePick { save: token.is_none(), selection: Some(checked.join(",")) })
        }
        /// An OS refresh while the app is stopped. Only the phone's local unread counts may be updated.
        pub fn home_refresh(payload: &str, now: i64, permitted: bool, live: Vec<HomeLocal>) -> Option<String> {
            if !permitted {
                return None;
            }
            let mut snapshot = current(payload, now)?.into_map();
            local(&mut snapshot, live);
            Some(Json::Map(snapshot).to_string())
        }
        /// Select a saved destination by its identity, never by its former position.
        pub fn home_rows(payload: &str, kind: &str, selected: Option<&str>, now: i64, permitted: bool) -> String {
            if !permitted || kind == "localUnread" {
                return "[]".into();
            }
            let Some(snapshot) = current(payload, now) else { return "[]".into() };
            Json::List(select(&snapshot, kind, selected, now)).to_string()
        }
        /// The destination, if it is still available to this account.
        pub fn home_open(start: HomeAccess, now: HomeAccess, destinations: &str, tap: &str) -> Option<String> {
            if !home_current(start, now) {
                return None;
            }
            Some(Json::read(destinations)?.get(tap)?.to_string())
        }
    }
    aside {
        /// Make one snapshot for every installed widget. Clear the launcher when no sheet is returned.
        pub fn home_widgets(access: HomeAccess, installed: Vec<String>, data: &str, now: i64) -> Option<HomeSheet> {
            if !access.permits() || installed.is_empty() {
                return None;
            }
            let data = Json::read(data)?;
            if data.get_text("owner") != access.owner || flag(data.get("reading")) {
                return None;
            }
            sheet(access.owner.as_deref(), now.max(0), &data, installed)
        }
    }
}
