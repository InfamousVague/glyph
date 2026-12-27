//! The lists Uplink itself keeps of a network's chats: archived, deleted, blocked, pinned, and the messages deleted in
//! one chat. Each is one text among the app's choices, which the person's other devices read too, so its form and its
//! name stay as they are.
use super::{LinkedService, said};
use crate::json::{Json, Map};
use std::collections::HashSet;

/// What stands between the things in a list.
const GAP: char = '\u{1f}';

/// What is in a list, in the order it was put there.
pub fn listed(kept: &str) -> Vec<&str> {
    let mut seen = HashSet::new();
    kept.split(GAP).filter(|it| !it.is_empty() && seen.insert(*it)).collect()
}

/// The list with one thing in it, or without it.
pub fn list_with(kept: &str, item: &str, is_in: bool) -> String {
    let mut all = listed(kept);
    if !is_in {
        all.retain(|it| *it != item);
    } else if !item.is_empty() && !item.contains(GAP) && !all.contains(&item) {
        all.push(item);
    }
    joined(&all)
}

pub(super) fn joined(all: &[impl AsRef<str>]) -> String {
    all.iter().map(AsRef::as_ref).collect::<Vec<_>>().join("\u{1f}")
}

/// Who is blocked, by the chat with them. It is kept in three texts: who (the list "blocked"), what they are called
/// ("blocked_names"), and whom the network itself was seen to have blocked ("blocked_seen", this device's own).
pub struct Blocked {
    who: Vec<String>,
    names: Map,
    seen: Vec<String>,
}

impl Blocked {
    pub fn read(who: &str, names: &str, seen: &str) -> Self {
        let all = |kept| listed(kept).into_iter().map(Into::into).collect();
        let names = if let Some(Json::Map(names)) = Json::read(names) { names.0 } else { Vec::new() };
        let names = names.into_iter().map(|(chat, name)| (chat, said(&name).into())).collect();
        Self { who: all(who), names: Map(names), seen: all(seen) }
    }
    /// The three texts again.
    pub fn texts(&self) -> [String; 3] {
        [joined(&self.who), Json::Map(self.names.clone()).to_string(), joined(&self.seen)]
    }

    pub fn has(&self, chat: &str) -> bool {
        self.who.iter().any(|it| it == chat)
    }
    pub fn block(&mut self, chat: &str, name: &str) {
        if chat.is_empty() || chat.contains(GAP) {
            return;
        }
        if !name.is_empty() {
            self.names.set(chat, name);
        }
        if !self.has(chat) {
            self.who.push(chat.into());
        }
    }
    pub fn unblock(&mut self, chat: &str) {
        self.names.remove(chat);
        self.who.retain(|it| it != chat);
    }

    /// Whom the network has blocked now, and whether that is everyone. Who isn't among them is unblocked only where this
    /// device saw the network have them before: one that has just signed in may be told of nobody yet, and the list is
    /// the person's on all their devices.
    pub fn take(&mut self, there: &[(String, String)], is_whole: bool) {
        if is_whole {
            let still: HashSet<_> = there.iter().map(|it| &it.0).collect();
            let gone: Vec<_> = self.who.iter().filter(|it| !still.contains(it) && self.seen.contains(it)).cloned().collect();
            gone.iter().for_each(|it| self.unblock(it));
            self.seen.clear();
        }
        for (chat, name) in there {
            if chat.is_empty() || chat.contains(GAP) {
                continue;
            }
            self.block(chat, name);
            if !self.seen.contains(chat) {
                self.seen.push(chat.clone());
            }
        }
    }

    /// Everyone who is blocked, with what they are called, by name.
    pub fn people(&self) -> Vec<(String, String)> {
        let name = |chat: &String| self.names.get(chat).map_or(chat.clone(), said);
        let mut all: Vec<_> = self.who.iter().map(|chat| (chat.clone(), name(chat))).collect();
        all.sort_by_key(|it| it.1.to_lowercase());
        all
    }
}

use crate::text::units;
use crate::{calls, names, wire};

names! {
    pub enum ListWriteMode { Background, Inline, Stop }
}

wire! {
    pub struct BlockedPerson {
        pub chat: String,
        pub name: String,
    }
    /// Only the first two choices are shared. The last belongs to this device.
    pub struct LinkedBlocks {
        pub who: String,
        pub names: String,
        pub seen: String,
    }
    pub struct LinkedListWrite {
        pub key: String,
        pub value: String,
        pub local: bool,
        pub redraw: bool,
    }
    pub struct DirectChat {
        pub team: Option<String>,
        pub who: String,
        pub chat: Option<String>,
    }
    pub struct RosterTeam {
        pub id: String,
        pub me: Option<String>,
    }
    pub struct RosterAsk {
        pub op: String,
        pub team: Option<String>,
        pub teams: Vec<String>,
        pub wait: Option<u32>,
    }
    pub struct FoundContact {
        pub id: String,
        pub name: String,
        pub handle: Option<String>,
        pub number: Option<String>,
    }
}

impl LinkedBlocks {
    fn read(&self) -> Blocked {
        Blocked::read(&self.who, &self.names, &self.seen)
    }
}

impl Blocked {
    fn kept(&self) -> LinkedBlocks {
        let [who, names, seen] = self.texts();
        LinkedBlocks { who, names, seen }
    }
}

pub(crate) fn linked_list_key(network: &str, what: &str) -> String {
    format!("inbox_{network}_{what}")
}

/// A directory search is never added to the account's own contacts.
pub(super) fn linked_directory(rows: &str, me: Option<&str>, hidden: Vec<&str>) -> Vec<FoundContact> {
    let mut found: Vec<FoundContact> = Vec::new();
    let hidden: HashSet<_> = hidden.into_iter().collect();
    let Some(Json::List(rows)) = Json::read(rows) else { return found };
    for row in rows {
        if super::flag(row.get("bot")) {
            continue;
        }
        let text = |key: &str| units::trim(&super::word(row.get(key))).to_owned();
        let id = text("id");
        if id.is_empty() || Some(id.as_str()) == me || hidden.contains(id.as_str()) {
            continue;
        }
        let handle = text("handle");
        let handle = handle.strip_prefix('@').unwrap_or(&handle);
        let handle = (!handle.is_empty()).then(|| format!("@{handle}"));
        let number = Some(text("number")).filter(|it| !it.is_empty());
        let name = Some(text("name")).filter(|it| !it.is_empty()).or_else(|| handle.clone()).or_else(|| number.clone()).unwrap_or_else(|| id.clone());
        let it = FoundContact { id, name, handle, number };
        if let Some(old) = found.iter_mut().find(|old| old.id == it.id) {
            *old = it;
        } else {
            found.push(it);
            if found.len() == 50 {
                break;
            }
        }
    }
    found
}

calls! {
    now {
        /// A burst of list writes is coalesced, but a continuous stream cannot defer it indefinitely.
        pub fn linked_write_after(elapsed: i64, wait: Option<i64>, most: Option<i64>) -> i64 {
            most.unwrap_or(10_000_000).saturating_sub(elapsed).min(wait.unwrap_or(2_000_000)).max(0)
        }
        /// Count UTF-16 units as the old writer did, even where chunks split a UTF-8 sequence.
        pub fn linked_write_units(chunk: &[u8]) -> u32 {
            chunk.iter().map(|&b| match b { 0x80..=0xbf => 0, 0xf0.. => 2, _ => 1 }).sum()
        }
        /// The same directory lets the host replace the destination atomically.
        pub fn linked_write_beside(path: &str, now: i64) -> String {
            format!("{path}.{now}.tmp")
        }
        pub fn linked_write_mode(failures: u32) -> ListWriteMode {
            match failures { 0 => ListWriteMode::Background, 1 => ListWriteMode::Inline, _ => ListWriteMode::Stop }
        }

        /// All chats hidden from the main list. Archived chats can still be found in the directory.
        pub fn linked_excluded(archived: &str, deleted: &str, blocked: &str, held: Vec<String>) -> Vec<String> {
            let mut ids = held;
            for list in [archived, deleted, blocked] {
                ids.extend(listed(list).into_iter().map(String::from));
            }
            ids
        }
        /// A list, in the order the person put things there.
        /// Use the same id selection for the archived page, shown chats, and deleted messages.
        pub fn linked_list_indices(ids: Vec<&str>, chosen: Vec<&str>, only: bool) -> Vec<u32> {
            let chosen: HashSet<_> = chosen.into_iter().collect();
            ids.into_iter().enumerate().filter(|(_, id)| chosen.contains(id) == only).map(|(i, _)| i as u32).collect()
        }
        /// Only the network's last report stays local. Names and blocked ids go to the other devices.
        pub fn linked_block_writes(network: &str, old: LinkedBlocks, next: LinkedBlocks, remote: bool) -> Vec<LinkedListWrite> {
            let mut writes = vec![];
            let mut put = |what, value, local, redraw| writes.push(LinkedListWrite { key: linked_list_key(network, what), value, local, redraw });
            if next.names != old.names { put("blocked_names", next.names, false, false); }
            if next.who != old.who { put("blocked", next.who, false, true); }
            if remote { put("blocked_seen", next.seen, true, false); }
            writes
        }
        pub fn linked_list(kept: &str) -> Vec<String> {
            listed(kept).into_iter().map(String::from).collect()
        }
        pub fn linked_list_set(kept: &str, item: &str, on: bool) -> String {
            list_with(kept, item, on)
        }
        pub fn linked_blocked_people(kept: LinkedBlocks) -> Vec<BlockedPerson> {
            kept.read().people().into_iter().map(|(chat, name)| BlockedPerson { chat, name }).collect()
        }
        /// A change made on this device.
        pub fn linked_keep_block(kept: LinkedBlocks, person: BlockedPerson, on: bool) -> LinkedBlocks {
            let mut it = kept.read();
            if on {
                it.block(&person.chat, &person.name);
            } else {
                it.unblock(&person.chat);
            }
            it.kept()
        }
        /// A service may have sent just one page.
        pub fn linked_take_blocks(kept: LinkedBlocks, people: Vec<BlockedPerson>, whole: bool) -> LinkedBlocks {
            let mut it = kept.read();
            let people = people.into_iter().map(|p| (p.chat, p.name)).collect::<Vec<_>>();
            it.take(&people, whole);
            it.kept()
        }
        /// Workspaces switched off or hidden, kept separately.
        pub fn linked_workspaces_in(kept: &str) -> Vec<String> {
            kept.split(',').map(units::trim).filter(|it| !it.is_empty()).map(String::from).collect()
        }
        pub fn linked_workspace_set(kept: &str, id: &str, on: bool) -> Option<String> {
            let mut all = linked_workspaces_in(kept);
            if id.is_empty() || id.contains(',') || all.iter().any(|it| it == id) == on {
                return None;
            }
            if on {
                all.push(id.into());
            } else {
                all.retain(|it| it != id);
            }
            all.sort_by(|a,b| units::order(a,b));
            all.dedup();
            Some(all.join(","))
        }
        /// A direct message on Slack is local to its workspace. Discord has one per person.
        /// A hidden conversation wins even if an older route is still in the directory.
        pub fn linked_directs(slack: bool, teams: Vec<RosterTeam>, chats: Vec<DirectChat>, hidden: Vec<String>, me: Option<&str>) -> Vec<DirectChat> {
            let hidden: HashSet<_> = hidden.into_iter().collect();
            let teams: std::collections::HashMap<_, _> = teams.into_iter().map(|t| (t.id,t.me)).collect();
            let mut seen = std::collections::HashMap::new();
            let mut routes: Vec<DirectChat> = vec![];
            for mut row in chats {
                if !slack || teams.is_empty() {
                    row.team = None;
                }
                if Some(row.who.as_str()) == me || row.team.as_ref().is_some_and(|id| {
                    teams.get(id).is_none_or(|it| it.as_ref() == Some(&row.who))
                }) {
                    continue;
                }
                if hidden.contains(&row.who) || row.chat.as_ref().is_some_and(|id| hidden.contains(id)) {
                    row.chat = None;
                }
                let at = *seen.entry((row.team.clone(), row.who.clone())).or_insert(routes.len());
                if at == routes.len() {
                    routes.push(row);
                } else if row.chat.is_none() {
                    routes[at].chat = None;
                }
            }
            routes
        }
        /// Typing never sends a directory lookup to a service. A helper can search the rosters it already holds.
        pub fn linked_rosters(network: Option<LinkedService>, teams: Vec<String>, query: &str) -> Vec<RosterAsk> {
            use LinkedService::*;
            if matches!(units::trim(query), "" | "@") {
                return vec![];
            }
            match network {
                Some(Discord) => vec![RosterAsk { op: "contacts".into(), team: None, teams, wait: None }],
                Some(Slack) if teams.is_empty() => vec![RosterAsk { op: "people".into(), team: None, teams, wait: None }],
                Some(Slack) => teams.into_iter().map(|id| RosterAsk {
                    op: "people".into(), team: Some(id), teams: vec![], wait: Some(6000),
                }).collect(),
                _ => vec![],
            }
        }
        pub fn linked_lookup_number(query: &str) -> Option<String> {
            crate::helpers::phone::phone_number(query)
        }
        pub fn linked_matches(name: &str, handle: Option<&str>, number: Option<&str>, query: &str) -> bool {
            let q = units::trim(query).to_lowercase();
            if q.is_empty() { return false; }
            let bare = q.strip_prefix('@').unwrap_or(&q);
            if name.to_lowercase().contains(&q) || (!bare.is_empty() && handle.is_some_and(|h| h.to_lowercase().contains(bare))) {
                return true;
            }
            let digits = |s: &str| s.chars().filter(char::is_ascii_digit).collect::<String>();
            let key = digits(&q);
            key.len() >= 3 && number.is_some_and(|it| digits(it).contains(&key))
        }
        pub fn linked_can_edit(workspaces: bool, mine: bool, id: &str) -> bool {
            workspaces && mine && super::start::known(id)
        }
        pub fn linked_accepts_lookup(query: &str) -> bool {
            (2..=100).contains(&units::length(units::trim(query)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_chats_belong_to_one_workspace_and_local_lookups_stay_local() {
        use super::super::LinkedService::*;
        let teams = || ["a", "b"].map(|id| RosterTeam { id: id.into(), me: Some("myself".into()) }).to_vec();
        let chats = || {
            [("a", "one"), ("b", "two"), ("a", "gone"), ("old", "stale")]
                .map(|(team, chat)| DirectChat { team: Some(team.into()), chat: Some(chat.into()), who: "her".into() })
                .to_vec()
        };
        let direct = linked_directs(true, teams(), chats(), vec!["gone".into()], None);
        assert_eq!(direct.len(), 2);
        assert_eq!(direct[0].chat, None);
        assert_eq!(direct[1].chat.as_deref(), Some("two"));
        assert!(linked_directs(false, teams(), chats(), vec![], Some("her")).is_empty());
        let ids = || vec!["a".into(), "b".into()];
        assert_eq!(linked_rosters(Some(Slack), ids(), "Ma")[1].wait, Some(6000));
        assert_eq!(linked_rosters(Some(Discord), ids(), "Ma")[0].teams, ids());
        assert!(linked_rosters(Some(Twitter), ids(), "Ma").is_empty());
        assert!(linked_matches("A", Some("@maya"), None, " @Ma "));
        assert!(!linked_matches("A", None, Some("+1 234"), "23"));
        assert!(linked_matches("A", None, Some("+1 234"), "2-34"));
    }

    #[test]
    fn a_partial_list_or_a_second_device_keeps_the_others() {
        let kept = LinkedBlocks { who: "one\u{1f}two".into(), names: "{}".into(), seen: "two".into() };
        let kept = linked_take_blocks(kept, vec![], false);
        assert_eq!(kept.who, "one\u{1f}two");
        let kept = linked_take_blocks(kept, vec![], true);
        assert_eq!(kept.who, "one");
        assert!(kept.seen.is_empty());
    }

    #[test]
    fn directory_excludes_hidden_and_self_and_keeps_the_last_name_in_place() {
        let rows = r#"[{"id":"me"},{"id":"b","bot":true},{"id":"c"},{"id":"a"},{"id":"d","number":" +44 "},{"id":"a","handle":"@first"}]"#;
        let got = linked_directory(rows, Some("me"), vec!["c"]);
        assert_eq!(got.iter().map(|it| it.name.as_str()).collect::<Vec<_>>(), ["@first", "+44"]);
        assert!(linked_accepts_lookup(" 🪴 "));
        assert!(!linked_accepts_lookup(&"x".repeat(101)));
        assert_eq!(linked_workspace_set("z, a", "b", true).as_deref(), Some("a,b,z"));
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;

    #[test]
    fn repeated_writes_are_bounded_and_multibyte_chunks_keep_the_old_count() {
        assert_eq!(linked_write_after(0, None, None), 2_000_000);
        assert_eq!(linked_write_after(240_000, Some(100_000), Some(250_000)), 10_000);
        assert_eq!(linked_write_after(260_000, Some(100_000), Some(250_000)), 0);
        let bytes = "é🔑".as_bytes();
        assert_eq!(linked_write_units(&bytes[..3]) + linked_write_units(&bytes[3..]), 3);
        assert_eq!(linked_write_beside("/a/b", 2), "/a/b.2.tmp");
        assert_eq!(linked_write_mode(0), ListWriteMode::Background);
        assert_eq!(linked_write_mode(1), ListWriteMode::Inline);
        assert_eq!(linked_write_mode(2), ListWriteMode::Stop);
    }

    #[test]
    fn old_block_keys_and_list_membership_are_unchanged() {
        let ids = vec!["three", "one", "two"];
        assert_eq!(linked_list_indices(ids.clone(), vec!["one"], true), [1]);
        assert_eq!(linked_list_indices(ids, vec!["one"], false), [0, 2]);
        let old = LinkedBlocks { who: "one".into(), names: "".into(), seen: "".into() };
        let next = LinkedBlocks { who: "two".into(), names: "".into(), seen: "two".into() };
        let writes = linked_block_writes("signal", old, next, true);
        assert!(writes[0].redraw && !writes[0].local);
        assert_eq!(writes[0].key, "inbox_signal_blocked");
        assert_eq!(writes[1].key, "inbox_signal_blocked_seen");
        assert!(writes[1].local && !writes[1].redraw);
    }
}
