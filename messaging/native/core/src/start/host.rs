//! Decisions made even before an account or a database exists.
use crate::text::{is_gap, small, units};
use crate::time::{Ahead, DAY};
use crate::{calls, names, wire};
use std::cmp::Ordering;

fn integer(value: &str) -> Option<i64> {
    let value = units::trim(value);
    let digits = value.strip_prefix(['-', '+']).unwrap_or(value);
    if let Some(hex) = digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X")) {
        if !hex.as_bytes().iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        let n = u64::from_str_radix(hex, 16).ok()? as i64;
        return Some(if value.starts_with('-') { n.wrapping_neg() } else { n });
    }
    value.parse().ok()
}

fn later(a: &str, b: &str) -> bool {
    fn parts(v: &str) -> impl Iterator<Item = i64> + '_ {
        v.split('+').next().unwrap_or_default().split('.').map(|p| integer(p).unwrap_or(-1))
    }
    let (mut x, mut y) = (parts(a), parts(b));
    loop {
        let (a, b) = (x.next(), y.next());
        if a.is_none() && b.is_none() {
            return false;
        }
        match a.unwrap_or(0).cmp(&b.unwrap_or(0)) {
            Ordering::Equal => (),
            other => return other.is_gt(),
        }
    }
}

names! {
    pub enum SignupResult { Accepted, Disabled, Refused, Unavailable }
}

wire! {
    pub struct ReleaseRequest<'a> {
        pub versions: Vec<&'a str>,
        pub seen: &'a str,
        pub current: &'a str,
        pub most: u32,
        pub automatic: bool,
        pub store: bool,
        pub remote: bool,
        pub onboarded: bool,
    }
    /// Asks the device for one round of local clock offsets. Once there
    /// are no more questions, keep contains the finished calendar.
    pub struct ClockSamples {
        pub keep: Vec<Ahead>,
        pub ask: Vec<i64>,
    }
    pub struct ReleaseWindow {
        pub remember: bool,
        pub places: Vec<u32>,
    }
    pub struct Foreground {
        pub seen: bool,
        pub front: bool,
    }
    pub struct WakePace {
        pub every: Option<i64>,
        pub catch_up: bool,
    }
    pub struct SignupCode {
        pub code: String,
        pub accepted: String,
        pub timeout_ms: i64,
    }
}

calls! {
    now {
        /// Search all changed fortnights together. The device only has to
        /// supply OS offsets, once per instant, in at most 32 batches.
        pub fn clock_samples(now: i64, samples: Vec<Ahead>) -> ClockSamples {
            clocks(now, samples)
        }

        pub fn release_later(a: &str, b: &str) -> bool { later(a, b) }

        /// Build numbers are local to the store. An unmarked, already set-up phone
        /// sees just this update. Other new installs only remember their version.
        pub fn release_window(request: ReleaseRequest) -> ReleaseWindow {
            let ReleaseRequest { versions, seen, current, most, automatic, store, remote, onboarded } = request;
            if automatic && (store || seen == current) {
                return ReleaseWindow { remember: false, places: vec![] };
            }
            let count = if automatic && seen.is_empty() {
                usize::from(!remote && onboarded)
            } else { most as usize };
            let places = versions.iter().enumerate()
                .filter(|(_, v)| later(v, seen) && !later(v, current))
                .take(count).map(|(i, _)| i as u32).collect();
            ReleaseWindow { remember: automatic, places }
        }

        /// -1 opens the list. Other negative ids belong to bridged conversations.
        pub fn bubble_target(argument: Option<&str>) -> Option<i64> {
            integer(argument?).filter(|id| *id != -1)
        }

        pub fn find_terms(query: &str) -> Vec<String> {
            query.split(is_gap).filter(|s| !s.is_empty()).map(|s| s.chars().map(small).collect()).collect()
        }

        /// A visible window behind another may animate but cannot mark a chat read.
        pub fn app_foreground(state: Option<&str>) -> Foreground {
            let front = matches!(state, None | Some("resumed"));
            Foreground { front, seen: front || state == Some("inactive") }
        }

        pub fn wake_pace(was: bool, visible: bool, seen: i64, away: Option<i64>) -> WakePace {
            WakePace { every: if visible { Some(seen) } else { away }, catch_up: !was && visible }
        }

        pub fn search_profile(locked: bool, device: Option<&str>, account: Option<&str>) -> String {
            if locked { String::new() } else { format!("{}|{}", device.unwrap_or_default(), account.unwrap_or_default()) }
        }

        pub fn signup_code(typed: &str, store: bool) -> Option<SignupCode> {
            let code = units::trim(typed);
            (!store && !code.is_empty()).then(|| SignupCode {
                code: code.into(), accepted: code.to_uppercase(), timeout_ms: 10_000,
            })
        }

        pub fn signup_result(off: bool, claimed: bool, failed: bool) -> SignupResult {
            if failed { SignupResult::Unavailable } else if off { SignupResult::Disabled }
            else if claimed { SignupResult::Accepted } else { SignupResult::Refused }
        }
    }
}

fn clocks(now: i64, mut samples: Vec<Ahead>) -> ClockSamples {
    const START: i64 = 946_684_800_000; // 2000-01-01 UTC
    const STEP: i64 = 14 * DAY;
    if samples.is_empty() {
        // Limit requests even for an invalid device clock. Year 9999 is
        // beyond any conversation the host can open.
        let end = now.min(253_402_300_799_999).saturating_add(2 * STEP);
        let count = (end.saturating_sub(START).max(0) + STEP - 1) / STEP;
        return ClockSamples { keep: vec![], ask: (0..=count).map(|n| START + n * STEP).collect() };
    }
    samples.sort_unstable_by_key(|a| a.from);
    let mut keep = vec![samples[0].clone()];
    let mut ask = Vec::new();
    for pair in samples.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if a.by == b.by || a.from >= b.from {
            continue;
        }
        // Preserve both sides even for a finished interval until the other
        // changes are located. Otherwise the next round reopens that gap.
        if keep.last().unwrap().from != a.from {
            keep.push(a.clone());
        }
        if a.from + 1 < b.from {
            ask.push(a.from.midpoint(b.from));
        }
        keep.push(b.clone());
    }
    if ask.is_empty() {
        keep.dedup_by_key(|sample| sample.by);
    }
    ClockSamples { keep, ask }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_changes_match_the_device_down_to_the_millisecond() {
        let old: serde_json::Value = serde_json::from_str(include_str!("../../vectors/clock_changes_v1.json")).unwrap();
        for (name, zone) in old["zones"].as_object().unwrap() {
            let offsets: Vec<[i64; 2]> = serde_json::from_value(zone.clone()).unwrap();
            let mut samples = vec![];
            for round in 0..=32 {
                let ClockSamples { mut keep, ask } = clock_samples(old["now"].as_i64().unwrap(), samples);
                if ask.is_empty() {
                    assert_eq!(keep.iter().map(|o| [o.from, o.by]).collect::<Vec<_>>(), offsets, "{name}");
                    break;
                }
                assert!(round < 32);
                keep.extend(ask.into_iter().map(|from| Ahead { from, by: offsets.iter().rev().find(|o| o[0] <= from).unwrap()[1] }));
                samples = keep;
            }
        }
    }

    #[test]
    fn only_notes_for_installed_versions() {
        let window = |seen, remote, used| {
            release_window(ReleaseRequest {
                versions: vec!["0.16.7", "0.16.6", "0.16.5"],
                seen,
                current: "0.16.6+346",
                most: 5,
                automatic: true,
                store: false,
                remote,
                onboarded: used,
            })
        };
        assert_eq!(window("0.16.4", true, true).places, [1, 2]);
        assert_eq!(window("", false, true).places, [1]);
        assert!(window("", true, true).places.is_empty());
        assert!(window("", false, false).remember);
        assert!(!window("0.16.6+346", false, true).remember);
        assert!(!later("1.2", "1.2.0+4"));
        assert!(later("1.0", "1.beta"));
        assert_eq!(bubble_target(Some(" -0x14 ")), Some(-20));
        assert_eq!(bubble_target(Some("-1")), None);
        assert_eq!(find_terms("  A\u{a0}b\u{feff}C\u{85}D"), ["a", "b", "c\u{85}d"]);
    }

    #[test]
    fn attention_and_wake_are_separate() {
        let behind = app_foreground(Some("inactive"));
        assert!(behind.seen && !behind.front);
        assert!(!app_foreground(Some("hidden")).seen);
        assert!(wake_pace(false, true, 100, None).catch_up);
        assert_eq!(wake_pace(true, false, 100, None).every, None);
        assert!(search_profile(true, Some("host"), Some("user")).is_empty());
        assert_eq!(search_profile(false, None, None), "|");
        assert_eq!(signup_result(true, true, false), SignupResult::Disabled);
    }
    #[test]
    fn host_answers_from_dart_before_the_switch() {
        let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/device_choices_v1.json")).unwrap();
        let versions: Vec<_> = cases["versions"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
        for (i, a) in versions.iter().enumerate() {
            for (j, b) in versions.iter().enumerate() {
                assert_eq!(cases["later"][i][j], later(a, b), "{a} after {b}");
            }
            let shown = release_window(ReleaseRequest {
                versions: versions.clone(),
                seen: a,
                current: "0.16.6",
                most: 3,
                automatic: false,
                store: false,
                remote: false,
                onboarded: false,
            });
            let notes = shown.places.iter().map(|&n| versions[n as usize]).collect::<Vec<_>>();
            assert_eq!(cases["windows"][i], serde_json::json!(notes));
        }
        for t in cases["targets"].as_array().unwrap() {
            assert_eq!(bubble_target(t[0].as_str()), t[1].as_i64());
        }
        for q in cases["terms"].as_array().unwrap() {
            assert_eq!(serde_json::json!(find_terms(q[0].as_str().unwrap())), q[1]);
        }
        for state in cases["visibility"].as_array().unwrap() {
            let foreground = app_foreground(state[0].as_str());
            assert_eq!(state[1], foreground.front);
            assert_eq!(state[2], foreground.seen);
        }
        let patch =
            crate::settings::standalone::settings_patch(r#"{"base":"abc","changes":{"voice_read":"1","fs_seen":"2","number":3}}"#, "abc").unwrap();
        let map: std::collections::BTreeMap<_, _> = patch.into_iter().map(|p| (p.name, p.value)).collect();
        assert_eq!(cases["patch"], serde_json::json!(map));
    }
}
