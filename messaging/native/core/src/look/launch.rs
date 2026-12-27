//! Desktop startup and the link's transitions. Rendering and platform handles
//! are host-owned. A failed startup still permits the next reconnection.
use crate::json::{Json, Map};
use crate::linked::word;
use crate::open_text::{OpenFrom, OpenPlace, join_address, open_text};
use crate::pair::desktop::{PairPeer, pair_peer};
use crate::{calls, json, names, wire};
use std::collections::BTreeMap;

names! {
    pub enum DeskUpdateButton { Busy, Install, Check }
    pub enum DeskPeerAction { Keep, Reject, Save }
    pub enum DeskExternalAction { Ignore, Relay, Add, HoldAdd, Circle, HoldCircle }
    pub enum DeskProfileAction { Check, Create, Verify, List, Probe, Cache, State }
    pub enum DeskBoot { Messages, Attach, Mirror, Link, Sounds, Summaries, MapWarmup, Notices, Keys, Lists }
    pub enum DeskConnect { Inbox, HumanCheck, WatchInbox, Updates, Plugins, Analytics, Links, PluginSync, Gateway, SignIns, Pull, Initial }
    pub enum DeskMemberships { Rooms, Saved, Ready, Fetching, Limited, Unavailable }
    pub enum DeskReviewGate { SignIn, LeaveCall, Choose }
    pub enum DeskLocalService { People, PhoneAccount, PairedSpaces, OwnFriends, PhoneFriends, Handover, Wake }
    pub enum DeskDestination { Wizard, Wait, Offer, Paired, Restart, Removed, Added, Welcome, Alone }
}

wire! {
    pub struct DeskPeerEdit {
        pub action:DeskPeerAction,
        pub text:String,
        pub peer:Option<PairPeer>,
    }
    pub struct DeskSyncWait {
        pub begin:bool,
        pub ready:bool,
        pub messages:bool,
        pub clear:bool,
        pub limit:i64,
    }
    pub struct DeskUpdateClock {
        pub look:i64,
        pub download:i64,
        pub restart:i64,
    }
    pub struct DeskUpdateWait {
        pub more:Option<i64>,
        pub install:bool,
        pub restart:Option<i64>,
    }
    pub struct DeskPairChoice {
        pub mode:String,
        pub relay:String,
        pub via:String,
        pub probe_ms:Option<u32>,
    }
    pub struct DeskAccountOffer {
        pub read:bool,
        pub key:String,
        pub value:String,
    }
    pub struct DeskProfileProbe {
        pub checks:Vec<DeskProfileAction>,
        pub prefix:String,
    }
    pub struct DeskExternal {
        pub action:DeskExternalAction,
        pub link:String,
        pub event:Option<String>,
    }
    pub struct DeskCacheBase {
        pub base:Option<String>,
        pub previous:Option<String>,
    }
    pub struct DeskMachine {
        pub boot:Vec<DeskBoot>,
        pub updates: bool,
        pub cpu: Option<u32>,
        pub sign_in: bool,
    }
    pub struct DeskReveal {
        pub welcome: bool,
        pub expand: bool,
        pub setup: Option<bool>,
    }
    pub struct DeskAccountView {
        pub status: DeskMemberships,
        pub recover: bool,
        pub restore: bool,
    }
    pub struct DeskReviewChoices {
        pub gate: DeskReviewGate,
        pub replay: bool,
    }

    /// Services and presentation settings at startup.
    pub struct DeskLaunch<'a> {
        pub alone: bool,
        pub own: bool,
        pub phone: bool,
        pub initial: &'a str,
        pub mac: bool,
        pub ios: bool,
        pub splash: bool,
        pub motion: &'a str,
        pub username: &'a str,
    }
    /// Current pairing and account status when choosing the home screen.
    pub struct DeskHomeState<'a> {
        pub phase: Option<&'a str>,
        pub phone: bool,
        pub standalone: bool,
        pub paired: bool,
        pub own: bool,
        pub signed_in: bool,
        pub offered: Option<bool>,
        pub ended: bool,
        pub texts: bool,
        pub named: bool,
    }
    pub struct DeskSchedule {
        pub connect:Vec<DeskConnect>,
        pub services:Vec<DeskLocalService>,
        pub first:bool,
        pub pace:bool,
        pub spacing:u32,
        pub games:u32,
        pub folders:u32,
        pub packs:u32,
    }
    pub struct DeskHomeChoice {
        pub destination:DeskDestination,
        pub dismiss:bool,
        pub restart_ms:u32,
    }
    pub struct DeskInboxLink {
        pub online:bool,
        pub starting:bool,
        pub pull:bool,
    }
    pub struct DeskRemoved {
        pub id:String,
        pub at:i64,
    }
    pub struct DeskRoster {
        pub same:bool,
        pub buddies:Option<String>,
        pub gone:Vec<DeskRemoved>,
        pub stamp:Option<String>,
    }
    pub struct DeskPhoneCopy {
        pub same:bool,
        pub account:bool,
        pub lists:Option<String>,
        pub key:String,
        pub valid:bool,
        pub address:bool,
    }
}

/// Dart exceptions can include their subtype and a platform code. Retain
/// arbitrary error messages that don't have this complete leading prefix.
fn problem(why: &str) -> Option<&str> {
    let prefix = why.bytes().take_while(u8::is_ascii_alphabetic).count();
    let (kind, mut details) = why.split_at(prefix);
    if !kind.ends_with("Exception") && !kind.ends_with("Error") {
        return None;
    }
    if details.starts_with('(') {
        details = details.split_once(')')?.1
    }
    let body = details.strip_prefix(':')?;
    Some(body.strip_prefix(' ').unwrap_or(body))
}

fn welcome(alone: bool, username: &str) -> bool {
    alone && username.is_empty()
}

fn external(place: OpenPlace, url: &str, ready: bool) -> DeskExternal {
    use DeskExternalAction::*;
    let raw = || crate::text::units::trim(url).to_owned();
    let (action, link, event) = match place {
        OpenPlace::Ignore => (Ignore, String::new(), None),
        OpenPlace::Relay => (if ready { Relay } else { Ignore }, raw(), Some("relay_link")),
        OpenPlace::Add => (if ready { Add } else { HoldAdd }, if ready { raw() } else { url.into() }, Some("add_link")),
        _ => (if ready { Circle } else { HoldCircle }, join_address(url), Some("circle_link")),
    };
    DeskExternal { action, link, event: event.map(str::to_owned) }
}

fn connections(first: bool) -> Vec<DeskConnect> {
    use DeskConnect::*;
    // The inbox connects alongside the plugin scan. Preferences and identity
    // precede queued launch links, and only a first sync blocks the splash.
    let mut steps = vec![Inbox, HumanCheck, WatchInbox, Updates, Plugins, Analytics, Links, PluginSync, Gateway, SignIns, Pull];
    if first {
        steps.push(Initial);
    }
    steps
}

calls! {
    now {
        /// Compare the trimmed entry before validating. Even an old address
        /// the current parser rejects stays untouched until edited.
        pub fn desk_peer_edit(typed:&str,previous:&str)->DeskPeerEdit {
            use DeskPeerAction::*;
            let text=crate::text::units::trim(typed);
            let peer=pair_peer(text);
            let action=if text==previous {Keep} else if !text.is_empty() && peer.is_none() {Reject} else {Save};
            DeskPeerEdit{action,text:text.into(),peer}
        }
        /// Allow an immediate refresh after a clear. Failed counts still
        /// consume their slot, including when the widget is rebuilt.
        pub fn desk_count_at(prior:i64,now:i64,force:bool)->Option<i64> {
            (force || now.saturating_sub(prior)>=3_000_000).then_some(now)
        }
        pub fn desk_update_button(phase:&str)->DeskUpdateButton {
            use DeskUpdateButton::*;
            match phase {
                "checking"|"downloading"|"restarting"=>Busy,
                "ready"=>Install,
                _=>Check,
            }
        }
        /// Only acknowledge the request we actually waited for. The deadline
        /// dismisses the window but never cancels a restore in progress.
        pub fn desk_sync_wait(pending:&str,current:&str,history:bool,limit:Option<i64>)->DeskSyncWait {
            let begin=!pending.is_empty();
            let ready=pending!="history" || history;
            let clear=begin && current==pending;
            DeskSyncWait{begin,ready,messages:!ready && clear,clear,limit:limit.unwrap_or(15_000_000)}
        }
        /// These deadlines are in microseconds to retain shorter caller overrides.
        pub fn desk_update_clock(look:Option<i64>,download:Option<i64>,restart:Option<i64>)->DeskUpdateClock {
            let download=download.unwrap_or(600_000_000);
            DeskUpdateClock{look:look.unwrap_or(8_000_000).min(download),download,restart:restart.unwrap_or(20_000_000)}
        }
        /// Checking the feed consumes part of the download allowance. Never
        /// raise an install permission prompt without the user's intervention.
        pub fn desk_update_wait(clock:DeskUpdateClock,phase:&str,elapsed:i64,password:bool)->DeskUpdateWait {
            DeskUpdateWait{
                more:(phase=="downloading" && elapsed<clock.download).then(||clock.download.saturating_sub(elapsed)),
                install:desk_update_button(phase)==DeskUpdateButton::Install && !password,
                restart:(phase=="restarting").then_some(clock.restart),
            }
        }
        /// Keep the chosen mode even when the absence of an address temporarily
        /// forces a local connection. Compare normalized choices after the save.
        pub fn desk_pair_choice(mode:Option<&str>,address:&str)->DeskPairChoice {
            let mode=mode.unwrap_or("both");
            let relay=crate::text::units::trim(address);
            let via=if relay.is_empty() {"local"} else {mode};
            DeskPairChoice{mode:mode.into(),relay:relay.into(),via:via.into(),probe_ms:(!relay.is_empty()).then_some(500)}
        }
        /// Linked chats travel between paired devices even without a signed-in
        /// desktop account. Evaluate the current address for each candidate,
        /// including after the same window signs out.
        pub fn desk_share_list(key: &str, links: &str, account: &str) -> bool {
            key == links || !account.is_empty()
        }
        pub fn desk_account_offer(paired:bool,own:bool,prior:Option<bool>)->DeskAccountOffer {
            DeskAccountOffer{read:paired && own && prior.is_none(),key:"account_offered".into(),value:"1".into()}
        }
        /// An unready window keeps invitations but cannot offer a new relay.
        pub fn desk_external(url:&str, ready:bool) -> DeskExternal {
            external(open_text(url,OpenFrom::Desktop).place,url,ready)
        }
        pub fn desk_profile_probe(root:&str,state:&str,separator:&str,process:i64) -> DeskProfileProbe {
            use DeskProfileAction::*;
            let mut checks=vec![Check,Create,Verify,List,Probe,Cache];
            if state!=root {checks.push(State)}
            DeskProfileProbe{checks,prefix:format!("{root}{separator}.uplink-profile-probe-{process}-")}
        }
        /// Leave a caller's own cache override alone when switching profiles.
        pub fn desk_cache_base(profile:Option<&str>,current:Option<&str>,previous:Option<&str>) -> DeskCacheBase {
            let (base,last)=if profile.is_some() {(profile,profile)}
                else if current==previous {(None,None)} else {(current,previous)};
            DeskCacheBase{base:base.map(str::to_owned),previous:last.map(str::to_owned)}
        }
        pub fn desk_machine(system:&str,updates:bool) -> DeskMachine {
            use DeskBoot::*;
            // Receive messages only after the mirror opens. Register notices
            // and list sharing before the local service phase can connect.
            let boot=vec![Messages,Attach,Mirror,Link,Sounds,Summaries,MapWarmup,Notices,Keys,Lists];
            let desktop=matches!(system,"macos"|"windows"|"linux");
            DeskMachine {boot,updates:updates && desktop,cpu:desktop.then_some(5),sign_in:system=="macos"}
        }
        /// The environment can list the same peer twice. Dedupe only at dial time.
        pub fn desk_given_peers(given:Option<&str>) -> Vec<PairPeer> {
            given.unwrap_or_default().split(',').filter_map(pair_peer).collect()
        }
        pub fn desk_reveal(alone:bool,username:&str,inset:f64) -> DeskReveal {
            let welcome=welcome(alone,username);
            DeskReveal {welcome,expand:!welcome && inset>0.0,setup:alone.then_some(welcome)}
        }
        pub fn desk_account_view(rooms:bool,saved:bool,circles:bool,taken:bool,loading:bool,error:Option<&str>) -> DeskAccountView {
            use DeskMemberships::*;
            let restore=!circles && !taken;
            let status=if rooms {Rooms} else if saved {Saved} else if !restore {Ready} else if loading {Fetching}
                else if error.is_some_and(|why|why.starts_with("Too many")) {Limited} else {Unavailable};
            DeskAccountView {status,restore,recover:restore && !loading}
        }
        pub fn desk_review_choices(signed_in:bool,calling:bool,circles:bool,hangout:bool) -> DeskReviewChoices {
            use DeskReviewGate::*;
            let gate=if !signed_in {SignIn} else if calling {LeaveCall} else {Choose};
            DeskReviewChoices {gate,replay:circles || hangout}
        }
        /// Ask with a mark or exchange the complete list. Preserve field order
        /// and absence of unnamed devices and unknown identities on old phones.
        pub fn desk_buddy_request(mark:Option<&str>,buddies:Option<&str>,gone:Vec<DeskRemoved>,mine:Option<&str>,device:&str) -> String {
            let request=json!({"only":"buddies"});
            let request=if let Some(list)=buddies {
                let gone=Json::Map(Map(gone.into_iter().map(|row|(row.id,Json::Int(row.at))).collect()));
                request.and("buddies",Some(list)).and("gone",Some(gone)).and("id",mine)
            } else {
                request.and("have",Some(mark.map(Json::from).unwrap_or_default()))
            };
            request.and("hd",(!device.is_empty()).then_some(device)).to_string()
        }
        pub fn desk_handover_problem(why:&str) -> String {problem(why).unwrap_or(why).to_owned()}
        pub fn desk_discovery(enabled:Option<bool>, preference:Option<&str>, mac:bool, ios:bool) -> bool {
            enabled.unwrap_or(preference!=Some("off") && (mac || ios))
        }
        pub fn desk_review_allowed(review:bool, mac:bool, adopted:bool, vault:bool, default_dir:bool) -> bool {
            review && mac && !adopted && !vault && default_dir
        }
        pub fn desk_schedule(launch: DeskLaunch<'_>) -> DeskSchedule {
            use DeskLocalService::*;
            let DeskLaunch { alone, own, phone, initial, mac, ios, splash, motion, username } = launch;
            let mut services=vec![];
            if alone {
                services.push(People);
                if phone {services.push(PhoneAccount)}
            } else {
                services.extend([PairedSpaces, if own {OwnFriends} else {PhoneFriends},Handover]);
            }
            if alone || own {services.push(Wake)}
            let first=!initial.is_empty();
            let pace=mac && !first && splash && motion!="off" && !welcome(alone,username);
            let connect=connections(first);
            DeskSchedule {connect,services,first,pace,spacing:if ios {0} else if pace {500} else {300},games:if pace {6} else {1},folders:3,packs:5}
        }
        pub fn desk_destination(state: DeskHomeState<'_>) -> DeskHomeChoice {
            use DeskDestination::*;
            let DeskHomeState { phase, phone, standalone, paired, own, signed_in, offered, ended, texts, named } = state;
            let dismiss=phase==Some("done");
            let linked=phone && (phase.is_none() || dismiss);
            let destination=if !standalone {
                if !linked {Wizard}
                else if paired && own && !signed_in && offered!=Some(true) {if offered.is_none() {Wait} else {Offer}}
                else {Paired}
            } else if ended {Restart}
            else if texts && !phone && phase.is_none() {Removed}
            else if linked && !texts {Added}
            else if !named {Welcome}
            else {Alone};
            DeskHomeChoice {destination,dismiss,restart_ms:900}
        }
        /// The initial pull covers every reconnect while the adapters start.
        pub fn desk_inbox_link(prior:Option<DeskInboxLink>, online:bool, started:Option<bool>) -> DeskInboxLink {
            let starting=started.is_none() && prior.as_ref().is_none_or(|v|v.starting);
            let pull=started.unwrap_or_else(||!starting && online && prior.is_some_and(|v|!v.online));
            DeskInboxLink{online,starting,pull}
        }
        pub fn desk_handover_ready(scalar:&str) -> bool {
            scalar.encode_utf16().count()==64
        }
        pub fn desk_handover_poll() -> u32 {60}
        pub fn desk_handover_changed(thread:i64, supported:bool, available:bool) -> bool {
            thread == -1 && supported != available
        }
        /// A check only accepts a numeric 1. Old phones may encode removals as nested JSON.
        pub fn desk_roster(reply:&str, local:Vec<DeskRemoved>) -> DeskRoster {
            let response=Json::read(reply).unwrap_or_default();
            let mut gone:BTreeMap<_,_>=local.into_iter().map(|v|(v.id,v.at)).collect();
            let removed=response.get("gone");
            let nested=removed.and_then(Json::str).and_then(Json::read);
            for (id,when) in nested.as_ref().or(removed).map(Json::members).unwrap_or_default() {
                if let Some(at)=when.int() {
                    let value=gone.entry(id.clone()).or_insert(at);
                    *value=(*value).max(at);
                }
            }
            let buddies=word(response.get("buddies"));
            DeskRoster{
                same:response.get("same").is_some_and(Json::is_one),
                buddies:(!buddies.is_empty()).then_some(buddies),
                gone:gone.into_iter().map(|(id,at)|DeskRemoved{id,at}).collect(),stamp:response.get_text("stamp"),
            }
        }
        pub fn desk_phone_copy(reply:&str, mine:Option<&str>, signed_in:bool) -> DeskPhoneCopy {
            let response=Json::read(reply).unwrap_or_default();
            let account=response.get("account").filter(|a|a.map().is_some());
            let same=mine.is_some() && response.get("me").and_then(|v|v.get_str("id"))==mine;
            let lists=account.filter(|_|!signed_in).and_then(|v|v.get_text("l"));
            let key=word(account.and_then(|v|v.get("m")));
            let address=!word(account.and_then(|v|v.get("a"))).is_empty();
            DeskPhoneCopy{same,account:account.is_some(),lists,valid:desk_handover_ready(&key),key,address}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn machines_launch_and_membership_choices() {
        assert_eq!(desk_machine("windows", false).cpu, Some(5));
        assert!(desk_machine("macos", true).updates);
        assert!(desk_machine("macos", true).sign_in);
        assert!(desk_machine("ios", true).cpu.is_none());
        let peers = desk_given_peers(Some(" x:42, bad, x:42, [::1]:8"));
        assert_eq!(peers.len(), 3);
        assert_eq!(peers[0], peers[1]);
        assert_eq!(peers[2].host, "::1");
        let first = desk_reveal(true, "", 10.0);
        assert!(first.welcome && !first.expand && first.setup == Some(true));
        let setup = desk_reveal(false, "", 10.0);
        assert!(setup.expand && setup.setup.is_none() && !setup.welcome);
        let waiting = desk_account_view(false, false, false, false, true, None);
        assert!(waiting.restore && !waiting.recover);
        assert_eq!(waiting.status, DeskMemberships::Fetching);
        let limited = desk_account_view(false, false, false, false, false, Some("Too many attempts"));
        assert!(limited.recover);
        assert_eq!(limited.status, DeskMemberships::Limited);
        assert_eq!(desk_account_view(false, true, true, false, false, None).status, DeskMemberships::Saved);
        assert_eq!(desk_review_choices(false, true, false, false).gate, DeskReviewGate::SignIn);
        assert_eq!(desk_review_choices(true, true, false, false).gate, DeskReviewGate::LeaveCall);
        assert!(desk_review_choices(true, false, false, true).replay);
    }

    #[test]
    fn handover_wire_and_exception_prefixes() {
        let removed = vec![DeskRemoved { id: "usr".into(), at: 17 }];
        assert_eq!(desk_buddy_request(Some("stamp"), None, vec![], None, ""), r#"{"only":"buddies","have":"stamp"}"#);
        assert_eq!(
            desk_buddy_request(None, Some("[]"), removed, Some("id"), "desk"),
            r#"{"only":"buddies","buddies":"[]","gone":{"usr":17},"id":"id","hd":"desk"}"#
        );
        assert_eq!(desk_handover_problem("Exception: old"), "old");
        assert_eq!(desk_handover_problem("PlatformException(foo): no"), "no");
        assert_eq!(desk_handover_problem("IOError(4):bad"), "bad");
        assert_eq!(desk_handover_problem("Error:  no"), " no");
        assert_eq!(desk_handover_problem("SomeError(x)y: hello"), "SomeError(x)y: hello");
    }

    #[test]
    fn people_and_optional_services_keep_the_recorded_launch_order() {
        use DeskLocalService::*;
        let mac = DeskLaunch {
            alone: true,
            own: false,
            phone: true,
            initial: "account",
            mac: true,
            ios: false,
            splash: true,
            motion: "on",
            username: "reader",
        };
        let cold = desk_schedule(mac.clone());
        assert_eq!(cold.services, [People, PhoneAccount, Wake]);
        assert_eq!((cold.first, cold.spacing, cold.games, cold.folders, cold.packs), (true, 300, 1, 3, 5));
        let warm = desk_schedule(DeskLaunch { alone: false, own: true, initial: "", username: "", ..mac });
        assert_eq!(warm.services, [PairedSpaces, OwnFriends, Handover, Wake]);
        assert_eq!((warm.pace, warm.spacing, warm.games), (true, 500, 6));
        let paired =
            desk_schedule(DeskLaunch { alone: false, initial: "", mac: false, ios: true, splash: false, motion: "off", username: "", ..mac });
        assert_eq!(paired.services, [PairedSpaces, PhoneFriends, Handover]);
        assert_eq!(paired.spacing, 0);
    }

    #[test]
    fn destinations_track_adoption_and_account_prompts() {
        use DeskDestination::*;
        let paired = DeskHomeState {
            phase: None,
            phone: true,
            standalone: false,
            paired: true,
            own: true,
            signed_in: false,
            offered: None,
            ended: false,
            texts: false,
            named: false,
        };
        assert_eq!(desk_destination(paired.clone()).destination, Wait);
        let ready = desk_destination(DeskHomeState { phase: Some("done"), offered: Some(false), ..paired });
        assert_eq!((ready.dismiss, ready.destination), (true, Offer));
        let alone = DeskHomeState { standalone: true, paired: false, signed_in: true, named: true, ..paired };
        assert_eq!(desk_destination(DeskHomeState { ended: true, ..alone }).destination, Restart);
        assert_eq!(desk_destination(DeskHomeState { phone: false, texts: true, ..alone }).destination, Removed);
        assert_eq!(desk_destination(alone.clone()).destination, Added);
        assert_eq!(desk_destination(DeskHomeState { phone: false, named: false, ..alone }).destination, Welcome);
    }
    #[test]
    fn a_failed_start_does_not_swallow_the_next_connection() {
        let before = desk_inbox_link(None, false, None);
        let up = desk_inbox_link(Some(before), true, None);
        assert!(!up.pull);
        let failed = desk_inbox_link(Some(up), true, Some(false));
        assert!(!failed.pull);
        let down = desk_inbox_link(Some(failed), false, None);
        let again = desk_inbox_link(Some(down), true, None);
        assert!(again.pull);
        assert!(!desk_inbox_link(Some(again), true, None).pull);
    }
    #[test]
    fn matching_phone_can_add_and_revoke_account_copies() {
        let response = r#"{"account":{"l":"lists","a":"user"},"me":{"id":"phone"},"gone":{"one":12,"two":4,"bad":false}}"#;
        let local = vec![DeskRemoved { id: "one".into(), at: 17 }];
        let merged = desk_roster(response, local);
        assert_eq!(merged.gone.iter().map(|v| v.at).collect::<Vec<_>>(), [17, 4]);
        assert!(!merged.same);
        let incoming = desk_phone_copy(response, Some("phone"), false);
        assert!(incoming.same && incoming.address && !incoming.valid);
        assert_eq!(incoming.lists.as_deref(), Some("lists"));
        let other = desk_phone_copy(response, Some("other"), true);
        assert!(!other.same && other.lists.is_none());
        assert!(desk_handover_ready(&"a".repeat(64)));
        assert!(!desk_handover_ready(""));
        assert!(!desk_handover_changed(44, false, true));
        assert!(desk_handover_changed(-1, false, true));
    }
}

#[cfg(test)]
mod sessions {
    use super::*;
    #[test]
    fn desktop_barriers_and_cache_profile_switches_match_the_device() {
        let mut rows = include_str!("../../vectors/desktop_sessions_v1.txt").lines();
        let machine = desk_machine("macos", true);
        assert_eq!(machine.boot.iter().map(|s| format!("{s:?}")).collect::<Vec<_>>().join(","), rows.next().unwrap());
        for first in [false, true] {
            assert_eq!(connections(first).iter().map(|s| format!("{s:?}")).collect::<Vec<_>>().join(","), rows.next().unwrap());
        }
        for profile in [None, Some("kept")] {
            for current in [None, Some("old"), Some("custom")] {
                for previous in [None, Some("old")] {
                    let result = desk_cache_base(profile, current, previous);
                    assert_eq!(
                        format!("{}|{}", result.base.as_deref().unwrap_or("null"), result.previous.as_deref().unwrap_or("null")),
                        rows.next().unwrap()
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod routing {
    use super::*;
    #[test]
    fn profile_probes_and_held_links_follow_the_host_recording() {
        let mut rows = include_str!("../../vectors/desktop_review_v1.txt").lines().skip(8);
        for state in ["root", "state"] {
            let plan = desk_profile_probe("root", state, "/", 32);
            assert_eq!(format!("{}1", plan.prefix), "root/.uplink-profile-probe-32-1");
            assert_eq!(plan.checks.iter().map(|s| format!("{s:?}")).collect::<Vec<_>>().join(","), rows.next().unwrap());
        }
        use OpenPlace::*;
        for ready in [false, true] {
            for place in [Ignore, Relay, Add, CircleInvite, Incomplete] {
                let plan = external(place, " x ", ready);
                assert_eq!(format!("{}|{:?}", plan.event.as_deref().unwrap_or("-"), plan.action), rows.next().unwrap());
            }
        }
        assert!(rows.next().is_none());
        assert_eq!(desk_external("ghostmsg://pair/abc", true).action, DeskExternalAction::Ignore);
        let add = "https://satellite.im/add/july?ref=K7PQ2MXR";
        assert_eq!(desk_external(add, false).action, DeskExternalAction::HoldAdd);
        assert_eq!(external(Add, " x ", false).link, " x ");
        assert_eq!(external(Add, " x ", true).link, "x");
    }
}

#[cfg(test)]
mod startup {
    use super::*;

    #[test]
    fn sync_and_update_timeouts_match_the_desktop() {
        let mut rows = include_str!("../../vectors/desktop_startup_v1.txt").lines();
        for (pending, current, done) in
            [("", "", false), ("sync", "sync", false), ("history", "history", false), ("history", "sync", false), ("history", "history", true)]
        {
            let p = desk_sync_wait(pending, current, done, None);
            assert_eq!(format!("{}|{}|{}|{}|{}", p.begin, p.ready, p.messages, p.clear, p.limit), rows.next().unwrap());
        }
        for (phase, time, password) in [
            ("checking", 0, false),
            ("downloading", 8_100_000, false),
            ("downloading", 600_000_000, false),
            ("ready", 100, true),
            ("ready", 100, false),
            ("restarting", 200, false),
            ("failed", 200, false),
        ] {
            let clock = desk_update_clock(None, None, None);
            let look = clock.look;
            let p = desk_update_wait(clock, phase, time, password);
            assert_eq!(format!("{}|{}|{}|{}", look, p.more.unwrap_or_default(), p.install, p.restart.unwrap_or_default()), rows.next().unwrap());
        }
        let short = desk_update_clock(Some(1000), Some(333), Some(15));
        assert_eq!(short.look, 333);
        assert_eq!(desk_update_wait(short, "downloading", 332, false).more, Some(1));
        assert_eq!(desk_sync_wait("history", "next", false, Some(73)).limit, 73);
    }

    #[test]
    fn pairing_keeps_the_selected_mode_across_blank_addresses() {
        let mut rows = include_str!("../../vectors/desktop_startup_v1.txt").lines().skip(12);
        for (mode, text) in [(None, "initial"), (Some("relay"), "   "), (Some(""), "  \u{feff}host:777 "), (Some("local"), "changed ")] {
            let p = desk_pair_choice(mode, text);
            assert_eq!(format!("{text}|{}|{}|{}|{}", p.mode, p.relay, p.via, p.probe_ms.unwrap_or_default()), rows.next().unwrap());
        }
        for (paired, own, prior) in
            [(true, true, None), (true, false, None), (false, true, None), (true, true, Some(true)), (true, true, Some(false))]
        {
            let p = desk_account_offer(paired, own, prior);
            assert_eq!(format!("{}|{}|{}", p.read, p.key, p.value), rows.next().unwrap());
        }
        assert_eq!(rows.next(), None);
    }
}

#[cfg(test)]
mod controls {
    use super::*;
    #[test]
    fn manual_peers_refresh_and_update_actions_follow_settings() {
        let mut rows = include_str!("../../vectors/desktop_controls_v1.txt").lines();
        for (typed, previous) in [(" kept ", "kept"), ("", "kept"), ("  ", ""), ("bad", ""), (" a:1 ", ""), ("[::1]:90", "")] {
            let edit = desk_peer_edit(typed, previous);
            let mut result = format!("{:?}", edit.action);
            if edit.action == DeskPeerAction::Save {
                let target = edit.peer.map_or_else(|| "-".into(), |peer| format!("{}:{}", peer.host, peer.port));
                result = format!("{result}|{}|{target}", edit.text);
            }
            assert_eq!(result, rows.next().unwrap());
        }
        for force in [false, true] {
            for elapsed in [-10, 0, 2_999_999, 3_000_000, 5_000_000] {
                let result = desk_count_at(10, 10 + elapsed, force).map_or_else(|| "skip".into(), |t| t.to_string());
                assert_eq!(result, rows.next().unwrap());
            }
        }
        for phase in ["idle", "checking", "ready", "downloading", "restarting", "manual", "failed"] {
            assert_eq!(format!("{:?}", desk_update_button(phase)), rows.next().unwrap());
        }
        assert!(rows.next().is_none());
    }
}

#[cfg(test)]
mod list_access {
    use super::*;

    #[test]
    fn pairing_alone_permits_only_the_exact_links_key() {
        // Recorded from the original desktop callback across sign-in,
        // account replacement and sign-out, without reinstalling it.
        let mut rows = include_str!("../../vectors/desktop_access_v1.txt").lines();
        let keys = ["inbox_links", "inbox_slack_pinned", "inbox_links ", "inbox_LINKS", ""];
        for account in [None, Some(""), Some("first"), Some("second"), Some(""), Some(" "), Some("")] {
            let allowed = keys.map(|key| desk_share_list(key, "inbox_links", account.unwrap_or_default()).to_string());
            assert_eq!(allowed.join("|"), rows.next().unwrap());
        }
        assert!(rows.next().is_none());
        assert!(desk_share_list("different", "different", ""));
        assert!(!desk_share_list("inbox_links", "different", ""));
    }
}
