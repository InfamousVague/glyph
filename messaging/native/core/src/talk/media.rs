//! A recording's words and the clock of the lossless side channel.
use super::changer::{self, ChangerConfig, ChangerFailure, ChangerForm, ChangerOption, ChangerPage, ChangerSaved, ChangerStart, ChangerState};
use crate::json::Json;
use crate::text::units;
use crate::{calls, json, names, wire};
use std::fmt::Write;

const CLIP: i64 = 1024 * 1024;
const BOARD_NAME: usize = 32;
const PADS: usize = 16;
const BURST: usize = 6;
const WINDOW: i64 = 10_000_000;
const ENDINGS: [&str; 7] = [".mp3", ".wav", ".ogg", ".m4a", ".aac", ".opus", ".flac"];

names! {
    pub enum BoardError { Denied, Full, Missing, Empty, Large, Format }
}
wire! {
    pub struct HeadsetSettings { pub every: i64, pub key: String }
    pub struct SongLookupLimits { pub within: i64, pub connect: i64, pub bytes: u32 }
    pub struct BoardLimits {
        pub clip: i64, pub name: u32, pub pads: u32, pub window: i64, pub burst: u32,
        pub shown: i64, pub locate: i64, pub open: i64, pub play: i64, pub endings: Vec<String>,
    }
    pub struct BoardPad { pub id: String, pub name: String, pub emoji: String }
    pub struct BoardSlot { pub at: u32, pub name: String, pub emoji: String }
    pub struct BoardLabel { pub name: String, pub emoji: String }
    pub struct BoardFile { pub error: Option<BoardError>, pub ending: String, pub name: String }
    pub struct BoardCurrent { pub play: bool, pub resolve: bool }
    pub struct BoardTick { pub started: bool, pub done: bool }
    pub struct SpokenTranscript { pub lines: Vec<SpokenLine>, pub summary: Option<String> }
    pub struct SpokenLine {
        pub who: String,
        pub start: i64,
        pub end: i64,
        pub text: String,
    }
    pub struct MusicHeader {
        pub at: i64,
        pub frames: u32,
        pub flac: bool,
    }
}

fn spoken(line: &Json) -> Option<SpokenLine> {
    Some(SpokenLine { who: line.get_text("who")?, text: line.get_text("text")?, start: line.get("start")?.int()?, end: line.get("end")?.int()? })
}

fn clock(ms: i64) -> String {
    let (s, m) = (ms / 1000, ms / 60_000);
    if m >= 60 { format!("{}:{:02}:{:02}", m / 60, m % 60, s % 60) } else { format!("{m}:{:02}", s % 60) }
}

fn subtitle(ms: i64) -> String {
    format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

pub(super) const DRIFT_MOST: i64 = 48_000 / 12;
pub(super) const DRIFT_NEAR: i64 = 48_000 / 50;

// The smoothed buffer level retains fractional frames at both thresholds.
pub(super) fn correction(direction: i32, offset: f64) -> i32 {
    if direction == 0 {
        if offset.abs() > DRIFT_MOST as f64 { offset.signum() as i32 } else { 0 }
    } else if offset * f64::from(direction) < DRIFT_NEAR as f64 {
        0
    } else {
        direction
    }
}

#[cfg(test)]
mod tests {
    use super::correction;

    #[test]
    fn fractional_buffer_offsets_keep_both_thresholds() {
        for sign in [-1, 1] {
            let scale = f64::from(sign);
            assert_eq!(correction(0, scale * 4000.0), 0);
            assert_eq!(correction(0, scale * 4000.01), sign);
            assert_eq!(correction(sign, scale * 960.0), sign);
            assert_eq!(correction(sign, scale * 959.99), 0);
        }
    }
}

calls! {
    now {
        pub fn headset_settings() -> HeadsetSettings { HeadsetSettings { every: 2000, key: "voice_headset_note_off".into() } }
        pub fn headset_saved(raw: &str, add: Option<&str>) -> Vec<String> {
            let mut seen = std::collections::HashSet::new();
            raw.split('\n').filter(|s| !s.is_empty()).chain(add).filter(|s| seen.insert(*s)).map(String::from).collect()
        }
        pub fn headset_dismiss(raw: &str, device: &str) -> String { headset_saved(raw, Some(device)).join("\n") }
        /// Decide before asking for the system microphone.
        pub fn headset_probe(headset: bool, saved: &str, device: &str, input: &str) -> bool {
            headset && input.is_empty() && !headset_saved(saved, None).iter().any(|it| it == device)
        }
        pub fn headset_offer(system_own: bool, bluetooth_own: bool) -> bool { !system_own && bluetooth_own }
        /// Play a private 16 kHz mono sample on the 48 kHz stereo device without changing its byte order.
        pub fn whisper_samples(pcm: &[u8]) -> Option<Vec<u8>> {
            let (samples, tail) = pcm.as_chunks::<2>();
            if !tail.is_empty() { return None; }
            let mut out = Vec::with_capacity(pcm.len() * 6);
            for sample in samples {
                for _ in 0..6 { out.extend_from_slice(sample); }
            }
            Some(out)
        }
        pub fn whisper_prompt(waiting: Option<i64>) -> bool { waiting.is_some_and(|n| n <= 48_000 / 3) }
        pub fn song_lookup_limits() -> SongLookupLimits { SongLookupLimits { within: 6000, connect: 5000, bytes: 64 * 1024 } }
        pub fn song_lookup_url(track: &str) -> Option<String> {
            super::music::is_track(track).then(|| format!("https://open.spotify.com/oembed?url=https%3A%2F%2Fopen.spotify.com%2Ftrack%2F{track}"))
        }
        pub fn changer_config() -> ChangerConfig { changer::config() }
        pub fn changer_option(data: &str, api: bool) -> Option<ChangerOption> {
            changer::option(&Json::read(data)?, api)
        }
        pub fn changer_saved(data: &str) -> Option<ChangerSaved> { changer::saved(data) }
        pub fn changer_page(data: &str, page: u32) -> Option<ChangerPage> { changer::page(data, page) }
        pub fn changer_form(id: &str, file: Option<&str>, clean: bool, micros: i64) -> ChangerForm {
            changer::form(id, file, clean, micros)
        }
        pub fn changer_failure(status: i64, body: &str) -> ChangerFailure { changer::failure(status, body) }
        /// An account change only invalidates a selection that disappeared.
        /// Retain its existing display metadata, even if the list was renamed.
        pub fn changer_retain(selected: Option<&str>, voices: Vec<&str>) -> bool {
            selected.is_some_and(|id| voices.contains(&id))
        }
        pub fn changer_key(value: &str) -> bool { units::length(value) <= 200 && !value.chars().any(crate::text::is_gap) }
        pub fn changer_state(key: bool, voice: bool, on: bool, paused: bool, live: bool, device: bool) -> ChangerState {
            let ready = key && voice;
            let active = on && ready && !paused;
            ChangerState { ready, active, call_ready: device || ready, live_active: live && (if device { on } else { active }) }
        }
        pub fn changer_start(on: bool, want: bool, device: bool, same: bool, effect: &str, previous: Option<&str>) -> Option<ChangerStart> {
            if want == on && (!want || same && (!device || previous == Some(effect))) { return None; }
            let phrases = want && !device;
            Some(ChangerStart {
                phrases, effect: (want && device).then(|| effect.to_owned()),
                interval: want.then_some(if phrases { 100 } else { 1000 }),
            })
        }
        pub fn changer_discard(count: u32) -> u32 { count.saturating_sub(3) }
        pub fn changer_delay(micros: i64, bytes: u32, rate: u32) -> i64 {
            micros.saturating_add(i64::from(bytes / 2) * 1000 / i64::from(rate.max(1)) * 1000)
        }
        pub fn changer_wave(pcm: &[u8], rate: u32) -> Vec<u8> { changer::wave(pcm, rate) }
        pub fn board_limits() -> BoardLimits {
            BoardLimits {
                clip: CLIP, name: BOARD_NAME as u32, pads: PADS as u32, window: WINDOW, burst: BURST as u32,
                shown: 4, locate: 4, open: 5, play: 10, endings: ENDINGS.into_iter().map(str::to_owned).collect(),
            }
        }
        pub fn board_label(name: &str, emoji: &str, size: i64) -> Option<BoardLabel> {
            let name = units::trim(name);
            if name.is_empty() || size > CLIP { return None; }
            let emoji = if !emoji.is_empty() && units::length(emoji) <= 16 { emoji } else { "🔊" };
            Some(BoardLabel { name: units::start(name, BOARD_NAME), emoji: emoji.into() })
        }
        pub fn board_slots(ids: Vec<String>) -> Vec<u32> {
            let mut seen = std::collections::HashSet::new();
            ids.into_iter().enumerate().filter_map(|(i, id)| seen.insert(id).then_some(i as u32)).take(PADS).collect()
        }
        /// The live manifest can change while the editor is open.
        pub fn board_edit(
            pads: Vec<BoardPad>, id: &str, remove: bool, name: Option<&str>, emoji: Option<&str>,
        ) -> Option<Vec<BoardSlot>> {
            let name = name.map(units::trim).filter(|s| !s.is_empty());
            let mut changed = false;
            let mut plan = Vec::new();
            for (at, pad) in pads.into_iter().enumerate() {
                let mut slot = BoardSlot { at: at as u32, name: pad.name, emoji: pad.emoji };
                if pad.id == id {
                    changed = true;
                    if remove { continue; }
                    if let Some(name) = name { slot.name = name.into(); }
                    if let Some(emoji) = emoji { slot.emoji = emoji.into(); }
                }
                plan.push(slot);
            }
            changed.then_some(plan)
        }
        pub fn board_upload(allowed: bool, count: u32) -> Option<BoardError> {
            if !allowed { Some(BoardError::Denied) }
            else if count as usize >= PADS { Some(BoardError::Full) }
            else { None }
        }
        pub fn board_file(path: &str, size: Option<i64>, name: &str) -> BoardFile {
            let ending = path.rfind('.').map_or_else(String::new, |i| path[i..].to_lowercase());
            let error = if size.is_none() { Some(BoardError::Missing) }
                else if size == Some(0) { Some(BoardError::Empty) }
                else if size.is_some_and(|s| s > CLIP) { Some(BoardError::Large) }
                else if !ENDINGS.contains(&ending.as_str()) { Some(BoardError::Format) }
                else { None };
            BoardFile { error, ending, name: units::trim(name).into() }
        }
        pub fn board_permit(recent: Vec<i64>, now: i64) -> Option<Vec<i64>> {
            let mut recent = recent;
            recent.retain(|at| now.saturating_sub(*at) <= WINDOW);
            if recent.len() >= BURST { return None; }
            recent.push(now);
            Some(recent)
        }
        pub fn board_audible(portable: bool, mine: bool, quiet: bool, deafened: bool) -> bool {
            !deafened && (!quiet || mine && !portable)
        }
        pub fn board_source(id: &str, member: bool, on: bool) -> Option<bool> {
            let portable = id.starts_with("pad:");
            (if portable { member } else { on }).then_some(portable)
        }
        pub fn board_current(quiet: bool, deafened: bool, same: bool, audition: bool) -> BoardCurrent {
            let play = !quiet && !deafened && same;
            BoardCurrent { play, resolve: play && !audition }
        }
        pub fn board_gain(volume: i64, playing: u32) -> Option<f64> {
            (volume > 0 && playing < 4).then_some(volume as f64 / 100.0)
        }
        pub fn board_tick(started: bool, playing: bool, error: bool, ended: bool) -> BoardTick {
            BoardTick { started: started || playing, done: error || ended || started && !playing }
        }
        pub fn spoken_line(data: &str) -> Option<SpokenLine> { spoken(&Json::read(data)?) }
        pub fn spoken_read(data: &str) -> Option<SpokenTranscript> {
            let doc = Json::read(data)?;
            let lines = doc.get("lines")?.list()?.iter().filter_map(spoken).collect();
            let summary = match doc.get("summary") {
                None | Some(Json::Null) => None,
                Some(value) => Some(value.text()?.into_owned()),
            };
            Some(SpokenTranscript { lines, summary })
        }
        pub fn spoken_save(doc: SpokenTranscript) -> String {
            let rows: Vec<_> = doc.lines.into_iter().map(|line| json!({
                "who": line.who, "start": line.start, "end": line.end, "text": line.text
            })).collect();
            json!({"lines":rows, "summary":doc.summary}).to_string()
        }
        pub fn spoken_summary(lines: Vec<SpokenLine>, supported: bool) -> Option<String> {
            (supported && !lines.is_empty()).then(|| {
                lines.into_iter().map(|line| format!("{}: {}", line.who, line.text)).collect::<Vec<_>>().join("\n")
            })
        }
        /// A stable sort preserves track order for simultaneous speech.
        pub fn spoken_order(tracks: Vec<Vec<SpokenLine>>) -> Vec<SpokenLine> {
            let mut lines:Vec<_>=tracks.into_iter().flatten().collect();
            lines.sort_by_key(|line|line.start);
            lines
        }
        pub fn spoken_time(ms: i64) -> String {clock(ms)}
        pub fn spoken_text(lines: Vec<SpokenLine>, summary: Option<&str>, subtitles: bool) -> String {
            let mut out=String::new();
            if !subtitles && let Some(summary)=summary { let _=writeln!(out,"{summary}"); }
            for (i,line) in lines.into_iter().enumerate() {
                if i!=0 || (!subtitles && summary.is_some()) {out.push('\n');}
                if subtitles {
                    let _=writeln!(out,"{}\n{} --> {}\n{}: {}",i+1,subtitle(line.start),subtitle(line.end),line.who,line.text);
                } else {
                    let _=write!(out,"[{}] {}: {}",clock(line.start),line.who,line.text);
                }
            }
            out
        }
        pub fn music_header(bytes: &[u8], most: u32) -> Option<MusicHeader> {
            let &[1,flags,a,b,c,d,e,f,g,h,i,j,..]=bytes else {return None};
            let frames=u32::from(u16::from_le_bytes([a,b]));
            let len=u16::from_le_bytes([i,j]) as usize;
            if flags>1 || !(16..=most).contains(&frames) || len==0 || bytes.len()!=12+len ||
                len>most as usize*4+64 || flags==0 && len!=frames as usize*4 {return None;}
            Some(MusicHeader{at:i64::from_le_bytes([c,d,e,f,g,h,0,0]),frames,flac:flags==1})
        }
    }
}

#[cfg(test)]
#[test]
fn recorded_board_limits() {
    let pad = board_label("  cheer ", "", 1_048_576).unwrap();
    assert_eq!((pad.name.as_str(), pad.emoji.as_str()), ("cheer", "🔊"));
    assert!(board_label("cheer", "", 1_048_577).is_none());
    assert_eq!(board_slots(vec!["a".into(), "a".into(), "b".into()]), [0, 2]);
    let burst = vec![0; 6];
    assert!(board_permit(burst.clone(), 10_000_000).is_none());
    assert_eq!(board_permit(burst, 10_000_001).unwrap(), [10_000_001]);
    assert!(board_audible(false, true, true, false));
    assert!(!board_audible(true, true, true, false));
    assert!(!board_audible(false, false, true, false));
}

#[cfg(test)]
#[test]
fn saved_transcript_skips_only_unreadable_rows() {
    let saved = r#"{"lines":[{},{"who":"Sam","start":-1,"end":20,"text":"yes"}],"summary":null}"#;
    let t = spoken_read(saved).unwrap();
    assert_eq!(t.lines.len(), 1);
    assert_eq!(spoken_summary(t.lines.clone(), true).as_deref(), Some("Sam: yes"));
    assert_eq!(spoken_read(&spoken_save(t.clone())), Some(t));
}

#[cfg(test)]
#[test]
fn editing_a_pad_reads_the_live_list() {
    let pads = vec![BoardPad { id: "new".into(), name: "Clap".into(), emoji: "a".into() }];
    assert!(board_edit(pads.clone(), "old", false, Some("missing"), None).is_none());
    let keep = board_edit(pads.clone(), "new", false, Some("   "), Some("")).unwrap();
    assert_eq!(keep[0].name, "Clap");
    assert!(keep[0].emoji.is_empty());
    assert!(board_edit(pads, "new", true, None, None).unwrap().is_empty());
    assert_eq!(board_upload(false, 16), Some(BoardError::Denied));
    assert_eq!(board_upload(true, 16), Some(BoardError::Full));
    assert_eq!(board_file("a.MP3", Some(1), "   ").ending, ".mp3");
    assert_eq!(board_file("a.jpg", Some(0), "").error, Some(BoardError::Empty));
}

#[test]
fn account_change_preserves_just_a_matching_voice_id() {
    assert!(!changer_retain(None, vec!["new"]));
    assert!(!changer_retain(Some("old"), vec![]));
    assert!(!changer_retain(Some("old"), vec!["Old"]));
    assert!(changer_retain(Some("old"), vec!["new", "old"]));
}

#[cfg(test)]
#[test]
fn released_audio_adapter_answers() {
    let tape: serde_json::Value = serde_json::from_str(include_str!("../../vectors/call_adapters_0166.json")).unwrap();
    assert_eq!(tape["samples"], serde_json::json!(whisper_samples(&[0, 255, 250, 10])));
    assert!(whisper_samples(&[1]).is_none());
    assert!(!whisper_prompt(None));
    assert_eq!(tape["wait"], serde_json::json!([15999, 16000, 16001].map(|n| whisper_prompt(Some(n)))));
    let mut offers = vec![];
    for headset in [false, true] {
        for saved in ["", "device"] {
            for input in ["", "mic"] {
                for own in [false, true] {
                    for bluetooth in [false, true] {
                        offers.push(headset_probe(headset, saved, "device", input) && headset_offer(own, bluetooth));
                    }
                }
            }
        }
    }
    assert_eq!(tape["offers"], serde_json::json!(offers));
    assert_eq!(tape["saved"], headset_dismiss("old\nold\n\nNew", "unit"));
    let limits = song_lookup_limits();
    assert_eq!(tape["limits"], serde_json::json!([headset_settings().every, limits.within, limits.connect, i64::from(limits.bytes)]));
    assert_eq!(tape["lookup"], song_lookup_url("0123456789abcdefghijAB").unwrap());
    assert!(song_lookup_url("nope").is_none());
}
