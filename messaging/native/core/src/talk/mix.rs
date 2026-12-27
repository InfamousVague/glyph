//! A recording's mix changes at sample positions. The individual voice tracks stay as recorded.
use crate::recording::GainPoint;
use std::collections::{BTreeSet, HashMap};

#[derive(Default)]
struct Mix {
    faders: HashMap<String, f64>,
    muted: BTreeSet<String>,
    solo: BTreeSet<String>,
    points: HashMap<String, Vec<GainPoint>>,
    revision: u64,
}

enum Control {
    Fader(f64),
    Mute(bool),
    Solo(bool),
}

fn set(group: &mut BTreeSet<String>, who: &str, on: bool) -> bool {
    if on { group.insert(who.into()) } else { group.remove(who) }
}

impl Mix {
    fn fader(&self, who: &str) -> f64 {
        self.faders.get(who).copied().unwrap_or(1.0)
    }

    fn gain(&self, who: &str) -> f64 {
        if self.muted.contains(who) || (!self.solo.is_empty() && !self.solo.contains(who)) {
            return 0.0;
        }
        self.fader(who)
    }

    fn at(&self, who: &str, sample: i64) -> f64 {
        let Some(points) = self.points.get(who) else { return 1.0 };
        let end = points.partition_point(|p| p.sample <= sample);
        points[..end].last().map_or(1.0, |p| p.gain)
    }

    fn clear(&mut self) {
        *self = Self { revision: self.revision.wrapping_add(1), ..Self::default() };
    }

    fn change(&mut self, who: &str, control: Control, sample: i64, among: &[&str]) {
        let mut voices = BTreeSet::from([who]);
        if matches!(control, Control::Solo(_)) {
            voices.extend(among.iter().copied());
        }
        let before: Vec<_> = voices.into_iter().map(|name| (name, self.gain(name))).collect();
        let changed = match control {
            Control::Mute(on) => set(&mut self.muted, who, on),
            Control::Solo(on) => set(&mut self.solo, who, on),
            Control::Fader(value) => {
                let gain = if value.is_nan() { 2.0 } else { value.clamp(0.0, 2.0) };
                if gain == self.fader(who) {
                    return;
                }
                if gain == 1.0 {
                    self.faders.remove(who);
                } else {
                    self.faders.insert(who.into(), gain);
                }
                true
            }
        };
        if !changed {
            return;
        }
        let sample = sample.max(0);
        for (name, was) in before {
            let gain = self.gain(name);
            if gain == was {
                continue;
            }
            let points = self.points.entry(name.into()).or_default();
            match points.last_mut() {
                Some(last) if last.sample >= sample => last.gain = gain,
                _ => points.push(GainPoint { sample, gain }),
            }
        }
        self.revision = self.revision.wrapping_add(1);
    }
}

/// Correct a one-frame clock difference at the smallest step across both channels. Ties take the first pair.
fn drift(samples: &[i16], more: bool) -> Vec<i16> {
    let frames = samples.len() / 2;
    if frames < 4 {
        return samples.to_vec();
    }
    let samples = &samples[..frames * 2];
    let span = if more { 1 } else { 2 };
    let before = (0..frames - span)
        .min_by_key(|&i| {
            let step = |channel: usize| {
                let at = 2 * i + channel;
                u32::from(samples[at].abs_diff(samples[at + 2 * span]))
            };
            step(0) + step(1)
        })
        .unwrap();
    let split = 2 * (before + 1);
    let mut out = Vec::with_capacity(samples.len() + 2);
    out.extend_from_slice(&samples[..split]);
    if more {
        for i in split..split + 2 {
            out.push(((i32::from(samples[i - 2]) + i32::from(samples[i])) / 2) as i16);
        }
        out.extend_from_slice(&samples[split..]);
    } else {
        out.extend_from_slice(&samples[split + 2..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;

    #[test]
    fn mix_and_clock_steps() {
        let cases = Json::read(include_str!("../../vectors/call_media_v1.json")).unwrap();
        let mut mix = Mix::default();
        for row in cases.get("mix").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let control = match r[0].str().unwrap() {
                "fader" => Control::Fader(r[2].real().unwrap()),
                "mute" => Control::Mute(r[2].bool().unwrap()),
                "solo" => Control::Solo(r[2].bool().unwrap()),
                _ => panic!("unknown control"),
            };
            mix.change(r[1].str().unwrap(), control, r[3].int().unwrap(), &["a", "b"]);
            assert_eq!(mix.revision as i64, r[4].int().unwrap());
            assert_eq!(mix.gain("a"), r[5].real().unwrap());
            assert_eq!(mix.gain("b"), r[6].real().unwrap());
        }
        for name in ["a", "b"] {
            let expected = cases.get("points").unwrap().get(name).unwrap().list().unwrap();
            assert_eq!(mix.points[name].len(), expected.len());
            for (point, row) in mix.points[name].iter().zip(expected) {
                let r = row.list().unwrap();
                assert_eq!(point.sample, r[0].int().unwrap());
                assert_eq!(point.gain, r[1].real().unwrap());
            }
        }
        assert_eq!(mix.at("a", 19), 0.0);
        assert_eq!(mix.at("a", 20), 1.25);
        mix.clear();
        assert_eq!(mix.gain("a"), 1.0);
        assert!(mix.points.is_empty());
        for row in cases.get("drift").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let samples = |i: usize| r[i].list().unwrap().iter().map(|v| v.int().unwrap() as i16).collect::<Vec<_>>();
            assert_eq!(drift(&samples(0), false), samples(1));
            assert_eq!(drift(&samples(0), true), samples(2));
        }
    }
}

use crate::{calls, names, wire};

names! {
    pub enum RecordingAdmission { Missing, Unsupported, Busy, Audio, Video }
}

wire! {
    pub struct RecordingWatch { pub stop: bool, pub release: bool }
    pub struct RecordingTransport { pub ready: bool, pub play: bool, pub rewind: bool, pub pause: bool, pub follow: bool }
    pub struct RecordingPermission { pub id: String, pub yes: bool, pub no: bool, pub share: bool }
    pub struct RecordingPermit { pub people: Vec<String>, pub allowed: bool }
    pub struct RecordingAttached { pub detach: bool, pub clear: bool, pub retry: Option<i64> }
    pub struct RecordingTap { pub name: bool, pub add: bool, pub remove: bool }
    pub struct RecordingClock { pub sample: i64, pub tick: u32, pub adjust: Vec<u32>, pub stop: bool }
    pub struct RecordingSeek { pub sample: i64, pub micros: i64 }
    pub struct RecordingCache { pub build: bool, pub keep: bool, pub temporary: String, pub discard: Vec<String> }
    pub struct RecordingStorage { pub header: u32, pub rate: i64, pub endings: Vec<String> }
    pub struct RecordingInput { pub id: String, pub samples: i64 }
    pub struct RecordingTracks { pub keys: Vec<String>, pub seconds: i64 }
    pub struct RecordingTiming { pub meter: i64, pub follow: i64 }
    pub struct RecordingFile { pub stem: String, pub people: Vec<String> }
    pub struct RecordingStream { pub kind: String, pub name: String }
    /// A mixer snapshot is owned by its recording. Independent previews never share state.
    pub struct RecordingVoice {
        pub key: String,
        pub fader: f64,
        pub muted: bool,
        pub solo: bool,
        pub gain: f64,
        pub points: Vec<GainPoint>,
    }
    pub struct RecordingControls {
        pub voices: Vec<RecordingVoice>,
        pub revision: i64,
    }
}

impl Mix {
    fn restore(state: RecordingControls) -> Self {
        let mut mix = Self { revision: state.revision as u64, ..Default::default() };
        for voice in state.voices {
            if voice.muted {
                mix.muted.insert(voice.key.clone());
            }
            if voice.solo {
                mix.solo.insert(voice.key.clone());
            }
            if voice.fader != 1.0 {
                mix.faders.insert(voice.key.clone(), voice.fader);
            }
            mix.points.insert(voice.key, voice.points);
        }
        mix
    }

    fn controls(mut self) -> RecordingControls {
        let keys: BTreeSet<String> = self.faders.keys().chain(&self.muted).chain(&self.solo).chain(self.points.keys()).cloned().collect();
        let voices = keys
            .into_iter()
            .map(|key| RecordingVoice {
                fader: self.fader(&key),
                muted: self.muted.contains(&key),
                solo: self.solo.contains(&key),
                gain: self.gain(&key),
                points: self.points.remove(&key).unwrap_or_default(),
                key,
            })
            .collect();
        RecordingControls { voices, revision: self.revision as i64 }
    }
}

const RATE: i64 = 48_000;
const HEADER: u32 = 44;
// The raw file marks an interrupted copy. It must go last, after any partial output.
const REMNANTS: [&str; 4] = [".pcm", ".part.wav", ".part.wav.pcm", ".raw"];
const RETRY: i64 = 1000;

fn sample_at(micros: i64) -> i64 {
    (i128::from(micros) * i128::from(RATE) / 1_000_000) as i64
}

calls! {
    now {
        pub fn recording_begin(call: bool, supported: bool, active: bool, finishing: bool, video: bool, camera: bool) -> RecordingAdmission {
            use RecordingAdmission::*;
            if !call { Missing }
            else if !supported { Unsupported }
            else if active || finishing { Busy }
            else if video && camera { Video }
            else { Audio }
        }
        /// A departed session ends the take. Never clear the announcement
        /// of a subsequent recording while the previous take is closing.
        pub fn recording_watch(current: bool, joined: bool, id: &str, announced: Option<&str>) -> RecordingWatch {
            RecordingWatch { stop: !current || !joined, release: announced == Some(id) }
        }
        pub fn recording_transport(opening: bool, failed: bool, playing: bool, position: i64, length: i64, players: bool) -> RecordingTransport {
            let ready = !opening && !failed;
            let play = ready && !playing;
            RecordingTransport { ready, play, rewind: play && position >= length, pause: playing, follow: players && playing }
        }
        pub fn recording_timing() -> RecordingTiming {
            RecordingTiming { meter: 50, follow: 40 }
        }
        /// Permission is withdrawn for the rest of the recording if someone
        /// who was heard takes it back, even if they later join again.
        pub fn recording_permit(people: Vec<String>, members: Vec<RecordingPermission>) -> RecordingPermit {
            let mut people = people;
            let mut allowed = true;
            for m in members {
                let known = people.contains(&m.id);
                if m.yes && !m.no {
                    if !known { people.push(m.id); }
                    allowed &= m.share;
                } else if known {
                    allowed = false;
                }
            }
            RecordingPermit { people, allowed }
        }
        pub fn recording_tap(yes: bool, no: bool, tapped: bool, previous: Option<&str>, mark: Option<&str>) -> RecordingTap {
            let name = yes && !no;
            let add = name && mark.is_some() && (!tapped || previous != mark);
            RecordingTap { name, add, remove: !name && tapped }
        }
        /// A missing native track is transient. An error opening one
        /// detaches it, and an older missing response cannot clear a replacement.
        pub fn recording_attached(result: Option<bool>, same: bool, failed: bool) -> RecordingAttached {
            let missing = !failed && result == Some(false);
            RecordingAttached { detach: failed, clear: failed || missing && same, retry: missing.then_some(RETRY) }
        }
        pub fn recording_picture(missing: bool, active: bool, current: bool) -> Option<i64> {
            (missing && active && current).then_some(RETRY)
        }
        pub fn recording_gone(tapped: Vec<String>, present: Vec<String>) -> Vec<String> {
            tapped.into_iter().filter(|id| !present.contains(id)).collect()
        }
        pub fn recording_people(names: Vec<String>, tapped: Vec<String>) -> Vec<String> {
            names.into_iter().filter(|id| id == "me" || tapped.contains(id)).collect()
        }
        pub fn recording_tracks(keys: Vec<String>, counts: Vec<RecordingInput>) -> RecordingTracks {
            let maximum = counts.iter().map(|c| c.samples).max().unwrap_or(0).max(0);
            let seconds = (maximum as f64 / RATE as f64).round() as i64;
            let keys = keys.into_iter().filter(|k| counts.iter().any(|c| &c.id == k && c.samples > 0)).collect();
            RecordingTracks { keys, seconds }
        }
        pub fn recording_id(micros: i64) -> String { format!("rec{micros:x}") }
        pub fn recording_key(id: &str) -> String {
            // Dart's original regex matched individual UTF-16 code units.
            id.encode_utf16().map(|unit| match u8::try_from(unit) {
                Ok(c) if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_') => c as char,
                _ => '_',
            }).collect()
        }
        pub fn recording_name(name: &str, parts: bool) -> bool {
            let ext = if parts { ".parts" } else { ".mp4" };
            let lowered;
            let name = if parts { name } else { lowered = name.to_ascii_lowercase(); &lowered };
            name.strip_prefix("rec").and_then(|n| n.strip_suffix(ext))
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        }
        pub fn recording_file(path: &str, tracks: Vec<RecordingStream>) -> Option<RecordingFile> {
            if tracks.len() < 2 || tracks[0].name != "Everyone" || tracks.iter().any(|t| t.kind != "soun") { return None; }
            let name = path.rsplit(['/', '\\']).next()?;
            let stem = if name.to_ascii_lowercase().ends_with(".mp4") { &name[..name.len()-4] } else { name };
            Some(RecordingFile { stem: stem.into(), people: tracks.into_iter().skip(1).map(|t| t.name).collect() })
        }
        pub fn recording_sample(micros: i64) -> i64 { sample_at(micros) }
        pub fn recording_seek(length: i64, second: f64) -> RecordingSeek {
            let end = length.max(0) as f64 / RATE as f64;
            let sample = (second.min(end).max(0.0) * RATE as f64).round() as i64;
            RecordingSeek { sample, micros: (i128::from(sample) * 1_000_000 / i128::from(RATE)) as i64 }
        }
        pub fn recording_clock(tick: u32, length: i64, lead: i64, playing: bool, others: Vec<i64>) -> RecordingClock {
            let tick = (tick % 25 + 1) % 25;
            let sample = sample_at(lead).min(length);
            let mut adjust = Vec::new();
            if tick == 0 {
                for (i, at) in others.into_iter().enumerate() {
                    if at.abs_diff(lead) > 50_000 { adjust.push(i as u32); }
                }
            }
            RecordingClock { sample, tick, adjust, stop: sample >= length.saturating_sub(RATE / 50) && !playing }
        }
        pub fn recording_storage() -> RecordingStorage {
            let endings = [".wav"].into_iter().chain(REMNANTS).map(String::from).collect();
            RecordingStorage { header: HEADER, rate: RATE, endings }
        }
        pub fn recording_abandoned(paths: Vec<&str>, active: Vec<&str>) -> Vec<u32> {
            paths.iter().enumerate().filter_map(|(i, path)| {
                let name = path.rsplit(['/', '\\']).next()?;
                (name.starts_with("save-") && !active.contains(&name)).then_some(i as u32)
            }).collect()
        }
        pub fn recording_data_size(header: &[u8]) -> Option<u32> {
            Some(u32::from_le_bytes(header.get(40..44)?.try_into().ok()?))
        }
        pub fn recording_samples(lengths: Vec<i64>) -> i64 {
            lengths.into_iter().map(|len| len.saturating_sub(i64::from(HEADER)) / 2).fold(0, i64::max)
        }
        /// A .raw left behind means the previous copy never completed.
        pub fn recording_cache(cut: bool, fresh: bool, length: i64, data: i64, pcm: i64) -> RecordingCache {
            let size = length.saturating_sub(i64::from(HEADER));
            let keep = !cut && fresh && size > 0 && data == (size & 0xffff_ffff);
            RecordingCache {
                build: !cut && pcm > 0 && !(keep && size == pcm), keep,
                temporary: ".part.wav".into(), discard: REMNANTS.into_iter().map(String::from).collect(),
            }
        }
        /// Effective gain automation, including every voice affected by a solo.
        pub fn recording_change(state: RecordingControls, key: &str, control: &str, value: f64, sample: i64, among: Vec<&str>) -> RecordingControls {
            let mut mix=Mix::restore(state);
            let change=match control {
                "mute"=>Control::Mute(value!=0.0),
                "solo"=>Control::Solo(value!=0.0),
                "clear"=>{mix.clear();return mix.controls();},
                _=>Control::Fader(value),
            };
            mix.change(key,change,sample,&among);
            mix.controls()
        }
        pub fn recording_gain(points: Vec<GainPoint>, sample: i64) -> f64 {
            let mut mix=Mix::default();
            mix.points.insert(String::new(),points);
            mix.at("",sample)
        }
        /// One frame of stereo drift, at the smallest possible discontinuity.
        pub fn music_drift(samples: Vec<i16>, more: bool) -> Vec<i16> {
            drift(&samples,more)
        }
    }
}

// Hand-recorded at 48 kHz from _Taking.checkConsent, _follow and RecordingPlayback.
#[cfg(test)]
#[test]
fn recording_recovery_order() {
    use serde_json::{Value, json};
    let tape: Value = serde_json::from_str(include_str!("../../vectors/recording_cleanup_0166.json")).unwrap();
    let paths = vec!["a/save-prev", r"a\save-new", "a/else", "a/other-save-q", r"C:\save-x"];
    assert_eq!(tape["saves"], json!(recording_abandoned(paths, vec!["save-new"])));
    for row in tape["rows"].as_array().unwrap() {
        let pcm = row[3].as_i64().unwrap();
        let mut plan = recording_cache(row[0].as_bool().unwrap(), true, row[1].as_i64().unwrap(), row[2].as_i64().unwrap(), pcm);
        let mut events = Vec::<String>::new();
        if plan.build {
            events.extend(["build".into(), plan.temporary]);
            if !row[4].as_bool().unwrap() {
                assert_eq!(row[5], json!(events));
                continue;
            }
            plan = recording_cache(false, true, pcm + 44, pcm, pcm);
        }
        if !plan.keep {
            events.push(".wav".into());
        }
        events.extend(plan.discard);
        assert_eq!(row[5], json!(events));
    }
    assert_eq!(recording_data_size(&[0; 43]), None);
    let mut bytes = [0u8; 44];
    bytes[41] = 1;
    assert_eq!(recording_data_size(&bytes), Some(256));
    assert_eq!(recording_samples(vec![40, 50, 45]), 3);
}

#[cfg(test)]
#[test]
fn recording_device_decisions() {
    let mut listener = RecordingPermission { id: "a".into(), yes: true, no: false, share: true };
    let choice = recording_permit(vec![], vec![listener.clone()]);
    assert!(choice.allowed);
    assert_eq!(choice.people, ["a"]);
    listener.no = true;
    assert!(!recording_permit(choice.people, vec![listener]).allowed);
    assert!(!recording_tap(true, false, true, Some("1"), Some("1")).add);
    assert!(recording_tap(true, false, true, Some("1"), Some("2")).add);
    assert!(recording_tap(true, true, true, Some("1"), None).remove);
    assert!(recording_name("recF2.MP4", false));
    assert!(!recording_name("recF2.parts", true));
    assert_eq!(recording_key("a.b/🥳"), "a_b___");
    assert_eq!(recording_clock(24, 96000, 1_000_000, true, vec![950_000, 949_999]).adjust, [1]);
    assert!(!recording_clock(0, 48_000, 979_999, false, vec![]).stop);
    assert!(recording_clock(0, 48_000, 980_000, false, vec![]).stop);
    assert_eq!(recording_seek(48_000, 0.125).micros, 125_000);
    assert!(!recording_cache(true, true, 45, 1, 1).keep);
    assert!(recording_cache(false, true, 45, 1, 2).build);
    assert!(recording_cache(false, true, 45, 1, 1).keep);
}

#[cfg(test)]
#[test]
fn unavailable_tracks_retry_without_detaching_replacements() {
    let late = recording_attached(Some(false), false, false);
    assert_eq!(late.retry, Some(1000));
    assert!(!late.detach && !late.clear);
    let same = recording_attached(Some(false), true, false);
    assert!(same.clear && !same.detach);
    assert_eq!(same.retry, Some(1000));
    let error = recording_attached(None, true, true);
    assert!(error.clear && error.detach && error.retry.is_none());
    let no_reply = recording_attached(None, true, false);
    assert!(!no_reply.clear && !no_reply.detach && no_reply.retry.is_none());
}

#[test]
fn recording_admission_and_departure() {
    use RecordingAdmission::*;
    assert_eq!(recording_begin(false, false, true, true, true, true), Missing);
    assert_eq!(recording_begin(true, false, true, true, true, true), Unsupported);
    assert_eq!(recording_begin(true, true, false, true, true, true), Busy);
    assert_eq!(recording_begin(true, true, true, false, true, true), Busy);
    assert_eq!(recording_begin(true, true, false, false, true, false), Audio);
    assert_eq!(recording_begin(true, true, false, false, false, true), Audio);
    assert_eq!(recording_begin(true, true, false, false, true, true), Video);
    let other = recording_watch(false, true, "old", Some("new"));
    assert!(other.stop && !other.release);
    let gone = recording_watch(true, false, "old", Some("old"));
    assert!(gone.stop && gone.release);
    assert!(!recording_watch(true, true, "old", None).stop);
}

#[test]
fn transport_waits_for_open_and_rewinds_only_at_the_end() {
    assert!(!recording_transport(true, false, false, 0, 0, false).play);
    assert!(!recording_transport(false, true, false, 0, 0, false).ready);
    let paused = recording_transport(false, false, false, 9, 10, true);
    assert!(paused.play && !paused.rewind && !paused.follow);
    assert!(recording_transport(false, false, false, 10, 10, true).rewind);
    assert!(recording_transport(false, false, false, 0, 0, false).rewind);
    let active = recording_transport(false, true, true, 10, 10, true);
    assert!(active.pause && active.follow && !active.play && !active.rewind);
}
