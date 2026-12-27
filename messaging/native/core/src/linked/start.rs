//! Starting the networks of a device and choosing where a message goes.
use super::accounts::LinkedView;
use super::{LinkedRefusal, LinkedService};
use crate::{calls, names, wire};

names! {
    pub enum LinkedStatus { Busy, Online, Away, JustNow, Minutes, Hours, Days, LongAgo, Rough }
    pub enum LinkedTimerUnit { Off, Seconds, Minutes, Hours, Days, Weeks }
    pub enum LinkedStop { SignOut, Inspect, Local, Release }
    pub enum LinkedSubset { Ready, Available, Official, Plugins }
    pub enum LinkedLoginIssue { Passcode, Empty, Missing }
    pub enum LinkedAdapter { Telegram, Bluesky, Mastodon, Signal, WhatsApp, Matrix, Teams, GoogleChat, Messenger, Instagram, Discord, Twitter, Slack }
    pub enum LinkedLaunch { Skip, Inspect, Start, KeepOff, KeepOn }
}

wire! {
    pub struct LinkedAge {
        pub status: LinkedStatus,
        pub count: i64,
    }
    pub struct LinkedTimer {
        pub seconds: i64,
        pub unit: LinkedTimerUnit,
        pub count: i64,
    }
    pub struct LinkedSlot {
        pub soon: bool,
        pub official: bool,
        pub ready: bool,
    }
    pub struct LinkedPresenceQuery {
        pub network: Option<String>,
        pub id: String,
        pub digits: Option<String>,
    }
    pub struct PresenceSample {
        pub online: bool,
        pub last: Option<i64>,
    }
    pub struct LinkedLogin {
        pub issue: Option<LinkedLoginIssue>,
        pub missing: Vec<String>,
        pub code: String,
        pub keep_open: bool,
    }
    pub struct LinkedPageLogin {
        pub token: Option<String>,
        pub passcode: Option<String>,
    }
    pub struct LinkedSignOut {
        pub key: String,
        pub value: String,
    }
    /// The choices and features of an account helper.
    pub struct LinkedOffer {
        pub id: String,
        pub url: String,
        pub needed: Vec<String>,
        pub optional: Vec<String>,
        pub passcode: bool,
        pub by_code: bool,
        pub workspaces: bool,
        pub threads: bool,
        pub presence: bool,
        pub features: Vec<String>,
    }
    /// What to write when a person switches a network on or off.
    pub struct LinkedSwitch {
        pub key: String,
        pub on: String,
        pub off_key: String,
        pub hand: String,
    }
}

pub(super) fn known(id: &str) -> bool {
    !id.is_empty() && !id.starts_with("local-") && !id.starts_with("in-")
}

calls! {
    now {
        pub fn linked_started_here(state: LinkedView) -> bool {
            matches!(state, LinkedView::Ready | LinkedView::SigningIn)
        }
        pub fn linked_unset(official: bool, choice: &str) -> bool {
            !official && choice.is_empty()
        }
        pub fn linked_subset(which: LinkedSubset, networks: Vec<LinkedSlot>) -> Vec<u32> {
            networks.iter().enumerate().filter(|(_, n)| match which {
                LinkedSubset::Ready => !n.soon && n.ready,
                LinkedSubset::Available => !n.soon,
                LinkedSubset::Official => n.official,
                LinkedSubset::Plugins => !n.official,
            }).map(|(i, _)| i as u32).collect()
        }
        /// A known network is authoritative even if it is signed out. Only an unknown prefix falls back to phone lookup.
        pub fn linked_presence_query(address: &str) -> LinkedPresenceQuery {
            let (network, id) = address.split_once(':').filter(|(n, _)| !n.is_empty()).unzip();
            let digits: String = address.chars().filter(char::is_ascii_digit).collect();
            LinkedPresenceQuery { network: network.map(str::to_owned), id: id.unwrap_or_default().into(), digits: (digits.len() >= 7).then_some(digits) }
        }
        /// A difference measured on the device in microseconds. A timestamp
        /// from the future is as recent as the current instant.
        pub fn linked_presence_age(busy: bool, online: bool, away: bool, elapsed: Option<i64>, rough: bool) -> Option<LinkedAge> {
            use crate::time::{MINUTE, HOUR, DAY};
            use LinkedStatus::*;
            let (status, count) = if busy {
                (Busy, 0)
            } else if online {
                (Online, 0)
            } else if away {
                (Away, 0)
            } else if let Some(elapsed) = elapsed {
                let ago = elapsed / 1000;
                if ago < MINUTE { (JustNow, 0) }
                else if ago < HOUR { (Minutes, ago / MINUTE) }
                else if ago < DAY { (Hours, ago / HOUR) }
                else if ago < 7 * DAY { (Days, ago / DAY) }
                else { (LongAgo, 0) }
            } else if rough {
                (Rough, 0)
            } else {
                return None;
            };
            Some(LinkedAge { status, count })
        }
        /// The disappearing message choices in menu order. Labels are supplied by the interface.
        pub fn linked_disappearing_timers() -> Vec<LinkedTimer> {
            use LinkedTimerUnit::*;
            let timer = |count, unit| {
                let scale = match unit { Off => 0, Seconds => 1, Minutes => 60, Hours => 3600, Days => 86400, Weeks => 604800 };
                LinkedTimer { seconds: count * scale, unit, count }
            };
            vec![timer(0, Off), timer(30, Seconds), timer(5, Minutes), timer(1, Hours), timer(8, Hours),
                timer(1, Days), timer(1, Weeks), timer(4, Weeks)]
        }
        pub fn linked_best_seen(seen: Vec<PresenceSample>) -> Option<u32> {
            let mut best = None;
            for (i, it) in seen.iter().enumerate() {
                if it.online { return Some(i as u32); }
                if best.is_none_or(|(_, last)| it.last > last) { best = Some((i as u32, it.last)); }
            }
            best.map(|(i, _)| i)
        }
        /// An idle helper can have a saved session even when launch failed. Removing it must not sign out other devices.
        pub fn linked_stop(state: LinkedView, helper: bool, store: bool, kept: Option<bool>) -> LinkedStop {
            match (state, helper && store, kept) {
                (LinkedView::SigningIn | LinkedView::Ready, _, _) => LinkedStop::SignOut,
                (_, true, None) => LinkedStop::Inspect,
                (_, true, Some(true)) => LinkedStop::Local,
                _ => LinkedStop::Release,
            }
        }
        /// The order on the rail is also the order in which the app offers launch slots.
        pub fn linked_adapters() -> Vec<LinkedAdapter> {
            use LinkedAdapter::*;
            vec![Telegram, Bluesky, Mastodon, Signal, WhatsApp, Matrix, Teams, GoogleChat, Messenger, Instagram, Discord, Twitter, Slack]
        }
        /// A device's first start may meet a session kept before switches existed. A newer choice always wins.
        pub fn linked_launch(choice: &str, official: bool, helper: bool, kept: Option<bool>) -> LinkedLaunch {
            use LinkedLaunch::*;
            if official {
                return Start;
            }
            if kept.is_some() && !choice.is_empty() || choice == "off" {
                return Skip;
            }
            if !choice.is_empty() || !helper {
                return Start;
            }
            match kept {
                None => Inspect,
                Some(true) => KeepOn,
                Some(false) => KeepOff,
            }
        }
        /// A delayed launch checks the switch again, after the previous network had its head start.
        pub fn linked_start_after(slot: u32, delay: i64, spacing: i64) -> i64 {
            delay.saturating_add(spacing.saturating_mul(i64::from(slot.min(4))))
        }
        pub fn linked_start_due(official: bool, choice: &str, stopping: bool, started: bool) -> bool {
            !stopping && !started && (official || choice != "off")
        }
        /// Finishing an automatic start must never undo a manual switch or an account change.
        pub fn linked_settled(unset: bool, same: bool, stopping: bool, choice: &str, started: bool) -> Option<String> {
            (unset && same && !stopping && choice.is_empty()).then(|| if started { "on" } else { "off" }.into())
        }
        /// A helper may still have the old session. Keep this marker until it accepted the sign-out.
        pub fn linked_sign_out_marker(id: &str, waits: bool) -> LinkedSignOut {
            LinkedSignOut { key: format!("inbox_signout_{id}"), value: if waits { "waits" } else { "" }.into() }
        }
        pub fn linked_retired(id: &str, choice: &str) -> bool {
            id == "linkedin" && !choice.is_empty()
        }
        pub fn linked_switch(id: &str, on: bool) -> LinkedSwitch {
            LinkedSwitch {
                key: format!("inbox_on_{id}"), on: if on { "on" } else { "off" }.into(),
                off_key: format!("inbox_off_{id}"), hand: if on { "" } else { "hand" }.into(),
            }
        }
        /// A place in the list of services. None for a network without a browser sign-in.
        pub fn linked_offer(network: LinkedService) -> Option<LinkedOffer> {
            use LinkedService::*;
            let url = match network {
                Messenger => "https://www.messenger.com/",
                Instagram => "https://www.instagram.com/direct/inbox/",
                Twitter => "https://x.com/messages",
                Slack => "https://app.slack.com/client",
                Discord => "https://discord.com/channels/@me",
                _ => return None,
            };
            let features: &[&str] = match network {
                Slack => &["search", "people", "browse", "newChannel", "topic", "purpose", "pins", "emoji", "dms", "signInEach"],
                Discord => &["search", "people", "newChannel", "topic", "pins", "emoji", "chooseSynced"],
                _ => &[],
            };
            let words = |all: &[&str]| all.iter().map(|s| s.to_string()).collect();
            let (needed, optional) = network.cookies();
            Some(LinkedOffer {
                id: network.id().into(), url: url.into(), needed: words(needed), optional: words(optional),
                passcode: network == Twitter, by_code: network == Discord, workspaces: network.has_workspaces(),
                threads: network.has_threads(), presence: network == Slack, features: words(features),
            })
        }
        /// A workspace login has one entry per account in browser order. Other services
        /// use the single session and, where applicable, the code supplied on this device.
        pub fn linked_page_logins(network: Option<LinkedService>, values: Vec<String>, passcode: Option<String>) -> Vec<LinkedPageLogin> {
            if network.is_some_and(|n| n.cookies().0.contains(&"token")) {
                return values.into_iter().map(|token| LinkedPageLogin { token: Some(token), passcode: None }).collect();
            }
            vec![LinkedPageLogin { token: None, passcode }]
        }

        pub fn linked_login(network: Option<LinkedService>, names: Vec<String>, code: &str, ready: bool) -> LinkedLogin {
            let code = crate::text::units::trim(code);
            let empty = names.is_empty();
            let missing = super::cookies::linked_missing(network, names);
            let issue = if network == Some(LinkedService::Twitter) && !linked_code_valid(code) {
                Some(LinkedLoginIssue::Passcode)
            } else if missing.is_empty() {
                None
            } else if empty {
                Some(LinkedLoginIssue::Empty)
            } else {
                Some(LinkedLoginIssue::Missing)
            };
            LinkedLogin { issue, missing, code: code.into(), keep_open: ready && network.is_some_and(|n| n.has_workspaces()) }
        }

        pub fn linked_code_valid(code: &str) -> bool {
            crate::helpers::accounts::valid_code(code)
        }
        /// A selection may no longer be the one that was on screen.
        pub fn linked_destination(available: bool, writable: bool, target: Option<&str>, deleted: bool) -> Option<LinkedRefusal> {
            if !available || !writable {
                Some(LinkedRefusal::ChatGone)
            } else if target.is_some_and(|id| !known(id) || deleted) {
                Some(LinkedRefusal::MessageGone)
            } else {
                None
            }
        }
        pub fn linked_reply_target(threads: bool, message: &str, root: Option<&str>) -> String {
            root.filter(|_| threads).unwrap_or(message).into()
        }
        /// A cursor may not lead back to a page that was already read.
        pub fn linked_more(next: &str, more: bool, repeated: bool) -> bool {
            !repeated && (!next.is_empty() || !more)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn page_logins_keep_the_other_workspaces_and_do_not_forward_the_page_code() {
        let slack = Some(LinkedService::Slack);
        assert!(linked_page_logins(slack, vec![], None).is_empty());
        let chosen = linked_page_logins(slack, vec!["a".into(), "b".into()], Some("1234".into()));
        assert_eq!(chosen.len(), 2);
        assert_eq!(chosen[0].token.as_deref(), Some("a"));
        assert_eq!(chosen[1].token.as_deref(), Some("b"));
        assert!(chosen.iter().all(|it| it.passcode.is_none()));
        assert!(linked_login(slack, vec![], "", true).keep_open);
        let x = Some(LinkedService::Twitter);
        assert_eq!(linked_login(x, vec![], "12a4", true).issue, Some(LinkedLoginIssue::Passcode));
        let step = linked_login(x, vec![], " 1234 ", true);
        assert_eq!(step.issue, Some(LinkedLoginIssue::Empty));
        assert_eq!(step.code, "1234");
        assert!(!step.keep_open);
    }

    #[test]
    fn a_start_does_not_overwrite_a_choice_made_while_it_read_the_disk() {
        assert_eq!(linked_adapters()[0], LinkedAdapter::Telegram);
        assert_eq!(linked_adapters().last(), Some(&LinkedAdapter::Slack));
        assert_eq!(linked_launch("", false, true, None), LinkedLaunch::Inspect);
        for new in ["on", "off"] {
            assert_eq!(linked_launch(new, false, true, Some(true)), LinkedLaunch::Skip);
        }
        assert_eq!(linked_launch("", false, true, Some(false)), LinkedLaunch::KeepOff);
        assert_eq!(linked_launch("", false, true, Some(true)), LinkedLaunch::KeepOn);
        assert_eq!(linked_start_after(7, 2, 10), 42);
        assert!(!linked_start_due(false, "off", false, false));
        assert!(!linked_start_due(true, "", true, false));
        assert_eq!(linked_switch("slack", false).hand, "hand");
        assert_eq!(linked_settled(true, true, false, "off", true), None);
        assert_eq!(linked_settled(true, false, false, "", true), None);
        assert_eq!(linked_settled(true, true, false, "", false).as_deref(), Some("off"));
        assert_eq!(linked_sign_out_marker("twitter", true).value, "waits");
        assert!(linked_retired("linkedin", "off"));
    }
    #[test]
    fn messages_and_pages_known_only_on_this_device() {
        for id in ["", "local-11", "in-a"] {
            assert_eq!(linked_destination(true, true, Some(id), false), Some(LinkedRefusal::MessageGone));
        }
        assert!(!linked_more("", true, false));
        assert!(!linked_more("abc", true, true));
        assert!(linked_more("", false, false));
        assert_eq!(linked_reply_target(true, "child", Some("parent")), "parent");
        assert!(linked_offer(LinkedService::Discord).unwrap().by_code);
    }
}

#[cfg(test)]
mod presence_tests {
    use super::*;

    /// Recorded from InboxPresence.words and disappearingTimers in v0.16.6.
    #[test]
    fn linked_status_and_timer_boundaries_match_the_phone() {
        use LinkedStatus::*;
        for (elapsed, status, count) in [
            (-1, JustNow, 0),
            (0, JustNow, 0),
            (59_999_999, JustNow, 0),
            (60_000_000, Minutes, 1),
            (3_599_999_999, Minutes, 59),
            (3_600_000_000, Hours, 1),
            (86_399_999_999, Hours, 23),
            (86_400_000_000, Days, 1),
            (604_799_999_999, Days, 6),
            (604_800_000_000, LongAgo, 0),
        ] {
            let age = linked_presence_age(false, false, false, Some(elapsed), true).unwrap();
            assert_eq!((age.status, age.count), (status, count));
        }
        assert_eq!(linked_presence_age(true, true, true, None, false).unwrap().status, Busy);
        assert_eq!(linked_presence_age(false, true, true, None, false).unwrap().status, Online);
        assert_eq!(linked_presence_age(false, false, false, None, true).unwrap().status, Rough);
        assert!(linked_presence_age(false, false, false, None, false).is_none());
        let seconds: Vec<_> = linked_disappearing_timers().into_iter().map(|item| item.seconds).collect();
        assert_eq!(seconds, [0, 30, 300, 3600, 28800, 86400, 604800, 2419200]);
    }

    #[test]
    fn a_signed_out_network_is_not_looked_up_by_number() {
        let it = linked_presence_query("telegram:7:123456");
        assert_eq!(it.network.as_deref(), Some("telegram"));
        assert_eq!(it.id, "7:123456");
        assert_eq!(linked_presence_query("+1 (555) 123-0001").digits.as_deref(), Some("15551230001"));
        assert_eq!(linked_presence_query("123-456").digits, None);
        let offline = |last| PresenceSample { online: false, last };
        assert_eq!(linked_best_seen(vec![offline(None), offline(Some(5)), offline(Some(5))]), Some(1));
        assert_eq!(linked_best_seen(vec![offline(Some(5)), PresenceSample { online: true, last: None }]), Some(1));
        assert_eq!(linked_best_seen(vec![]), None);
    }

    #[test]
    fn local_session_cleanup_follows_the_helper_probe() {
        assert_eq!(linked_stop(LinkedView::SignedOut, true, true, None), LinkedStop::Inspect);
        assert_eq!(linked_stop(LinkedView::SignedOut, true, true, Some(true)), LinkedStop::Local);
        assert_eq!(linked_stop(LinkedView::SignedOut, true, true, Some(false)), LinkedStop::Release);
        assert_eq!(linked_stop(LinkedView::SigningIn, false, true, None), LinkedStop::SignOut);
    }
}
