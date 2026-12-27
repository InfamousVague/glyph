//! A linked computer's first handover and later exchanges with its phone.
use crate::json::Json;
use crate::running::Kept;
use crate::time::MINUTE;
use crate::{calls, names, wire};
use std::collections::HashSet;

names! {
    pub enum DeskProfileSource { Inspect, Local, Companion, Adopted }
    pub enum DeskHandoverAction { Identity, Profile, Sync, Done, Flush, Restart }
    pub enum DeskExchangeEvent { Flush, Joined, Finish, Synced }
    pub enum HandoverStep { Idle, Waiting, Old, Adopt, Check, Exchange }
    pub enum CopyKey { Keep, Replace, Clear }
    pub enum CatchUpWith { Nobody, Account, Friends }
}

wire! {
    pub struct DeskProfileOrigin {
        /// None if not paired. Otherwise, whether this pairing has already
        /// received an identity. An unpaired launch never reads the marker.
        pub adoption: Option<bool>,
        pub review: bool,
        pub mac: bool,
        pub vault: bool,
        pub default_dir: bool,
    }
    pub struct DeskOpening {
        pub source: DeskProfileSource,
        pub prepare_review: bool,
        pub phone_texts: bool,
    }
    pub struct DeskAcceptance {
        pub steps: Vec<DeskHandoverAction>,
        pub sync: Kept,
    }
    pub struct DeskExchange {
        pub busy:bool,
        pub settled:bool,
        pub stamp:Option<String>,
        pub synced:Option<i64>,
    }
    pub struct DeskMeeting {
        pub prior:Option<DeskExchange>,
        pub online:bool,
        pub changed:bool,
        pub supported:bool,
        pub adopted:bool,
        pub asked:bool,
        pub now:i64,
        pub same:bool,
    }
    pub struct DeskTurn {
        pub state:DeskExchange,
        pub step:HandoverStep,
    }
    pub struct PhoneHandover {
        pub busy: bool,
        pub online: bool,
        pub supported: bool,
        pub adopted: bool,
        pub asked: bool,
        pub since: Option<i64>,
        pub marked: bool,
        pub same: bool,
    }
}

calls! {
    now {
        /// Before reading a local profile, check whether this pairing has
        /// already taken the phone's identity. Only an unadopted profile
        /// may run Review recovery, and only before its first read.
        pub fn desk_opening(origin: DeskProfileOrigin, username: Option<&str>) -> DeskOpening {
            use DeskProfileSource::*;
            let DeskProfileOrigin { adoption, review, mac, vault, default_dir } = origin;
            let linked = adoption.is_some();
            let adopted = adoption == Some(true);
            let source = match username {
                _ if adopted => Adopted,
                None => Inspect,
                Some(name) if super::choices::computer_alone(linked, adopted, !name.is_empty()) => Local,
                Some(_) => Companion,
            };
            let prepare_review = username.is_none() && crate::look::launch::desk_review_allowed(review, mac, adopted, vault, default_dir);
            DeskOpening { source, prepare_review, phone_texts: linked && source == Local }
        }
        /// Finish the first transfer in order. If an earlier write fails,
        /// the host never reaches restart. The account restore marker must
        /// be durable along with the copied name before leaving this process.
        pub fn desk_accept_identity(scalar: &str) -> Option<DeskAcceptance> {
            use DeskHandoverAction::*;
            crate::look::launch::desk_handover_ready(scalar).then(|| DeskAcceptance {
                steps: vec![Identity, Profile, Sync, Done, Flush, Restart],
                sync: Kept { name: "desktop_initial_sync".into(), value: "account".into() },
            })
        }
        /// An intervening disconnection invalidates the phone's stamp even
        /// during an exchange. Retry requests alone do not change that stamp.
        pub fn desk_meet(input:DeskMeeting) -> DeskTurn {
            let DeskMeeting{prior,online,changed,supported,adopted,asked,now,same}=input;
            let mut state=prior.unwrap_or(DeskExchange{busy:false,settled:false,stamp:None,synced:None});
            if changed && !online {state.stamp=None;}
            let since=state.synced.map(|time|now.saturating_sub(time)/1000);
            let step=handover_step(PhoneHandover{busy:state.busy,online,supported,adopted,asked,since,marked:state.stamp.is_some(),same:state.settled && same});
            state.busy |= matches!(step, HandoverStep::Adopt | HandoverStep::Check | HandoverStep::Exchange);
            DeskTurn{state,step}
        }
        /// Times are epoch microseconds so the five-minute comparison
        /// truncates only the elapsed duration. A failed turn keeps its clock.
        /// The host compares its large serialized buffer in place. A local
        /// edit during the exchange invalidates the comparison permanently,
        /// even if the next edit restores the original bytes before polling.
        pub fn desk_exchange(prior:DeskExchange, event:DeskExchangeEvent, stamp:Option<&str>, now:i64, unchanged:Option<bool>) -> DeskExchange {
            let mut state=prior;
            match event {
                DeskExchangeEvent::Flush=>{state.stamp=None;state.settled=false;}
                DeskExchangeEvent::Joined=>{state.stamp=stamp.map(str::to_owned);state.settled=unchanged==Some(true);}
                DeskExchangeEvent::Finish=>state.busy=false,
                DeskExchangeEvent::Synced=>{state.busy=false;state.synced=Some(now);}
            }
            state
        }
        /// A matching mark can stand for both lists only while this list too is unchanged.
        pub fn handover_step(state: PhoneHandover) -> HandoverStep {
            let PhoneHandover { busy, online, supported, adopted, asked, since, marked, same } = state;
            use HandoverStep::*;
            if busy { return Idle; }
            if !online { return if adopted { Idle } else { Waiting }; }
            if !supported { return if adopted { Idle } else { Old }; }
            if !adopted { return Adopt; }
            if !asked && since.is_some_and(|it|it < 5 * MINUTE) { return Idle; }
            if marked && same { Check } else { Exchange }
        }

        /// Once adopted, take only fields still missing and never the same value that was cleared here.
        pub fn handover_profile(kept: &str, current: Vec<Kept>, phone: &str, only_missing: bool) -> Vec<Kept> {
            let mut taken = Json::read(kept).unwrap_or_default().into_map();
            let mut changes = Vec::new();
            let Some(Json::Map(said)) = Json::read(phone) else { return changes };
            for (name, field) in [("me_username","u"), ("me_display","n"), ("me_bio","b")] {
                let Some(value) = said.get(field).and_then(Json::str).filter(|it|!it.is_empty()) else { continue };
                let have = current.iter().find(|it|it.name==name).map_or("",|it|it.value.as_str());
                if have == value || (only_missing && (!have.is_empty() || taken.get(name).and_then(Json::str)==Some(value))) { continue; }
                changes.push(Kept {name:name.into(),value:value.into()});
                taken.set(name,value);
            }
            if !changes.is_empty() {
                let mut value = String::new();
                Json::Map(taken).write(&mut value);
                changes.push(Kept {name:"me_from_phone".into(),value});
            }
            changes
        }

        /// The key itself stays in the device store.
        pub fn handover_key(same_account: bool, has_key: bool, has_address: bool, held: bool, unchanged: bool, cleared: bool) -> CopyKey {
            if !same_account { return CopyKey::Keep; }
            if has_key && (!unchanged || !held) { CopyKey::Replace }
            else if !has_key && !has_address && (!cleared || held) { CopyKey::Clear }
            else { CopyKey::Keep }
        }

        pub fn handover_catch_up(keyed: bool, held: bool, before: &str, after: &str) -> CatchUpWith {
            if !held { return CatchUpWith::Nobody; }
            if !keyed { return CatchUpWith::Account; }
            if before != after && !ids(after).is_subset(&ids(before)) { CatchUpWith::Friends } else { CatchUpWith::Nobody }
        }
    }
}

fn ids(list: &str) -> HashSet<String> {
    let Some(Json::List(rows)) = Json::read(list) else { return HashSet::new() };
    rows.iter().filter_map(|it| it.get_text("i")).collect()
}

#[cfg(test)]
mod sessions {
    use super::*;
    #[test]
    fn disconnected_and_concurrent_turns_and_clock_boundaries() {
        let mut rows = include_str!("../../vectors/desktop_sessions_v1.txt").lines().skip(15);
        for busy in [false, true] {
            for offline in [false, true] {
                for adopted in [false, true] {
                    for synced in [None, Some(500000000), Some(200000000), Some(200000001)] {
                        let prior = Some(DeskExchange { busy, settled: true, stamp: Some("m".into()), synced });
                        let got = desk_meet(DeskMeeting {
                            prior,
                            online: !offline,
                            changed: true,
                            supported: true,
                            adopted,
                            asked: false,
                            now: 500000000,
                            same: true,
                        });
                        let state = got.state;
                        assert_eq!(format!("{:?}|{}|{}", got.step, state.busy, state.stamp.as_deref().unwrap_or("null")), rows.next().unwrap());
                    }
                }
            }
        }
        assert!(rows.next().is_none());
        use DeskExchangeEvent::*;
        let active = DeskExchange { busy: true, settled: true, stamp: Some("before".into()), synced: Some(3) };
        let clear = desk_exchange(active, Flush, None, 6, None);
        assert!(clear.stamp.is_none() && clear.busy && !clear.settled);
        let joined = desk_exchange(clear, Joined, Some("new"), 7, Some(true));
        let failed = desk_exchange(joined.clone(), Finish, None, 8, None);
        assert_eq!(failed.synced, Some(3));
        let done = desk_exchange(joined, Synced, None, 9, None);
        assert_eq!(done.synced, Some(9));
        assert_eq!(done.stamp.as_deref(), Some("new"));
        assert!(!done.busy && done.settled);
    }
}

#[cfg(test)]
mod settlement {
    use super::*;

    #[test]
    fn the_stamp_is_usable_only_with_a_successfully_settled_list() {
        use DeskExchangeEvent::*;
        let mut rows = include_str!("../../vectors/desktop_settlement_v1.txt").lines().skip(30);
        for stamp in [None, Some(""), Some("stamp")] {
            for current in ["old", "new"] {
                for later in ["old", "new"] {
                    for fail in [false, true] {
                        let active = DeskExchange { busy: true, settled: true, stamp: Some("previous".into()), synced: None };
                        let flushed = desk_exchange(active, Flush, None, 1, None);
                        let completed = if fail {
                            desk_exchange(flushed, Finish, None, 2, None)
                        } else {
                            let joined = desk_exchange(flushed, Joined, stamp, 2, Some(current == "old"));
                            desk_exchange(joined, Synced, None, 3, None)
                        };
                        let next = desk_meet(DeskMeeting {
                            prior: Some(completed),
                            online: true,
                            changed: false,
                            supported: true,
                            adopted: true,
                            asked: true,
                            now: 4,
                            same: later == "old",
                        });
                        let mark = next.state.stamp.as_deref().unwrap_or("null");
                        let buffer = if next.state.settled { "old" } else { "null" };
                        assert_eq!(format!("{mark}|{buffer}|{:?}", next.step), rows.next().unwrap());
                    }
                }
            }
        }
        assert!(rows.next().is_none());
    }
}

#[cfg(test)]
mod opening {
    use super::*;

    #[test]
    fn choose_the_call_source_before_touching_the_local_profile() {
        let mut rows = include_str!("../../vectors/desktop_opening_v1.txt").lines();
        for paired in [false, true] {
            for marked in [false, true] {
                for username in ["", "robin", " "] {
                    for mode in ["ordinary", "review", "vault", "elsewhere", "linux"] {
                        let origin = DeskProfileOrigin {
                            adoption: paired.then_some(marked),
                            review: mode != "ordinary",
                            mac: mode != "linux",
                            vault: mode == "vault",
                            default_dir: mode != "elsewhere",
                        };
                        let first = desk_opening(origin.clone(), None);
                        let after = desk_opening(origin, Some(username));
                        assert!(!first.phone_texts);
                        assert!(!after.prepare_review);
                        let line = format!("{}|{:?}|{:?}|{}", first.prepare_review, first.source, after.source, after.phone_texts);
                        assert_eq!(line, rows.next().unwrap());
                    }
                }
            }
        }
        assert_eq!(rows.count(), 5);
    }

    #[test]
    fn relaunch_only_after_identity_profile_and_sync_marker_have_flushed() {
        let mut rows = include_str!("../../vectors/desktop_opening_v1.txt").lines().skip(60);
        for scalar in [String::new(), "a".repeat(63), "a".repeat(64), "a".repeat(65), "📘".repeat(32)] {
            let Some(plan) = desk_accept_identity(&scalar) else {
                assert_eq!(rows.next(), Some("failed"));
                continue;
            };
            let trace = plan
                .steps
                .iter()
                .map(|step| match step {
                    DeskHandoverAction::Sync => format!("{}={}", plan.sync.name, plan.sync.value),
                    DeskHandoverAction::Done => "done".into(),
                    _ => format!("{step:?}"),
                })
                .collect::<Vec<_>>();
            assert_eq!(trace.join("|"), rows.next().unwrap());
        }
        assert!(rows.next().is_none());
    }
}
