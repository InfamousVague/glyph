//! Snapshot decisions for the call controls. Stream handles, media permissions,
//! the actual recording and its clocks stay with the device.
use crate::{calls, wire};
use std::collections::{HashMap, HashSet};

wire! {
    pub struct ControlsPersonInput<'a> {
        pub me: bool,
        pub present: bool,
        pub username: bool,
        pub state: Option<&'a str>,
        pub pinnable: bool,
        pub pinned: bool,
        pub stage: bool,
        pub manage: bool,
        pub outranks: bool,
        pub muted: bool,
        pub may_mute: bool,
        pub video: bool,
        pub screen: bool,
        pub camera: bool,
    }
    pub struct ControlsRecordingInput<'a> {
        pub space: &'a str,
        pub iso: &'a str,
        pub video: bool,
        pub people: u32,
        pub words: bool,
        pub scribe: bool,
        pub working: bool,
        pub writable: bool,
    }
    pub struct ControlsTiming {
        pub sample: i64,
        pub readings: u32,
        pub clock: i64,
        pub hush: i64,
        pub hide: i64,
        pub closing: i64,
    }
    pub struct ControlsClock {
        pub elapsed: i64,
        pub full: bool,
    }
    pub struct ControlsPicture {
        pub key: String,
        pub id: String,
        pub screen: bool,
        pub before: Option<i64>,
    }
    pub struct ControlsOrder {
        pub ranks: Vec<i64>,
        pub next: i64,
        pub talker: Option<String>,
    }
    pub struct ControlsFloat {
        pub closed: Option<String>,
        pub show: bool,
    }
    pub struct ControlsView {
        pub id: String,
        pub screen: bool,
        pub me: bool,
    }
    pub struct ControlsTiles {
        pub main: Option<u32>,
        pub others: Vec<u32>,
    }
    pub struct ControlsLevel {
        pub id: String,
        pub level: f64,
    }
    pub struct ControlsSpeakers {
        pub ids: Vec<String>,
        pub changed: bool,
    }
    pub struct ControlsConsent {
        pub ask: bool,
        pub video: bool,
        pub include: bool,
        pub exclude: bool,
    }
    pub struct ControlsRecording {
        pub first: bool,
        pub mixer: bool,
        pub read: bool,
        pub transcribe: bool,
        pub send: bool,
        pub send_words: bool,
        pub file: String,
    }
    pub struct ControlsPerson {
        pub gone: bool,
        pub add: bool,
        pub pin: bool,
        pub move_to_stage: bool,
        pub moderator_mute: bool,
        pub camera: bool,
    }
}

calls! {
    now {
        pub fn controls_timing() -> ControlsTiming {
            ControlsTiming { sample: 100, readings: 64, clock: crate::time::SECOND, hush: 900, hide: 4000, closing: 900 }
        }
        pub fn controls_clock(beats: i64, watch: i64, seconds: i64) -> ControlsClock {
            let counted = beats.saturating_mul(controls_timing().sample * 1000);
            let most = seconds.saturating_mul(1_000_000);
            let elapsed = watch.max(counted).min(most);
            ControlsClock { elapsed, full: elapsed >= most }
        }
        pub fn controls_order(items: Vec<ControlsPicture>, next: i64, talker: Option<String>) -> ControlsOrder {
            let mut next = next;
            let mut positions = HashMap::new();
            let talker = talker.filter(|id| items.iter().any(|p| !p.screen && p.id == *id));
            let ranks = items
                .into_iter()
                .map(|p| {
                    *positions.entry(p.key).or_insert_with(|| {
                        p.before.unwrap_or_else(|| {
                            next = next.saturating_add(1);
                            next
                        })
                    })
                })
                .collect();
            ControlsOrder { ranks, next, talker }
        }
        pub fn controls_float(
            room: Option<&str>,
            before: Option<&str>,
            closed: Option<String>,
            picture: bool,
            page: bool,
            seen: bool,
            pip: bool,
        ) -> ControlsFloat {
            let closed = closed.filter(|id| room == before || room == Some(id.as_str()));
            let show = room.is_some() && picture && !page && closed.as_deref() != room && seen && !pip;
            ControlsFloat { closed, show }
        }
        pub fn controls_reopen(room: Option<&str>, closed: Option<&str>, shown: bool, picture: bool) -> bool {
            !shown && room.is_some() && closed == room && picture
        }
        pub fn controls_tiles(items: Vec<ControlsView>, pin: Option<&str>) -> ControlsTiles {
            let main =
                items.iter().position(|p| Some(p.id.as_str()) == pin).or_else(|| items.iter().position(|p| p.screen && !p.me)).map(|i| i as u32);
            ControlsTiles { main, others: (0..items.len() as u32).filter(|i| Some(*i) != main).collect() }
        }
        pub fn controls_stream(video: bool, there: bool) -> bool {
            video && there
        }
        pub fn controls_offer(can_share: bool, discord_stage: Option<bool>) -> bool {
            can_share || discord_stage == Some(false)
        }
        pub fn controls_speakers(before: Vec<String>, levels: Vec<ControlsLevel>, threshold: f64) -> ControlsSpeakers {
            let levels_by_id: HashMap<_, _> = levels.iter().map(|l| (l.id.as_str(), l.level)).collect();
            let mut ids: Vec<String> = before
                .iter()
                .filter(|id| {
                    !matches!(
                        levels_by_id.get(id.as_str()).copied().unwrap_or(0.).partial_cmp(&threshold),
                        Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
                    )
                })
                .cloned()
                .collect();
            let mut held: HashSet<String> = ids.iter().cloned().collect();
            for l in levels {
                if l.level > threshold && held.insert(l.id.clone()) {
                    ids.push(l.id);
                }
            }
            ControlsSpeakers { changed: ids != before, ids }
        }
        pub fn controls_consent(agreed: bool, declined: bool, pictured: bool, video: bool) -> ControlsConsent {
            ControlsConsent { ask: !agreed && !declined, video: if agreed { pictured } else { video }, include: !agreed, exclude: !declined }
        }
        /// An answer may only authorize the exact audience and media that were shown.
        pub fn controls_same_request(destination: Option<&str>, current: Option<&str>, video: bool, now: bool) -> bool {
            destination == current && video == now
        }
        pub fn controls_recording(input: ControlsRecordingInput) -> ControlsRecording {
            let ControlsRecordingInput { space, iso, video, people, words, scribe, working, writable } = input;
            let date = iso.chars().take(16).collect::<String>().replace(':', ".");
            let label = if space.is_empty() { String::new() } else { format!("{space} ") };
            ControlsRecording {
                first: video,
                mixer: people > 0,
                read: words,
                transcribe: !words && scribe && !working,
                send: writable,
                send_words: words && writable,
                file: format!("Recording {label}{date}.mp4"),
            }
        }
        pub fn controls_banner(own: bool, others: bool, finishing: bool) -> bool {
            own || others || finishing
        }
        pub fn controls_closing(own: bool, finishing: bool) -> Option<i64> {
            (!own && !finishing).then_some(controls_timing().closing)
        }
        pub fn controls_unmute(locked: bool, muted: bool) -> bool {
            !(locked && muted)
        }
        pub fn controls_noise(browser: bool, mode: &str, available: bool) -> bool {
            if browser { matches!(mode, "off" | "webrtc") } else { mode != "deepfilter" || available }
        }
        pub fn controls_person(input: ControlsPersonInput) -> ControlsPerson {
            let ControlsPersonInput { me, present, username, state, pinnable, pinned, stage, manage, outranks, muted, may_mute, video, screen, camera } = input;
            ControlsPerson {
                gone: !me && !present,
                add: username && state != Some("yes"),
                pin: pinnable || pinned,
                move_to_stage: stage && manage && outranks,
                moderator_mute: muted && !may_mute,
                camera: video && !screen && camera,
            }
        }
    }
}

#[cfg(test)]
mod tests;
