//! Joining the phone's rows with its local marks and the rows of the Google bridge.
//! Pages give positions back. Contact photos, the message bodies and attachments stay on the phone.
use crate::helpers::google::{business::gm_group_name, threads::gm_placeholder};
use crate::json::Json;
use crate::text::units;
use crate::time::MINUTE;
use crate::{calls, wire};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

wire! {
    pub struct SmsHeadHints {
        pub peer: Option<String>,
        pub hear: bool,
        pub name: Option<String>,
    }
    /// One row from the provider or the Google bridge, newest first.
    pub struct SmsHead {
        pub thread: i64,
        pub date: i64,
        pub unread: bool,
    }
    pub struct SmsTime {
        pub thread: i64,
        pub at: i64,
    }
    pub struct SmsChat {
        pub provider: Option<u32>,
        /// The bridge supplies the snippet only if it is newer than the provider row.
        pub bridge: Option<u32>,
        pub unread: bool,
    }
    pub struct SmsRow {
        pub kind: String,
        pub id: i64,
        pub date: i64,
        pub outgoing: bool,
        pub read: bool,
    }
    pub struct SmsPage {
        pub positions: Vec<SmsPosition>,
        pub unread: i32,
    }
    pub struct SmsPosition {
        pub row: u32,
        pub original: Option<u32>,
    }
    /// The two preferences that follow deletions on this phone.
    pub struct SmsHidden {
        pub threads: String,
        pub messages: Vec<String>,
        pub changed: bool,
    }
}

calls! {
    now {
        /// Phone preferences use string forms of signed thread ids, including bridge-only rows.
        pub fn sms_thread_times(kept: &str) -> Vec<SmsTime> {
            let Some(Json::Map(map)) = Json::read(kept) else { return vec![] };
            let mut times = vec![];
            for (key, value) in map.0 {
                let Ok(thread) = key.parse() else { continue };
                let Some(at) = value.whole().or_else(|| value.str()?.parse().ok()) else { return vec![] };
                times.push(SmsTime { thread, at });
            }
            times
        }
        pub fn sms_thread_stamp(kept: &str, thread: i64, now: i64) -> String {
            let mut map = Json::read(kept).unwrap_or_default().into_map();
            map.set(&thread.to_string(), now);
            Json::Map(map).to_string()
        }
        /// Discard marks of threads that were joined. Only a newly created thread inherits a deletion time.
        pub fn sms_join_hidden(kept: &str, from: Vec<i64>, to: i64, fresh: bool) -> Option<String> {
            let from: HashSet<_> = from.into_iter().collect();
            let times = sms_thread_times(kept);
            let newest = times.iter().filter(|t| from.contains(&t.thread)).map(|t| t.at).max()?;
            let mut map = crate::json::Map::default();
            for it in &times {
                if !from.contains(&it.thread) { map.set(&it.thread.to_string(), it.at); }
            }
            if fresh {
                let previous = times.iter().find(|t| t.thread == to).map_or(0, |t| t.at);
                map.set(&to.to_string(), newest.max(previous));
            }
            Some(Json::Map(map).to_string())
        }
        pub fn sms_thread_extra(pinned: bool, muted: bool, archived: bool, unread: bool, remaining: i32) -> bool {
            pinned || remaining > 0 && unread && !muted && !archived
        }
        pub fn sms_thread_unread_limit() -> i32 { 20 }
        pub fn sms_thread_back(thread: i64, archived: bool) -> bool { thread != -1 && archived }
        pub fn sms_stale_age() -> i64 { 15 * MINUTE }
        /// The phone reads an encryption/contact record only for a single non-group recipient.
        pub fn sms_head_hints(
            addresses: Vec<&str>, group: Option<&str>, title: Option<&str>, heard: bool, named: bool,
        ) -> SmsHeadHints {
            let peer = match addresses.as_slice() {
                [one] if group.is_none() => Some((*one).into()),
                _ => None,
            };
            let name = group.filter(|s| !s.chars().all(super::local::android_space)).or(title).map(String::from).or_else(|| {
                (group.is_none() && addresses.iter().any(|s| gm_placeholder(s))).then(|| gm_group_name(addresses[0]))
            });
            SmsHeadHints { hear: heard && peer.is_some() && !named, peer, name }
        }
        /// Prefer the phone's contacts over a business name. Keep visible spacing on either.
        pub fn sms_phone_label(address: &str, name: Option<&str>, business: Option<&str>) -> String {
            let visible = |s: &&str| !s.chars().all(super::local::android_space);
            super::channel::sms_label(address, name.filter(visible), business.filter(visible))
        }
        /// Only ask the OS to compare phone numbers if the ten-digit suffix didn't settle the match.
        pub fn sms_phone_match(first: &str, second: &str, ignoring_case: bool) -> Option<bool> {
            if first.contains('@') || second.contains('@') { return Some(ignoring_case); }
            let digits = |s: &str| s.chars().rev().filter(|c| super::phone::digit(*c).is_some()).take(10).collect::<String>();
            let (a, b) = (digits(first), digits(second));
            if a.is_empty() || b.is_empty() { return Some(first == second); }
            (a == b).then_some(true)
        }
        /// The provider rows to fetch in addition to this page for conversations that have moved up.
        pub fn sms_missing(bridged: Vec<SmsTime>, have: Vec<String>, lower: Option<i64>, upper: Option<i64>) -> Vec<String> {
            let have: HashSet<_> = have.iter().filter_map(|it| it.parse::<i64>().ok()).collect();
            bridged.into_iter().filter(|it| !have.contains(&it.thread) && on_page(it.at, lower, upper)).map(|it| it.thread.to_string()).collect()
        }
        /// Combines the two sources by thread. Read and deletion times belong to the phone alone.
        pub fn sms_chats(
            provider: Vec<SmsHead>,
            bridged: Vec<SmsHead>,
            hidden: Vec<SmsTime>,
            read: Vec<SmsTime>,
            lower: Option<i64>,
            upper: Option<i64>,
            only: Option<Vec<String>>,
        ) -> Vec<SmsChat> {
            let only = only.map(|all| all.into_iter().filter_map(|it| it.parse::<i64>().ok()).collect::<HashSet<_>>());
            let times = |all: Vec<SmsTime>| all.into_iter().map(|one| (one.thread, one.at)).collect::<HashMap<_, _>>();
            let (read, hidden) = (times(read), times(hidden));
            let include =
                |head: &SmsHead| only.as_ref().is_none_or(|ids| ids.contains(&head.thread)) && hidden.get(&head.thread).is_none_or(|at| head.date > *at);
            let mut out = Vec::new();
            let mut at = HashMap::new();
            for (i, head) in provider.iter().enumerate() {
                if !include(head) || at.contains_key(&head.thread) {
                    continue;
                }
                at.insert(head.thread, out.len());
                out.push((head.thread, head.date, SmsChat { provider: Some(i as u32), bridge: None, unread: head.unread }));
            }
            let mut added = false;
            for (i, head) in bridged.iter().enumerate() {
                if !include(head) {
                    continue;
                }
                if let Some(&index) = at.get(&head.thread) {
                    let (_, date, chat) = &mut out[index];
                    chat.unread |= head.unread;
                    if head.date > *date {
                        *date = head.date;
                        chat.bridge = Some(i as u32);
                        added = true;
                    }
                } else if on_page(head.date, lower, upper) {
                    at.insert(head.thread, out.len());
                    out.push((head.thread, head.date, SmsChat { provider: None, bridge: Some(i as u32), unread: head.unread }));
                    added = true;
                }
            }
            if added {
                out.sort_by_key(|it| Reverse(it.1));
            }
            out.into_iter()
                .map(|(thread, date, mut chat)| {
                    if read.get(&thread).is_some_and(|at| date <= *at) {
                        chat.unread = false;
                    }
                    chat
                })
                .collect()
        }
        /// The page to show and the count from the same rows. Equal dates retain source order.
        pub fn sms_page(rows: Vec<SmsRow>, hidden: Vec<&str>, originals: Vec<&str>, limit: i32) -> SmsPage {
            let hidden: HashSet<_> = hidden.into_iter().collect();
            let originals: HashMap<_, _> = originals.into_iter().enumerate().map(|(i, name)| (name, i as u32)).collect();
            let mut positions: Vec<_> = rows
                .iter()
                .enumerate()
                .filter_map(|(i, row)| {
                    let key = format!("{}:{}", row.kind, row.id);
                    (!hidden.contains(key.as_str())).then(|| SmsPosition { row: i as u32, original: originals.get(key.as_str()).copied() })
                })
                .collect();
            positions.sort_by_key(|it| Reverse(rows[it.row as usize].date));
            positions.truncate(limit.max(0) as usize);
            let unread = positions
                .iter()
                .filter(|it| {
                    let row = &rows[it.row as usize];
                    !row.read && !row.outgoing
                })
                .count() as i32;
            SmsPage { positions, unread }
        }
        /// How the provider box, delivery status and the phone's own receipt appear together.
        pub fn sms_row_state(picture: bool, box_id: i32, status: i32, kind: i32, receipt: Option<&str>) -> String {
            match box_id {
                _ if picture && kind == 0x82 => {
                    if status == 129 {
                        "downloading"
                    } else {
                        "pending_download"
                    }
                }
                1 => "received",
                4 => "sending",
                6 if !picture => "sending",
                5 => "failed",
                _ if picture => receipt.unwrap_or("sent"),
                _ if status == 0 => "delivered",
                _ => "sent",
            }
            .into()
        }
        /// An incoming report can advance the delivery state but never undo a read.
        pub fn sms_receipt(kind: i32, status: Option<u8>, read_status: Option<u8>, current: Option<&str>) -> Option<String> {
            match kind {
                0x88 if read_status.is_none_or(|it| it == 0x80) => Some("read".into()),
                0x86 if status == Some(0x81) && current != Some("read") => Some("delivered".into()),
                _ => None,
            }
        }
        /// Incorporates this phone's own hidden rows from a copy of the account.
        pub fn sms_hide(kept: &str, messages: Vec<String>, threads: Vec<SmsTime>, more: Vec<String>) -> SmsHidden {
            let mut all = Json::read(kept).unwrap_or_default().into_map();
            let mut changed = false;
            for one in threads {
                let id = one.thread.to_string();
                if all.get(&id).and_then(Json::int).unwrap_or_default() < one.at {
                    all.set(&id, one.at);
                    changed = true;
                }
            }
            let mut seen = HashSet::new();
            let mut messages = messages;
            seen.extend(messages.iter().cloned());
            for id in more {
                if seen.insert(id.clone()) {
                    messages.push(id);
                    changed = true;
                }
            }
            SmsHidden { threads: Json::Map(all).to_string(), messages, changed }
        }
        /// A name for a conversation, or none to go back to its people.
        pub fn sms_name(value: &str) -> Option<String> {
            let name = units::cut(value.trim(), 60);
            (!name.is_empty()).then(|| name.to_string())
        }
        /// What is remembered of rows sent over the app's routes, including the one just written.
        pub fn sms_mark_row(kept: &str, id: i64) -> String {
            let mut newest: Vec<_> = kept.rsplit(',').filter(|s| !s.is_empty()).take(3999).collect();
            newest.reverse();
            let id = id.to_string();
            newest.push(&id);
            newest.join(",")
        }
    }
}

fn on_page(time: i64, lower: Option<i64>, upper: Option<i64>) -> bool {
    lower.is_none_or(|from| time >= from) && upper.is_none_or(|until| time < until)
}
