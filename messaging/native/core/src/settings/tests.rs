use super::pages::*;
use super::record::*;
use super::*;
use crate::calls::Outcome;
use crate::json::Json;
use crate::relays::choice::is_site_host;
use crate::running::tests::Device;
use crate::wire::{In, Put, Take};
use std::collections::HashSet;

fn kept(name: &str, value: &str) -> Kept {
    Kept { name: name.into(), value: value.into() }
}

fn change(name: &str, value: Option<&str>) -> ChoiceUpdate {
    ChoiceUpdate { name: name.into(), value: value.map(String::from) }
}

#[test]
fn recorded_choices_and_exact_files() {
    let cases = Json::read(include_str!("../../vectors/settings_v1.json")).unwrap();
    for case in cases.list().unwrap() {
        let row = case.list().unwrap();
        let text = |i: usize| row[i].str().unwrap();
        match text(0) {
            "place" => assert_eq!(settings_place(text(1)), text(2)),
            "text" => assert_eq!(i64::from(choices::percent(text(2), text(1))), row[3].int().unwrap()),
            "site" => assert_eq!(is_site_host(text(1)), row[2].bool().unwrap()),
            "record" => {
                let prefs = row[1].members().iter().map(|(k, v)| kept(k, v.str().unwrap())).collect::<Vec<_>>();
                let read = settings_file(text(4), false, None, None).unwrap();
                assert_eq!(read.prefs, prefs);
                assert_eq!(read.revision.as_deref(), row[3].str());
                assert_eq!(read.buddies, text(2));
                assert!(read.ours && !read.within);
                assert_eq!(settings_encode(prefs.clone(), Some(text(2)), row[3].str(), vec![]), text(4).as_bytes());
                assert_eq!(settings_compose(prefs, Some(text(2)), row[3].str(), vec![]), text(4));
            }
            "overlay" => {
                let all = row[3].members().iter().chain(row[1].members()).chain(row[2].members());
                let mut seen = HashSet::new();
                let delta = all
                    .filter(|(k, _)| seen.insert(k.clone()))
                    .map(|(key, _)| SettingsDelta {
                        name: key.clone(),
                        base: row[1].get_text(key),
                        kept: row[2].get_text(key),
                        now: row[3].get_text(key),
                    })
                    .collect();
                let expected = row[4].map().map(|_| SettingsPatches { marks: row[4].get_text("marks"), activity: row[4].get_text("activity") });
                assert_eq!(settings_beside("v1", delta), expected);
            }
            _ => panic!(),
        }
    }
}

#[test]
fn unreadable_or_older_records_and_their_two_patches() {
    assert!(settings_file("[]", true, None, None).unwrap().prefs.is_empty());
    assert!(settings_file("[]", false, None, None).is_none());
    assert!(settings_file("{", true, None, None).is_none());
    for broken in ["{", "null", r#"{"prefs":[]}"#, r#"{"buddies":[]}"#] {
        assert!(settings_file(broken, false, None, None).is_none());
    }
    let raw = r#"{"prefs":{"theme":"dark","summary_2":"old","voice_read":"1","unknown":"\ud83d"},"buddies":"[]","rev":"ok","threads":[]}"#;
    let marks = r#"{"base":"ok","changes":{"voice_read":"2","theme":"light","fs_seen":"x"}}"#;
    let activity = r#"{"base":"ok","changes":{"summary_2":"new","other":"x"}}"#;
    let record = settings_file(raw, false, Some(marks), Some(activity)).unwrap();
    assert!(record.within && !record.ours);
    assert_eq!(record.marks.unwrap(), [kept("voice_read", "2")]);
    assert_eq!(record.activity.unwrap(), [kept("summary_2", "new")]);
    let saved = settings_compose(record.prefs, Some("[]"), Some("now"), record.halves);
    assert!(saved.contains(r#""unknown":"\ud83d""#));
    let old = settings_file(&saved, false, Some(marks), Some(activity)).unwrap();
    assert!(old.marks.is_none() && old.activity.is_none());
    let flat = settings_compose(vec![kept("theme", "light")], None, Some("ok"), vec![]);
    assert_eq!(flat, r#"{"theme":"light","__uplink_activity_base_v1":"ok"}"#);
    assert!(settings_file(&flat, true, None, Some(activity)).is_none());
    assert!(settings_file(&flat, true, None, Some("")).is_none());
    assert!(settings_file(&flat, true, Some(""), Some(r#"{"base":"no"}"#)).is_some());
}

#[test]
fn a_cursor_moving_back_requires_the_whole_record() {
    let fold = |name: &str, was: &str, now: &str| {
        let delta = SettingsDelta { name: name.into(), base: Some(was.into()), kept: Some(was.into()), now: Some(now.into()) };
        settings_beside("abc", vec![delta]).is_none()
    };
    assert!(fold("hub_room_at|x", "22", "21"));
    assert!(fold("since_last", "22", ""));
    assert!(fold("friends_in", "z,aa,bb", "aa,cc"));
    assert!(fold("friends_in", "zaa,bb", "aa,bb"));
    assert!(!fold("friends_in", "🚀,aa,bb", "aa,bb,cc"));
    assert!(!settings_too_long(10, 40));
    assert!(settings_too_long(11, 40));
}

#[test]
fn device_defaults_and_explicit_values_are_distinct() {
    for computer in [true, false] {
        assert_eq!(settings_flag("enter_sends", None, None, computer, false), computer);
        assert!(!settings_flag("stay_reachable", None, None, computer, false));
        assert!(!settings_flag("dev_mode", Some("on"), Some(true), computer, true));
        assert!(!settings_flag("effects", Some("1"), Some(true), computer, false));
        assert!(settings_flag("any", None, None, computer, false));
        assert!(settings_flag("any", Some("on"), Some(false), computer, false));
        assert_eq!(settings_noise("", "on", computer), "webrtc");
        assert_eq!(settings_noise("off", "on", computer), "off");
        assert_eq!(settings_noise("", "", computer), if computer { "deepfilter" } else { "rnnoise" });
    }
    let all = settings_catalog(true, false);
    assert_eq!(all.iter().map(|r| &r.name).collect::<HashSet<_>>().len(), all.len());
    for name in ["net_lan", "net_direct", "fs_pq"] {
        assert_eq!(choices::find(name).unwrap().fallback, "");
    }
    assert!(settings_accepts("set", "emoji", "system"));
    assert!(!settings_accepts("set", "emoji", "other"));
    assert!(!settings_accepts("set", "enter_sends", "on"));
    assert!(!settings_accepts("set", "chat_bg", "image:/x"));
    assert!(settings_accepts("set", "chat_bg", "wash:#123456,abcdef,fffeff,#123456"));
    assert!(settings_accepts("front", "tldr_layout_v1:mine", "[1]"));
    assert!(!settings_accepts("front", "tldr_layout_v1:mine", "["));
    assert!(!settings_accepts("set", "sound_fake", "on"));
    assert!(!settings_accepts("look", "bubble", &"🚀".repeat(21)));
}

#[test]
fn keyboard_colour_precedes_the_new_look_and_reply_colour() {
    let display = settings_display("system", true, "", "", "", "large");
    assert_eq!((display.look.as_str(), display.bubble.as_str(), display.percent), ("orbit", "theme", 115));
    let writes = settings_look("ghost", "mist", vec![kept("bubble", "pink")], false);
    let ordered: Vec<_> = writes.iter().map(|w| (w.name.as_str(), w.value.as_str(), w.draw)).collect();
    assert_eq!(
        ordered,
        [
            ("bubble_before_look", "pink", true),
            ("look_pack_ghost", "", false),
            ("look_pack_ghost", "mist", false),
            ("theme_bubble", "ghost", true),
            ("look", "mist", true),
            ("bubble", "theme", true)
        ]
    );
    let prefs = vec![kept("bubble", "theme"), kept("bubble_before_look", "pink"), kept("look", "mist")];
    assert!(settings_look("mist", "mist", prefs.clone(), false).is_empty());
    assert_eq!(settings_look("mist", "ghost", prefs, false).last().unwrap().value, "pink");
}

#[test]
fn a_phone_groups_android_and_nested_developer_pages() {
    let sections: Vec<_> = ["me", "android", "voice", "developer", "tests", "api", "inbox-signal", "vpn", "plugin-quiet"]
        .into_iter()
        .map(|id| SettingsSectionInfo { id: id.into(), group: String::new(), label: id.into(), device: "everywhere".into(), home: String::new() })
        .collect();
    let pages = settings_pages(sections.clone(), false, false);
    let parent = |id: &str| pages.iter().find(|p| p.id == id).unwrap().inside.as_str();
    assert_eq!(parent("android"), "phone");
    assert_eq!(parent("phone"), "devices");
    assert_eq!(parent("api"), "developer");
    assert_eq!(parent("developer"), "about-app");
    assert_eq!(parent("inbox-signal"), "devices");
    assert_eq!(parent("vpn"), "network");
    assert_eq!(settings_order(sections, false, true), ["me", "voice", "inbox-signal"]);
    assert_eq!(settings_refresh(-125), 375);
    assert!(!settings_requests(false).iter().any(|k| k == "log"));
}

#[test]
fn the_mirror_hears_a_change_once_and_an_older_copy_can_replace_or_remove_it() {
    let mut device = Device::new([]);
    device.feed(3, |core, first, _, out| {
        if let Some(batch) = settings_changes(core, first) {
            batch.put(out);
        }
        Outcome::Done
    });
    let read = |d: &mut Device| ChoiceBatch::take(&mut In::new(&d.seen.remove(0).what)).unwrap();
    assert!(read(&mut device).reset);
    let delta = vec![change("theme", Some("light")), change("net_lan", Some(""))];
    device.turn(|core| settings_change(core, delta.clone()));
    let updates = read(&mut device);
    assert!(!updates.reset);
    assert_eq!(updates.changes, delta);
    device.turn(|core| settings_change(core, delta));
    assert!(device.seen.is_empty());
    device.turn(|core| settings_begin(core, Some(vec![kept("theme", "dark")])));
    let full = read(&mut device);
    assert!(full.reset);
    assert_eq!(full.changes, [change("theme", Some("dark"))]);
}

#[cfg(not(target_family = "wasm"))]
#[test]
fn a_native_database_reopens_every_choice_and_forgets_removed_names() {
    let path = std::env::temp_dir().join(format!("uplink-settings-{}.db", std::process::id()));
    let mut d = Device::new([]);
    d.file = Some(path.to_string_lossy().into_owned());
    d.open_again();
    let all: Vec<_> = settings_catalog(false, false).into_iter().map(|r| kept(&r.name, &r.fallback)).collect();
    let record = settings_compose(all.clone(), Some("[]"), None, vec![]);
    let from_file = settings_file(&record, false, None, None).unwrap();
    d.turn(|c| settings_begin(c, Some(from_file.prefs)));
    d.open_again();
    assert_eq!(d.core.settings.values.len(), all.len());
    for one in all {
        assert_eq!(d.core.settings.values[&one.name], one.value);
    }
    d.turn(|c| settings_begin(c, Some(vec![])));
    d.open_again();
    assert!(d.core.settings.values.is_empty());
    drop(d);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn settings_find_the_visible_row_before_a_hint_and_skip_a_duplicate_heading() {
    let entry =
        |name: &str, detail: &str, duplicate| SettingsEntry { name: name.into(), words: settings_words(&format!("{name} {detail}")), duplicate };
    let rows = vec![
        entry("more", "calls", false),
        entry("calls", "", true),
        entry("all calls", "", false),
        entry("calls and video", "", false),
        entry("calls", "", false),
    ];
    assert_eq!(settings_find("calls", rows.clone(), 10), [4, 3, 2, 0]);
    assert_eq!(settings_find("vid ca", rows.clone(), 1), [3]);
    assert!(settings_find("…", rows, 10).is_empty());
    assert!(settings_matches(vec!["語", "2"], vec!["語文", "23"]));
    assert!(!settings_matches(vec![], vec!["23"]));
}

#[test]
fn recorded_index_anchors_and_plugin_groups() {
    let cases = Json::read(include_str!("../../vectors/settings_navigation_v1.json")).unwrap();
    let mut sections = vec![];
    for case in cases.list().unwrap() {
        let row = case.list().unwrap();
        match row[0].str().unwrap() {
            "sources" => {
                let mut labels = Vec::new();
                for item in row[1].list().unwrap() {
                    let s = item.list().unwrap();
                    sections.push(SettingsIndexSource {
                        id: s[0].str().unwrap().into(),
                        label: s[1].str().unwrap().into(),
                        inside: s[2].str().map(String::from),
                        apart: s[3].bool().unwrap(),
                    });
                    labels.push(s[4].list().unwrap().iter().map(|l| l.str().unwrap().to_owned()).collect::<Vec<_>>());
                }
                let mut entries = Vec::new();
                let mut pages = vec![vec![]; sections.len()];
                for page in settings_index_pages(sections.clone()) {
                    let n = page.index as usize;
                    entries.push((sections[n].id.as_str(), None, page.duplicate));
                    if page.read {
                        pages[n] = labels[n].clone();
                    }
                }
                for entry in settings_index_labels(sections.clone(), pages) {
                    let n = entry.page as usize;
                    entries.push((sections[n].id.as_str(), Some(labels[n][entry.row as usize].as_str()), false));
                }
                let expected = row[2]
                    .list()
                    .unwrap()
                    .iter()
                    .map(|e| {
                        let e = e.list().unwrap();
                        (e[0].str().unwrap(), e[1].str(), e[2].bool().unwrap())
                    })
                    .collect::<Vec<_>>();
                assert_eq!(entries, expected);
            }
            "opened" => {
                let id = row[1].str().unwrap();
                let section = sections.iter().find(|s| s.id == id).unwrap();
                let parent = sections.iter().find(|s| Some(s.id.as_str()) == row[2].str());
                let same = parent.is_some_and(|p| p.label == section.label);
                let anchor = settings_anchor(id, parent.is_some(), row[3].bool().unwrap(), row[4].bool().unwrap(), same);
                let result = match anchor {
                    SettingsAnchor::Own => (Some(id), None),
                    SettingsAnchor::Parent => (row[2].str(), None),
                    SettingsAnchor::Label => (row[2].str(), Some(section.label.as_str())),
                    SettingsAnchor::Blocked => (row[2].str(), Some("Blocked")),
                };
                assert_eq!(result, (row[5].str(), row[6].str()));
            }
            "groups" => {
                let ids = ["a", "b", "c", "d", "e", "f"];
                let items =
                    ids.iter().map(|&id| SettingsMenuItem { id: id.into(), group: if id == "b" { "page" } else { "plugin-pages" }.into() }).collect();
                let groups = settings_menu(items, row[1].bool().unwrap(), row[2].str());
                let expected = row[3].list().unwrap();
                assert_eq!(groups.len(), expected.len());
                for (group, want) in groups.iter().zip(expected) {
                    let fields = want.list().unwrap();
                    assert_eq!(group.group, fields[0].str().unwrap());
                    assert_eq!(group.expandable, fields[2].bool().unwrap());
                    assert!(group.indexes.iter().map(|i| ids[*i as usize]).eq(fields[1].list().unwrap().iter().map(|t| t.str().unwrap())));
                }
            }
            _ => panic!(),
        }
    }
}

#[test]
fn recorded_overlapping_phone_reads() {
    let cases = Json::read(include_str!("../../vectors/settings_refresh_v1.json")).unwrap();
    let mut state = settings_reader(false);
    for case in cases.list().unwrap() {
        let row = case.list().unwrap();
        let event = row[0].str().unwrap();
        let mut accepted = false;
        let mut notify = false;
        match event {
            "refresh" | "enable" | "disable" | "computers" => {
                let kind = match event {
                    "refresh" => SettingsReadEvent::Refresh,
                    "computers" => SettingsReadEvent::Computers,
                    _ => SettingsReadEvent::Preferences,
                };
                let plan = settings_read_plan(state, kind, event == "enable", true);
                state = plan.next;
            }
            other => {
                let (round, name) = other.split_once('-').map_or((None, "update"), |(n, name)| (n.parse().ok(), name));
                let result = settings_read_result(state, name, round);
                accepted = result.accept && round.is_some();
                notify = result.notify;
                state = result.next;
            }
        }
        assert_eq!(state.round as i64, row[1].int().unwrap(), "{event}");
        assert_eq!(state.developer, row[2].bool().unwrap(), "{event}");
        assert_eq!(notify, row[3].bool().unwrap(), "{event}");
        assert_eq!(accepted, row[4].bool().unwrap(), "{event}");
        let names = |i: usize| row[i].list().unwrap().iter().map(|s| s.str().unwrap()).collect::<Vec<_>>();
        assert_eq!(state.waiting, names(5), "{event}");
        assert_eq!(state.pending.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), names(6), "{event}");
    }
}

#[test]
fn recorded_looks_and_permission_decisions() {
    use super::controls::*;
    use crate::look;
    let picker = look::look_picker();
    let all = look::look_presets();
    let cases = Json::read(include_str!("../../vectors/settings_looks_v1.json")).unwrap();
    for case in cases.list().unwrap() {
        let row = case.list().unwrap();
        let names = |i: usize| row[i].list().unwrap().iter().map(|s| s.str().unwrap()).collect::<Vec<_>>();
        let yes = |i: usize| row[i].bool().unwrap();
        let flag = |mask: i64| row[1].int().unwrap() & mask != 0;
        match row[0].str().unwrap() {
            "offered" => assert_eq!(picker.offered, names(1)),
            "themes" => assert_eq!(picker.themes, names(1)),
            "retired" => assert_eq!(picker.retired, names(1)),
            "look" => {
                let name = row[1].str().unwrap();
                let entry = all.iter().find(|p| p.name == name).unwrap();
                assert_eq!(entry.forced.as_deref() != Some("dark"), yes(2));
                assert_eq!(entry.forced.as_deref() != Some("light"), yes(3));
                assert_eq!(entry.keyboard, row[4].str().unwrap());
                assert_eq!(entry.family, row[5].str().unwrap());
                assert_eq!(entry.pack_key, row[6].str().unwrap());
                assert_eq!(entry.packs, names(7));
            }
            "pack" => {
                let name = row[1].str().unwrap();
                assert_eq!(names(2).into_iter().map(|p| look::look_last(name, p)).collect::<Vec<_>>(), names(3));
            }
            "permission" => {
                let granted = row[2].bool();
                let view = settings_notifications(flag(1), flag(2), flag(4), granted);
                let sleep = settings_reach(flag(8), granted);
                assert_eq!((view.open_settings, view.show_reach, view.request), (yes(3), yes(4), yes(5)));
                assert_eq!((sleep.ask, sleep.allowed.is_some()), (yes(6), yes(7)));
            }
            "phone" => {
                let view = settings_phone_menu(flag(1), flag(2), flag(4), flag(8));
                assert_eq!((view.texts, view.rcs), (yes(2), yes(3)));
            }
            _ => panic!(),
        }
    }
}
