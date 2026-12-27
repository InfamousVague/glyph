//! The action offered before connecting a work account. No credential is kept or returned.
use crate::{calls, text::units};

calls! {
    now {
        /// Handle a token entered in settings. The host performs the request and writes the vault.
        pub fn work_login_action(service:&str,browser:bool,input:&str,busy:bool,active:bool)->String {
            let token=units::trim(input);
            let action=if busy||!active {"stop"}
            else if service=="github"&&browser {"browser"}
            else if token.is_empty() {"empty"}
            else {
                let accepted = match service {
                    "github" => token.starts_with("github_pat_"),
                    "notion" => token.strip_prefix("ntn_").or_else(|| token.strip_prefix("secret_")).is_some_and(|t| {
                        t.len() >= 20 && t.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                    }),
                    _ => true,
                };
                if accepted { "connect" } else { "refused" }
            };
            action.into()
        }
        /// A change may be applied only while it still names the same integration.
        pub fn work_circle_current(editing:bool,same_owner:bool,same_token:bool,before:Option<bool>,now:Option<bool>)->bool{
            editing&&same_owner&&same_token&&before==now
        }
        /// Whether a space has a usable Notion reader.
        pub fn work_circle_reader(web:bool,enabled:bool,token:bool)->bool{
            !web&&enabled&&token
        }
        /// Nothing done on the old account should open a browser after a switch.
        pub fn work_login_current(mounted:bool,attempt:i64,current:i64,signed_in:bool,active:bool)->bool{
            mounted&&attempt==current&&signed_in&&active
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn two_kinds_of_sign_in_and_account_changes() {
        assert_eq!(work_login_action("github", true, "", false, true), "browser");
        assert_eq!(work_login_action("github", false, "x", false, true), "refused");
        assert_eq!(work_login_action("notion", false, "ntn_short", false, true), "refused");
        assert_eq!(work_login_action("notion", false, " ntn_01234567890123456789 ", false, true), "connect");
        assert!(!work_login_current(true, 1, 2, true, true));
        assert!(!work_circle_current(true, true, true, None, Some(false)));
        assert!(!work_circle_current(true, true, false, Some(true), Some(true)));
    }
}
