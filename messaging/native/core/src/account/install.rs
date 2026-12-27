//! Decisions about this installation before and after a sign in. A snapshot is read after each await so that leaving
//! an account invalidates outstanding work immediately. Secrets themselves stay in the host key store.
use super::{
    access, afresh, devices, entry::Do, kept, outside::RecordHere, shared_parts::integer, standings::Standings, strangers, things, turns::ToKeep,
};
use crate::json::Json;
use crate::text::units::length;
use crate::time::{MINUTE, SECOND, day};
use crate::{calls, names, wire};

names! {
    pub enum AccountClear {
        Friends, Mine, Curl, LeaveDrive, Put, LeaveGithub, LeaveWork, LeaveImages, Exclude, ClearChoice, ClearSecret,
        ImagesKey, GithubKey, WorkKey, ClearIfKept, WaitDrive, Prekeys, CircleKeys, Direct, RelayHost, Ledger, LedgerFiles,
        Routes, WaitFriends, LegacyLedger
    }
    pub enum AccountChannel { Want, Follow, WaitUp, Probe, Redial, WaitAgain, Send, Receive, Reset, Answer, Unanswered, Unavailable }
    pub enum AccountExit { SignOut, Delete, Removed }
    pub enum ExitAction {
        LeaveList, RequireWords, ReleaseName, DeleteAccount, StopAll, ForgetAccount, RenewIdentity, ForgetProfile, ClearKeys,
        WipeProfile, WipeStore, Restart
    }
}

wire! {
    pub struct ExitPlan {
        pub actions: Vec<ExitAction>, pub note: Option<String>, pub wait: Option<i64>,
    }
    pub struct AccountInstall {
        pub address: Option<String>, pub signed_in: bool, pub automatic: bool, pub joined: i64, pub words: bool, pub unprotected: bool,
    }
    pub struct AccountTimings {
        pub keeping: i64, pub sign_out: i64, pub release_push: i64, pub network: i64, pub hub: i64, pub poll: i64, pub connect: i64,
        pub alive: i64, pub answer: i64, pub recovery: i64, pub again: i64, pub watch: i64, pub watch_first: i64, pub list: i64,
        pub settle: i64, pub forget: i64, pub most: u32, pub approval: i64,
    }
    pub struct LeftOnDevice {
        pub kept: String, pub said: String, pub write: bool,
    }
    pub struct AccountCleanup {
        pub act: AccountClear, pub name: String, pub value: String, pub optional: bool,
    }
    pub struct AccountForget {
        pub owner: Option<ToKeep>, pub here: Vec<ToKeep>, pub exclude: String, pub lists: Vec<String>, pub before: Vec<String>,
        pub recovery: String, pub mine: String, pub was: String,
    }
    pub struct ProfileWrites {
        pub first: Vec<ToKeep>, pub after: Vec<ToKeep>, pub friends: String,
    }
    pub struct RecoverySchedule {
        pub dropped: bool, pub underway: bool, pub at_start: bool, pub first: Option<i64>, pub retry: Option<i64>,
    }
    pub struct RecoveryFolder {
        pub name: String, pub parent: Option<String>,
    }
    pub struct RecoveryStatus {
        pub previous: Option<String>,
        pub at: i64, pub done: bool, pub switched: bool, pub relay: Option<String>, pub contested: bool,
        pub friends_told: i64, pub friends_of: Option<i64>, pub circles_told: i64, pub circles_of: Option<i64>,
        pub computers: bool, pub files_copied: i64, pub files_of: Option<i64>, pub drive_done: bool, pub problem: Option<String>,
    }
}

calls! {
    now {
        pub fn account_install(address: &str, automatic: &str, joined: &str, browser: bool) -> AccountInstall {
            let signed_in = !address.is_empty();
            let automatic = signed_in && automatic == "yes";
            AccountInstall {
                address: signed_in.then(|| address.into()),
                signed_in,
                automatic,
                joined: integer(joined).unwrap_or_default(),
                words: signed_in && !browser,
                unprotected: automatic && !browser,
            }
        }
        pub fn account_continues(left: u32, since: u32, leaving: u32, address: Option<&str>, active: Option<&str>, resuming: bool) -> bool {
            left == since && leaving == 0 && (active.is_none() || address == active) && !(resuming && address.is_some())
        }
        pub fn account_keeps_words(browser: bool) -> bool {
            !browser
        }
        /// The vault holds canonical words. Typed words may be normalized elsewhere, but a damaged vault entry must not be.
        pub fn account_words_valid(kept: &str) -> bool {
            stored_words(kept).is_some()
        }
        /// A paired computer must ask before changing identities. If the store can't be read, ask too.
        pub fn account_identity_changes(current: Option<&[u8]>, next: &str) -> bool {
            use crate::crypto::{name_of, public_key};
            let name = |scalar: &[u8]| name_of(&public_key(scalar)?);
            let next = crate::files::unhex(next).map(zeroize::Zeroizing::new);
            current.and_then(name).is_none_or(|was| next.is_none_or(|scalar| name(&scalar) != Some(was)))
        }
        pub fn account_restore_moved(from: &str, was: &str, next: &str, current: Option<&str>) -> bool {
            !from.is_empty() && !was.is_empty() && was != next && current == Some(next)
        }
        pub fn account_needs_stretch(password: bool, sealed: bool) -> bool {
            password && !sealed
        }
        pub fn account_must_unlock(browser: bool, password: bool) -> bool {
            browser || password
        }
        pub fn account_part_of(address: &str, words: &str) -> bool {
            access::account_address(words).as_deref() == Some(address)
        }
        pub fn account_roster_password(request: super::roster::RosterRequest, browser: bool, keys: bool) -> bool {
            browser && !keys && !leaving(request)
        }
        pub fn account_roster_current(request: super::roster::RosterRequest, address: Option<&str>, was: &str, in_flight: u32) -> bool {
            address == Some(was) && (leaving(request) || in_flight == 0)
        }
        pub fn account_vouchable(account: &str, hub: &str) -> bool {
            !account.is_empty() && !hub.is_empty()
        }
        pub fn account_deleted(reply: &str) -> bool {
            Json::read(reply).and_then(|r| r.get("ok").and_then(Json::bool)) == Some(true)
        }
        pub fn account_active(address: &str, expected: &str, leaving: u32) -> bool {
            leaving == 0 && !address.is_empty() && address == expected
        }
        pub fn account_catch_up(friends: u32) -> bool {
            friends > 0
        }
        pub fn account_number(kept: &str) -> Option<String> {
            (length(kept) != 32).then(devices::new_number)
        }
        pub fn account_automatic_password() -> String {
            crate::files::hex(&crate::crypto::random::<24>())
        }
        pub fn account_resume_day(address: &str, last: &str, now: i64) -> Option<String> {
            let today = day(now);
            (address.is_empty() && last != today).then_some(today)
        }
        pub fn account_join_time(kept: &str, now: i64) -> Option<String> {
            kept.is_empty().then(|| now.to_string())
        }
        pub fn account_check_before(first: bool, answer: &str) -> bool {
            first && Json::read(answer).and_then(|j| j.get("known").and_then(Json::bool)) == Some(false)
        }
        pub fn account_copy_due(address: &str, browser: bool, last: &str, now: i64, force: bool) -> bool {
            !address.is_empty() && !browser && (force || access::account_take_due(integer(last).unwrap_or(0), now))
        }
        pub fn account_reseal_due(address: &str, last: &str, now: i64, force: bool) -> bool {
            !address.is_empty() && (force || access::account_renew_due(last, now))
        }
        pub fn account_changed(profile: &str, last: &str) -> bool {
            access::account_holds(profile) != last
        }
        pub fn account_timings() -> AccountTimings {
            AccountTimings {
                keeping: 30 * MINUTE,
                sign_out: 6 * SECOND,
                release_push: 300,
                network: 12 * SECOND,
                hub: 20 * SECOND,
                poll: 250,
                connect: 10 * SECOND,
                alive: 5 * SECOND,
                answer: 25 * SECOND,
                recovery: afresh::FIRST_TURN,
                again: afresh::AGAIN,
                watch: strangers::LOOK,
                watch_first: strangers::FIRST,
                list: strangers::ASK,
                settle: strangers::SETTLE,
                forget: strangers::FORGET,
                most: strangers::MOST as u32,
                approval: devices::WAITS,
            }
        }
        pub fn account_wait_hub(elapsed: i64, within: i64) -> Option<i64> {
            (elapsed < within).then_some(account_timings().poll)
        }
        pub fn account_platform(platform: &str, browser: bool) -> String {
            if browser {
                "web"
            } else if matches!(platform, "android" | "ios" | "macos" | "windows") {
                platform
            } else {
                "linux"
            }
            .into()
        }
        /// Probe before sending. A silent link is reopened first. If the request itself went missing,
        /// reconnect for the next request without repeating an operation the relay may already have acted on.
        pub fn account_channel(after: Option<AccountChannel>, ok: bool) -> AccountChannel {
            use AccountChannel::*;
            match after {
                None => Want,
                Some(Want) => if ok { Follow } else { Unavailable },
                Some(Follow) => WaitUp,
                Some(WaitUp) => Probe,
                Some(Probe) => if ok { Send } else { Redial },
                Some(Redial) => WaitAgain,
                Some(WaitAgain) => Send,
                Some(Send) => if ok { Receive } else { Unavailable },
                Some(Receive) => if ok { Answer } else { Reset },
                Some(Reset) => Unanswered,
                Some(done @ (Answer | Unanswered | Unavailable)) => done,
            }
        }
        pub fn account_unasked(dir: Option<&str>) -> bool {
            matches!(dir, Some("acct-ask" | "acct-go"))
        }
        pub fn account_reply(dir: Option<&str>, reply: Option<&str>, about: Option<&str>) -> bool {
            reply == dir || reply == Some("err") && about == dir
        }
        pub fn account_reply_error(reply: Option<&str>, error: Option<&str>) -> Option<String> {
            (reply == Some("err")).then(|| error.unwrap_or("That did not work.").into())
        }
        /// Local deletion must not start before a successful relay deletion. A lost answer to a device leaving
        /// the roster, however, never prevents a local sign-out.
        pub fn account_exit(reason: AccountExit, standalone: bool, browser: bool, everything: bool, signed_in: bool, named: bool) -> ExitPlan {
            use ExitAction::*;
            let mut actions = vec![];
            let mut wait = None;
            let note = match reason {
                AccountExit::Delete => {
                    if !signed_in {
                        return ExitPlan { actions, note: None, wait };
                    }
                    actions.push(RequireWords);
                    if named {
                        actions.push(ReleaseName);
                    }
                    actions.push(DeleteAccount);
                    Some("deleted")
                }
                AccountExit::Removed => Some("removed"),
                AccountExit::SignOut => {
                    if signed_in {
                        actions.push(LeaveList);
                        wait = browser.then(|| account_timings().sign_out);
                    }
                    account_should_wipe(standalone, browser, everything).then_some("signed-out")
                }
            };
            if note.is_some() {
                actions.push(StopAll);
                if account_keeps_words(browser) {
                    actions.extend([ForgetAccount, ClearKeys]);
                }
                actions.extend([WipeProfile, WipeStore]);
            } else {
                actions.extend([ForgetAccount, RenewIdentity, ForgetProfile]);
            }
            actions.push(Restart);
            ExitPlan { actions, note: note.map(String::from), wait }
        }
        pub fn account_should_wipe(standalone: bool, browser: bool, everything: bool) -> bool {
            standalone && (everything || browser)
        }
        pub fn account_cleanup(address: &str, current: bool, drive: bool) -> Vec<AccountCleanup> {
            cleanup(address, current, drive)
        }
        pub fn account_forget(address: &str) -> AccountForget {
            forget(address)
        }
        /// Only customizable pieces have a per-account choice to move.
        pub fn account_choice_pieces(ids: Vec<String>, counts: Vec<u32>) -> Vec<String> {
            ids.into_iter().zip(counts).filter_map(|(id,n)| (n>0).then_some(id)).collect()
        }
        pub fn account_profile_fresh(paired: bool, username: Option<&str>, friends: bool, circles: bool, links: bool) -> bool {
            !paired && username.is_none() && !friends && !circles && !links
        }
        pub fn account_device_name(browser: Option<&str>, host: &str, platform: &str) -> String {
            if let Some(name) = browser {
                return name.into();
            }
            let kind = match platform {
                "android" => "Android phone",
                "ios" => "iPhone",
                "macos" => "Mac",
                "windows" => "Windows PC",
                _ => "Computer",
            };
            if host.is_empty() || host == "localhost" { kind.into() } else { format!("{kind} · {host}") }
        }
        pub fn account_profile_apply(username: &str, display: &str, bio: &str, key: &str, circles: &str, friends: &str) -> ProfileWrites {
            let mut first = vec![keep("me_username", username), keep("me_display", display), keep("me_bio", bio)];
            if length(key) == 64 {
                first.push(keep("kept_key", key));
            }
            let after = vec![keep("circles", circles), keep("circles_gone", "[]"), keep("circles_left_at", "{}"), keep("buddies_gone", "{}")];
            ProfileWrites { first, after, friends: friends.into() }
        }
        pub fn account_profile_forget(standalone: bool, empty: Vec<ToKeep>, kept: Vec<ToKeep>) -> ProfileWrites {
            profile_forget(standalone, empty, kept)
        }
        pub fn account_network_folders() -> Vec<String> {
            ["tdlib", "signal", "whatsapp", "matrix", "gmessages"].map(String::from).into()
        }
        pub fn account_wipe_folders(home: &str, helpers: Vec<String>) -> Vec<String> {
            ["recordings", "voicechanger", "relay"]
                .map(String::from)
                .into_iter()
                .chain(account_network_folders())
                .chain(helpers)
                .map(|name| format!("{home}/{name}"))
                .collect()
        }
        pub fn account_quiet(key: &str) -> bool {
            key == things::AFTER || key.starts_with("shared_")
        }
        pub fn account_can_put(was: Option<RecordHere>, now: RecordHere, look: u32) -> bool {
            was.is_some_and(|was| {
                was.look == look
                    && was.account == now.account
                    && was.after == now.after
                    && was.parts == now.parts
            })
        }
        pub fn standings_load(kept: &str, undated: Vec<&str>, now: i64) -> LeftOnDevice {
            let (result, write) = Standings::load(kept, &undated, now);
            view(&result, write, kept, &undated)
        }
        pub fn standings_left(kept: &str, id: &str, at: Option<i64>, came: i64, mine: bool, now: i64) -> LeftOnDevice {
            let (mut it, _) = Standings::load(kept, &[], now);
            let write = it.left(id, at, came, mine, now);
            view(&it, write, kept, &[id])
        }
        pub fn standings_since(kept: &str, id: &str, at: i64) -> bool {
            Standings::load(kept, &[], 0).0.left_since(id, at)
        }
        pub fn standings_after(kept: &str, id: &str, now: i64) -> i64 {
            Standings::load(kept, &[], now).0.after(id, now)
        }
        pub fn recovery_unpair(android: bool, standalone: bool) -> bool {
            android && !standalone
        }
        pub fn recovery_folder(path: &str) -> RecoveryFolder {
            match path.rsplit_once('/') {
                Some((parent, name)) => RecoveryFolder { name: name.into(), parent: Some(parent.into()) },
                None => RecoveryFolder { name: path.into(), parent: None },
            }
        }
        /// A completed record still needs to be checked once at startup. An account change invalidates
        /// both the record and any retry, including a retry that had been waiting for the routes to start.
        pub fn recovery_schedule(since: u32, left: u32, done: Option<bool>, again_micros: i64) -> RecoverySchedule {
            let dropped = since != left;
            let underway = !dropped && done == Some(false);
            RecoverySchedule {
                dropped, underway, at_start: !dropped && done.is_some(),
                first: underway.then_some(afresh::FIRST_TURN), retry: underway.then_some(again_micros),
            }
        }
        pub fn recovery_owned(address: &str, words: Option<&str>) -> bool {
            words.is_some_and(|words| account_part_of(address, words))
        }
        pub fn recovery_status(kept: &str) -> Option<RecoveryStatus> {
            afresh::status(kept)
        }
        pub fn recovery_why(signed_in: bool, browser: bool, paired: bool, underway: bool, password: Option<&str>) -> Option<String> {
            if !signed_in {
                Some("Sign in to your account first.".into())
            } else if browser {
                Some("Start over on your phone or computer: a browser keeps no recovery words.".into())
            } else if paired {
                Some("This computer is the same you as your phone: start over on your phone, and pair this computer again after.".into())
            } else if underway {
                Some("You're starting over already.".into())
            } else if password.is_some_and(|p| length(p) < 10) {
                Some("A password is at least 10 characters.".into())
            } else {
                None
            }
        }
    }
}

pub(super) fn stored_words(kept: &str) -> Option<super::words::Words> {
    super::words::Words::read(kept).filter(|words| words.text() == kept)
}

fn leaving(request: super::roster::RosterRequest) -> bool {
    use super::roster::RosterRequest::*;
    matches!(request, Leave | Delete)
}

fn view(result: &Standings, write: bool, before: &str, added: &[&str]) -> LeftOnDevice {
    let (kept, said) = result.in_order(before, added);
    LeftOnDevice { kept, said, write }
}
fn keep(name: &str, value: &str) -> ToKeep {
    ToKeep { name: name.into(), value: value.into() }
}

/// Names and order come from the same plan used for a device taken off the account. The identity for the exclusion is
/// read after removing the address, before clearing the list keys.
fn forget(address: &str) -> AccountForget {
    let mut out = AccountForget {
        owner: None,
        here: vec![],
        exclude: kept::NOT_FOR.into(),
        lists: vec![],
        before: vec![],
        recovery: String::new(),
        mine: String::new(),
        was: String::new(),
    };
    let mut lists = false;
    for step in devices::forgotten(address, "") {
        match step {
            Do::Choose(things::OF, owner) => out.owner = Some(keep(things::OF, &owner)),
            Do::Choose(kept::NOT_FOR, _) => lists = true,
            Do::Choose(k, _) if lists => out.lists.push(k.into()),
            Do::Choose(k, v) => out.here.push(keep(k, &v)),
            Do::Keep(afresh::KEPT, _) => out.recovery = afresh::KEPT.into(),
            Do::Keep(super::entry::MINE, _) => out.mine = super::entry::MINE.into(),
            Do::Keep(super::entry::WAS, _) => out.was = super::entry::WAS.into(),
            Do::Keep(k, _) => out.before.push(k.into()),
            _ => {}
        }
    }
    out
}
/// Clear live keys before the first await. An outstanding read can put a key back, so clear it
/// again after removing its source. Departing services must finish their writes before vault cleanup.
fn cleanup(address: &str, current: bool, drive: bool) -> Vec<AccountCleanup> {
    use AccountClear::*;
    let plan = forget(address);
    let step = |act, name: &str| AccountCleanup {
        act,
        name: name.into(),
        value: String::new(),
        optional: matches!(
            act,
            Mine | Curl
                | Exclude
                | ClearIfKept
                | ImagesKey
                | GithubKey
                | WorkKey
                | WaitDrive
                | Prekeys
                | CircleKeys
                | Direct
                | RelayHost
                | Ledger
                | LedgerFiles
                | Routes
        ),
    };
    let action = |act| step(act, "");
    let put = |v: ToKeep| AccountCleanup { value: v.value, ..step(Put, &v.name) };
    let mut out = Vec::new();
    if current {
        out.push(action(Friends));
    }
    out.extend([Mine, Curl].map(action));
    if drive {
        out.push(action(LeaveDrive));
    }
    out.extend(plan.owner.map(put));
    out.extend([LeaveGithub, LeaveWork, LeaveImages].map(action));
    out.extend(plan.here.into_iter().map(put));
    out.push(step(Exclude, &plan.exclude));
    out.extend(plan.lists.iter().map(|name| step(ClearChoice, name)));
    out.extend(plan.before.iter().map(|name| step(ClearSecret, name)));
    out.extend([ImagesKey, GithubKey, WorkKey].map(action));
    out.push(step(ClearIfKept, &plan.recovery));
    out.push(step(ClearSecret, &plan.mine));
    out.extend([Mine, Curl].map(action));
    if drive {
        out.push(action(WaitDrive));
    }
    out.push(step(ClearSecret, &plan.was));
    out.extend([Prekeys, CircleKeys, Direct].map(action));
    out.extend(["p2p_node", "p2p_where"].map(|name| step(ClearIfKept, name)));
    out.extend(crate::net::direct::KEPT.map(|name| step(ClearChoice, name)));
    out.push(action(RelayHost));
    out.push(step(ClearIfKept, "relay_pass"));
    out.extend([Ledger, LedgerFiles, Routes].map(action));
    if current {
        out.push(action(WaitFriends));
    }
    out.push(step(LegacyLedger, "ldg"));
    out.push(step(ClearChoice, "name_watch"));
    out
}

fn profile_forget(standalone: bool, empty: Vec<ToKeep>, kept: Vec<ToKeep>) -> ProfileWrites {
    let mut first = vec![
        keep("me_username", ""),
        keep("me_display", ""),
        keep("me_bio", ""),
        keep("kept_key", ""),
        keep("circles", "[]"),
        keep("circles_left_at", "{}"),
        keep("buddies_gone", "{}"),
    ];
    first.extend(
        [
            "desktop_initial_sync",
            "history_n",
            "history_done",
            "history_tries",
            "history_last",
            "history_answered",
            "history_note",
            "history_empty",
            "history_partial",
            "since_last",
            "since_by",
            "since_asks",
            "since_done",
            "copies_out",
            "read_out",
        ]
        .map(|k| keep(k, "")),
    );
    let mut after = vec![keep(strangers::SEEN, ""), keep(strangers::LINKED, "")];
    if standalone {
        after.extend(empty.into_iter().filter(|e| kept.iter().any(|it| it.name == e.name && !it.value.is_empty() && it.value != e.value)));
    }
    ProfileWrites { first, after, friends: "[]".into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recovery_timer_belongs_to_one_installation() {
        let pending = recovery_schedule(1, 1, Some(false), 125);
        assert!(pending.at_start && pending.underway);
        assert_eq!(pending.retry, Some(125));
        assert_eq!(pending.first, Some(afresh::FIRST_TURN));
        let completed = recovery_schedule(1, 1, Some(true), 125);
        assert!(completed.at_start && !completed.underway);
        assert_eq!(completed.retry, None);
        let moved = recovery_schedule(1, 2, Some(false), 125);
        assert!(moved.dropped && !moved.at_start && !moved.underway);
        assert_eq!(moved.first, None);
        assert!(!recovery_schedule(1, 1, None, 125).at_start);
    }

    #[test]
    fn the_relay_is_checked_and_reconnected_as_the_dart_host_did() {
        use crate::account::testing::{list, text};
        use AccountChannel::*;
        let rows = Json::read(include_str!("../../vectors/account_adapter_v1.json")).unwrap();
        for row in list(rows.get("relay").unwrap()) {
            let [alive, mode, expected] = list(row) else { panic!() };
            let mode = text(mode);
            let mut events = vec![];
            let answer;
            let mut action = account_channel(None, true);
            loop {
                let mut ok = true;
                match action {
                    Want => {
                        events.push("want");
                        ok = mode != "absent";
                    }
                    Follow => events.push("follow"),
                    WaitUp | WaitAgain => events.push("up"),
                    Probe => {
                        events.push("alive");
                        ok = alive.bool().unwrap();
                    }
                    Redial | Reset => events.push("redial"),
                    Send => {
                        events.push("send");
                        ok = mode != "failed";
                    }
                    Receive => ok = mode != "unanswered",
                    Unavailable => {
                        events.push("The relay server can't be reached right now.");
                        break;
                    }
                    Unanswered => {
                        events.push("unanswered");
                        break;
                    }
                    Answer => {
                        let reply = if mode == "refused" { "err" } else { "ask" };
                        assert!(account_reply(Some("ask"), Some(reply), Some("ask")));
                        answer = account_reply_error(Some(reply), Some("refused")).unwrap_or_else(|| "ok".into());
                        events.push(answer.as_str());
                        break;
                    }
                }
                assert!(events.len() <= 9);
                action = account_channel(Some(action), ok);
            }
            assert_eq!(Json::from(events), *expected);
        }
    }

    #[test]
    fn browser_upgrade_stores_the_session_key_before_clearing_the_old_secrets() {
        use super::super::access::{EntryAct, account_browser_upgrade, account_relay_copy};
        assert!(account_browser_upgrade(None, false).is_empty());
        let orphan = account_browser_upgrade(None, true);
        assert_eq!(orphan.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["account_words", "account_pwkey"]);
        let words = super::super::words::Words::new();
        let migrated = account_browser_upgrade(Some(words.text()), false);
        assert!(migrated.iter().all(|s| s.act == EntryAct::Secret));
        assert_eq!(migrated.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["account_mine", "account_words", "account_pwkey"]);
        assert!(account_relay_copy(words.text(), "address", r#"{"blob":false}"#).is_none());
    }

    #[test]
    fn a_departure_only_wipes_whats_owned_by_the_account() {
        use AccountExit::*;
        use ExitAction::*;
        let local = account_exit(SignOut, false, false, true, true, true);
        assert_eq!(local.actions, [LeaveList, ForgetAccount, RenewIdentity, ForgetProfile, Restart]);
        assert_eq!(local.note, None);
        let removed = account_exit(Removed, true, false, false, true, true);
        assert_eq!(removed.actions, [StopAll, ForgetAccount, ClearKeys, WipeProfile, WipeStore, Restart]);
        assert_eq!(removed.note.as_deref(), Some("removed"));
        let browser = account_exit(SignOut, true, true, false, true, true);
        assert_eq!(browser.actions, [LeaveList, StopAll, WipeProfile, WipeStore, Restart]);
        assert_eq!(browser.wait, Some(6 * SECOND));
        let deletion = account_exit(Delete, true, false, false, true, true);
        assert_eq!(deletion.actions, [RequireWords, ReleaseName, DeleteAccount, StopAll, ForgetAccount, ClearKeys, WipeProfile, WipeStore, Restart]);
        assert_eq!(deletion.note.as_deref(), Some("deleted"));
        assert!(account_exit(Delete, true, false, false, false, true).actions.is_empty());
    }

    #[test]
    fn local_cleanup_replays_the_old_device_including_partial_failures() {
        use super::AccountClear::*;
        use crate::account::testing::{list, text};
        let records = Json::read(include_str!("../../vectors/account_cleanup_v1.json")).unwrap();
        for row in list(&records) {
            let [owner, live, mode, expected] = list(row) else { panic!() };
            let owner = owner.str().unwrap_or_default();
            let (live, mode) = (live.bool().unwrap(), text(mode));
            let (present, fail) = (mode != "empty", mode == "optional");
            let mut events = Vec::<String>::new();
            'actions: {
                for step in account_cleanup(owner, live, live) {
                    let key = step.name;
                    let mut failed = false;
                    match step.act {
                        Friends => events.push("buddies".into()),
                        Mine | Curl | LeaveDrive | Prekeys | CircleKeys | Direct | RelayHost | Ledger | LedgerFiles | Routes => {
                            events.push(
                                match step.act {
                                    Mine => "mine",
                                    Curl => "curl",
                                    LeaveDrive => "drive",
                                    Prekeys => "board",
                                    CircleKeys => "circles",
                                    Direct => "direct",
                                    RelayHost => "host",
                                    Ledger => "ledger",
                                    LedgerFiles => "ledgerFiles",
                                    Routes => "routes",
                                    _ => unreachable!(),
                                }
                                .into(),
                            );
                            failed = fail && step.act != LeaveDrive;
                        }
                        LeaveGithub => events.push(format!("github/{owner}")),
                        LeaveWork => events.push(format!("work/{owner}")),
                        LeaveImages => events.push(format!("images/{owner}")),
                        Put => events.push(format!("set/{key}/{}", step.value)),
                        Exclude => {
                            events.push("identity".into());
                            failed = fail;
                            if !failed {
                                events.push(format!("set/{key}/identity"));
                            }
                        }
                        ClearChoice => {
                            if present {
                                events.push(format!("set/{key}/"));
                            }
                        }
                        ClearSecret => {
                            events.push(format!("clear/{key}"));
                            failed = mode == "required" && key == "account_words";
                        }
                        ImagesKey | GithubKey | WorkKey | ClearIfKept => {
                            let key = match step.act {
                                ImagesKey => "images-key",
                                GithubKey => "github-key",
                                WorkKey => "work-key",
                                _ => &key,
                            };
                            events.push(format!("read/{key}"));
                            failed = fail;
                            if present && !fail {
                                events.push(format!("clear/{key}"));
                            }
                        }
                        WaitDrive => failed = fail,
                        WaitFriends => {}
                        LegacyLedger => {
                            assert_eq!(key, "ldg");
                            if present {
                                events.extend(crate::net::ledger::ledger_files("{}").iter().map(|key| format!("set/{key}/")));
                            }
                        }
                    }
                    if failed && !step.optional {
                        events.push("error/required".into());
                        break 'actions;
                    }
                }
                events.push("notify".into());
            }
            assert_eq!(Json::from(events), *expected, "{owner} {live} {mode}");
        }
        for (current, drive) in [(true, false), (false, true)] {
            let actions: Vec<_> = account_cleanup("", current, drive).into_iter().map(|it| it.act).collect();
            assert_eq!(actions.contains(&Friends) && actions.contains(&WaitFriends), current);
            assert_eq!(actions.contains(&LeaveDrive) && actions.contains(&WaitDrive), drive);
        }
    }

    #[test]
    fn early_clear_precedes_secrets_and_preserves_device_preferences() {
        let plan = account_forget("account");
        assert_eq!(
            plan.here.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(),
            ["acct_address", "inbox_links", "acct_sealed", "acct_mode", "acct_pw_auto"]
        );
        assert_eq!(plan.owner.unwrap().value, "account");
        assert_eq!(plan.lists, ["kept_key", "kept_key_before"]);
        assert_eq!(plan.before, ["account_words", "account_pwkey"]);
        assert_eq!(plan.recovery, "recovery");
        assert_eq!(plan.mine, "account_mine");
        assert_eq!(plan.was, "was_key");
        assert_eq!(account_forget("").here[0].name, "acct_address");
        let here = account_profile_forget(
            true,
            vec![keep("voice_read", "{}"), keep("missing", "[]"), keep("empty", "{}")],
            vec![keep("voice_read", "data"), keep("empty", "{}")],
        );
        assert_eq!(here.after.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(), ["acct_strangers", "linked_hubs", "voice_read"]);
        assert_eq!(here.after[2].value, "{}");
        let phone = account_profile_forget(false, vec![keep("voice_read", "{}")], vec![keep("voice_read", "data")]);
        assert_eq!(phone.after.len(), 2);
    }

    #[test]
    fn old_order_survives_saving_another_entry() {
        let a = standings_load(r#"{"z":20,"a":17}"#, vec!["before", "ago"], 30);
        assert!(a.write);
        assert_eq!(a.kept, r#"{"z":20,"a":17,"before":-30,"ago":-30}"#);
        let b = standings_left(&a.kept, "first", Some(40), 0, true, 0);
        assert_eq!(b.said, r#"{"z":20,"a":17,"first":40}"#);
    }

    #[test]
    fn stale_work_and_browser_words_are_refused() {
        assert!(account_continues(1, 1, 0, Some("a"), Some("a"), false));
        assert!(!account_continues(1, 0, 0, Some("a"), Some("a"), false));
        assert!(!account_continues(1, 1, 1, Some("a"), Some("a"), false));
        assert!(!account_continues(1, 1, 0, Some("b"), Some("a"), false));
        assert!(!account_continues(1, 1, 0, Some("a"), None, true));
        let browser = account_install("a", "yes", "123", true);
        assert!(browser.automatic && !browser.words && !browser.unprotected);
        assert!(!account_copy_due("a", true, "", 100, true));
        assert!(account_should_wipe(true, true, false));
        assert!(!account_should_wipe(false, true, true));
    }

    #[test]
    fn changes_between_a_read_and_a_write_are_not_overwritten() {
        use crate::account::outside::RecordPart;
        let snapshot = |account: &str, ready: bool, lines: &str| RecordHere {
            account: account.into(),
            after: String::new(),
            put: false,
            look: 4,
            parts: vec![RecordPart { id: "set".into(), ready, damaged: false, covers: vec![], lines: lines.into(), others: vec![] }],
        };
        let before = Some(snapshot("a", true, "{}"));
        assert!(account_can_put(before.clone(), snapshot("a", true, "{}"), 4));
        assert!(!account_can_put(before.clone(), snapshot("b", true, "{}"), 4));
        assert!(!account_can_put(before.clone(), snapshot("a", true, "{}"), 3));
        assert!(!account_can_put(before.clone(), snapshot("a", false, "{}"), 4));
        let mut changed = snapshot("a", true, "{}");
        changed.after = "another".into();
        assert!(!account_can_put(before.clone(), changed, 4));
        let mut changed = snapshot("a", true, "{}");
        changed.parts[0].id = "other".into();
        assert!(!account_can_put(before.clone(), changed, 4));
        let mut changed = snapshot("a", true, "{}");
        changed.parts[0].damaged = true;
        assert!(!account_can_put(before.clone(), changed, 4));
        assert!(!account_can_put(before, snapshot("a", true, r#"{"a":true}"#), 4));
        assert!(!account_can_put(None, snapshot("a", true, "{}"), 4));
    }

    #[test]
    fn sign_in_events_are_not_delivered_twice_and_answers_match_the_request() {
        use crate::account::roster::{EntryWaiting, entry_approval, entry_received};
        let state = EntryWaiting { asks: vec![], answered: vec![] };
        let asked = r#"{"dir":"acct-ask","a":"local","req":"one","by":"device","at":20}"#;
        let received = entry_received(state, asked, Some("local"), 20);
        assert!(received.changed);
        let again = entry_received(received.waiting, asked, Some("local"), 21);
        assert!(!again.changed);
        let ask = again.waiting.asks[0].clone();
        let key = crate::crypto::new_key();
        let request = entry_approval(ask.clone(), "local", true, 22, &key).unwrap();
        let request = Json::read(&request).unwrap();
        assert_eq!(request.get_str("by"), Some("device"));
        assert_eq!(request.get_str("req"), Some("one"));
        let signature = crate::text::base64::decode(request.get_str("sig").unwrap()).unwrap();
        let public = crate::crypto::public_key(&key).unwrap();
        let words = crate::account::roster::entry_approve(ask, "local", true, 22);
        assert!(crate::crypto::verify(&public, words.as_bytes(), &signature));
        assert!(!account_identity_changes(Some(&key), &crate::files::hex(&key)));
        assert!(account_identity_changes(None, &crate::files::hex(&key)));
        assert!(account_identity_changes(Some(&key), "invalid"));
        let finished = r#"{"dir":"acct-go","req":"one","ok":true}"#;
        let replied = entry_received(again.waiting, finished, Some("local"), 23);
        assert_eq!(replied.answered.as_deref(), Some("one"));
        assert!(entry_received(replied.waiting, finished, Some("local"), 24).answered.is_none());
    }

    #[test]
    fn a_late_approval_is_consumed_once() {
        use crate::account::roster::{EntryAnswer, EntryWaiting, entry_decision};
        let waiting = EntryWaiting {
            asks: vec![],
            answered: vec![EntryAnswer { request: "x".into(), yes: false }, EntryAnswer { request: "y".into(), yes: true }],
        };
        let no = entry_decision(waiting, "x");
        assert_eq!(no.answer, Some(false));
        let missing = entry_decision(no.waiting, "x");
        assert_eq!(missing.answer, None);
        assert_eq!(entry_decision(missing.waiting, "y").answer, Some(true));
    }

    #[test]
    fn sibling_list_interval_and_unnamed_self() {
        use crate::account::roster::{SiblingHeard, SiblingListed, SiblingScan, siblings_seen};
        let hub = "1".repeat(32);
        let observe = |kept: &str, now: i64, last: Option<i64>, mine: bool| {
            siblings_seen(SiblingScan {
                here: "",
                kept,
                linked: "",
                now,
                heard: vec![SiblingHeard { hub: hub.clone(), made: now }],
                listed: vec![SiblingListed { hub: String::new(), here: mine }],
                last,
                look: true,
                mine: None,
                paired: None,
            })
        };
        let first = observe("", 100, None, true);
        assert!(first.wants_list && first.warnings.is_empty());
        assert!(!observe(&first.kept, 100 + strangers::ASK - 1, Some(100), true).wants_list);
        assert!(observe(&first.kept, 100 + strangers::ASK, Some(100), true).wants_list);
        let later = 100 + strangers::SETTLE;
        assert!(observe(&first.kept, later, None, false).warnings.is_empty());
        let alert = observe(&first.kept, later, None, true);
        assert_eq!(alert.warnings.len(), 1);
        assert_eq!(alert.warnings[0].hub, hub);
        assert_eq!(alert.warnings[0].first, 100);
        assert_eq!(alert.warnings[0].warned_at, later);
        let again = observe(&alert.kept, later + 1, None, true);
        assert!(again.warnings.is_empty() && again.warned.len() == 1);
    }

    #[test]
    fn old_recovery_progress_and_timers() {
        let p =
            recovery_status(r#"{"step":"switched","at":27,"relay":"beaten","friends":["alice"],"friendsOf":3,"drive":{"copied":4,"of":8}}"#).unwrap();
        assert!(p.switched && !p.done && p.contested);
        assert_eq!((p.at, p.friends_told, p.friends_of, p.files_copied, p.files_of), (27, 1, Some(3), 4, Some(8)));
        assert!(recovery_status("[]").is_none());
        assert_eq!(account_wait_hub(9999, 10000), Some(250));
        assert_eq!(account_wait_hub(10000, 10000), None);
        assert_eq!(account_resume_day("", "1969-12-31", 0).as_deref(), Some("1970-01-01"));
        assert!(account_resume_day("", "1970-01-01", 0).is_none());
    }
}
