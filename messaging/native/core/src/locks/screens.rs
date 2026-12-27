//! The pad, prompts and vault pages. Proof of identity and the open vault
//! belong to the lock and vault themselves. Pages never hold that authority.
use crate::text::units;
use crate::{calls, wire};

wire! {
    pub struct LockDelay {
        pub count: i64,
        pub minutes: bool,
    }
    pub struct VaultTickState {
        pub now: i64,
        pub last: i64,
        pub active: bool,
        pub card: bool,
        pub verified: bool,
        pub expires: Option<i64>,
        pub once: bool,
        pub elapsed: i64,
        pub reading: bool,
    }
    pub struct VaultSelection {
        pub selected: Option<String>,
        pub shown: bool,
    }
    pub struct VaultSave {
        pub page: String,
        /// Positions in the grants as they were before the save.
        pub affected: Vec<u32>,
    }
}

calls! {
    now {
        /// The standalone sign-in note replaces a previous local lock.
        pub fn lock_superseded(set: bool, standalone: bool, note: &str) -> bool {
            set && standalone && !note.is_empty()
        }
        /// An ordinary PIN or a one-time code of the specified length.
        pub fn lock_digits(typed: &str, digits: Option<u32>) -> bool {
            match digits {
                None => super::lock::is_pin(typed),
                Some(n) => n != 0 && typed.len() == n as usize && typed.bytes().all(|c| c.is_ascii_digit()),
            }
        }
        pub fn lock_second(has_keys: bool, can_key: bool, has_code: bool) -> String {
            if has_keys && can_key { "key" }
            else if has_keys && !has_code { "unavailable" }
            else { "code" }.into()
        }
        pub fn lock_delay(milliseconds: i64) -> LockDelay {
            let seconds = (milliseconds / 1000).max(1);
            LockDelay {count:if seconds < 60 {seconds} else {(seconds + 59) / 60},minutes:seconds >= 60}
        }
        /// The next pad action after submitting a PIN. The old PIN is checked by the lock.
        pub fn lock_pin_action(mode: &str, known: bool, checked: Option<bool>, same: Option<bool>) -> String {
            match mode {
                "change" | "ask" | "off" if !known => match checked {
                    None => "check",
                    Some(false) => "retry",
                    Some(true) => match mode {"ask" => "accept", "off" => "remove", _ => "choose"},
                }
                "set" | "change" => match same {None => "repeat", Some(false) => "mismatch", Some(true) => "save"},
                _ => "cancel",
            }.into()
        }
        /// When replacing keys a declined biometric prompt cancels this try. On
        /// a phone signing in another device it falls back to the PIN or password.
        pub fn lock_prompt(replacing: bool, has_pin: bool, biometric: bool, available: bool, answer: Option<bool>, no_password: bool) -> String {
            if (!has_pin || biometric) && available {
                match answer {
                    None => return "biometric".into(),
                    Some(false) if replacing => return "cancel".into(),
                    Some(true) => return if replacing && !no_password {"password"} else {"continue"}.into(),
                    Some(false) => {}
                }
            }
            if has_pin {"pin"} else if replacing && no_password {"continue"} else {"password"}.into()
        }
        /// Creating a PIN leaves the vault closed. Ask for proof on the next try.
        pub fn vault_prompt(force_pin: bool, can_biometric: bool, has_pin: bool) -> String {
            if !force_pin && can_biometric {"biometric"} else if has_pin {"pin"} else {"setup"}.into()
        }
        /// Rechecked both before and after waiting for the window or the device store.
        pub fn vault_current(mounted: bool, same_try: bool, grant: bool, same_account: bool, locked: bool, plugin: bool) -> bool {
            mounted && same_try && grant && same_account && !locked && plugin
        }
        pub fn vault_recent(now: i64, last: i64) -> bool {
            now >= last && now.saturating_sub(last) < 60_000
        }
        /// The periodic check seals first. Reading again must never consume a one-time grant.
        pub fn vault_tick(state: VaultTickState) -> String {
            let VaultTickState { now, last, active, card, verified, expires, once, elapsed, reading } = state;
            if !active || !vault_recent(now,last) || card && !verified || expires.is_some_and(|t| t != 0 && t <= now) {"seal"}
            else if expires.is_some() && !once && elapsed >= 10_000 && !reading {"read"}
            else {"keep"}.into()
        }
        /// Reveal applies to one item and one value. Compare values in place to avoid copying a secret to the page model.
        pub fn vault_selection(items: Vec<String>, previous: Option<&str>, same_value: bool, shown: bool) -> VaultSelection {
            let selected = if items.len() == 1 { items.into_iter().next() } else { items.into_iter().find(|id| Some(id.as_str()) == previous) };
            let shown = shown && same_value && previous.is_some() && selected.as_deref() == previous;
            VaultSelection {selected,shown}
        }
        pub fn vault_back(page: &str, items: u32, selected: bool) -> String {
            match page {
                "received" if items > 1 && selected => "clear",
                "received" | "home" => "seal",
                _ => "home",
            }.into()
        }
        pub fn vault_save_page(title: &str, has_value: bool, id: &str, folder: Option<&str>, old_folder: Option<&str>, targets: Vec<&str>, chat: bool) -> Option<VaultSave> {
            if units::trim(title).is_empty() || !has_value { return None; }
            let affected = targets.into_iter().enumerate().filter_map(|(index,target)| {
                (target == id || Some(target) == folder || Some(target) == old_folder).then_some(index as u32)
            }).collect();
            Some(VaultSave {page:if chat {"confirmText"} else {"detail"}.into(),affected})
        }
        /// Check again before sending a card and undo a grant when the send failed.
        pub fn vault_card_action(verified: bool, sent: Option<bool>, closed: bool) -> String {
            match sent {
                Some(true) => "access",
                Some(false) if !closed => "revoke",
                None if verified && !closed => "send",
                _ => "deny",
            }.into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_second_step_and_wait() {
        assert!(lock_digits("9876", None));
        assert!(!lock_digits("987", None));
        assert!(!lock_digits("123456789", None));
        assert!(!lock_digits("1234a6", Some(6)));
        assert!(lock_digits("123456", Some(6)));
        assert_eq!(lock_pin_action("off", false, None, None), "check");
        assert_eq!(lock_pin_action("off", false, Some(false), None), "retry");
        assert_eq!(lock_pin_action("off", false, Some(true), None), "remove");
        assert_eq!(lock_pin_action("ask", false, Some(true), None), "accept");
        assert_eq!(lock_pin_action("change", false, Some(true), None), "choose");
        assert_eq!(lock_pin_action("change", true, None, None), "repeat");
        assert_eq!(lock_pin_action("change", true, None, Some(false)), "mismatch");
        assert_eq!(lock_pin_action("change", true, None, Some(true)), "save");
        assert_eq!(lock_second(true, true, true), "key");
        assert_eq!(lock_second(true, false, true), "code");
        assert_eq!(lock_second(true, false, false), "unavailable");
        assert_eq!(lock_delay(1), LockDelay { count: 1, minutes: false });
        assert_eq!(lock_delay(60_999), LockDelay { count: 1, minutes: true });
        assert_eq!(lock_delay(61_000), LockDelay { count: 2, minutes: true });
    }

    #[test]
    fn each_prompt_has_its_own_fallback() {
        assert_eq!(lock_prompt(true, true, false, true, None, false), "pin");
        assert_eq!(lock_prompt(true, true, true, true, Some(false), false), "cancel");
        assert_eq!(lock_prompt(true, true, true, true, Some(true), false), "password");
        assert_eq!(lock_prompt(true, false, false, false, None, true), "continue");
        assert_eq!(lock_prompt(false, false, false, true, Some(false), true), "password");
        assert_eq!(lock_prompt(false, true, true, true, Some(false), true), "pin");
        assert_eq!(vault_prompt(true, true, false), "setup");
        assert_eq!(vault_prompt(true, true, true), "pin");
        assert_eq!(vault_prompt(false, true, true), "biometric");
        assert!(!vault_current(true, false, true, true, false, true));
        assert!(!vault_current(true, true, true, false, false, true));
        assert!(!vault_current(true, true, true, true, true, true));
        assert!(vault_current(true, true, true, true, false, true));
    }

    #[test]
    fn expiry_beats_a_refresh_and_a_new_item_stays_hidden() {
        let tick = |now, expires, once| {
            vault_tick(VaultTickState {
                now,
                last: 1,
                active: true,
                card: true,
                verified: true,
                expires: Some(expires),
                once,
                elapsed: 10_000,
                reading: false,
            })
        };
        assert_eq!(tick(0, 0, false), "seal");
        assert_eq!(tick(60_000, 0, false), "read");
        assert_eq!(tick(60_001, 0, false), "seal");
        assert_eq!(tick(40_000, 40_000, false), "seal");
        assert_eq!(tick(40_000, 40_001, true), "keep");
        let remote = |id: &str, same| vault_selection(vec![id.into()], Some("a"), same, true);
        assert!(!remote("a", false).shown);
        assert!(!remote("b", true).shown);
        assert!(remote("a", true).shown);
        assert_eq!(vault_back("received", 2, true), "clear");
        assert_eq!(vault_back("received", 2, false), "seal");
        assert_eq!(vault_card_action(false, None, false), "deny");
        assert_eq!(vault_card_action(false, Some(false), false), "revoke");
        assert_eq!(vault_card_action(false, Some(false), true), "deny");
        let targets = vec!["a", "b", "old", "new"];
        let save = vault_save_page("a", true, "a", Some("new"), Some("old"), targets, true).unwrap();
        assert_eq!(save.affected, [0, 2, 3]);
        assert_eq!(save.page, "confirmText");
    }
}
