//! The file layout and choices shared by vault clients. Views use positions and
//! expiry times, so revealing a reader list never requires copying a password.
use super::{items, outside};
use crate::{calls, wire};
use std::collections::HashSet;

wire! {
    pub struct VaultFiles {
        pub name: String,
        pub lock: String,
        pub slots: Vec<String>,
    }
    pub struct VaultRemaining {
        pub amount: i64,
        pub unit: String,
    }
    pub struct VaultReaders {
        pub count: u32,
        pub matching: Vec<u32>,
    }
}

fn peers(ids: Vec<&str>, verified: impl Iterator<Item = bool>) -> Vec<String> {
    let mut seen = HashSet::new();
    ids.into_iter().zip(verified).filter(|&(id, ok)| seen.insert(id) && ok).map(|(id, _)| id.to_owned()).collect()
}

calls! {
    now {
        pub fn vault_files(account: &str, web: bool, busy: bool) -> Option<VaultFiles> {
            if web || busy { return None; }
            let name = outside::vault_name(account)?;
            Some(VaultFiles { lock: format!("{name}.lock"), slots: vec![format!("{name}.0"), format!("{name}.1")], name })
        }
        /// A missing receipt is a new vault only if neither generation exists.
        pub fn vault_fresh(present: Vec<bool>) -> bool {
            present == [false, false]
        }
        pub fn vault_remaining(until: i64, now: i64) -> VaultRemaining {
            let seconds = until.saturating_sub(now) / 1000;
            let (amount, unit) = if until == 0 { (0, "forever") }
                else if seconds <= 0 { (0, "expired") }
                else if seconds < 60 { (seconds, "seconds") }
                else if seconds < 3600 { ((seconds + 59) / 60, "minutes") }
                else { ((seconds + 3599) / 3600, "hours") };
            VaultRemaining { amount, unit: unit.into() }
        }
        pub fn vault_readers(targets: Vec<&str>, expires: Vec<i64>, folder: Option<&str>, selected: Option<&str>, now: i64) -> VaultReaders {
            let mut readers = VaultReaders { count: 0, matching: vec![] };
            for (index, (target, expiry)) in targets.into_iter().zip(expires).enumerate() {
                if items::is_on(expiry, now) {
                    readers.count += 1;
                    if Some(target) == selected || Some(target) == folder {
                        readers.matching.push(index as u32);
                    }
                }
            }
            readers
        }
        pub fn vault_folder_counts(folders: Vec<&str>, assignments: Vec<Option<&str>>) -> Vec<u32> {
            folders.into_iter().map(|id| assignments.iter().filter(|s| **s == Some(id)).count() as u32).collect()
        }
        pub fn vault_recipients(states: Vec<&str>) -> Vec<u32> {
            states.into_iter().enumerate().filter_map(|(i,state)| (state == "yes").then_some(i as u32)).collect()
        }
        /// Ask the device once per peer, in first-seen order, including retained peers.
        pub fn vault_peer_candidates(ids: Vec<&str>) -> Vec<String> {
            peers(ids, std::iter::repeat(true))
        }
        pub fn vault_peers(ids: Vec<&str>, verified: Vec<bool>) -> Vec<String> {
            peers(ids, verified.into_iter())
        }
        pub fn vault_destination(chat: bool, friend: bool, card: bool) -> bool {
            !chat || !friend && !card
        }
        pub fn vault_setup(has_pin: bool, needs_pin: bool, busy: bool, granted: bool) -> bool {
            !has_pin && needs_pin && !busy && granted
        }
        /// A biometric sheet can temporarily take focus before opening.
        pub fn vault_focus(open: bool, state: &str) -> String {
            match state { "resumed" => "resume", "inactive" if !open => "wait", _ => "seal" }.into()
        }
        /// The open vault itself enforces idle, expiry and refresh deadlines.
        pub fn vault_watch(active: bool, card: bool, verified: bool, access: bool, remote: bool) -> String {
            if !active || card && !verified { "seal" } else if access || remote { "refresh" } else { "keep" }.into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    // Captured with the released Dart predicates and _remaining at 100000 ms.
    fn recorded() -> Value {
        serde_json::from_str(include_str!("../../vectors/vault_views_dart_v1.json")).unwrap()
    }

    #[test]
    fn only_failed_gets_interrupt_their_own_wait() {
        use super::super::vault::outgoing_request;
        assert_eq!(outgoing_request(&crate::json!({"op": "get", "request": "current"})), Some("current"));
        assert!(outgoing_request(&crate::json!({"op": "give", "request": "current"})).is_none());
        assert!(outgoing_request(&crate::json!({"op": "changed"})).is_none());
    }

    #[test]
    fn missing_receipt_and_layout() {
        let account = "0123456789abcdef0123456789abcdef";
        let expected = recorded();
        let files = vault_files(account, false, false).unwrap();
        assert_eq!(expected["name"], files.name);
        assert_eq!(expected["lock"], files.lock);
        assert_eq!(expected["files"], json!(files.slots));
        assert!(vault_files(account, true, false).is_none());
        assert!(vault_files(account, false, true).is_none());
        assert!(vault_files("..", false, false).is_none());
        assert!(!vault_fresh(vec![false]));
        for i in 0..4 {
            assert_eq!(expected["fresh"][i], vault_fresh(vec![i & 2 != 0, i & 1 != 0]));
        }
    }

    #[test]
    fn grants_folders_and_rounding() {
        let expected = recorded();
        for row in expected["timings"].as_array().unwrap() {
            let left = vault_remaining(row[0].as_i64().unwrap(), 100000);
            let n = left.amount;
            let label = match left.unit.as_str() {
                "forever" => "Until revoked".into(),
                "expired" => "Expired".into(),
                "seconds" => format!("{n}s left"),
                "minutes" => format!("{n} min left"),
                "hours" => format!("{n} h left"),
                _ => panic!(),
            };
            assert_eq!(row[1], label);
        }
        let readers = vault_readers(vec!["f", "s", "s", "outside"], vec![0, 100000, 100001, 100001], Some("f"), Some("s"), 100000);
        assert_eq!(expected["readers"], json!(readers.matching));
        assert_eq!(expected["active"], readers.count);
        let counts = vault_folder_counts(vec!["f", "empty"], vec![Some("f"), None, Some("f")]);
        assert_eq!(expected["counts"], json!(counts));
        assert_eq!(expected["friends"], json!(vault_recipients(vec!["yes", "request", "no", "yes"])));
        assert_eq!(expected["peers"], json!(vault_peers(vec!["a", "b", "b", "c"], vec![true, false, false, true])));
    }

    #[test]
    fn peer_checks_follow_the_order_of_the_dart_set() {
        let tape: serde_json::Value = serde_json::from_str(include_str!("../../vectors/vault_checks_dart_v1.json")).unwrap();
        let mut kept = Vec::<String>::new();
        for (i, more) in [["one", "two", "two", "three"], ["two", "one", "one", "new"]].into_iter().enumerate() {
            let checks = vault_peer_candidates(kept.iter().map(String::as_str).chain(more).collect());
            assert_eq!(tape["checked"][i], json!(checks));
            let verified = checks.iter().map(|id| id != "two").collect();
            kept = vault_peers(checks.iter().map(String::as_str).collect(), verified);
        }
        assert_eq!(tape["retained"], json!(kept));
    }

    #[test]
    fn setup_focus_and_visibility() {
        let expected = recorded();
        for i in 0..32 {
            let (a, b, c, d, e) = (i & 1 != 0, i & 2 != 0, i & 4 != 0, i & 8 != 0, i & 16 != 0);
            assert_eq!(expected["guard"][i], vault_watch(a, b, c, d, e));
            if i < 16 {
                assert_eq!(expected["pin"][i], vault_setup(a, b, c, d));
            }
            if i < 8 {
                assert_eq!(expected["chat"][i], vault_destination(a, b, c));
            }
            if i < 6 {
                assert_eq!(expected["focus"][i], vault_focus(i >= 3, ["resumed", "inactive", "paused"][i % 3]));
            }
        }
    }
}
