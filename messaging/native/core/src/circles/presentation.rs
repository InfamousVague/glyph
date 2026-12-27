//! What a device may do with a displayed channel. An unrecognised channel is not
//! an invitation to infer a role from a different circle.
use super::{CircleRight, Rights, SpaceWriters};
use crate::{calls, wire};
use std::collections::HashSet;

wire! {
    pub struct CircleRoleState {pub mine:bool,pub holders:u32}
    pub struct CircleVoiceRoom {pub index:u32,pub joined:bool}
    pub struct CirclePostRoute {pub check:bool,pub at:Option<i64>}
    pub struct CircleChannelView {
        pub blend: bool,
        pub rights: Option<u32>,
        pub slow: i64,
        pub read_only: bool,
        pub admins_only: bool,
        pub writers: SpaceWriters,
        pub guarded: bool,
        pub room_writes: bool,
    }
    pub struct CircleChannelRules {
        pub allowed: u32,
        pub write: bool,
        pub attach: bool,
        pub slow: i64,
        pub read_only: bool,
        pub admins_only: bool,
        pub writers: SpaceWriters,
        pub guard_chat: bool,
        pub guard_call: bool,
    }
    pub struct CircleLoadState {
        pub reads: u32,
        pub loading: bool,
        pub notify: bool,
    }
    pub struct CircleMoveProgress {
        pub told: u32,
        pub total: u32,
        pub newly_told: Vec<String>,
        pub complete: bool,
    }
}

calls! {
    now {
        /// Keep the exact body of the wire record, including whitespace.
        pub fn circle_record_body(said:&str)->Option<String>{
            crate::json::Json::read(said)?.get_str("b").map(str::to_owned)
        }
        /// Missing roles use role creation rights, never ownership of another role.
        pub fn circle_role_state(current:Option<CircleRoleState>,create:bool)->CircleRoleState{
            current.unwrap_or(CircleRoleState{mine:create,holders:0})
        }
        pub fn circle_voice_rooms(voice:Vec<bool>, rooms:Vec<&str>, active:Option<&str>)->Vec<CircleVoiceRoom>{
            voice.into_iter().zip(rooms).enumerate().filter_map(|(i,(has_voice,room))|
                has_voice.then_some(CircleVoiceRoom{index:i as u32,joined:Some(room)==active})
            ).collect()
        }
        /// Blends and chats outside a circle have their own moderation.
        /// A historical message is checked at its own date, live speech against current revocations.
        pub fn circle_post_route(circle:bool,blend:bool,history:bool,at:Option<i64>)->CirclePostRoute{
            CirclePostRoute{check:circle&&!blend,at:at.filter(|_|history)}
        }
        pub fn circle_forget_known(ids:Vec<&str>,known:Vec<bool>)->Vec<String>{
            ids.into_iter().zip(known).filter(|(_,known)|*known).map(|(id,_)|id.to_owned()).collect()
        }
        /// A space manager is exempt from slow mode. A blend has its own moderation.
        pub fn circle_channel_rules(view: CircleChannelView) -> CircleChannelRules {
            let rights = view.rights.map_or(Rights::ALL, Rights::of_bits);
            // A files list may allow uploads independently. Sending one in
            // chat also needs the roster's permission for this thread.
            let write = view.room_writes && rights.has(CircleRight::Write);
            CircleChannelRules {
                allowed: rights.bits(),
                write,
                attach: write && rights.has(CircleRight::Files),
                slow: if rights.has(CircleRight::Spaces) { 0 } else { view.slow },
                read_only: !view.blend && view.read_only,
                admins_only: !view.blend && view.admins_only,
                writers: if view.blend { SpaceWriters::Both } else { view.writers },
                guard_chat: !view.blend,
                guard_call: view.guarded,
            }
        }
        /// The wire order is shared by the role editor and the manifest.
        pub fn circle_right_list(bits: u32) -> Vec<CircleRight> {
            let rights = Rights::of_bits(bits);
            CircleRight::ALL.iter().copied().filter(|&r| rights.has(r)).collect()
        }
        pub fn circle_right_bits(rights: Vec<CircleRight>) -> u32 {
            Rights::of(&rights).bits()
        }
        pub fn circle_needs_signature(bits: u32) -> bool {
            Rights::of_bits(bits).signs()
        }
        pub fn circle_override_choice(allow: u32, deny: u32, right: CircleRight) -> Option<bool> {
            if Rights::of_bits(deny).has(right) { Some(false) }
            else { Rights::of_bits(allow).has(right).then_some(true) }
        }
        /// A list may arrive from more than one place. Only the first start and last finish repaint it.
        pub fn circle_list_load(empty: bool, starting: bool, reads: u32, begin: Option<bool>) -> CircleLoadState {
            let next = match begin {
                Some(true) if empty => reads.saturating_add(1),
                Some(false) => reads.saturating_sub(1),
                _ => reads,
            };
            CircleLoadState { reads: next, loading: empty && (starting || next > 0), notify: (next == 0) != (reads == 0) }
        }
        /// A finished turn names only its own circles. The total includes any reported by earlier turns.
        pub fn circle_move_progress(circles: Vec<&str>, done: Vec<&str>, answer: &str) -> CircleMoveProgress {
            let mut seen: HashSet<_> = done.into_iter().collect();
            let newly_told = answer.split(' ').filter(|seed| !seed.is_empty() && seen.insert(*seed)).map(str::to_owned).collect();
            let told = circles.iter().filter(|seed| seen.contains(**seed)).count();
            CircleMoveProgress { newly_told, told: told as u32, total: circles.len() as u32, complete: told == circles.len() }
        }
        /// Preserve the order of asks in the account feed.
        pub fn circle_ask_rows(seed: &str, circles: Vec<&str>) -> Vec<u32> {
            circles.iter().enumerate().filter_map(|(i, &of)| (seed == of).then_some(i as u32)).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    #[test]
    fn circle_adapter_handles_unknown_roles_and_keeps_body_verbatim() {
        assert!(!circle_role_state(None, false).mine);
        assert!(circle_role_state(None, true).mine);
        let state = circle_role_state(Some(CircleRoleState { mine: false, holders: 3 }), true);
        assert!(!state.mine);
        assert_eq!(state.holders, 3);
        assert_eq!(circle_record_body(r#"{"b":"  []  "}"#).as_deref(), Some("  []  "));
        assert_eq!(circle_record_body("{}"), None);
    }
    #[test]
    fn circle_adapter_voice_and_history() {
        let shown = circle_voice_rooms(vec![false, true, true], vec!["a", "b", "c"], Some("b"));
        assert_eq!(shown.len(), 2);
        assert!(shown[0].joined);
        assert_eq!(shown[0].index, 1);
        assert!(!shown[1].joined);
        assert!(!circle_post_route(true, true, true, Some(8)).check);
        assert!(!circle_post_route(false, false, false, None).check);
        assert_eq!(circle_post_route(true, false, true, Some(8)).at, Some(8));
        assert_eq!(circle_post_route(true, false, false, Some(8)).at, None);
    }
    #[test]
    fn roster_and_role_intersection_and_handover_completion_match_release() {
        let recorded: Value = serde_json::from_str(include_str!("../../vectors/rooms_access_v1.json")).unwrap();
        for row in recorded["compose"].as_array().unwrap() {
            let b = |i: usize| row[i].as_bool().unwrap();
            let mut rights = vec![];
            if b(1) {
                rights.push(CircleRight::Write);
            }
            if b(2) {
                rights.push(CircleRight::Files);
            }
            let view = circle_channel_rules(CircleChannelView {
                room_writes: b(0),
                rights: Some(Rights::of(&rights).bits()),
                blend: false,
                slow: 0,
                read_only: false,
                admins_only: false,
                writers: SpaceWriters::Both,
                guarded: false,
            });
            assert_eq!((view.write, view.attach), (b(3), b(4)));
        }
        for row in recorded["steps"].as_array().unwrap() {
            let done = row[0].as_array().unwrap().iter().map(|seed| seed.as_str().unwrap()).collect();
            let step = circle_move_progress(vec!["near", "far"], done, row[1].as_str().unwrap());
            assert_eq!(row[2], step.told);
            assert_eq!(row[3], step.complete);
        }
    }

    #[test]
    fn circle_adapter_matches_dart() {
        let old: Value = serde_json::from_str(include_str!("../../vectors/circle_adapter_dart.json")).unwrap();
        for row in old["space"].as_array().unwrap() {
            let b = |i: usize| row[i].as_bool().unwrap();
            let view = circle_channel_rules(CircleChannelView {
                blend: b(0),
                rights: Some(if b(1) { Rights::ALL.bits() } else { 0 }),
                slow: 10,
                writers: SpaceWriters::ALL[row[2].as_u64().unwrap() as usize],
                read_only: b(3),
                admins_only: true,
                guarded: false,
                room_writes: false,
            });
            assert_eq!(json!([view.slow, view.read_only, view.admins_only, view.writers as u8]), json!(&row.as_array().unwrap()[4..]));
        }
        for row in old["override"].as_array().unwrap() {
            let rights = |i: usize| if row[i].as_bool().unwrap() { 1 } else { 0 };
            let choice = circle_override_choice(rights(0), rights(1), CircleRight::Circle);
            assert_eq!(
                row[2],
                match choice {
                    Some(false) => 0,
                    None => 1,
                    Some(true) => 2,
                }
            );
        }
        for row in old["loads"].as_array().unwrap() {
            let state = circle_list_load(row[0].as_bool().unwrap(), row[1].as_bool().unwrap(), row[2].as_u64().unwrap() as u32, None);
            assert_eq!(row[3], state.loading);
        }
        for row in old["move"].as_array().unwrap() {
            let step = circle_move_progress(vec!["near", "far"], vec![], row[0].as_str().unwrap());
            assert_eq!(json!(step.newly_told), row[1]);
        }
        for bits in 0..=Rights::ALL.bits() {
            assert_eq!(circle_right_bits(circle_right_list(bits)), bits);
            assert_eq!(circle_needs_signature(bits), bits & 7 != 0);
        }
        assert_eq!(circle_ask_rows("a", vec!["b", "a", "a"]), [1, 2]);
    }
}

#[cfg(test)]
mod carrier_tests {
    use super::super::room::Room;
    use serde_json::Value;

    #[test]
    fn circle_adapter_roster_is_delivered_once_after_each_join() {
        let old: Value = serde_json::from_str(include_str!("../../vectors/circle_adapter_dart.json")).unwrap();
        let mut room = Room::default();
        for row in old["route"].as_array().unwrap() {
            let answer = match row[0].as_str().unwrap() {
                "here" => {
                    if room.roster(true) {
                        "enter"
                    } else {
                        ""
                    }
                }
                "close" => {
                    if room.roster(false) {
                        "leave"
                    } else {
                        ""
                    }
                }
                "again" => {
                    room.roster_delivered = false;
                    ""
                }
                movement => movement,
            };
            assert_eq!(row[1], answer);
        }
    }
}
