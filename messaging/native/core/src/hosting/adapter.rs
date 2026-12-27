//! How a local or paired relay is presented to the host. Credential contents never cross this boundary.
use super::manage::{DEVICES, NONCES, OPS, PAIR_LIFETIME, TRIES, WINDOW};
use crate::{calls, json, names, text::units, wire};

names! {
    pub enum HostSave { Inspect, Require, Write, Read, Clear, Stop, Done }
}

wire! {
    pub struct HostRemoteOps {
        pub pair: String, pub get_limits: String, pub set_limits: String,
        pub stats: String, pub pause: String, pub resume: String, pub set_grants: String,
    }
    pub struct HostRelayRules {
        pub ops: HostRemoteOps, pub window: i64, pub nonces: u32, pub lasts: i64, pub tries: i64,
        pub devices: u32, pub refresh: i64, pub events: u32, pub least_disk: i64, pub history_most: i64, pub held_most: i64,
    }
    pub struct HostAtDoor {
        pub address: String, pub through: bool,
    }
    pub struct HostRemoteView {
        pub set_up: bool, pub fetch_limits: bool, pub refresh: bool, pub since: Option<i64>, pub use_drives: bool,
    }
}

calls! {
    now {
        pub fn hosting_relay_rules() -> HostRelayRules {
            let [pair, get_limits, set_limits, stats, pause, resume, set_grants] = OPS.map(String::from);
            HostRelayRules {
                ops:HostRemoteOps { pair, get_limits, set_limits, stats, pause, resume, set_grants },
                window: WINDOW as i64, nonces: NONCES as u32, lasts: PAIR_LIFETIME, tries: TRIES, devices: DEVICES as u32,
                refresh: 3000, events: super::kept::EVENTS as u32, least_disk: super::GB,
                history_most: super::HISTORY_MOST, held_most: super::HELD_MOST,
            }
        }
        pub fn hosting_away(state: &str) -> bool {
            matches!(state, "paused" | "hidden" | "detached")
        }
        pub fn hosting_side(name: &str, other: bool) -> Option<String> {
            let app = match name { "app" => true, "window" => false, _ => return None };
            Some(if app != other { "app" } else { "window" }.into())
        }
        /// The host looks up a count for each requested room. Missing rooms contribute nothing.
        pub fn hosting_total(counts: Vec<Option<i64>>) -> i64 {
            counts.into_iter().flatten().fold(0, i64::wrapping_add)
        }
        pub fn hosting_hint(helpers: Vec<String>) -> Option<String> { helpers.into_iter().next() }
        pub fn hosting_new_helpers(live: bool, same: bool) -> bool { live && !same }
        pub fn hosting_allow_hop(active: Vec<&str>, from: &str, enabled: bool) -> bool {
            super::device::hosting_bridge(active.len() as i64, active.contains(&from), enabled)
        }
        pub fn hosting_platform(web: bool, mac: bool, windows: bool, linux: bool, android: bool) -> bool {
            !web && (mac || windows || linux || android)
        }
        pub fn hosting_configured(limits: bool, on: bool) -> bool { limits || on }
        pub fn hosting_through(address: &str, open: Vec<HostAtDoor>, each: i64) -> bool {
            (open.iter().filter(|it| it.through && it.address == address).count() as i64) < each
        }
        /// Require before writing. Clear only after readback. A handover may never drop a required credential.
        pub fn hosting_save_pass(after: Option<HostSave>, present: bool, transfer: bool, ok: bool) -> HostSave {
            use HostSave::*;
            match after {
                None if present => Require,
                None if transfer => Inspect,
                None | Some(Require) => Write,
                Some(Inspect) if ok => Write,
                Some(Write) => Read,
                Some(Read) if ok && !present => Clear,
                Some(Read) if ok => Done,
                Some(Clear | Done) => Done,
                _ => Stop,
            }
        }
        pub fn hosting_pair_input(typed: &str) -> Option<String> {
            let text = units::trim(typed);
            (!text.is_empty()).then(|| text.into())
        }
        pub fn hosting_pair_payload(code: &str) -> String {
            json!({"code":code,"name":"Uplink"}).to_string()
        }
        pub fn hosting_saved_peer(relay: &str, label: &str, via: &str) -> String {
            json!({"relay":relay,"label":label}).and("via", (!via.is_empty()).then_some(via)).to_string()
        }
        pub fn hosting_remote_switch(on: bool) -> String { OPS[if on {5} else {4}].into() }
        pub fn hosting_remote_view(limits: bool, on: bool, read: bool, reached: bool, since: Option<i64>, drives: bool) -> HostRemoteView {
            HostRemoteView {
                set_up:hosting_configured(limits,on), fetch_limits:!read, refresh:!reached,
                since:since.filter(|_|on), use_drives:drives,
            }
        }
        /// Only a successful write advances the comparison. Keep the order in which the sender supplied the grants.
        pub fn hosting_grant_change(grants: &str, keeper: Option<&str>, sent: Option<&str>) -> Option<String> {
            let record = super::control::hosting_grant_record(grants, keeper);
            (sent != Some(&record)).then_some(record)
        }
        pub fn hosting_limits_problem(text: &str) -> Option<String> {
            crate::json::Json::read(text)?.get_text("problem")
        }
        pub fn hosting_zone_env(zone: Option<&str>) -> Option<String> {
            Some(zone?.replacen(':', "", 1)).filter(|z| z.contains('/'))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;

    #[test]
    fn released_credential_actions_and_grant_retries() {
        // v0.16.6 RelayPassPolicy.save with flags only and RemoteRelay.setGrants with an in-memory sink.
        let old = Json::read(include_str!("../../vectors/hosting_adapter_v1.json")).unwrap();
        let rules = hosting_relay_rules();
        let ops = rules.ops;
        let operations = vec![ops.pair, ops.get_limits, ops.set_limits, ops.stats, ops.pause, ops.resume, ops.set_grants.clone()];
        let away = ["resumed", "inactive", "paused", "hidden", "detached"].map(|s| json!([s, hosting_away(s)])).to_vec();
        let mut grants = Vec::new();
        let mut sent = None;
        for (success, keeper) in [(false, None), (true, None), (true, None), (true, Some(r#"{"id":"two"}"#))] {
            if let Some(change) = hosting_grant_change(r#"[{"id":"one"}]"#, keeper, sent.as_deref()) {
                grants.push(json!([ops.set_grants.as_str(), Json::read(&change)]));
                if success {
                    sent = Some(change);
                }
            }
        }
        let mut save = Vec::new();
        for row in old.get("save").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let [present, transfer, required, good] = [0, 1, 2, 3].map(|i| r[i].bool().unwrap());
            let (mut step, mut ok) = (None, true);
            let mut actions = Vec::new();
            for _ in 0..6 {
                let next = hosting_save_pass(step, present, transfer, ok);
                if next == HostSave::Done {
                    break;
                }
                actions.push(format!("{next:?}").to_lowercase());
                if next == HostSave::Stop {
                    break;
                }
                ok = match next {
                    HostSave::Inspect => !required,
                    HostSave::Read => good,
                    _ => true,
                };
                step = Some(next);
            }
            save.push(json!([present, transfer, required, good, actions]));
        }
        assert_eq!(
            old,
            json!({"operations":operations,"window":rules.window,"nonces":i64::from(rules.nonces),
            "lasts":rules.lasts,"tries":rules.tries,"away":away,"grants":grants,"save":save})
        );
    }

    #[test]
    fn released_order_and_room_totals() {
        let side = ["app", "window", "other"].map(|s| hosting_side(s, true)).to_vec();
        let totals = vec![
            hosting_total(vec![Some(2), Some(7), Some(1)]),
            hosting_total(vec![Some(3), None, Some(3), Some(4)]),
            hosting_total(vec![Some(5), None, Some(5), Some(11)]),
        ];
        let helpers = vec![hosting_hint(vec![]), hosting_hint(vec!["a".into(), "b".into()])];
        let bridge = [vec![], vec!["a"], vec!["b"], vec!["b"; 8]].map(|links| hosting_allow_hop(links, "a", true)).to_vec();
        assert_eq!(
            Json::read(include_str!("../../vectors/hosting_order_v1.json")).unwrap(),
            json!({
                "side":side, "totals":totals, "helpers":helpers, "bridge":bridge
            })
        );
        assert!(!hosting_new_helpers(false, false));
        assert!(!hosting_new_helpers(true, true));
        assert!(hosting_new_helpers(true, false));
        assert!(!hosting_allow_hop(vec![], "a", false));
    }

    #[test]
    fn local_and_remote_host_boundaries() {
        let doors = || vec![HostAtDoor { address: "a".into(), through: true }, HostAtDoor { address: "a".into(), through: false }];
        assert!(!hosting_through("a", doors(), 1));
        assert!(hosting_through("b", doors(), 1));
        assert!(hosting_through("a", doors(), 2));
        assert!(!hosting_platform(true, true, false, false, false));
        assert!(hosting_platform(false, false, false, false, true));
        assert!(hosting_zone_env(Some("UTC")).is_none());
        assert_eq!(hosting_zone_env(Some(":Area/Site")).as_deref(), Some("Area/Site"));
        let remote = hosting_remote_view(false, false, false, false, Some(9), false);
        assert!(remote.refresh && remote.fetch_limits && !remote.set_up && remote.since.is_none());
        assert_eq!(hosting_remote_switch(true), "resume");
        assert_eq!(hosting_remote_switch(false), "pause");
        assert_eq!(hosting_saved_peer("id", "name", ""), r#"{"relay":"id","label":"name"}"#);
        assert_eq!(hosting_pair_input(" code ").as_deref(), Some("code"));
        assert!(hosting_pair_input(" ").is_none());
        assert_eq!(hosting_pair_payload("A"), r#"{"code":"A","name":"Uplink"}"#);
    }
}
