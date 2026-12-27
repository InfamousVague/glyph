//! Choices, actions and measurements for a hosted relay, local or managed from another device.
//! The face provides device capabilities and live readings, and supplies the words for each result.
#![expect(
    clippy::too_many_arguments,
    reason = "hosting_dashboard and hosting_reach expose named live storage and route readings to the settings screen"
)]
use super::kept::HostDrive;
use super::{GB, HostingLimits, budget, divide};
use crate::{calls, names, wire};
use std::collections::{HashMap, HashSet};

const MB: i64 = GB / 1000;
const LAST_STEP: u32 = 4;
const MOST_WEIGHT: i64 = 10;

names! {
    pub enum HostingSave { Limits, Phrase, Circles, Start, Done, Failed }
    pub enum HostingPage { Quick, Wizard, Dashboard }
    pub enum HostingSummary { Setup, Off, Paused, State, Running }
    pub enum HostingHealth { Quiet, Connected, DiskLow, Capped }
    pub enum HostingUnit { Seconds, Minutes, Hours, Days }
    pub enum HostingRoute { Missing, Disabled, Waiting, Starting, Available }
    pub enum HostingTransfer { Server, Download, Move, Away, Open }
    pub enum HostingRemote { Connecting, Retry, Manage }
}

wire! {
    pub struct HostingPane {
        pub page: HostingPage,
        pub first_setup: bool,
        pub sync: bool,
    }
    pub struct HostingWizard {
        pub step: u32,
        pub count: u32,
        pub back: Option<u32>,
        pub next: Option<u32>,
        pub start: bool,
        pub can_finish: bool,
        pub pass: bool,
        pub default_disk: i64,
        pub wifi_only: bool,
    }
    pub struct HostingStorage {
        pub most: i64,
        pub steps: Vec<i64>,
        pub position: u32,
        pub circles: i64,
        pub history: i64,
        pub held: i64,
        pub files: i64,
    }
    pub struct HostingDriveChoice {
        pub index: u32,
        pub path: String,
        pub disk: i64,
    }
    pub struct HostingSpeed {
        pub members: i64,
        pub time: i64,
        pub unit: HostingUnit,
    }
    pub struct HostingTraffic {
        pub up: Vec<i64>,
        pub down: Vec<i64>,
        pub month: Vec<i64>,
        pub capped: bool,
        pub earlier: Option<i64>,
        pub later: Option<i64>,
        pub wifi: bool,
        pub fixed: bool,
        pub speed: Option<HostingSpeed>,
    }
    pub struct HostingDivision {
        pub room: String,
        pub circle: Option<u32>,
        pub bytes: i64,
        pub position: u32,
        pub weights: Vec<i64>,
    }
    pub struct HostingChange {
        pub index: u32,
        pub on: bool,
    }
    pub struct HostingSelection {
        pub chosen: Vec<u32>,
        pub served: Vec<u32>,
        pub others: Vec<u32>,
        pub changes: Vec<HostingChange>,
    }
    pub struct HostingDashboard {
        pub local: bool,
        pub counts: bool,
        pub reach: bool,
        pub idle: bool,
        pub up: bool,
        pub health: HostingHealth,
        pub can_toggle: bool,
        pub linked: bool,
        pub linking: bool,
        pub reachable: bool,
        pub disk_ok: bool,
    }
    pub struct HostingUsage {
        pub disk: i64,
        pub month: i64,
        pub disk_part: f64,
        pub month_part: Option<f64>,
    }
    pub struct HostingChart {
        pub seconds: u32,
        pub slots: u32,
        pub parts: Vec<f64>,
    }
    pub struct HostingLog {
        pub shown: u32,
        pub total: u32,
        pub more: bool,
    }
    pub struct HostingReach {
        pub show: bool,
        pub place: bool,
        pub lan: HostingRoute,
        pub direct: HostingRoute,
        pub needs_helper: bool,
    }
    pub struct HostingAge {
        pub unit: HostingUnit,
        pub count: i64,
        pub minutes: i64,
    }
    pub struct HostingAmount {
        pub unit: u32,
        pub value: f64,
        pub decimals: u32,
    }
}

fn disk_steps(most: i64) -> Vec<i64> {
    let most = most.max(GB);
    let mut out = Vec::new();
    let mut gb = 1;
    // A remote drive supplies its own size. Keep the list bounded even for a nonsensical reading.
    while gb <= most / GB && out.len() < 4096 {
        out.push(gb * GB);
        gb += match gb {
            ..10 => 1,
            10..50 => 5,
            50..200 => 10,
            200..1000 => 50,
            _ => 250,
        };
    }
    if out.last() != Some(&most) {
        out.push(most);
    }
    out
}

fn storage(disk: i64, available: Option<i64>) -> HostingStorage {
    let most = available.map_or_else(|| disk.max(100 * GB), |free| free.max(GB));
    let steps = disk_steps(most);
    let position = steps.partition_point(|s| *s < disk).min(steps.len() - 1);
    let split = budget(steps[position], &[]);
    HostingStorage {
        most,
        steps,
        position: position as u32,
        circles: (split.history / (500 * MB)).max(1),
        history: split.history,
        held: split.held,
        files: split.files,
    }
}

fn speed(up: i64, down: i64) -> Option<HostingSpeed> {
    let least = [up, down].into_iter().filter(|r| *r > 0).min()?;
    let seconds = 1 + (GB - 1) / least;
    let (time, unit) = match seconds {
        ..90 => (seconds, HostingUnit::Seconds),
        90..5400 => ((seconds + 30) / 60, HostingUnit::Minutes),
        _ => ((seconds + 1800) / 3600, HostingUnit::Hours),
    };
    Some(HostingSpeed { members: (least / 25_000).max(1), time, unit })
}

fn choices(mut options: Vec<i64>, now: i64) -> Vec<i64> {
    if let Err(index) = options.binary_search(&now) {
        options.insert(index, now);
    }
    options
}

fn fraction(got: i64, maximum: i64) -> f64 {
    if maximum <= 0 { 0.0 } else { got.clamp(0, maximum) as f64 / maximum as f64 }
}

calls! {
    now {
        pub fn hosting_pane(configured: bool, local: bool, standalone: bool, remote: bool, circles: bool, again: bool, initial: bool) -> HostingPane {
            let quick = local && !standalone && circles;
            let page = if again || initial {
                HostingPage::Wizard
            } else if configured {
                HostingPage::Dashboard
            } else if quick {
                HostingPage::Quick
            } else {
                HostingPage::Wizard
            };
            HostingPane { page, first_setup: !configured && !quick, sync: remote && configured }
        }
        pub fn hosting_summary(configured: bool, on: bool, running: bool, circles_only: bool, chosen: bool) -> HostingSummary {
            use HostingSummary::*;
            match () {
                _ if !configured => Setup,
                _ if !on && circles_only && !chosen => Off,
                _ if !on => Paused,
                _ if !running => State,
                _ => Running,
            }
        }
        pub fn hosting_wizard(step: u32, on: bool, remote: bool, busy: bool, phone: bool, android: bool) -> HostingWizard {
            let step = step.min(LAST_STEP);
            HostingWizard {
                step, count: LAST_STEP + 1, back: step.checked_sub(1), next: (step < LAST_STEP).then_some(step + 1),
                start: step == LAST_STEP && !on, can_finish: step == LAST_STEP && !busy,
                pass: !remote, default_disk: 20 * GB, wifi_only: phone || android,
            }
        }
        /// Complete storage and any pass change before touching the selection.
        /// Read the live on/off state after applying it to avoid starting a relay twice.
        pub fn hosting_save(after: Option<HostingSave>, failed: bool, phrase: bool, on: bool) -> HostingSave {
            use HostingSave::*;
            match after {
                None => Limits,
                Some(Limits | Phrase) if failed => Failed,
                Some(Limits) if phrase => Phrase,
                Some(Limits | Phrase) => Circles,
                Some(Circles) if !on => Start,
                Some(Circles | Start | Done) => Done,
                Some(Failed) => Failed,
            }
        }
        pub fn hosting_drive(drives: Vec<HostDrive>, path: &str, disk: i64, initial: bool, dashboard: bool) -> Option<HostingDriveChoice> {
            let index = drives.iter().position(|d| {
                if dashboard && path.is_empty() { d.own } else { d.path == path || d.own && path.is_empty() }
            }).or_else(|| (initial && !drives.is_empty()).then_some(0))?;
            let drive = &drives[index];
            let most = drive.free.saturating_add(drive.kept).max(GB);
            Some(HostingDriveChoice {
                index: index as u32, path: if drive.own { String::new() } else { drive.path.clone() },
                disk: disk.clamp(GB, most),
            })
        }
        pub fn hosting_storage(disk: i64, available: Option<i64>) -> HostingStorage {
            storage(disk, available)
        }
        pub fn hosting_traffic(limits: HostingLimits, phone: bool) -> HostingTraffic {
            let rates = |r| choices(vec![0, MB, 5 * MB, 10 * MB, 25 * MB], r);
            HostingTraffic {
                up: rates(limits.up), down: rates(limits.down),
                month: choices(vec![0, 100 * GB, 500 * GB, 1000 * GB, 2000 * GB], limits.month),
                capped: limits.month > 0,
                earlier: (limits.reset_day > 1).then(|| limits.reset_day - 1),
                later: (limits.reset_day < 28).then(|| limits.reset_day + 1),
                wifi: phone || limits.wifi_only, fixed: phone, speed: speed(limits.up, limits.down),
            }
        }
        pub fn hosting_divisions(limits: HostingLimits, rooms: Vec<String>) -> Vec<HostingDivision> {
            let saved: HashMap<_, _> = limits.shares.into_iter().map(|s| (s.room, s.weight)).collect();
            let mut keys = Vec::new();
            if limits.public {
                keys.push(("public".to_owned(), None));
            }
            keys.extend(rooms.into_iter().enumerate().map(|(i, room)| (room, Some(i as u32))));
            let weights = keys.iter().map(|(room, _)| saved.get(room).copied().unwrap_or(1)).collect::<Vec<_>>();
            let amounts = divide(limits.disk, &weights);
            keys.into_iter().enumerate().map(|(i, (room, circle))| HostingDivision {
                room, circle, bytes: amounts[i], position: (weights[i].clamp(1, MOST_WEIGHT) - 1) as u32,
                weights: (1..=MOST_WEIGHT).collect(),
            }).collect()
        }
        pub fn hosting_selection(rooms: Vec<&str>, chosen: Vec<&str>, declined: Vec<&str>, before: Vec<&str>) -> HostingSelection {
            let chosen: HashSet<_> = chosen.into_iter().collect();
            let declined: HashSet<_> = declined.into_iter().collect();
            let before: HashSet<_> = before.into_iter().collect();
            let mut result = HostingSelection { chosen: vec![], served: vec![], others: vec![], changes: vec![] };
            for (i, room) in rooms.into_iter().enumerate() {
                let index = i as u32;
                let on = chosen.contains(room);
                if on {
                    result.chosen.push(index);
                    if !declined.contains(room) { result.served.push(index); }
                } else {
                    result.others.push(index);
                }
                if on != before.contains(room) { result.changes.push(HostingChange { index, on }); }
            }
            result
        }
        pub fn hosting_dashboard(
            hosting: bool, offers: bool, away: bool, reach: bool, on: bool, state: &str, circles_only: bool,
            chosen: bool, via: &str, switching: bool, capped: bool, disk_low: bool, free_known: bool,
        ) -> HostingDashboard {
            use HostingHealth::*;
            let local = hosting && offers;
            let up = state == "up";
            HostingDashboard {
                local, counts: !away, reach: reach && hosting && !away,
                idle: local && !on && !chosen && circles_only, up,
                health: if capped { Capped } else if disk_low { DiskLow } else if up { Connected } else { Quiet },
                can_toggle: !switching && state != "starting",
                linked: matches!(via, "stays" | "linkedOnly"), linking: via == "linking",
                reachable: up && via == "stays", disk_ok: !disk_low && free_known,
            }
        }
        pub fn hosting_usage(given: i64, cap: i64, disk: Option<i64>, month: Option<i64>, used: i64, traffic: i64) -> HostingUsage {
            let disk = if given == 0 { disk.unwrap_or(0) } else { given };
            let month = if given == 0 { month.unwrap_or(cap) } else { cap };
            HostingUsage {
                disk, month, disk_part: fraction(used, disk), month_part: (month > 0).then(|| fraction(traffic, month)),
            }
        }
        pub fn hosting_chart(span: &str, kinds: Vec<i64>) -> HostingChart {
            let (seconds, slots) = match span { "hour" => (60, 60), "day" => (900, 96), _ => (1, 60) };
            let total = kinds.iter().map(|b| i128::from((*b).max(0))).sum::<i128>().max(1) as f64;
            HostingChart { seconds, slots, parts: kinds.into_iter().map(|n| n.max(0) as f64 / total).collect() }
        }
        pub fn hosting_top(samples: Vec<i64>, seconds: u32) -> i64 {
            let most = samples.into_iter().max().unwrap_or(0);
            if most > 0 { 1 + (most - 1) / i64::from(seconds.max(1)) } else { 0 }
        }
        pub fn hosting_log(entries: u32, expanded: bool) -> HostingLog {
            let total = entries.min(12);
            HostingLog { total, shown: if expanded { total } else { total.min(4) }, more: total > 4 }
        }
        pub fn hosting_reach(
            on: bool, up: bool, place: bool, lan: bool, addresses: bool, built: bool,
            direct: bool, url: bool, helped: bool,
        ) -> HostingReach {
            use HostingRoute::*;
            let lan = if !on || !lan { Disabled } else if addresses { Available } else if up { Missing } else { Waiting };
            let direct = if !built { Missing } else if !on || !direct { Disabled } else if url { Available } else if up { Starting } else { Waiting };
            HostingReach { show: on, place: on && place, lan, direct, needs_helper: direct == Available && !helped }
        }
        pub fn hosting_join(hosted: bool, federated: bool) -> bool { !hosted || federated }
        pub fn hosting_sharing(on: bool, capable: bool) -> bool { on && capable }
        pub fn hosting_can_transfer(browser: bool, mac: bool, windows: bool, linux: bool, allowed: bool) -> bool {
            !browser && allowed && (mac || windows || linux)
        }
        pub fn hosting_transfer(mac: bool, installed: bool, away: bool) -> HostingTransfer {
            use HostingTransfer::*;
            match (mac, installed, away) {
                (false, _, _) => Server,
                (true, true, true) => Open,
                (true, false, true) => Away,
                (true, true, false) => Move,
                (true, false, false) => Download,
            }
        }
        pub fn hosting_paired(before: Vec<&str>, after: Vec<&str>) -> Option<u32> {
            after.iter().position(|id| !before.contains(id)).or_else(|| after.len().checked_sub(1)).map(|i| i as u32)
        }
        pub fn hosting_remote(reached: bool, failed: bool) -> HostingRemote {
            if reached { HostingRemote::Manage } else if failed { HostingRemote::Retry } else { HostingRemote::Connecting }
        }
        pub fn hosting_age(milliseconds: i64, waiting: bool) -> HostingAge {
            use HostingUnit::*;
            let minutes = milliseconds / 60_000;
            let (unit, count) = match minutes {
                ..60 if waiting => (Minutes, minutes.max(1)),
                ..1 => (Seconds, 0),
                1..60 => (Minutes, minutes),
                _ if waiting || minutes < 1440 => (Hours, minutes / 60),
                _ => (Days, minutes / 1440),
            };
            HostingAge { unit, count, minutes: minutes % 60 }
        }
        pub fn hosting_amount(bytes: i64, binary: bool) -> HostingAmount {
            let (unit, divisor, decimals) = if binary {
                match bytes {
                    ..1_048_576 => (1, 1024, 0),
                    1_048_576..1_073_741_824 => (2, 1 << 20, 1),
                    _ => (3, 1 << 30, 1),
                }
            } else {
                match bytes {
                    ..1000 => (0, 1, 0),
                    1000..1_000_000 => (1, 1000, 0),
                    1_000_000..1_000_000_000 => (2, MB, u32::from(bytes < 10 * MB)),
                    1_000_000_000..1_000_000_000_000 => (3, GB, u32::from(bytes < 10 * GB)),
                    _ => (4, 1000 * GB, 1),
                }
            };
            let value = bytes as f64 / divisor as f64;
            let value = if binary && unit == 1 { value.ceil() } else if decimals == 0 { value.round() } else { value };
            HostingAmount { unit, value, decimals }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_keeps_the_last_fractional_step_and_the_minimum() {
        let drive = storage(20 * GB + 1, Some(21 * GB + 3));
        assert_eq!(drive.steps[drive.position as usize], drive.most);
        assert_eq!(drive.history + drive.held + drive.files, drive.most);
        assert_eq!(disk_steps(500), vec![GB]);
        assert_eq!(disk_steps(8_000 * GB).last(), Some(&(8_000 * GB)));
        assert!(disk_steps(i64::MAX).len() <= 4097);
    }

    #[test]
    fn recorded_host_setup_order() {
        use HostingSave::*;
        let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/host_order_v9.json")).unwrap();
        for r in cases.as_array().unwrap() {
            let phrase = crate::net::display::route_phrase(r[1].as_str().unwrap()).is_some();
            let mut after = None;
            for step in r[4].as_array().unwrap() {
                let failed = match after {
                    Some(Limits) => r[0].as_bool().unwrap(),
                    Some(Phrase) => r[2].as_bool().unwrap(),
                    _ => false,
                };
                let action = hosting_save(after, failed, phrase, r[3].as_bool().unwrap());
                after = Some(action);
                assert_eq!(after, HostingSave::named(step.as_str().unwrap()));
            }
            assert!(matches!(after, Some(Done | Failed)));
        }
    }

    #[test]
    fn the_initial_wizard_stays_open_while_saving_a_pass_phrase() {
        assert_eq!(hosting_pane(false, true, false, false, true, false, false).page, HostingPage::Quick);
        assert_eq!(hosting_pane(true, true, true, false, false, false, true).page, HostingPage::Wizard);
        let last = hosting_wizard(4, true, true, true, false, false);
        assert_eq!((last.next, last.back, last.start, last.can_finish, last.pass), (None, Some(3), false, false, false));
    }

    #[test]
    fn only_changed_choices_are_sent_and_declines_do_not_share_disk() {
        let picked = hosting_selection(vec!["a", "b", "c"], vec!["b", "a"], vec!["b"], vec!["b", "c"]);
        assert_eq!(picked.chosen, [0, 1]);
        assert_eq!(picked.served, [0]);
        assert_eq!(picked.others, [2]);
        assert_eq!(picked.changes, [HostingChange { index: 0, on: true }, HostingChange { index: 2, on: false }]);
    }

    #[test]
    fn limits_and_live_readings_do_not_mix() {
        let initial = hosting_usage(0, 0, Some(GB), Some(5 * GB), GB * 2, GB);
        assert_eq!((initial.disk_part, initial.month_part), (1.0, Some(0.2)));
        let running = hosting_usage(GB, 0, None, Some(5 * GB), 0, GB);
        assert_eq!(running.month_part, None);
        assert_eq!(hosting_chart("day", vec![0, 1, 3]).parts, vec![0.0, 0.25, 0.75]);
        assert_eq!(hosting_top(vec![901, 1], 900), 2);
        assert_eq!(speed(0, MB).unwrap().members, 40);
        assert!(speed(0, 0).is_none());
    }

    #[test]
    fn absent_capabilities_never_offer_an_address_or_a_transfer() {
        let menu = hosting_reach(false, true, true, true, true, true, true, true, false);
        assert_eq!((menu.direct, menu.lan, menu.place), (HostingRoute::Disabled, HostingRoute::Disabled, false));
        assert_eq!(hosting_transfer(false, true, true), HostingTransfer::Server);
        assert!(!hosting_join(true, false));
        assert_eq!(hosting_paired(vec!["a"], vec!["a", "b", "c"]), Some(1));
        assert_eq!(hosting_paired(vec!["a"], vec![]), None);
    }
}
