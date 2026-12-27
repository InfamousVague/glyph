//! Sharing the app's own lists. Only an item observed here can be removed here.
//! Items left by another account are held apart until removed locally or seen on this account.
use super::links::chat_links_joined;
use super::lists::{joined, listed};
use crate::{calls, wire};
use std::collections::HashSet;

wire! {
    pub struct JoinedList {
        pub here: String,
        pub there: String,
        pub held: String,
        pub removed: String,
    }
    pub struct RecoveredList {
        pub live: String,
        pub dead: String,
    }
}

fn set<'a>(items: &[&'a str]) -> HashSet<&'a str> {
    items.iter().copied().collect()
}

fn union<'a>(left: Vec<&'a str>, right: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut seen: HashSet<_> = left.iter().copied().collect();
    let mut all = left;
    all.extend(right.filter(|it| seen.insert(*it)));
    all
}

calls! {
    now {
        /// Which choices belong to the account. The list of blocks observed here never leaves this device.
        pub fn linked_shared(key: &str) -> bool {
            let Some((id, what)) = key.strip_prefix("inbox_").and_then(|it| it.split_once('_')) else { return false };
            !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
                && (matches!(what, "archived" | "deleted" | "blocked" | "pinned" | "muted" | "notspam")
                    || what.strip_prefix("deleted_msg_").is_some_and(|id| !id.is_empty() && !id.contains(['\n', '\r', '\u{2028}', '\u{2029}'])))
        }

        /// Recover entries from a satellite without undoing a newer addition at home.
        pub fn linked_recover_list(home: &str, removed: &str, edge: &str, gone: &str) -> RecoveredList {
            let live = listed(home);
            let has: HashSet<_> = live.iter().copied().collect();
            let dead = union(listed(removed), listed(gone).into_iter().filter(|it| !has.contains(it)));
            let was: HashSet<_> = dead.iter().copied().collect();
            let live = union(live, listed(edge).into_iter().filter(|it| !was.contains(it)));
            RecoveredList { live: joined(&live), dead: joined(&dead) }
        }

        /// Joins in insertion order. An absent base and a base known to be empty are different.
        pub fn linked_join_list(key: &str, local: &str, remote: &str, base: Option<&str>, held: &str, removed: &str) -> JoinedList {
            if key == "inbox_links" {
                let there = chat_links_joined(local, remote);
                return JoinedList { here: there.clone(), there, held: String::new(), removed: removed.into() };
            }
            let (all, there, old, gone) = (listed(local), listed(remote), listed(base.unwrap_or_default()), listed(removed));
            let (present, remote, previous, deleted) = (set(&all), set(&there), set(&old), set(&gone));
            let kept: Vec<_> = listed(held).into_iter().filter(|it| present.contains(it) && !remote.contains(it)).collect();
            let apart = set(&kept);
            let here: HashSet<_> = present.difference(&apart).copied().collect();
            let added = all.into_iter().filter(|it| here.contains(it) && !previous.contains(it));
            let mut merged = union(there, added);
            merged.retain(|it| (!previous.contains(it) || here.contains(it)) && (base.is_some() || !deleted.contains(it)));
            let mut removed = union(gone, old.into_iter().filter(|it| !here.contains(it)));
            let included = set(&merged);
            removed.retain(|it| !included.contains(it));
            let there = joined(&merged);
            let here = joined(&union(merged, kept.iter().copied()));
            JoinedList { here, there, held: joined(&kept), removed: joined(&removed) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exchanging_lists_does_not_pass_on_another_accounts_chats() {
        let key = "inbox_a_pinned";
        assert!(linked_shared(key));
        assert!(!linked_shared("inbox_a_blocked_seen"));
        let it = linked_join_list(key, "b\u{1f}c", "a\u{1f}d", Some("a"), "b", "");
        assert_eq!(it.here, "d\u{1f}c\u{1f}b");
        assert_eq!((it.there.as_str(), it.removed.as_str(), it.held.as_str()), ("d\u{1f}c", "a", "b"));
        assert_eq!(linked_join_list(key, "b", "", None, "", "b").there, "");
        assert_eq!(linked_join_list(key, "b", "", Some(""), "", "b").there, "b");
        assert_eq!(linked_recover_list("a", "z", "z\u{1f}b", "a").live, "a\u{1f}b");
    }
}
