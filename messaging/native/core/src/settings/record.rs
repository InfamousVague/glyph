//! The app's record and the two small files that may go with it. A paired computer
//! has a flat map instead, with the revision among the choices.
use crate::json::{Json, Map};
use crate::running::Kept;
use crate::text::units;
use crate::{calls, wire};

const REVISION: &str = "__uplink_activity_base_v1";
const CURSOR: &str = "hub_room_at|";

wire! {
    /// A record as read. Apply the two patches over the base, in order.
    pub struct SettingsFile {
        pub prefs: Vec<Kept>,
        pub buddies: String,
        pub revision: Option<String>,
        pub within: bool,
        pub ours: bool,
        pub marks: Option<Vec<Kept>>,
        pub activity: Option<Vec<Kept>>,
        /// Original escaped strings that could not be represented as UTF-8.
        pub halves: Vec<Kept>,
    }
    /// A damaged base must be preserved before opening with defaults. A bad
    /// activity patch instead leaves its valid base untouched and stops opening.
    pub struct DesktopSettings {
        pub damaged: bool,
        pub record: Option<SettingsFile>,
        pub size: i64,
    }
    /// A choice that differs between the base, the last successful write and now.
    pub struct SettingsDelta {
        pub name: String,
        pub base: Option<String>,
        pub kept: Option<String>,
        pub now: Option<String>,
    }
    /// The files to replace in order. A missing file is to be left alone.
    pub struct SettingsPatches {
        pub marks: Option<String>,
        pub activity: Option<String>,
    }
}

calls! {
    now {
        /// A sibling outside the ordinary write targets. The host reserves a
        /// new name if the clock has returned to a time used before.
        pub fn settings_unreadable_name(path: &str, millis: i64) -> String {
            format!("{path}.unreadable-{millis}")
        }
        /// Where a choice may be kept beside the record, or empty for the record alone.
        pub fn settings_place(name: &str) -> String {
            place(name).into()
        }

        /// How long a computer may gather changes before writing this one.
        pub fn settings_delay(name: &str) -> i64 {
            if matches!(name, "relay_host_activity" | "analytics_queue") || name.starts_with(CURSOR) { 1500 } else { 200 }
        }

        /// A marks file over one quarter of the record is folded back into it.
        pub fn settings_too_long(marks: i64, record: i64) -> bool {
            marks.saturating_mul(4) > record
        }
    }

    aside {
        /// Only called for bytes that were read successfully. Like the Dart
        /// UTF-8 decoder, accept a single leading byte order mark.
        pub fn desktop_settings(bytes: &[u8], marks: Option<&str>, activity: Option<&str>) -> DesktopSettings {
            let text = std::str::from_utf8(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).ok();
            let Some((text, Json::Map(base))) = text.and_then(|s| Some((s, Json::read(s)?))) else {
                return DesktopSettings { damaged: true, record: None, size: 0 };
            };
            let record = from_map(base, true, marks, activity);
            DesktopSettings { damaged: false, record, size: units::length(text) as i64 }
        }
        /// None where the record makes no sense. A failed read is never passed as an empty record.
        pub fn settings_file(text: &str, paired: bool, marks: Option<&str>, activity: Option<&str>) -> Option<SettingsFile> {
            read(text, paired, marks, activity)
        }

        /// The files beside the record that changed, with all they have to say over it.
        /// None means to write the whole record. Give the differences in the order of today's choices.
        pub fn settings_beside(revision: &str, differences: Vec<SettingsDelta>) -> Option<SettingsPatches> {
            beside(revision, differences)
        }

        /// A folder writes UTF-8 directly so the screen never encodes a large record.
        pub fn settings_encode(prefs: Vec<Kept>, buddies: Option<&str>, revision: Option<&str>, halves: Vec<Kept>) -> Vec<u8> {
            settings_compose(prefs, buddies, revision, halves).into_bytes()
        }

        /// In the order older versions read. A paired computer has no friends in this file.
        pub fn settings_compose(prefs: Vec<Kept>, buddies: Option<&str>, revision: Option<&str>, halves: Vec<Kept>) -> String {
            let mut prefs = Map(prefs.into_iter().map(|item| (item.name, Json::Text(item.value))).collect());
            for one in halves {
                if let Some(raw @ Json::Halves(_)) = Json::read(&one.value)
                    && let Some(value) = prefs.get(&one.name).and_then(Json::str)
                    && raw.text().as_deref() == Some(value)
                {
                    prefs.set(&one.name, raw);
                }
            }
            let record = if let Some(friends) = buddies {
                let mut record = Map(vec![("prefs".into(), Json::Map(prefs)), ("buddies".into(), friends.into())]);
                if let Some(rev) = revision { record.set("rev", rev); }
                record.set("history", 1_i64);
                record.set("core", 1_i64);
                record
            } else {
                if let Some(rev) = revision { prefs.set(REVISION, rev); }
                prefs
            };
            Json::Map(record).to_string()
        }
    }
}

fn place(name: &str) -> &'static str {
    if matches!(
        name,
        "voice_read"
            | "voice_seen"
            | "read_out"
            | "friends_in"
            | "since_last"
            | "since_by"
            | "since_asks"
            | "since_done"
            | "fs_passed"
            | "relay_host_activity"
            | "analytics_queue"
    ) || name.starts_with(CURSOR)
        || name.strip_prefix("hangout_").and_then(|rest| rest.strip_suffix("_v")).is_some_and(|room| {
            let (room, suffix) = room.split_once(':').map_or((room, None), |(id, suffix)| (id, Some(suffix)));
            !room.is_empty() && matches!(suffix, None | Some("vs" | "r" | "rs" | "n" | "cx" | "t"))
        })
    {
        return "marks";
    }
    // A paired computer refuses any other name in this file.
    if name == "fs_seen"
        || ["seen_env_", "map_summaries_", "tldr_summaries_", "tldr_week_", "summary_outbox_", "summary_inbox_"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
        || name.strip_prefix("summary_").is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
    {
        return "activity";
    }
    ""
}

fn went_back(name: &str, was: Option<&str>, now: &str) -> bool {
    let Some(was) = was.filter(|value| !value.is_empty() && *value != now) else { return false };
    if name == "since_last" || name.starts_with(CURSOR) {
        let number = |s: &str| units::trim(s).parse::<i64>().unwrap_or_default();
        return number(now) < number(was);
    }
    if name != "friends_in" {
        return false;
    }
    // Newest last. The surviving suffix must still be there, in order.
    let first = now.split(',').next().unwrap_or_default();
    if first.is_empty() {
        return true;
    }
    let Some(at) = format!(",{was},").find(&format!(",{first},")) else { return true };
    !format!("{now},").starts_with(&format!("{},", &was[at..]))
}

fn beside(revision: &str, differences: Vec<SettingsDelta>) -> Option<SettingsPatches> {
    let (mut moved, mut files) = ([false; 2], [Map::default(), Map::default()]);
    for item in differences {
        let now = item.now?;
        let stands = item.kept.as_ref() == Some(&now);
        let same = item.base.as_ref() == Some(&now);
        if stands && same {
            continue;
        }
        let i = match place(&item.name) {
            "marks" => 0,
            "activity" => 1,
            _ => return None,
        };
        if went_back(&item.name, item.base.as_deref(), &now) {
            return None;
        }
        if !same {
            files[i].0.push((item.name, Json::Text(now)));
        }
        moved[i] |= !stands;
    }
    let patch = |i: usize, changes| {
        moved[i].then(|| Json::Map(Map(vec![("base".into(), revision.into()), ("changes".into(), Json::Map(changes))])).to_string())
    };
    let [marks, activity] = files;
    Some(SettingsPatches { marks: patch(0, marks), activity: patch(1, activity) })
}

fn read(text: &str, paired: bool, marks: Option<&str>, activity: Option<&str>) -> Option<SettingsFile> {
    let record = match Json::read(text)? {
        Json::Map(record) => record,
        // A paired desktop's flat preferences file may contain a valid
        // non-map. Older desktops read that as no choices. A standalone
        // profile is a store with an identity, never an empty fallback.
        _ if paired => Map::default(),
        _ => return None,
    };
    from_map(record, paired, marks, activity)
}

fn from_map(mut record: Map, paired: bool, marks: Option<&str>, activity: Option<&str>) -> Option<SettingsFile> {
    let (base, buddies, revision, within, ours) = if paired {
        let revision = record.remove(REVISION).as_ref().map(Json::displayed);
        (record, "[]".into(), revision, false, false)
    } else {
        let base = match record.remove("prefs") {
            None | Some(Json::Null) => Map::default(),
            Some(Json::Map(map)) => map,
            _ => return None,
        };
        let buddies = match record.get("buddies") {
            None | Some(Json::Null) => "[]".into(),
            Some(value) => value.text()?.into_owned(),
        };
        let revision = record.get("rev").and_then(Json::str).map(String::from);
        (base, buddies, revision, record.get("threads").is_some(), record.get("core").is_some_and(Json::is_one))
    };
    let halves = base.0.iter().filter(|(_, v)| matches!(v, Json::Halves(_))).map(|(k, v)| Kept { name: k.clone(), value: v.to_string() }).collect();
    let prefs = base.0.into_iter().map(|(name, value)| Kept { name, value: value.displayed() }).collect();
    let patch = |text: Option<&str>, file: &str| -> Option<Option<Vec<Kept>>> {
        let (Some(text), Some(rev)) = (text, revision.as_deref()) else { return Some(None) };
        let patch = Json::read(text)?;
        if patch.get_str("base")? != rev {
            return Some(None);
        }
        let mut changes = Vec::new();
        for (name, value) in &patch.get("changes")?.map()?.0 {
            if let Some(value) = value.text()
                && place(name) == file
            {
                changes.push(Kept { name: name.clone(), value: value.into_owned() });
            } else if paired && file == "activity" {
                return None;
            }
        }
        Some(Some(changes))
    };
    let marks = patch(marks, "marks").flatten();
    let activity = patch(activity, "activity");
    let activity = if paired { activity? } else { activity.flatten() };
    Some(SettingsFile { prefs, buddies, revision, within, ours, marks, activity, halves })
}

#[cfg(test)]
mod file_tests {
    use super::*;

    #[test]
    fn only_a_damaged_snapshot_is_put_aside() {
        for bytes in [b"".as_slice(), b"{", b"[]", b"{\x22bad\xff\x22:1}"] {
            let kept = desktop_settings(bytes, None, None);
            assert!(kept.damaged && kept.record.is_none());
        }
        assert_eq!(settings_unreadable_name("prefs.json", 12), "prefs.json.unreadable-12");
        assert_eq!(settings_unreadable_name("standalone.json", 13), "standalone.json.unreadable-13");

        let base = r#"{"__uplink_activity_base_v1":"one","theme":"dark","title":"🌍"}"#;
        let bytes = [b"\xef\xbb\xbf".as_slice(), base.as_bytes()].concat();
        let kept = desktop_settings(&bytes, None, None);
        assert!(!kept.damaged);
        assert_eq!(kept.size, base.encode_utf16().count() as i64);
        assert_eq!(kept.record.unwrap().prefs[0].value, "dark");

        let patch = r#"{"base":"one","changes":{"theme":"light"}}"#;
        let invalid = desktop_settings(&bytes, None, Some(patch));
        assert!(!invalid.damaged && invalid.record.is_none());
        let stale = desktop_settings(&bytes, None, Some(r#"{"base":"another"}"#));
        assert!(!stale.damaged && stale.record.is_some());
    }
}
