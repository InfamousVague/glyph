//! Settings pages share these selections with the API and route diagnostics.
//! Only identifiers and measurements cross the boundary, never packet bodies,
//! API tokens or callbacks.
use super::pages::SettingsPlace;
use crate::{
    api::{
        device::api_group,
        settings::{SyncNeed, diagnostics_sync},
    },
    calls,
    look::meter::meter_policy,
    money::vpn::VpnPhase,
    names,
    net::display::{RouteAge, route_age},
    wire,
};
use std::collections::HashMap;

names! {
    pub enum InspectionStatus { Syncing, Watching, Incomplete }
    pub enum InspectionRun { Confirm, Start, Stop }
    pub enum InspectionLocations { Finding, Empty, Ready }
}
wire! {
    pub struct InspectionReplay {
        pub ready: bool,
        pub rooms: Vec<String>,
    }
    pub struct InspectionFrame {
        pub build: i64,
        pub raster: i64,
    }
    pub struct InspectionTotals {
        pub frames: i64,
        pub slow: i64,
        pub peak: i64,
    }
    pub struct InspectionApi {
        pub wifi: bool,
        pub local_keys: bool,
        pub remote_keys: bool,
        pub groups: Vec<Vec<u32>>,
    }
    pub struct InspectionKey {
        pub group: String,
        pub offered: bool,
        pub changed: bool,
    }
    pub struct InspectionKeyGroup {
        pub group: String,
        pub rows: Vec<u32>,
    }
    pub struct InspectionKeys {
        pub reset: bool,
        pub groups: Vec<InspectionKeyGroup>,
    }
    pub struct InspectionModel {
        pub id: String,
        pub supported: bool,
        pub ready: bool,
    }
    pub struct InspectionQuality {
        pub index: u32,
        pub chosen: bool,
        pub download: bool,
        pub intensive: bool,
    }
    pub struct InspectionModels {
        pub automatic: bool,
        pub ollama: bool,
        pub rows: Vec<InspectionQuality>,
    }
    pub struct InspectionFolder {
        pub id: String,
        pub children: Vec<u32>,
    }
    pub struct InspectionRoutes {
        pub list: bool,
        pub lately: bool,
        pub relay: bool,
        pub lan: bool,
    }
    pub struct InspectionDirect {
        pub explain: bool,
        pub failed: bool,
        pub offered: bool,
    }
    pub struct InspectionHost {
        pub paused: bool,
        pub shares: bool,
    }
    pub struct InspectionBuild {
        pub phone: bool,
        pub lock: bool,
        pub agents: bool,
        pub rcs: bool,
        pub about_everywhere: bool,
        pub check_updates: bool,
    }
    pub struct InspectionMeter {
        pub spike: bool,
        pub fps: Option<i64>,
    }
    pub struct InspectionVpn {
        pub load_nodes: bool,
        pub busy: bool,
        pub checked: bool,
        pub locations: InspectionLocations,
        pub placeholders: u32,
    }
}
calls! {
    now {
        /// Resolve the selected circle against the live list again. All spaces
        /// can also be watched on an account without any circles.
        pub fn inspection_circle(seeds: Vec<&str>, selected: Option<&str>) -> Option<u32> {
            match selected {
                Some(seed) => seeds.iter().position(|s| *s == seed).map(|i| i as u32),
                None => (!seeds.is_empty()).then_some(0),
            }
        }
        pub fn inspection_replay(online: bool, circles: Vec<String>, spaces: Vec<Option<String>>) -> InspectionReplay {
            let ready =
                diagnostics_sync(online, !circles.is_empty(), !spaces.is_empty(), spaces.iter().any(Option::is_some), true) == SyncNeed::Ready;
            let mut rooms: Vec<_> = circles.into_iter().chain(spaces.into_iter().flatten()).collect();
            rooms.sort_unstable();
            rooms.dedup();
            InspectionReplay { ready, rooms }
        }
        pub fn inspection_packet(rooms: Vec<&str>, room: &str) -> bool {
            rooms.binary_search(&room).is_ok()
        }
        pub fn inspection_status(total: i64, ready: i64, failed: i64) -> InspectionStatus {
            if failed > 0 {
                InspectionStatus::Incomplete
            } else if ready < total {
                InspectionStatus::Syncing
            } else {
                InspectionStatus::Watching
            }
        }
        pub fn inspection_hz(rate: f64) -> f64 {
            if rate > 0. { rate } else { 60. }
        }
        pub fn inspection_frames(previous: InspectionTotals, rate: f64, batch: Vec<InspectionFrame>) -> InspectionTotals {
            let mut totals = previous;
            let budget = 1_000_000. / inspection_hz(rate);
            for frame in batch {
                let longest = frame.build.max(frame.raster);
                totals.peak = totals.peak.max(longest);
                totals.frames = totals.frames.saturating_add(1);
                if longest as f64 > budget {
                    totals.slow = totals.slow.saturating_add(1);
                }
            }
            totals
        }
        /// First registered group order and method order are independent.
        pub fn inspection_api(local: bool, remote: bool, groups: Vec<&str>, methods: Vec<&str>) -> InspectionApi {
            let mut by_group = HashMap::<String, Vec<u32>>::new();
            for (i, name) in methods.into_iter().enumerate() {
                by_group.entry(api_group(name)).or_default().push(i as u32);
            }
            let groups = groups.into_iter().map(|g| by_group.remove(g).unwrap_or_default()).collect();
            InspectionApi { wifi: local, local_keys: local, remote_keys: remote, groups }
        }
        pub fn inspection_recent(count: u32) -> u32 {
            count.min(8)
        }
        pub fn inspection_run(danger: bool, confirmed: Option<bool>) -> InspectionRun {
            match (danger, confirmed) {
                (true, None) => InspectionRun::Confirm,
                (true, Some(false)) => InspectionRun::Stop,
                _ => InspectionRun::Start,
            }
        }
        pub fn inspection_build(browser: bool, web: bool, remote: bool, store: bool) -> InspectionBuild {
            InspectionBuild { phone: !remote, lock: !browser, agents: !web, rcs: !store, about_everywhere: store, check_updates: !store }
        }
        pub fn inspection_sessions(own: bool, account: bool) -> bool {
            own && account
        }
        pub fn inspection_tests(ci: bool, developer: bool) -> bool {
            ci && developer
        }
        pub fn inspection_models_here(supported: bool, kept: bool) -> bool {
            supported || kept
        }
        pub fn inspection_models(models: Vec<InspectionModel>, chosen: Option<&str>, ollama: bool) -> InspectionModels {
            let mut out = InspectionModels { automatic: chosen.is_none(), ollama: false, rows: vec![] };
            for (i, m) in models.into_iter().enumerate() {
                if !m.supported {
                    continue;
                }
                out.ollama |= m.id == "qwen35TwentySeven";
                out.rows.push(InspectionQuality {
                    index: i as u32,
                    chosen: !ollama && chosen == Some(m.id.as_str()),
                    download: !m.ready,
                    intensive: m.id != "qwen25",
                });
            }
            out
        }
        /// Catalog order is authoritative for every folder. Avoid crossing
        /// the host boundary again for each separate destination.
        pub fn inspection_children(places: Vec<SettingsPlace>) -> Vec<InspectionFolder> {
            let mut folders: Vec<InspectionFolder> = vec![];
            let mut seen = HashMap::new();
            for (index, p) in places.into_iter().enumerate() {
                if !p.linked {
                    continue;
                }
                let at = *seen.entry(p.inside.clone()).or_insert_with(|| {
                    folders.push(InspectionFolder { id: p.inside, children: vec![] });
                    folders.len() - 1
                });
                folders[at].children.push(index as u32);
            }
            folders
        }
        pub fn inspection_routes(board: bool, error: bool, recent: bool, used: bool, hub: bool, local: bool, enabled: bool) -> InspectionRoutes {
            InspectionRoutes { list: board || error, lately: recent || used, relay: board && hub, lan: board && local && enabled }
        }
        pub fn inspection_direct(linked: bool, offered: bool, problem: bool) -> InspectionDirect {
            InspectionDirect { explain: !linked && offered && !problem, failed: !linked && problem, offered: offered && !problem }
        }
        pub fn inspection_host(on: bool, selected: bool, public: bool) -> InspectionHost {
            InspectionHost { paused: !on && selected, shares: selected || public }
        }
        pub fn inspection_bubble(chosen: &str, palette: bool) -> String {
            if chosen == "wallpaper" && !palette { "white".into() } else { chosen.into() }
        }
        pub fn inspection_named(ids: Vec<&str>, id: &str) -> Vec<u32> {
            ids.into_iter().enumerate().filter_map(|(i, s)| (s == id).then_some(i as u32)).collect()
        }
        pub fn inspection_keys(keys: Vec<InspectionKey>) -> InspectionKeys {
            let mut groups: Vec<InspectionKeyGroup> = vec![];
            let mut reset = false;
            for (i, key) in keys.into_iter().enumerate() {
                // Reset also covers custom shortcuts hidden on this device.
                reset |= key.changed;
                if !key.offered {
                    continue;
                }
                if let Some(group) = groups.iter_mut().find(|g| g.group == key.group) {
                    group.rows.push(i as u32);
                } else {
                    groups.push(InspectionKeyGroup { group: key.group, rows: vec![i as u32] });
                }
            }
            InspectionKeys { reset, groups }
        }
        pub fn inspection_age(at: i64, now: i64, days: bool) -> RouteAge {
            route_age(now.saturating_sub(at) / 1000, days)
        }
        pub fn inspection_checked(enabled: bool, at: i64) -> bool {
            enabled && at > 0
        }
        pub fn inspection_told(times: Vec<i64>) -> Vec<u32> {
            // Reverse arrival order even if two devices disagree on clock time.
            (0..times.len() as u32).rev().collect()
        }
        pub fn inspection_phone(id: &str, previous: Option<&str>) -> bool {
            id != "presence" && previous.is_none_or(|s| s == "presence")
        }
        pub fn inspection_meter(cpu: Option<f64>, frames: Option<i64>, seen: bool) -> InspectionMeter {
            let policy = meter_policy();
            let seconds = (if seen { policy.seen } else { policy.away }) / 1_000_000;
            InspectionMeter { spike: cpu.is_some_and(|c| c >= policy.spike), fps: frames.map(|n| (n as f64 / seconds as f64).round() as i64) }
        }
        pub fn inspection_profile(store: bool, enabled: Option<bool>) -> bool {
            !store && enabled.unwrap_or(false)
        }
        pub fn inspection_claiming(busy: bool, id: &str) -> bool {
            busy || id.is_empty()
        }
        pub fn inspection_vpn_credit(extra: i64, used: i64) -> Option<i64> {
            (extra > 0).then(|| extra.saturating_sub(used))
        }
        pub fn inspection_vpn(phase: VpnPhase, wanted: bool, on: bool, nodes: u32, asked: bool) -> InspectionVpn {
            use InspectionLocations::*;
            let locations = if nodes > 0 {
                Ready
            } else if asked {
                Empty
            } else {
                Finding
            };
            InspectionVpn {
                load_nodes: nodes == 0,
                busy: matches!(phase, VpnPhase::Connecting | VpnPhase::Signing),
                checked: wanted || on,
                locations,
                placeholders: 8,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn old() -> Value {
        serde_json::from_str(include_str!("../../vectors/inspection_dart_v1.json")).unwrap()
    }

    #[test]
    fn packets_only_from_requested_spaces() {
        let plan = inspection_replay(true, vec!["circle".into()], vec![Some("room".into()), Some("room".into()), None, Some("other".into())]);
        assert!(plan.ready);
        let rooms = plan.rooms.iter().map(String::as_str).collect::<Vec<_>>();
        assert_eq!(json!(["circle", "x", "room", "other", ""].map(|r| inspection_packet(rooms.clone(), r))), old()["packets"]);
        assert_eq!(inspection_circle(vec!["a", "b"], Some("stale")), None);
        assert_eq!(inspection_circle(vec!["a", "b"], None), Some(0));
        assert!(!inspection_replay(true, vec![], vec![None]).ready);
        assert!(!inspection_replay(false, vec!["circle".into()], vec![]).ready);
        assert!(inspection_replay(true, vec![], vec![Some("r".into())]).ready);
    }

    #[test]
    fn watch_keeps_frame_thresholds_and_failed_tasks() {
        let mut counts = vec![];
        for hz in [0., 60., 120.] {
            let mut totals = InspectionTotals { frames: 0, slow: 0, peak: 0 };
            for (build, raster) in [(17000, 10), (1000, 16000), (16666, 20), (0, 16667)] {
                totals = inspection_frames(totals, hz, vec![InspectionFrame { build, raster }]);
            }
            assert_eq!((totals.frames, totals.peak), (4, 17000));
            counts.push(totals.slow);
        }
        assert_eq!(json!(counts), old()["frames"]);
        let status: Vec<_> = (0..4).map(|i| format!("{:?}", inspection_status(1, i % 2, i / 2))).collect();
        assert_eq!(json!(status), old()["status"]);
    }

    #[test]
    fn method_order_and_confirmation_without_calling_methods() {
        let api = inspection_api(false, true, vec!["net", "app", "test"], vec!["app.info", "net.open", "app.ping", "test"]);
        assert!(!api.wifi && !api.local_keys && api.remote_keys);
        assert_eq!(json!(api.groups), old()["groups"]);
        assert_eq!(json!((0..inspection_recent(12)).collect::<Vec<_>>()), old()["recent"]);
        assert_eq!(inspection_run(true, None), InspectionRun::Confirm);
        assert_eq!(inspection_run(true, Some(false)), InspectionRun::Stop);
        assert_eq!(inspection_run(true, Some(true)), InspectionRun::Start);
        assert_eq!(inspection_run(false, None), InspectionRun::Start);
    }

    #[test]
    fn availability_uses_this_device_and_offered_choices() {
        let flags: Vec<_> = (0..4).map(|i| inspection_sessions(i >= 2, i % 2 == 1)).collect();
        assert_eq!(json!(flags), old()["availability"]);
        assert!(!inspection_tests(true, false));
        assert!(!inspection_profile(true, Some(true)));
        assert!(!inspection_phone("presence", None));
        assert!(inspection_phone("devices", Some("presence")));
        assert!(!inspection_phone("devices", Some("voice")));
        assert_eq!(inspection_meter(Some(50.), Some(23), true), InspectionMeter { spike: true, fps: Some(12) });
        assert_eq!(inspection_meter(None, Some(23), false), InspectionMeter { spike: false, fps: Some(2) });
        assert!(!inspection_build(true, true, true, true).check_updates);
        let models = ["qwen25", "missing", "qwen35Two", "missing", "qwen35TwentySeven"]
            .into_iter()
            .map(|id| InspectionModel { id: id.into(), supported: id != "missing", ready: id == "qwen25" })
            .collect();
        let plan = inspection_models(models, Some("qwen35Two"), false);
        assert!(plan.ollama && !plan.automatic && plan.rows[1].chosen && plan.rows[1].download);
        assert_eq!(json!(plan.rows.iter().map(|r| r.index).collect::<Vec<_>>()), old()["models"]);
        let keys = inspection_keys(
            ["A", "A", "B", "A"].into_iter().enumerate().map(|(i, g)| InspectionKey { group: g.into(), offered: i != 1, changed: i == 1 }).collect(),
        );
        assert!(keys.reset);
        assert_eq!(json!(keys.groups.into_iter().map(|g| g.rows).collect::<Vec<_>>()), old()["keys"]);
    }

    #[test]
    fn route_ages_and_empty_location_lists() {
        for (i, now) in [0, 59999, 60000, 3599999, 3600000, 172800000].into_iter().enumerate() {
            assert_eq!(inspection_age(0, now, true), route_age(old()["age"][i].as_i64().unwrap(), true));
        }
        assert_eq!(json!(inspection_told((0..12).collect())), old()["reverse"]);
        let vpn: Vec<_> =
            (0..4).map(|i| format!("{:?}", inspection_vpn(VpnPhase::Off, false, false, i / 2, i % 2 == 1).locations).to_lowercase()).collect();
        assert_eq!(json!(vpn), old()["vpn"]);
        assert!(inspection_vpn(VpnPhase::Connecting, true, false, 0, true).load_nodes);
        assert_eq!(inspection_vpn_credit(40, 15), Some(25));
        assert_eq!(inspection_vpn_credit(0, 0), None);
        assert!(inspection_claiming(false, ""));
        assert!(!inspection_checked(false, 1));
        assert!(!inspection_checked(true, 0));
    }

    #[test]
    fn route_pages_and_linked_sections_preserve_dart_order() {
        let captured: Value = serde_json::from_str(include_str!("../../vectors/inspection_routes_dart_v1.json")).unwrap();
        for i in 0..32 {
            let bit = |n: usize| i & (1usize << n) != 0;
            let routes = inspection_routes(bit(0), bit(1), bit(2), bit(3), bit(4), bit(4), bit(3));
            assert_eq!(json!([routes.list, routes.lately, routes.relay, routes.lan]), captured["routes"][i]);
            if i < 8 {
                let d = inspection_direct(bit(0), bit(1), bit(2));
                assert_eq!(json!([d.explain, d.failed, d.offered]), captured["direct"][i]);
                let h = inspection_host(bit(0), bit(1), bit(2));
                assert_eq!(json!([h.paused, h.shares]), captured["host"][i]);
            }
        }
        let sections = inspection_children(
            ["phone", "voice", "phone", "voice"]
                .into_iter()
                .enumerate()
                .map(|(i, s)| SettingsPlace { id: i.to_string(), inside: s.into(), apart: false, linked: i != 1 })
                .collect(),
        );
        let groups = ["voice", "phone", "absent"].map(|name| sections.iter().find(|f| f.id == name).map(|f| f.children.clone()).unwrap_or_default());
        assert_eq!(json!(groups), captured["children"]);
        assert_eq!(inspection_bubble("wallpaper", false), "white");
        assert_eq!(inspection_bubble("wallpaper", true), "wallpaper");
    }
}
