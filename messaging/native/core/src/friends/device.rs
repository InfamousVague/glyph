//! Device-side friend choices. The host keeps its live futures and handles.
//! Recorded from friend_files.dart, friends_host.dart and people.dart, with
//! thread_friend_controls_test.dart:633–715 and conversation_actions_test.dart:571.
use crate::{text::units, wire};

wire! {
    pub struct FriendFilePeer<'a> {
        pub username: &'a str, pub beyond: bool,
    }
    pub struct FriendFileTarget {
        pub index: u32, pub allowed: bool,
    }
    pub struct FriendPresence<'a> {
        pub id: &'a str, pub apart: bool,
    }
    pub struct FriendsWatch {
        pub wanted: bool, pub peers: Vec<String>,
    }
    pub struct FriendDevice {
        pub moved: String, pub warning: String, pub strangers: bool, pub notify: bool,
    }
    pub struct FriendReminder {
        pub key: String, pub title: String, pub body: String, pub toast: String,
    }
}

/// Strip exactly one initial @. File sending compares against the visible
/// record, not the last accepted address (which may now belong to someone else).
pub fn target(address: &str, shown: Vec<FriendFilePeer>) -> Option<FriendFileTarget> {
    let name = address.strip_prefix('@').unwrap_or(address).to_lowercase();
    (0u32..).zip(shown).find(|(_, peer)| peer.username.to_lowercase() == name).map(|(index, peer)| FriendFileTarget { index, allowed: !peer.beyond })
}

pub fn watch(known: bool, username: Option<&str>, friends: Vec<FriendPresence>) -> FriendsWatch {
    FriendsWatch {
        wanted: known || username.is_some(),
        peers: friends.into_iter().filter(|peer| !peer.apart).map(|peer| peer.id.to_owned()).collect(),
    }
}

pub fn device(words: bool, remote: bool, android: bool) -> FriendDevice {
    FriendDevice { moved: "net_moved_told".into(), warning: "account:devices".into(), strangers: words, notify: android && !remote }
}

pub fn reminder(chat: &str, id: Option<&str>, title: &str, words: &str) -> FriendReminder {
    let title = if title.is_empty() { "A conversation" } else { title };
    let Some(id) = id else {
        return FriendReminder { key: format!("snooze:{chat}"), title: title.into(), body: "Back from snooze".into(), toast: title.into() };
    };
    let body = if words.is_empty() {
        "A snoozed message is back".into()
    } else if units::length(words) > 120 {
        format!("Snoozed: {}…", units::start(words, 120))
    } else {
        format!("Snoozed: {words}")
    };
    FriendReminder { key: format!("snooze:{chat}#{id}"), title: title.into(), body, toast: format!("A message in {title}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::friends::{friend_card_limit, friends_drop_write, friends_warn_move};

    /// OwnDevices.vouch in v0.16.6 read nothing for a partial request.
    #[test]
    fn only_a_complete_device_request_reads_the_account() {
        use crate::friends::own_device_query;
        assert!(!own_device_query("", "hub"));
        assert!(!own_device_query("b", ""));
        assert!(own_device_query("b", "hub"));
    }

    #[test]
    fn file_lookups_use_the_visible_username_and_shared_relay() {
        let lookup =
            |name| target(name, vec![FriendFilePeer { username: "Alice", beyond: false }, FriendFilePeer { username: "BOB@RELAY", beyond: true }]);
        for name in ["alice", "@ALIce"] {
            assert_eq!(lookup(name), Some(FriendFileTarget { index: 0, allowed: true }));
        }
        assert_eq!(lookup("@bob@relay"), Some(FriendFileTarget { index: 1, allowed: false }));
        for name in ["@alice ", "@@alice", "missing"] {
            assert!(lookup(name).is_none());
        }
        assert_eq!(friend_card_limit(), 5);
    }

    #[test]
    fn watch_takes_all_local_ids_but_an_outstanding_request_also_needs_the_hub() {
        assert!(!watch(false, None, vec![]).wanted);
        assert!(watch(true, None, vec![]).wanted);
        assert!(watch(false, Some(""), vec![]).wanted);
        assert!(watch(false, Some("me"), vec![]).wanted);
        let list = watch(
            true,
            None,
            vec![FriendPresence { id: "a", apart: false }, FriendPresence { id: "b", apart: true }, FriendPresence { id: "c", apart: false }],
        );
        assert_eq!(list.peers, ["a", "c"]);
    }

    #[test]
    fn the_warning_is_per_retired_key_and_writes_are_evicted_before_the_next_insert() {
        assert!(friends_warn_move(None, false, "").is_none());
        assert!(friends_warn_move(Some("old"), false, "").is_none());
        assert!(friends_warn_move(Some("old"), true, "old").is_none());
        assert_eq!(friends_warn_move(Some("older"), true, "old").as_deref(), Some("older"));
        assert!(!friends_drop_write(999));
        assert!(!friends_drop_write(1000));
        assert!(friends_drop_write(1001));
    }

    #[test]
    fn snooze_notices_preserve_phone_targets_and_text_unit_limits() {
        assert!(device(true, false, true).notify);
        assert!(!device(true, true, true).notify);
        assert!(!device(false, false, false).notify);
        assert_eq!(reminder("text:2", None, "Devon", "").toast, "Devon");
        let message = |body: &str| reminder("space:a", Some("m"), "", body);
        let brief = message("");
        assert_eq!(brief.key, "snooze:space:a#m");
        assert_eq!(brief.toast, "A message in A conversation");
        assert_eq!(brief.body, "A snoozed message is back");
        assert_eq!(message("hi").body, "Snoozed: hi");
        let full = "x".repeat(120);
        assert_eq!(message(&full).body, format!("Snoozed: {full}"));
        assert_eq!(message(&"x".repeat(121)).body, format!("Snoozed: {full}…"));
        assert!(message(&format!("{}🚀", "x".repeat(119))).body.ends_with("�…"));
    }
}
