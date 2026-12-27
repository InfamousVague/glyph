//! Device plugins provide handles, capabilities and provider replies. Keep
//! choices about destinations, menu entries and message facts in the core.
use crate::linked::workspace::collections::workspace_quiet;
use crate::text::{translate::translation_find, units};
use crate::{calls, names, wire};

names! {
    pub enum RecordingEvent { Started, Stopped }
    pub enum RecordingChoice { Call, Video, Audio }
    pub enum ChangerSetup { Key, Voice, Paused, Active }
}

wire! {
    pub struct RecordingNotice {
        pub event: RecordingEvent,
        pub author: Option<String>,
        pub video: bool,
        pub seconds: Option<i64>,
        pub voices: Option<i64>,
    }
    pub struct RecordingTime {
        pub seconds: Option<i64>,
        pub minutes: i64,
        pub hours: i64,
    }
    pub struct PluginSpaceLocation {
        pub circle: Option<u32>,
        pub index: u32,
    }
    pub struct PluginWorkLimits {
        pub connect_seconds: u32,
        pub bytes: u32,
        pub suffix: u32,
    }
    pub struct PluginLanguageRow {
        pub tag: String,
        pub checked: bool,
    }
    pub struct PluginLanguagePage {
        pub show_default: bool,
        pub rows: Vec<PluginLanguageRow>,
    }
    pub struct PluginLanguageChange {
        pub selected: Vec<String>,
        pub on: bool,
        pub close: bool,
    }
    pub struct PluginReplyStrip {
        pub request: bool,
        pub check: bool,
        pub offer: bool,
        pub summarize: bool,
        pub show: bool,
    }
}

calls! {
    now {
        /// Reject a recording after its source space was removed from the
        /// approving circle, even when the destination itself is unchanged.
        pub fn plugin_record_source(seed: &str, blend: bool, spaces: Vec<&str>) -> bool {
            !blend && spaces.contains(&seed)
        }
        /// Circle files take precedence over device spaces. An absent seed
        /// is not a reason to open another room with a similar name.
        pub fn plugin_media_space(seed: &str, circles: Vec<Vec<&str>>, device: Vec<&str>) -> Option<PluginSpaceLocation> {
            let locate = |spaces: &[&str], circle| {
                spaces.iter().position(|s| *s == seed).map(|i| PluginSpaceLocation { circle, index: i as u32 })
            };
            circles.iter().enumerate().find_map(|(i, group)| locate(group, Some(i as u32)))
                .or_else(|| locate(&device, None))
        }
        pub fn plugin_record_choices(video: bool, header: bool) -> Vec<RecordingChoice> {
            use RecordingChoice::*;
            if !video { vec![Call] } else if header { vec![Video] } else { vec![Video, Audio] }
        }
        pub fn plugin_record_notice(
            kind: &str, author: Option<&str>, video: Option<&str>, seconds: Option<&str>, voices: Option<&str>
        ) -> Option<RecordingNotice> {
            let event = match kind {
                "started" => RecordingEvent::Started,
                "stopped" => RecordingEvent::Stopped,
                _ => return None,
            };
            let stopped = event == RecordingEvent::Stopped;
            Some(RecordingNotice {
                event, video: video == Some("1"),
                author: author.map(units::trim).filter(|s| !s.is_empty()).map(str::to_owned),
                seconds: seconds.filter(|_| stopped).and_then(units::integer),
                voices: voices.filter(|_| stopped).and_then(units::integer).filter(|n| *n > 0),
            })
        }
        pub fn plugin_record_time(seconds: i64) -> RecordingTime {
            if seconds < 60 {
                return RecordingTime { seconds: Some(seconds), hours: 0, minutes: 0 };
            }
            let minutes = ((seconds as f64) / 60.0).round() as i64;
            RecordingTime { seconds: None, minutes: minutes % 60, hours: minutes / 60 }
        }
        pub fn plugin_voice_header(voice: bool, in_call: bool) -> bool { voice && in_call }
        pub fn plugin_changer_setup(key: bool, selected: bool, paused: bool) -> ChangerSetup {
            use ChangerSetup::*;
            if !key { Key } else if !selected { Voice } else if paused { Paused } else { Active }
        }
        /// The host keeps token bytes in its own store.
        pub fn plugin_work_limits() -> PluginWorkLimits {
            PluginWorkLimits { connect_seconds: 15, bytes: 2 << 20, suffix: 4 }
        }
        /// Read saved channel lists only from tools which own a quiet switch.
        pub fn plugin_quiet_sources(features: Vec<Vec<&str>>) -> Vec<u32> {
            features.iter().enumerate().filter_map(|(i, row)| row.contains(&"quiet").then_some(i as u32)).collect()
        }
        pub fn plugin_space_quiet(handle: &str, choices: Vec<&str>) -> bool {
            workspace_quiet(choices).iter().any(|v| v == handle)
        }
        /// The device default supersedes one selected language, never a set
        /// of other languages the person knows.
        pub fn plugin_language_page(
            query: &str, default_row: bool, automatic: bool, many: bool, selected: Vec<&str>
        ) -> PluginLanguagePage {
            let rows = translation_find(query).into_iter().map(|tag| PluginLanguageRow {
                checked: (!automatic || many) && selected.contains(&tag.as_str()), tag,
            }).collect();
            PluginLanguagePage { show_default: default_row && units::trim(query).is_empty(), rows }
        }
        pub fn plugin_language_change(tag: String, many: bool, selected: Vec<String>) -> PluginLanguageChange {
            if !many { return PluginLanguageChange { selected: vec![tag], on: true, close: true }; }
            let mut next = selected;
            let on = !next.contains(&tag);
            if on { next.push(tag); } else { next.retain(|s| s != &tag); }
            PluginLanguageChange { selected: next, on, close: false }
        }
        pub fn plugin_reply_strip(
            recent: bool, catch_up: bool, status: Option<&str>, summary: bool, dismissed: bool, pending: bool
        ) -> PluginReplyStrip {
            let offer = catch_up && status == Some("available") && !summary;
            PluginReplyStrip {
                request: recent, check: catch_up && status.is_none(), offer,
                summarize: offer && !pending, show: summary && !dismissed,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn recording_and_caption_facts_match_device() {
        let cases: Value = serde_json::from_str(include_str!("../../vectors/plugin_tools_dart.json")).unwrap();
        for case in cases["time"].as_array().unwrap() {
            let time = plugin_record_time(case[0].as_i64().unwrap());
            let formatted = match (time.seconds, time.hours, time.minutes) {
                (Some(s), _, _) => format!("{s} s"),
                (_, 0, m) => format!("{m} min"),
                (_, h, 0) => format!("{h} h"),
                (_, h, m) => format!("{h} h {m} min"),
            };
            assert_eq!(case[1], formatted);
        }
        for case in cases["cards"].as_array().unwrap() {
            let n = case[2].as_str();
            let note = plugin_record_notice("stopped", case[0].as_str(), case[3].as_str(), n, n).unwrap();
            let by = if case[1].as_bool().unwrap() { "You" } else { note.author.as_deref().unwrap_or("Someone") };
            assert_eq!(case[4], json!([by, note.seconds, note.voices, note.video]));
        }
        assert!(plugin_record_notice("other", None, None, None, None).is_none());
        assert_eq!(plugin_record_notice("started", None, Some("1"), Some("1"), None).unwrap().seconds, None);
        use crate::text::translate::{TranslationNote, translation_view};
        for case in cases["captions"].as_array().unwrap() {
            let reply = translation_view("hello", case[0].as_str().unwrap(), case[1].as_str(), false);
            let words = reply.filter(|v| v.note == TranslationNote::Done).map(|v| v.words);
            assert_eq!(case[2], json!(words));
        }
    }

    #[test]
    fn saved_spaces_and_call_choices() {
        assert!(!plugin_record_source("a", true, vec!["a"]));
        assert!(!plugin_record_source("old", false, vec!["a"]));
        assert!(plugin_record_source("a", false, vec!["a"]));
        let place = plugin_media_space("a", vec![vec!["b"], vec!["a"]], vec!["a"]).unwrap();
        assert_eq!((place.circle, place.index), (Some(1), 0));
        assert_eq!(plugin_media_space("a", vec![], vec!["b", "a"]).unwrap().index, 1);
        assert!(plugin_media_space("old", vec![], vec!["b"]).is_none());
        assert_eq!(plugin_record_choices(true, false), [RecordingChoice::Video, RecordingChoice::Audio]);
        assert_eq!(plugin_record_choices(true, true), [RecordingChoice::Video]);
        assert_eq!(plugin_record_choices(false, false), [RecordingChoice::Call]);
        assert_eq!(plugin_quiet_sources(vec![vec!["pins"], vec!["quiet", "notes"]]), [1]);
        assert!(!plugin_space_quiet("missing", vec!["[]"]));
        let cases: Value = serde_json::from_str(include_str!("../../vectors/plugin_tools_dart.json")).unwrap();
        for case in cases["slots"].as_array().unwrap() {
            let mask = case[0].as_u64().unwrap();
            let bit = |n: u64| mask & n != 0;
            assert_eq!(case[1], plugin_voice_header(bit(1), bit(2)));
            assert_eq!(case[2], plugin_changer_setup(true, bit(8), bit(4)) == ChangerSetup::Active);
            assert_eq!(case[3], plugin_reply_strip(false, bit(16), bit(2).then_some("available"), bit(4), false, false).offer);
        }
    }

    #[test]
    fn picker_and_summary_transitions() {
        let pick = plugin_language_change("fr".into(), true, vec!["es".into(), "fr".into()]);
        assert!(!pick.close && !pick.on);
        assert_eq!(pick.selected, ["es"]);
        let single = plugin_language_change("fr".into(), false, pick.selected);
        assert!(single.on && single.close);
        let auto = plugin_language_page("  ", true, true, false, vec!["fr"]);
        assert!(auto.show_default && !auto.rows.iter().any(|row| row.checked));
        let known = plugin_language_page("fr", true, true, true, vec!["fr"]);
        assert!(!known.show_default && known.rows.iter().any(|row| row.checked && row.tag == "fr"));
        let pending = plugin_reply_strip(true, true, Some("available"), false, false, true);
        assert!(pending.request && pending.offer && !pending.summarize);
        let closed = plugin_reply_strip(false, true, Some("available"), true, true, false);
        assert!(!closed.show && !closed.offer);
    }
}
