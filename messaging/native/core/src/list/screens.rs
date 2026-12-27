//! Conversation, archive and workspace choices. The face keeps the actual
//! message, profile and permission handles for each returned position.
use super::display::FeedItem;
use super::engine::{ListMark, list_archive_read, list_linked_text};
use crate::linked::workspace::{WorkspaceChange, workspace_watching};
use crate::text::units;
use crate::{calls, names, wire};

names! {
    pub enum DeviceAction { None, Compare, Resolve }
    pub enum ChatSpeaker { Mine, Known, Only, Address }
    pub enum SourceThread { None, Local, External }
}

wire! {
    pub struct SourcePresence<'a> {pub id:&'a str,pub known:bool,pub bot:bool}
    pub struct DeviceNotice {pub count:i64, pub compare:bool}
    pub struct FileCardCache {pub read:bool, pub evict:bool}
    pub struct MessageChoiceGroups {pub normal:Vec<u32>,pub danger:Vec<u32>}
    pub struct ArchivedText {
        pub group:bool, pub people:u32, pub linked:bool, pub archived:bool, pub mark:ListMark,
    }
    pub struct ArchivedTexts {pub linked:Vec<u32>,pub unread:u32,pub total:u32}
    pub struct NetworkListChat<'a> {
        pub network:&'a str, pub id:&'a str, pub workspace:bool,
        pub stranger:bool, pub service:bool, pub unread:i64, pub trusted:bool,
    }
    pub struct NetworkListRow {
        pub index:u32, pub key:String, pub contact:bool, pub unread:bool,
        pub trusted:bool, pub inspect:bool,
    }
    pub struct SavedHandle<'a> {pub handle:&'a str,pub change:WorkspaceChange}
    pub struct SourceMatch {pub previous:Option<u32>,pub watching:bool,pub selected:bool,pub open:bool}
}

calls! {
    now {
        /// Only the length of the safety number is needed.
        pub fn screen_device_notice(body: &str, safety: u32, people: bool) -> DeviceNotice {
            DeviceNotice { count: units::integer(body).unwrap_or(1), compare: safety != 0 && people }
        }
        pub fn screen_move_notice(notice: Option<&str>, conflict: Option<bool>) -> DeviceAction {
            match (notice, conflict) {
                (_, None) | (Some("contested"), Some(false)) => DeviceAction::None,
                (Some("contested"), Some(true)) => DeviceAction::Resolve,
                _ => DeviceAction::Compare,
            }
        }
        pub fn screen_chat_speaker(outgoing: bool, known: bool, people: u32) -> ChatSpeaker {
            if outgoing {
                ChatSpeaker::Mine
            } else if known {
                ChatSpeaker::Known
            } else if people == 1 {
                ChatSpeaker::Only
            } else {
                ChatSpeaker::Address
            }
        }
        pub fn screen_chat_words(ink: bool, revealed: bool) -> bool {
            !ink || revealed
        }
        pub fn screen_file_card_cache(same_time: bool, same_sender: bool, same_body: bool, others: u32) -> FileCardCache {
            FileCardCache { read: !same_time || !same_sender || !same_body, evict: others >= 100 }
        }
        /// Effects sit between ordinary actions and destructive actions.
        pub fn screen_message_groups(danger: Vec<bool>) -> MessageChoiceGroups {
            let mut groups = MessageChoiceGroups { normal: vec![], danger: vec![] };
            for (i, destructive) in danger.into_iter().enumerate() {
                if destructive {
                    groups.danger.push(i as u32);
                } else {
                    groups.normal.push(i as u32);
                }
            }
            groups
        }
        pub fn screen_archive(rows: Vec<ArchivedText>) -> ArchivedTexts {
            let linked = rows
                .iter()
                .enumerate()
                .filter_map(|(i, row)| list_linked_text(row.group, row.people, row.linked, row.archived, None).then_some(i as u32))
                .collect();
            let total = rows.len() as u32;
            let unread = list_archive_read(rows.into_iter().map(|r| r.mark).collect()).len() as u32;
            ArchivedTexts { linked, total, unread }
        }
        pub fn screen_text_index(ids: Vec<i64>, thread: i64) -> Option<u32> {
            ids.iter().position(|&id| id == thread).map(|i| i as u32)
        }
        pub fn screen_archive_changed(thread: i64, rows: Vec<FeedItem>) -> bool {
            thread == -1 || rows.iter().find(|r| r.id == thread).is_none_or(|r| r.archived)
        }
        pub fn screen_group_chat(thread: Option<i64>, gone: bool, in_call: bool) -> Option<i64> {
            thread.filter(|&id| !gone && id >= 0 && !in_call)
        }
        /// A manually trusted chat overrides any provider warning. Do not even
        /// ask the local scam detector for it, or when the filter is off.
        pub fn screen_network_rows(chats: Vec<NetworkListChat>, spam: bool) -> Vec<NetworkListRow> {
            chats
                .into_iter()
                .enumerate()
                .filter(|(_, c)| !c.workspace)
                .map(|(i, c)| NetworkListRow {
                    index: i as u32,
                    key: format!("{}:{}", c.network, c.id),
                    contact: !c.stranger && !c.service,
                    unread: c.unread > 0,
                    trusted: spam && c.trusted,
                    inspect: spam && !c.trusted,
                })
                .collect()
        }
        pub fn screen_block_contact(group: bool, eligible: bool, allowed: bool) -> bool {
            !group && eligible && allowed
        }
        pub fn screen_workspace_presence(people: Vec<SourcePresence>) -> Vec<String> {
            people.into_iter().filter_map(|p| (!p.known && !p.bot).then(|| p.id.to_string())).collect()
        }
        pub fn screen_workspace_rows(teams: Vec<Option<&str>>, team: &str) -> Vec<u32> {
            teams.into_iter().enumerate().filter_map(|(i, id)| (id == Some(team)).then_some(i as u32)).collect()
        }
        /// The caller supplies only this plugin's live sources for the current
        /// account and team. Matching a handle is not a grant to open it.
        pub fn screen_saved_source(rows: Vec<SavedHandle>, handle: &str, selected: Option<&str>) -> SourceMatch {
            let previous = rows.iter().position(|s| s.handle == handle);
            let change = previous.map(|i| rows[i].change);
            let selected = selected == Some(handle);
            SourceMatch {
                previous: previous.map(|i| i as u32),
                watching: change.is_some_and(workspace_watching),
                selected,
                open: (selected || previous.is_some()) && change != Some(WorkspaceChange::Deleted),
            }
        }
        pub fn screen_can_save_source(message: &str, label: &str) -> bool {
            !message.is_empty() && !units::trim(label).is_empty() && units::length(label) <= 80
        }
        pub fn screen_source_thread(can_start: bool, url: bool, child: bool, local: bool) -> SourceThread {
            if !can_start || !url || child {
                SourceThread::None
            } else if local {
                SourceThread::Local
            } else {
                SourceThread::External
            }
        }
        /// The existing draft stays private to the host and the core.
        pub fn screen_workspace_preview(existing: &str, text: &str) -> String {
            if existing.is_empty() { text.to_owned() } else { format!("{existing}\n{text}") }
        }
        pub fn screen_workspace_insert(unchanged: bool, active: bool) -> bool {
            unchanged && active
        }
        pub fn screen_topic_positions(ids: Vec<&str>, target: &str) -> Vec<u32> {
            ids.into_iter().enumerate().filter_map(|(i, id)| (id == target).then_some(i as u32)).collect()
        }
        /// A linked source can have several versions with a common provider
        /// ID. Only compare references for that ID, and require an exact match.
        pub fn screen_topic_live(linked: bool, ready: bool, current: Vec<Option<&str>>, expected: &str) -> bool {
            !linked || (ready && current.contains(&Some(expected)))
        }
        pub fn screen_topic_attach(at: i64, shown: i64, current: Option<&str>, expected: &str) -> bool {
            at == shown && current == Some(expected)
        }
        pub fn screen_topic_words(words: &str) -> Option<String> {
            let words = units::trim(words);
            (!words.is_empty()).then(|| words.to_owned())
        }
        pub fn screen_topic_word_limit() -> u32 {
            500
        }
        pub fn screen_topic_target(guard: bool, unchanged: bool, same_destination: bool, same_network: bool) -> bool {
            guard && unchanged && same_destination && same_network
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    // Captured from the screens in app 891d5d69 before changing their adapters.
    fn answers() -> Value {
        serde_json::from_str(include_str!("../../vectors/list_screens_dart.json")).unwrap()
    }

    #[test]
    fn device_counts_and_access_follow_the_previous_notices() {
        let data = answers();
        for row in data["count"].as_array().unwrap() {
            assert_eq!(screen_device_notice(row[0].as_str().unwrap(), 0, false).count, row[1]);
        }
        for (i, row) in data["flags"].as_array().unwrap().iter().enumerate() {
            let bit = |n: u32| i & (1usize << n) != 0;
            assert_eq!(screen_device_notice("1", if bit(0) && !bit(1) { 6 } else { 0 }, bit(2)).compare, row[0]);
            assert_eq!(
                Some(screen_move_notice(Some(if bit(3) { "contested" } else { "moved" }), bit(4).then_some(bit(5)))),
                DeviceAction::named(row[1].as_str().unwrap())
            );
            let chat = NetworkListChat { network: "a", id: "b", workspace: false, stranger: bit(0), service: bit(1), unread: 0, trusted: bit(1) };
            let result = &screen_network_rows(vec![chat], bit(0))[0];
            assert_eq!(result.contact, row[2]);
            let spam = if result.trusted {
                Some(false)
            } else if result.inspect && bit(2) {
                Some(true)
            } else {
                None
            };
            assert_eq!(json!(spam), row[3]);
            assert_eq!(screen_group_chat(bit(2).then_some(7), bit(0), !bit(1)).is_some(), row[4]);
            assert_eq!(!screen_file_card_cache(bit(3), bit(4), bit(5), 0).read, row[5]);
            assert_eq!(screen_topic_target(bit(0), bit(1), bit(2), bit(3)), row[6]);
        }
        assert_eq!(screen_group_chat(Some(-1), false, false), None);
        assert!(!screen_chat_words(true, false));
        assert!(screen_chat_words(true, true));
        assert_eq!(screen_chat_speaker(true, true, 1), ChatSpeaker::Mine);
        assert_eq!(screen_chat_speaker(false, false, 1), ChatSpeaker::Only);
        assert!(screen_file_card_cache(true, true, true, 100).evict);
    }

    #[test]
    fn archive_and_message_positions_keep_their_order() {
        let data = answers();
        let rows = data["archive"].as_array().unwrap();
        let archive = screen_archive(
            rows.iter()
                .enumerate()
                .map(|(i, r)| ArchivedText {
                    group: r[0].as_bool().unwrap(),
                    people: r[1].as_u64().unwrap() as u32,
                    linked: r[2].as_bool().unwrap(),
                    archived: true,
                    mark: ListMark { key: format!("t:{i}"), unread: i % 2 == 0 },
                })
                .collect(),
        );
        assert_eq!(archive.total, 12);
        assert_eq!(archive.unread, 6);
        for (i, r) in rows.iter().enumerate() {
            assert_eq!(archive.linked.contains(&(i as u32)), r[3]);
        }
        assert!(screen_archive_changed(-1, vec![FeedItem { id: -1, archived: false }]));
        assert!(!screen_archive_changed(1, vec![FeedItem { id: 1, archived: false }]));
        assert!(screen_archive_changed(2, vec![FeedItem { id: 1, archived: false }]));
        for row in data["menus"].as_array().unwrap() {
            let groups = screen_message_groups(serde_json::from_value(row[0].clone()).unwrap());
            assert_eq!(json!(groups.normal), row[1]);
            assert_eq!(json!(groups.danger), row[2]);
        }
        for row in data["topics"].as_array().unwrap() {
            assert_eq!(json!(screen_topic_positions(vec!["a", "a", "b"], row[0].as_str().unwrap())), row[1]);
        }
        assert!(screen_topic_live(true, true, vec![None, Some("v")], "v"));
        assert!(!screen_topic_live(true, false, vec![Some("v")], "v"));
        assert!(!screen_topic_live(true, true, vec![Some("older")], "v"));
        assert!(!screen_topic_attach(4, 5, Some("v"), "v"));
        assert_eq!(screen_topic_word_limit(), data["limits"][1]);
    }
    #[test]
    fn saved_sources_use_the_first_handle_and_reject_a_deleted_entry() {
        let data = answers();
        for row in data["sources"].as_array().unwrap() {
            let rows = vec![
                SavedHandle { handle: "first", change: WorkspaceChange::Deleted },
                SavedHandle { handle: "second", change: WorkspaceChange::Following },
                SavedHandle { handle: "first", change: WorkspaceChange::Saved },
            ];
            let item = screen_saved_source(rows, row[0].as_str().unwrap(), Some("first"));
            assert_eq!(item.previous.map_or(-1, i64::from), row[1]);
            assert_eq!(item.open, item.previous == Some(1));
            assert_eq!(item.watching, item.previous == Some(1));
        }
        assert!(screen_saved_source(vec![], "selected", Some("selected")).open);
        for row in data["labels"].as_array().unwrap() {
            assert_eq!(screen_can_save_source("m", row[0].as_str().unwrap()), row[1]);
        }
        assert!(!screen_can_save_source("", "title"));
        for row in data["preview"].as_array().unwrap() {
            assert_eq!(screen_workspace_preview(row[0].as_str().unwrap(), row[1].as_str().unwrap()), row[2]);
        }
        for row in data["tools"].as_array().unwrap() {
            let (allowed, url, local, child) =
                (row[0].as_bool().unwrap(), row[1].as_bool().unwrap(), row[2].as_bool().unwrap(), row[3].as_bool().unwrap());
            let thread = screen_source_thread(allowed, url, child, local);
            assert_eq!(thread == SourceThread::Local, row[5]);
            assert_eq!(thread != SourceThread::External, row[6]);
        }
        assert_eq!(
            screen_workspace_presence(vec![
                SourcePresence { id: "a", known: false, bot: false },
                SourcePresence { id: "b", known: false, bot: true }
            ]),
            ["a"]
        );
        assert_eq!(screen_workspace_rows(vec![None, Some("other"), Some("team")], "team"), [2]);
    }
}
