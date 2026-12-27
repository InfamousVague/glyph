//! A username conversation presented to a host that expects the phone's list.
use super::{Chat, ChatLine, ChatState, NOTES};
use crate::account::profile::bare_name;
use crate::notices::{OutgoingRoute, outgoing_route};
use crate::open_chat::words::message_line;
use crate::people::{self, NamedSince, friend};
use crate::running::Core;
use crate::text::base64;
use crate::{calls, crypto, names, wire};
use std::cmp::Reverse;
use std::collections::HashMap;

names! {
    pub enum UsernameAction {
        Forward, Nothing, Buddies, States, Search, Conversations, Page, Count, DeleteTogether, DeleteThreads,
        Open, Send, MissingThread, InvalidSend, UsernameAlone, TextsOff,
        State, Person, CallNote, Conversation, People, Messages, Read, SetOpen, DeleteThread, DeleteMessage,
        Archive, Flag, Draft, SaveDraft,
    }
    pub enum DeliveryStep { Retry, Sent, Failed }
    pub enum HistoryCopy { Linked, Username }
}
wire! {
    pub struct HistoryCheckpoint {
        pub first: HistoryCopy,
        pub always: HistoryCopy,
        pub after_ms: i64,
    }
    pub struct UsernameRequest<'a> {
        pub method: &'a str,
        pub overlay: bool,
        pub own: bool,
        pub address: Option<&'a str>,
        pub row: i64,
        pub base: i64,
        pub offset: i64,
        pub limit: i64,
        pub pinned: bool,
        pub texts_off: bool,
        pub addresses: Vec<String>,
    }
    pub struct UsernameDispatch {
        pub action: UsernameAction,
        pub local: bool,
        pub phone: bool,
        pub recipient: Option<String>,
        pub offset: i64,
        pub limit: i64,
        pub pinned: bool,
    }
    pub struct ChatRevision {
        pub id: i64,
        pub before: u32,
        pub now: u32,
    }
    pub struct OverlayRoute {
        pub local: bool,
        pub phone: bool,
    }
    pub struct UsernamePage {
        pub ids: Vec<i64>,
        pub next: Option<i64>,
    }
    pub struct UsernameSummary {
        pub date: i64,
        pub mine: bool,
        pub snippet: String,
        pub failed: bool,
    }
    pub struct UsernameCard<'a> {
        pub username: &'a str,
        pub name: &'a str,
        pub id: &'a str,
        pub picture: bool,
    }
    pub struct UsernamePerson {
        pub notes: bool,
        pub name: Option<String>,
        pub photo: Option<String>,
    }
    pub struct UsernameFriend<'a> {
        pub username: &'a str,
        pub state: &'a str,
    }
    pub struct DirectoryEntry {
        pub id: String,
        pub username: String,
        pub name: String,
        pub key: String,
        pub state: String,
        pub picture: String,
        pub at: i64,
    }
    pub struct DirectoryDevice<'a> {
        pub id: &'a str,
        pub username: &'a str,
        pub state: &'a str,
        pub at: i64,
    }
    pub struct PresentFriend {
        pub name: String,
        pub place: u32,
        pub others: Vec<String>,
    }
    pub struct DirectoryKey {
        pub id: String,
        pub username: String,
        pub state: String,
        pub key: String,
    }
    pub struct UsernamePeer {
        pub id: String,
        pub address: String,
        pub key: Vec<u8>,
    }
}

fn visible(chat: &Chat, archived: bool, notes: bool) -> bool {
    let h = &chat.head;
    h.archived == archived && (chat.last.is_some() || h.draft.is_some() || (notes && h.address == NOTES))
}

fn page(mut rows: Vec<&Chat>, offset: i64, limit: i64, pinned: bool) -> UsernamePage {
    rows.sort_by_key(|it| Reverse(it.last.as_ref().map_or(it.head.made, |r| r.at)));
    let start = usize::try_from(offset.max(0)).unwrap_or(usize::MAX).min(rows.len());
    let end = if limit <= 0 { rows.len() } else { start.saturating_add(usize::try_from(limit).unwrap_or(usize::MAX)).min(rows.len()) };
    let mut ids = rows[start..end].iter().map(|c| c.head.id).collect::<Vec<_>>();
    // Extra pins on the first page do not advance the cursor.
    if offset == 0 && pinned {
        ids.extend(rows[end..].iter().filter(|it| it.head.pinned).map(|it| it.head.id));
    }
    UsernamePage { ids, next: (end < rows.len()).then_some(end as i64) }
}

calls! {
    now {
        /// The overlay adds the username list only to the first page. A
        /// phone contact named like a username cannot own a username thread.
        pub fn username_overlay(method: &str, own: bool, address: Option<&str>, row: i64,
                                base: i64, offset: i64, texts_off: bool) -> OverlayRoute {
            let local = match method {
                "conversation" | "messages" | "people" | "markRead" | "archive" | "threadFlag"
                | "draft" | "setDraft" | "deleteThread" => own,
                "callNote" | "contact" | "e2e" | "friendSet" => address.is_some_and(|a| a.starts_with('@')),
                "deleteMessage" => row > base,
                "conversationsPage" => offset == 0,
                "conversations" | "archivedCount" | "e2eList" | "searchContacts" | "setOpenThread" => true,
                _ => false,
            };
            let phone = match method {
                "conversations" | "conversationsPage" | "archivedCount" => !texts_off,
                "e2eList" | "searchContacts" | "setOpenThread" => true,
                _ => !local,
            };
            OverlayRoute { local, phone }
        }

        /// Select the handler once, before a device opens or changes anything. The phone still receives
        /// unrecognized calls, and a standalone device has no phone book or SMS fallback.
        pub fn username_dispatch(input: UsernameRequest) -> UsernameDispatch {
            use UsernameAction::*;
            let UsernameRequest { method, overlay, own, address, row, base, offset, limit, pinned, texts_off, addresses } = input;
            let route = if overlay {
                username_overlay(method, own, address, row, base, offset, texts_off)
            } else {
                OverlayRoute { local: true, phone: false }
            };
            let mut recipient = None;
            let action = match method {
                "buddiesKeep" if overlay => Buddies,
                "e2eList" => States,
                "searchContacts" => Search,
                "conversations" => Conversations,
                "conversationsPage" => Page,
                "archivedCount" => Count,
                "deleteThreads" if overlay => DeleteTogether,
                "deleteThreads" => DeleteThreads,
                "threadFor" | "send" | "sendGmGroup" if overlay => {
                    let sending = method == "send";
                    let recipients = if method == "sendGmGroup" { vec![] } else { addresses.iter().map(String::as_str).collect() };
                    match outgoing_route(recipients, sending, texts_off) {
                        OutgoingRoute::Username => {
                            recipient = username_recipient(addresses);
                            if sending { Send } else { Open }
                        }
                        OutgoingRoute::UsernameAlone => UsernameAlone,
                        OutgoingRoute::TextsOff => TextsOff,
                        OutgoingRoute::Text => Forward,
                    }
                }
                "threadFor" | "send" => {
                    recipient = username_recipient(addresses);
                    match (method, recipient.is_some()) {
                        ("threadFor", true) => Open,
                        ("threadFor", false) => MissingThread,
                        (_, true) => Send,
                        (_, false) => InvalidSend,
                    }
                }
                _ if !route.local => Forward,
                "e2e" => State,
                "contact" => Person,
                "callNote" => CallNote,
                "conversation" => Conversation,
                "people" => People,
                "messages" => Messages,
                "markRead" => Read,
                "setOpenThread" => SetOpen,
                "deleteThread" => DeleteThread,
                "deleteMessage" => DeleteMessage,
                "archive" => Archive,
                "threadFlag" => Flag,
                "draft" => Draft,
                "setDraft" => SaveDraft,
                _ => Nothing,
            };
            let (local, phone) = match action {
                Forward => (false, true),
                Buddies | DeleteTogether => (true, true),
                Open | Send | UsernameAlone | TextsOff => (true, false),
                _ => (route.local, route.phone),
            };
            // Overlays merge all username chats once, without advancing the phone's page cursor.
            let (offset, limit, pinned) = if overlay { (0, 0, false) } else { (offset, limit, pinned) };
            UsernameDispatch { action, local, phone, recipient, offset, limit, pinned }
        }

        /// Each changed conversation before the list. A full replay can contain unchanged heads.
        pub fn username_changes(before: u32, now: u32, chats: Vec<ChatRevision>) -> Vec<i64> {
            let mut changed: Vec<_> = chats.into_iter().filter(|c| c.before != c.now).map(|c| c.id).collect();
            if before != now { changed.push(-1); }
            changed
        }

        pub fn username_find(address: &str, addresses: Vec<&str>) -> Option<u32> {
            let key = address.to_lowercase();
            addresses.into_iter().position(|a| a.to_lowercase() == key).map(|i| i as u32)
        }

        pub fn username_database(path: &str) -> String {
            format!("{}.db", path.strip_suffix(".json").unwrap_or(path))
        }

        pub fn username_space_mb(bytes: i64) -> i64 {
            (bytes as f64 / 1_000_000.0).ceil() as i64
        }

        pub fn username_summary(chat: ChatLine, now: i64) -> UsernameSummary {
            let last = chat.last.as_ref();
            let mine = chat.address != NOTES && last.is_some_and(|r| r.out);
            let line = last.map_or("", |r| message_line(&r.body));
            UsernameSummary {
                date: last.map_or(chat.made, |r| r.at).min(now),
                mine,
                snippet: if mine { format!("You: {line}") } else { line.into() },
                failed: last.is_some_and(|r| r.state == ChatState::Failed),
            }
        }

        /// Settling writes any pending changes without waiting for the next large export.
        /// The username history must still be attempted if a linked store fails.
        pub fn username_checkpoint(settling: bool, after: Option<i64>) -> HistoryCheckpoint {
            let after_ms = if settling { 0 } else { after.unwrap_or(crate::time::HOUR) };
            HistoryCheckpoint { first: HistoryCopy::Linked, always: HistoryCopy::Username, after_ms }
        }

        pub fn username_delivery(sent: bool, attempt: i64, tries: i64) -> DeliveryStep {
            if sent { DeliveryStep::Sent } else if attempt < tries { DeliveryStep::Retry } else { DeliveryStep::Failed }
        }

        pub fn username_address(username: &str) -> String { format!("@{username}") }

        /// The localized label for notes belongs to the screen. Notes never borrow a contact's picture.
        pub fn username_person(address: &str, card: Option<UsernameCard>, photos: bool) -> UsernamePerson {
            let notes = address == NOTES;
            let known = card.filter(|_| !notes);
            let name = known.as_ref().map(|c| bare_name(if c.name.is_empty() { c.username } else { c.name }).to_owned());
            let photo = known.filter(|c| photos && c.picture).map(|c| format!("friend:{}", c.id));
            UsernamePerson { notes, name, photo }
        }

        /// Keep a phone record intact, including unknown platform fields, but never let it represent a username.
        /// None represents a non-record. A record without an address supplies an empty address.
        pub fn username_phone_records(addresses: Vec<Option<&str>>) -> Vec<u32> {
            addresses.into_iter().enumerate().filter_map(|(i, address)| {
                address.filter(|s| !s.starts_with('@')).map(|_| i as u32)
            }).collect()
        }

        pub fn username_contact(address: &str) -> Option<String> {
            address.strip_prefix('@').map(str::to_lowercase)
        }

        pub fn username_recipient(addresses: Vec<String>) -> Option<String> {
            (addresses.len() == 1).then(|| addresses.into_iter().next().unwrap())
        }

        /// Decode once using the same reader as the account. Omitted profile fields
        /// never get written back to the stored friends list by this adapter.
        pub fn username_directory_entries(kept: &str) -> Vec<DirectoryEntry> {
            friend::read_list(kept).into_iter().map(|b| DirectoryEntry {
                id: b.id, username: b.username, name: b.name, key: b.key, state: b.state,
                picture: b.picture, at: b.at,
            }).collect()
        }

        /// A request or a blocked device cannot supply another friend's display name.
        pub fn username_devices(devices: Vec<DirectoryDevice>) -> Vec<PresentFriend> {
            let mut ids = HashMap::<String,Vec<String>>::new();
            let yes = devices.iter().enumerate().filter(|(_,it)| it.state == friend::YES).collect::<Vec<_>>();
            let names = yes.iter().map(|(_,it)| {
                ids.entry(it.username.to_lowercase()).or_default().push(it.id.into());
                NamedSince { username: it.username.into(), at: it.at }
            }).collect();
            people::friends_shown(names).into_iter().map(|i| {
                let (place, it) = yes[i as usize];
                let name = it.username.to_lowercase();
                let mut others = ids.remove(&name).unwrap_or_default();
                others.retain(|id| id != it.id);
                PresentFriend { name, place: place as u32, others }
            }).collect()
        }
    }
    aside {
        /// Use the existing route implementation once per distinct verified key.
        /// Requests need a route but are not yet contacts.
        pub fn username_peers(own: &[u8], devices: Vec<DirectoryKey>) -> Vec<UsernamePeer> {
            if !crypto::key_fits(own) { return vec![]; }
            let mut keys = Vec::new();
            let mut places = HashMap::new();
            let mut rows = Vec::new();
            for it in devices {
                if !matches!(it.state.as_str(), friend::YES | friend::INVITED | friend::ASKED) { continue; }
                let Some(key) = base64::decode(&it.key) else { continue };
                if crypto::name_of(&key).as_deref() != Some(it.id.as_str()) { continue; }
                let at = *places.entry(it.id.clone()).or_insert_with(|| {
                    keys.push(key);
                    keys.len() - 1
                });
                let address = if it.state == friend::YES { format!("@{}", it.username) } else { String::new() };
                rows.push((it.id, address, at));
            }
            let routes = crypto::p256::route_keys(own, keys.iter().map(Vec::as_slice).collect());
            rows.into_iter().filter_map(|(id,address,i)| {
                Some(UsernamePeer { id, address, key: routes[i].clone()? })
            }).collect()
        }
    }
    turn {
        /// Only confirmed friends can receive messages, but a pending name can still be an old conversation label.
        pub fn username_friends(core: &mut Core, directory: Vec<UsernameFriend>) -> bool {
            let yes = directory.iter().filter(|b| b.state == friend::YES).map(|b| b.username).collect();
            super::chats_friends(core, yes, directory.into_iter().map(|b| b.username).collect())
        }

        /// Split before removing anything. A just-deleted id must not become
        /// a request to delete a second conversation on the phone.
        pub fn username_delete(core: &mut Core, ids: Vec<i64>) -> Vec<i64> {
            let (ours, others) = ids.into_iter().partition(|id| core.chats.at(*id).is_some());
            super::chats_delete(core, ours);
            others
        }
        pub fn username_flag(core: &mut Core, name: &str, thread: i64, on: bool) {
            if matches!(name, "muted" | "pinned") && let Some(mark) = super::ChatMark::named(name) {
                super::chat_mark(core, thread, mark, on);
            }
        }

        /// Read the existing heads directly. No message bodies make a round trip to sort the list.
        pub fn username_page(core: &mut Core, archived: bool, offset: i64, limit: i64, pinned: bool) -> UsernamePage {
            let chats = &core.chats;
            let rows = chats.all.iter().filter(|it| visible(it, archived, chats.notes)).collect();
            page(rows, offset, limit, pinned)
        }

        /// Count from the same heads as the archived page without sorting them or sending every id.
        pub fn username_archived(core: &mut Core, phone: Option<i64>) -> i64 {
            let chats = &core.chats;
            let count = chats.all.iter().filter(|it| visible(it, true, chats.notes)).count();
            phone.unwrap_or_default().saturating_add(count as i64)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Recorded from the pre-migration Dart adapters at 5450b89.
    #[test]
    fn directory_contacts_and_phone_records() {
        use crate::json::Json;
        let cases = Json::read(include_str!("../../vectors/standalone_adapter_v1.json")).unwrap();
        for case in cases.list().unwrap() {
            let row = case.list().unwrap();
            match row[0].str().unwrap() {
                "person" => {
                    let card = row[3].str().map(|picture| UsernameCard { username: "bee", name: "Bee", id: "bee", picture: !picture.is_empty() });
                    let person = username_person(row[2].str().unwrap(), card, row[1].bool().unwrap());
                    let name = if person.notes { Some("Notes") } else { person.name.as_deref() };
                    assert_eq!(name, row[4].get_str("name"));
                    assert_eq!(person.photo.as_deref(), row[4].get_str("photo"));
                }
                "show" => {
                    let heads = vec![
                        ChatRevision { id: 1, before: 9, now: 9 },
                        ChatRevision { id: 2, before: 10, now: 11 },
                        ChatRevision { id: 3, before: 0, now: 0 },
                        ChatRevision { id: 4, before: 0, now: 1 },
                    ];
                    let want = row[3].list().unwrap().iter().map(|n| n.int().unwrap()).collect::<Vec<_>>();
                    assert_eq!(username_changes(4, row[1].int().unwrap() as u32, heads), want);
                }
                "database" => assert_eq!(username_database(row[1].str().unwrap()), row[2].str().unwrap()),
                "space" => assert_eq!(username_space_mb(row[1].int().unwrap()), row[2].int().unwrap()),
                "records" => {
                    let source = vec![None, None, Some("@bee"), Some("+1"), Some(""), Some(" @bee"), Some("@"), Some("7"), Some("")];
                    let want = row[1].list().unwrap().iter().map(|n| n.int().unwrap() as u32).collect::<Vec<_>>();
                    assert_eq!(username_phone_records(source), want);
                }
                _ => {}
            }
        }
        let card = UsernameCard { username: " @Bee ", name: "", id: "b", picture: true };
        assert_eq!(username_person("@bee", Some(card), false).name.as_deref(), Some("Bee"));
        assert_eq!(username_address("Bee@relay.test"), "@Bee@relay.test");
    }

    #[test]
    fn only_outgoing_messages_outside_notes_have_a_prefix() {
        let line = |address: &str, out| ChatLine {
            id: 1,
            address: address.into(),
            rev: 1,
            made: 12,
            unread: false,
            read_at: 12,
            archived: false,
            muted: false,
            pinned: false,
            draft: None,
            last: Some(super::super::ChatRow { id: 2, body: "hello".into(), at: 16, out, state: ChatState::Failed, notice: None }),
        };
        let sent = username_summary(line("@bee", true), 14);
        assert!(sent.failed && sent.mine);
        assert_eq!(sent.date, 14);
        assert_eq!(sent.snippet, "You: hello");
        assert_eq!(username_summary(line(NOTES, true), 14).snippet, "hello");
        assert_eq!(username_summary(line("@bee", false), 14).snippet, "hello");
        assert_eq!(username_archived(&mut Core::default(), Some(7)), 7);
    }

    #[test]
    fn dispatch_keeps_standalone_and_overlay_recipients_distinct() {
        use UsernameAction::*;
        let route = |method, overlay, off, addresses: &[&str]| {
            username_dispatch(UsernameRequest {
                method,
                overlay,
                own: false,
                address: Some("@bee"),
                row: 10,
                base: 10,
                offset: 2,
                limit: 5,
                pinned: true,
                texts_off: off,
                addresses: addresses.iter().map(|s| (*s).into()).collect(),
            })
        };
        assert_eq!(route("threadFor", false, false, &[]).action, MissingThread);
        assert_eq!(route("send", false, false, &["@bee", "123"]).action, InvalidSend);
        assert_eq!(route("send", true, false, &["@bee", "123"]).action, UsernameAlone);
        assert_eq!(route("threadFor", true, false, &["@bee", "123"]).action, Forward);
        let dm = route("send", true, true, &["@bee"]);
        assert_eq!((dm.action, dm.phone, dm.recipient.as_deref()), (Send, false, Some("@bee")));
        assert_eq!(route("send", true, true, &["123"]).action, TextsOff);
        assert_eq!(route("sendGmGroup", true, false, &["@bee"]).action, Forward);
        assert_eq!(route("setOpenThread", true, false, &[]).action, SetOpen);
        let later = route("conversationsPage", true, true, &[]);
        assert_eq!((later.action, later.local, later.phone), (Page, false, false));
        assert_eq!((later.offset, later.limit, later.pinned), (0, 0, false));
        let single = route("conversationsPage", false, true, &[]);
        assert_eq!((single.offset, single.limit, single.pinned), (2, 5, true));
        assert_eq!(route("deleteMessage", true, false, &[]).action, Forward);
        assert_eq!(route("contact", true, true, &[]).action, Person);
        assert_eq!(route("friendSet", true, true, &[]).action, Nothing);
        assert_eq!(route("unknown", true, false, &[]).action, Forward);
        assert_eq!(route("unknown", false, false, &[]).action, Nothing);
        assert_eq!(username_find("@Maya", vec!["maya", "@maya", "@Maya"]), Some(1));
    }

    #[test]
    fn phone_and_username_rows_have_separate_owners() {
        let route = |method, offset, off| username_overlay(method, false, Some("@bee"), 81, 80, offset, off);
        assert_eq!(route("conversationsPage", 5, true), OverlayRoute { local: false, phone: false });
        assert_eq!(route("conversationsPage", 0, false), OverlayRoute { local: true, phone: true });
        assert_eq!(route("contact", 0, false), OverlayRoute { local: true, phone: false });
        assert_eq!(route("deleteMessage", 0, true), OverlayRoute { local: true, phone: false });
        assert_eq!(route("conversation", 0, false), OverlayRoute { local: false, phone: true });
    }
    #[test]
    fn checkpoint_order_includes_the_second_write_on_failure() {
        let recording = crate::json::Json::read(include_str!("../../vectors/review_choices.json")).unwrap();
        let mut actual = vec![];
        for settling in [false, true] {
            let plan = username_checkpoint(settling, None);
            for copy in [plan.first, plan.always] {
                let name = match copy {
                    HistoryCopy::Username => "username",
                    HistoryCopy::Linked => "linked",
                };
                actual.push(crate::json!([name, plan.after_ms]));
            }
        }
        // Keep the recorded order and normal interval. On exit the final copy
        // now includes pending changes even if a large file was just written.
        let recorded = recording.get("flush").unwrap().list().unwrap();
        assert_eq!(recorded.len(), actual.len());
        assert_eq!(recorded[..2], actual[..2]);
        for (then, now) in recorded[2..].iter().zip(&actual[2..]) {
            let name = then.list().unwrap()[0].str().unwrap();
            assert_eq!(now, &crate::json!([name, 0]));
        }
        assert_eq!(username_checkpoint(false, Some(0)).after_ms, 0);
    }

    #[test]
    fn requests_do_not_rename_a_friend() {
        let device = |id, state, at| DirectoryDevice { id, username: "Bee", state, at };
        let list = username_devices(vec![device("a", "yes", 1), device("b", "yes", 2), device("c", "asked", 3)]);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].place, 1);
        assert_eq!(list[0].others, ["a"]);
        assert_eq!(username_delivery(false, 3, 4), DeliveryStep::Retry);
        assert_eq!(username_delivery(false, 4, 4), DeliveryStep::Failed);
        assert_eq!(username_recipient(vec!["one".into(), "two".into()]), None);
    }
}
