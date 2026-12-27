//! Device facts for Drop and one-off location sharing. The host retains its
//! revocable plugin callbacks, clipboard handle, pickers and map transport.
use super::{engine, screen};
use crate::{calls, names, wire};

names! {
    pub enum DropFix { Ask, Read, Stop }
}

wire! {
    pub struct DropOptions {
        pub fix_ms: u32,
        pub tile_ms: u32,
        pub tile_age: i64,
        pub agent: String,
    }
    pub struct DropReset {
        pub epoch: i64,
        pub disarm: bool,
    }
}
calls! {
    now {
        pub fn drop_options() -> DropOptions {
            DropOptions {
                fix_ms: 18_000,
                tile_ms: 12_000,
                tile_age: screen::TILE_AGE,
                agent: "UplinkMessenger/0.14.7 (+https://uplinkmessenger.com)".into(),
            }
        }
        /// The original account and device must both match. The host alone owns
        /// the live callback and plugin references, so just their equality crosses.
        pub fn drop_same_host(live: bool, session: bool, device: bool, address: bool) -> bool {
            live && session && device && address
        }
        pub fn drop_reset(epoch: i64, locked: bool) -> DropReset {
            DropReset { epoch: epoch.wrapping_add(i64::from(locked)), disarm: locked }
        }
        pub fn drop_changed(locked: bool, before: u32, after: u32) -> bool {
            locked || before != after
        }
        /// A sent offer holds a slot until its receipt arrives or the wire closes.
        pub fn drop_release(slot: Option<String>, taken: bool, closed: bool) -> Option<String> {
            slot.filter(|_| !taken && !closed)
        }
        pub fn drop_granted(current: bool, permitted: bool, now: i64, until: i64) -> bool {
            current && permitted && engine::drop_current(Some(until), now, true)
        }
        pub fn drop_link(scheme: Option<&str>, authority: bool) -> bool {
            authority && matches!(scheme, Some("https" | "http"))
        }
        pub fn drop_export(current: bool, active: bool, digest: &str, expected: &str) -> bool {
            current && active && digest == expected
        }
        /// Only ask once. A refusal after a prompt is terminal for this fix.
        pub fn drop_fix(current: bool, permission: &str, prompted: bool) -> DropFix {
            match permission {
                "denied" if current && !prompted => DropFix::Ask,
                "always" | "whileInUse" if current => DropFix::Read,
                _ => DropFix::Stop,
            }
        }
        pub fn drop_clipboard_visible(granted: bool, same: bool, visible: bool, resumed: bool, now: i64, until: i64) -> bool {
            granted && same && visible && resumed && now < until
        }
        /// The original permission is checked after every host read. Unlike a
        /// handshake, a delivery must have a live grant with a deadline.
        pub fn drop_delivery(active: bool, current: bool, until: Option<i64>, now: i64, arrived: bool, permitted: bool) -> bool {
            active && current && engine::drop_current(until, now, arrived) && permitted
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    fn cases() -> Value {
        serde_json::from_str(include_str!("../../vectors/nearby_host_v1.json")).unwrap()
    }
    fn yes(x: &Value) -> bool {
        x.as_bool().unwrap()
    }
    #[test]
    fn permission_reset_and_reply_checks_match_the_device() {
        let v = cases();
        for r in v["session"].as_array().unwrap() {
            assert_eq!(drop_same_host(yes(&r[0]), yes(&r[1]), yes(&r[2]), yes(&r[3])), yes(&r[4]));
        }
        for r in v["clean"].as_array().unwrap() {
            let reset = drop_reset(r[0].as_i64().unwrap(), yes(&r[1]));
            assert_eq!(reset.epoch, r[3].as_i64().unwrap());
            assert_eq!(reset.disarm, yes(&r[1]));
            assert_eq!(drop_changed(yes(&r[1]), r[2].as_u64().unwrap() as u32, 1), yes(&r[4]));
        }
        for r in v["grant"].as_array().unwrap() {
            assert_eq!(drop_granted(yes(&r[0]), yes(&r[1]), r[2].as_i64().unwrap(), r[3].as_i64().unwrap()), yes(&r[4]));
        }
        for r in v["cancel"].as_array().unwrap() {
            assert_eq!(drop_release(yes(&r[0]).then(|| "slot".into()), yes(&r[1]), yes(&r[2])).is_some(), yes(&r[3]));
        }
        for r in v["link"].as_array().unwrap() {
            assert_eq!(drop_link(r[1].as_str(), yes(&r[2])), yes(&r[3]));
        }
        let clock = drop_options();
        assert_eq!(serde_json::json!([clock.fix_ms, clock.tile_ms, clock.tile_age]), v["clock"]);
    }
    #[test]
    fn permissions_are_current_at_each_boundary() {
        let v = cases();
        for r in v["clipboard"].as_array().unwrap() {
            assert_eq!(drop_clipboard_visible(yes(&r[0]), yes(&r[1]), yes(&r[2]), yes(&r[3]), r[4].as_i64().unwrap(), 10), yes(&r[5]));
        }
        for r in v["guard"].as_array().unwrap() {
            let until = r[3].as_i64();
            let permitted = until.is_none() || yes(&r[4]);
            assert_eq!(drop_delivery(yes(&r[0]), yes(&r[1]), until, 10, yes(&r[2]), permitted), yes(&r[5]));
        }
        for r in v["location"].as_array().unwrap() {
            let status = r[0].as_str().unwrap();
            assert_eq!(drop_fix(yes(&r[1]), status, false) == DropFix::Ask, yes(&r[2]));
            assert_eq!(drop_fix(yes(&r[1]), status, true) == DropFix::Read, yes(&r[3]));
        }

        for r in v["unsafe"].as_array().unwrap() {
            assert_eq!(drop_export(yes(&r[0]), yes(&r[1]), "old", if yes(&r[2]) { "old" } else { "other" }), yes(&r[3]));
        }
    }
}
