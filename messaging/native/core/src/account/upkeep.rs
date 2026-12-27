//! Password changes, backup maintenance and relisting after a relay lost its copy.
//! The device holds the keychain handles and the opened copy. A step names just the next
//! effect, so signing out during a keychain or relay operation can still cancel the write.
use super::access::Private;
use super::install::{account_copy_due, account_must_unlock, account_reseal_due, stored_words};
use super::roster::{RosterRequest, RosterState};
use super::turns::ToKeep;
use crate::{calls, names, wire};

names! {
    pub enum RosterCredentials { SignedOut, Password, Supplied, Kept }
    pub enum AccountStart { RemoveWords, Check, Resume }
    pub enum AccountSync { Unknown, Known, Take, Refresh, IfChanged, Periodic }
    pub enum AccountProfileTask { Apply, Forget, Take, Stop, Leave, Wipe }
    pub enum ProfileEffect {
        Prepare, First, StopCircles, Removal, ForgetFriends, Last, SaveFriends, JoinFriends, JoinCircles, CatchUp,
        ReleasePush, Shutdown, FinishCircles, StopSync, LeaveDrives, WipeFiles, LeaveNetworks, EraseFolders,
    }
    pub enum AccountUpkeep { First, Change, Refresh, WithPassword, Take, Relist }
    pub enum UpkeepStep {
        ReadWords, ReadKey, Recheck, Unlock, OpenKeys, Verify, Identity, Fill, Stretch, Password, Renew,
        Seed, OpenCopy, Merge, List, Notify, Skip, Done, SignedOut, HasPassword, AskPassword, Unreadable,
        ShowWords, WrongAccount, CannotList
    }
}

wire! {
    pub struct ProfileHost {
        pub store: bool, pub browser: bool, pub push: bool, pub custom: bool,
    }
    pub struct PreviousInstall {
        pub owner: String, pub identity: String, pub stretch: bool,
    }
    pub struct UpkeepHere<'a> {
        pub address: Option<&'a str>, pub browser: bool, pub accepts: bool, pub password: bool, pub force: bool,
        pub refreshed: &'a str, pub taken: &'a str, pub now: i64, pub wall: i64,
    }
    pub struct UpkeepStatus {
        pub active: bool, pub automatic: bool, pub words: bool, pub key: bool, pub ok: bool,
    }
}

calls! {
    now {
        pub fn account_roster_credentials(request: RosterRequest, address: Option<&str>, browser: bool, supplied: bool) -> RosterCredentials {
            if address.is_none() { RosterCredentials::SignedOut }
            else if super::install::account_roster_password(request, browser, supplied) { RosterCredentials::Password }
            else if supplied { RosterCredentials::Supplied }
            else { RosterCredentials::Kept }
        }
        pub fn account_roster_send(request: RosterRequest, address: Option<&str>, was: &str, leaving: u32, signed: bool) -> bool {
            signed && super::install::account_roster_current(request, address, was, leaving)
        }
        pub fn account_refusal(message: &str) -> String {
            crate::json!({"dir": "err", "err": message}).to_string()
        }
        pub fn account_refresh_identity(forgot: bool) -> Option<Vec<u8>> {
            (!forgot).then(crate::crypto::new_key)
        }
        pub fn account_start(browser: bool, cleaned: bool, signed_in: bool) -> AccountStart {
            if browser && !cleaned { AccountStart::RemoveWords }
            else if signed_in { AccountStart::Check }
            else { AccountStart::Resume }
        }
        pub fn account_automatic_choice(failed: bool, signed_in: bool) -> Option<ToKeep> {
            if failed && signed_in { return None; }
            Some(ToKeep { name: "acct_pw_auto".into(), value: if failed { "" } else { "yes" }.into() })
        }
        pub fn account_restore_from(address: Option<&str>, owner: &str, excluded: &str, identity: Option<&[u8]>, key: bool, password: bool, sealed: bool) -> PreviousInstall {
            let current = identity.filter(|_| address.is_some()).and_then(crate::crypto::public_key).and_then(|key| crate::crypto::name_of(&key));
            PreviousInstall {
                owner: address.unwrap_or(owner).into(), identity: current.unwrap_or_else(|| excluded.into()),
                stretch: !key && super::install::account_needs_stretch(password, sealed),
            }
        }
        pub fn account_resume_attempt(words: bool, address: &str, last: &str, now: i64) -> Option<ToKeep> {
            if !words { return None; }
            super::install::account_resume_day(address, last, now).map(|value| ToKeep { name: "acct_resumed".into(), value })
        }
        pub fn account_ready_to_check(connected: bool, checking: bool, signed_in: bool) -> bool {
            connected && !checking && signed_in
        }
        pub fn account_ready_to_resume(connected: bool, signed_in: bool) -> bool {
            connected && !signed_in
        }
        /// The timer checks for changes after merging. A successful roster check also arms the timer.
        pub fn account_sync(standing: Option<RosterState>, active: bool, unknown: bool) -> Vec<AccountSync> {
            use AccountSync::*;
            if !active { return vec![]; }
            match standing {
                None => vec![Take, IfChanged],
                Some(RosterState::Unknown) if !unknown => vec![Unknown],
                Some(RosterState::Listed | RosterState::ListAgain) if unknown => vec![Known, Take, Refresh, Periodic],
                Some(RosterState::Listed | RosterState::ListAgain) => vec![Take, Refresh, Periodic],
                _ => vec![],
            }
        }
        pub fn account_profile_effects(task: AccountProfileTask, host: ProfileHost) -> Vec<ProfileEffect> {
            use ProfileEffect::*;
            use AccountProfileTask::*;
            match task {
                Apply | Forget | Take if !host.store => vec![],
                Apply => vec![Prepare, First, StopCircles, Last, SaveFriends],
                // Persist any rooms that were just heard before taking the snapshot to forget.
                Forget => vec![StopCircles, Removal, First, ForgetFriends, Last, SaveFriends],
                Take => vec![JoinFriends, JoinCircles, CatchUp],
                Stop if host.push => vec![ReleasePush, Shutdown, FinishCircles],
                Stop => vec![Shutdown, FinishCircles],
                Leave | Wipe if host.browser => vec![],
                Leave if host.custom => vec![LeaveDrives],
                Leave => vec![StopSync, LeaveDrives],
                Wipe => vec![WipeFiles, LeaveNetworks, EraseFolders],
            }
        }
        pub fn account_exit_keys() -> Vec<String> {
            vec![crate::packets::prekeys::SECRETS.into(), "circle_keys".into()]
        }
        pub fn account_ended(restarted: bool, note: Option<&str>) -> bool {
            !restarted && note.is_some()
        }
        pub fn account_kept_words(text: Option<&str>) -> Option<Vec<Private>> {
            let words = stored_words(text?)?;
            Some(words.text().split(' ').map(|w| Private(String::from(w).into())).collect())
        }
        pub fn account_unchanged_words(words: &str, reread: Option<&str>) -> bool {
            reread == Some(words)
        }
        pub fn account_begin_upkeep(task: AccountUpkeep, here: UpkeepHere) -> UpkeepStep {
            use AccountUpkeep::*;
            use UpkeepStep::*;
            let address = here.address.unwrap_or_default();
            match task {
                Change => Unlock,
                WithPassword => OpenKeys,
                First | Relist if address.is_empty() => SignedOut,
                Relist if account_must_unlock(here.browser, here.password) => if here.password { OpenKeys } else { AskPassword },
                Refresh if !account_reseal_due(address, here.refreshed, here.now, here.force) => Skip,
                Take if !here.accepts || !account_copy_due(address, here.browser, here.taken, here.wall, here.force) => Skip,
                First | Refresh | Take | Relist => ReadWords,
            }
        }
        pub fn account_upkeep_step(task: AccountUpkeep, after: UpkeepStep, status: UpkeepStatus) -> UpkeepStep {
            use AccountUpkeep::*;
            use UpkeepStep::*;
            match (task, after) {
                (First, ReadWords) if !status.automatic || !status.words => HasPassword,
                (First, ReadWords) => Identity,
                (First, Identity) => Fill,
                (First, Fill) | (Change, Unlock) => Stretch,
                (First, Stretch) if status.active && status.automatic => Password,
                (Change, Stretch) if status.active => Fill,
                (First | Change, Stretch) => SignedOut,
                (Change, Fill) => Password,
                (First | Change, Password) | (Relist, List) => Notify,
                (_, Notify | Merge) => Done,
                (Refresh | Relist, ReadWords) => ReadKey,
                (Relist, ReadKey) if !status.words => Unreadable,
                (Relist, ReadKey) if !status.key => ShowWords,
                (Refresh, ReadKey) if status.words && status.key => Recheck,
                (Refresh, Recheck) if !status.ok => Skip,
                (Relist, ReadKey | OpenKeys) if !status.active => SignedOut,
                (Take, ReadWords) if !status.words => Skip,
                (Take, ReadWords) | (Relist, ReadKey | OpenKeys) | (WithPassword, OpenKeys) | (Refresh, Recheck) => {
                    if status.active { Verify } else { Skip }
                }
                (Relist, Verify) if !status.ok => WrongAccount,
                (Take, Verify) if status.ok => Seed,
                (Take, Seed) if status.active => OpenCopy,
                (Take, OpenCopy) if status.active && status.ok => Merge,
                (Relist | WithPassword | Refresh, Verify) if status.ok => Identity,
                (Relist, Identity) if !status.active => CannotList,
                (Relist | WithPassword | Refresh, Identity) if status.active => Fill,
                (Relist | WithPassword | Refresh, Fill) => Renew,
                (Relist, Renew) => if status.ok { List } else { CannotList },
                (Refresh | WithPassword, Renew) if status.ok => Done,
                _ => Skip,
            }
        }
        pub fn account_copy_stamp(at: i64) -> ToKeep {
            ToKeep { name: "acct_taken".into(), value: at.to_string() }
        }
        pub fn account_renew_error(password: bool, unreadable: bool, active: bool) -> bool {
            password || (!unreadable && active)
        }
        pub fn account_discard_secret(left: u32, since: u32, address: Option<&str>) -> bool {
            left != since && address.is_none()
        }
        pub fn account_forget_buddies(restore: bool, current: bool, was: Option<&str>, id: &str) -> bool {
            restore && current && was != Some(id)
        }
        pub fn account_previous_owner(previous: Option<&str>, address: Option<&str>, stored: &str) -> String {
            previous.or(address).unwrap_or(stored).into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;
    use crate::time::day;

    // Port calls from the Dart account methods before moving their ordering into the core.
    #[test]
    fn upkeep_matches_device_traces() {
        use UpkeepStep::*;
        let rows = Json::read(include_str!("../../vectors/account_upkeep_v1.json")).unwrap();
        for row in rows.list().unwrap() {
            let fields = row.list().unwrap();
            let mode = fields[0].str().unwrap();
            let scenario = fields[1].str().unwrap();
            let task = AccountUpkeep::named(mode).unwrap_or(AccountUpkeep::Relist);
            let fresh = scenario == "fresh";
            let now = 1_800_000_000_000;
            let today = day(now);
            let taken = now.to_string();
            let mut step = account_begin_upkeep(
                task,
                UpkeepHere {
                    address: (scenario != "none").then_some("A"),
                    browser: scenario == "web",
                    accepts: true,
                    password: mode == "RelistWithPassword",
                    force: false,
                    now,
                    wall: now,
                    refreshed: if fresh { &today } else { "" },
                    taken: if fresh { &taken } else { "" },
                },
            );
            let mut trace = vec![];
            let mut status = UpkeepStatus { active: scenario != "left", automatic: scenario != "manual", words: false, key: false, ok: true };
            let outcome = loop {
                assert!(trace.len() < 15);
                match step {
                    ReadWords => {
                        trace.push("words");
                        status.words = scenario != "nowords";
                    }
                    ReadKey => {
                        trace.push("key");
                        status.key = scenario != "nokey";
                    }
                    Recheck => {
                        trace.push("words");
                        status.ok = scenario != "changed";
                    }
                    OpenKeys | Unlock => {
                        trace.push("unlock");
                        if scenario == "none" {
                            break "error";
                        }
                        status.key = true;
                        status.words = true;
                    }
                    Verify => status.ok = scenario != "other" || mode.ends_with("Password"),
                    Identity => {
                        trace.push("identity");
                        status.active &= scenario != "depart";
                    }
                    Fill => trace.push("fill"),
                    Stretch => trace.push("stretch"),
                    Password => trace.push("password"),
                    Renew => {
                        trace.push("renew");
                        status.ok = scenario != "failed";
                    }
                    Seed => trace.push("seed"),
                    OpenCopy => {
                        trace.push("open");
                        status.ok = scenario != "badcopy";
                    }
                    Merge => trace.extend(["stamp", "merge"]),
                    List => trace.push("add"),
                    Notify => trace.push("notify"),
                    Skip => break "false",
                    Done if trace.contains(&"notify") => break "ok",
                    Done => break "true",
                    _ => break "error",
                }
                step = account_upkeep_step(task, step, status.clone());
            };
            assert_eq!(trace.join(","), fields[2].str().unwrap(), "{mode}/{scenario}");
            assert_eq!(outcome, fields[3].str().unwrap(), "{mode}/{scenario}");
        }
    }

    #[test]
    fn browser_needs_credentials_except_when_leaving() {
        use RosterCredentials::*;
        assert_eq!(account_roster_credentials(RosterRequest::Delete, None, true, true), SignedOut);
        assert_eq!(account_roster_credentials(RosterRequest::Add, Some("A"), true, false), Password);
        assert_eq!(account_roster_credentials(RosterRequest::Add, Some("A"), true, true), Supplied);
        assert_eq!(account_roster_credentials(RosterRequest::Leave, Some("A"), true, false), Kept);
        assert!(account_roster_send(RosterRequest::Leave, Some("A"), "A", 1, true));
        assert!(!account_roster_send(RosterRequest::Add, Some("A"), "A", 1, true));
        assert!(!account_roster_send(RosterRequest::Leave, Some("A"), "A", 0, false));
        assert_eq!(account_refusal("no"), r#"{"dir":"err","err":"no"}"#);
        assert!(account_refresh_identity(true).is_none());
        assert!(account_refresh_identity(false).is_some_and(|key| crate::crypto::key_fits(&key)));
    }

    #[test]
    fn a_roster_check_and_a_periodic_turn_are_different() {
        use AccountSync::*;
        assert_eq!(account_sync(None, true, false), [Take, IfChanged]);
        assert_eq!(account_sync(Some(RosterState::Unknown), true, false), [Unknown]);
        assert!(account_sync(Some(RosterState::Unknown), true, true).is_empty());
        assert_eq!(account_sync(Some(RosterState::ListAgain), true, true), [Known, Take, Refresh, Periodic]);
        assert!(account_sync(Some(RosterState::Listed), false, false).is_empty());
        assert!(account_sync(Some(RosterState::Removed), true, false).is_empty());
        assert!(!account_ready_to_resume(true, true));
        assert!(!account_ready_to_check(true, true, true));
        assert!(account_resume_attempt(false, "", "", 0).is_none());
        assert_eq!(account_start(true, false, true), AccountStart::RemoveWords);
        assert_eq!(account_start(true, true, false), AccountStart::Resume);
    }

    #[test]
    fn profile_cleanup_order_keeps_new_and_old_owners_apart() {
        use ProfileEffect::*;
        let mut here = ProfileHost { browser: false, push: true, custom: false, store: true };
        assert_eq!(account_profile_effects(AccountProfileTask::Stop, here.clone()), [ReleasePush, Shutdown, FinishCircles]);
        assert_eq!(account_profile_effects(AccountProfileTask::Wipe, here.clone()), [WipeFiles, LeaveNetworks, EraseFolders]);
        assert_eq!(
            account_profile_effects(AccountProfileTask::Forget, here.clone()),
            [StopCircles, Removal, First, ForgetFriends, Last, SaveFriends]
        );
        assert_eq!(account_profile_effects(AccountProfileTask::Apply, here.clone()), [Prepare, First, StopCircles, Last, SaveFriends]);
        assert_eq!(account_profile_effects(AccountProfileTask::Take, here.clone()), [JoinFriends, JoinCircles, CatchUp]);
        here.browser = true;
        assert!(account_profile_effects(AccountProfileTask::Wipe, here.clone()).is_empty());
        assert!(account_profile_effects(AccountProfileTask::Leave, here).is_empty());
        assert!(account_automatic_choice(true, true).is_none());
        assert!(account_ended(false, Some("deleted")));
        assert!(!account_ended(false, None));
    }

    #[test]
    fn leaving_stops_stale_writes() {
        assert!(!account_unchanged_words("old", Some("new")));
        assert!(account_discard_secret(3, 2, None));
        assert!(!account_discard_secret(3, 2, Some("another")));
        assert!(account_renew_error(true, true, false));
        assert!(!account_renew_error(false, false, false));
        assert!(!account_forget_buddies(true, false, Some("old"), "new"));
        assert_eq!(account_previous_owner(Some("origin"), Some("here"), "disk"), "origin");
    }
}
