//! A grant belongs to the current call and the exact installation. The host
//! owns the opaque tokens, provider session and actual playback controls.
use crate::shared_files::{CHUNK, sealed_size};
use crate::spaces::file::clean_folder;
use crate::text::units;
use crate::{calls, wire};

wire! {
    pub struct PluginRecordingSpace {
        pub seed: String,
        pub files: bool,
    }
    pub struct PluginRecordingTarget {
        pub index: u32,
        pub folder: String,
    }
    pub struct PluginRecordingDestination {
        pub circle: String,
        pub space: String,
        pub folder: String,
        pub manifest: String,
        pub label: String,
    }
    pub struct PluginPad {
        pub digest: String,
        pub index: u32,
    }
    pub struct PluginMusicState {
        pub active: bool,
        pub music: bool,
        pub dj: bool,
        pub choose: bool,
        pub supported: bool,
        pub starting: bool,
        pub live: bool,
        pub mine: bool,
    }
    pub struct PluginMusicAccess {
        pub allowed: bool,
        pub choose: bool,
        pub start: bool,
        pub mine: bool,
        pub live: bool,
        pub controls: bool,
    }
}

calls! {
    now {
        /// A missing or stale preference falls back to the first Files space.
        pub fn plugin_record_target(spaces: Vec<PluginRecordingSpace>, chosen: Option<&str>, folder: Option<&str>) -> Option<PluginRecordingTarget> {
            let mut files = spaces.iter().enumerate().filter(|(_,s)|s.files);
            let (index,_) = files.clone().find(|(_,s)|Some(s.seed.as_str())==chosen).or_else(||files.next())?;
            Some(PluginRecordingTarget{index:index as u32,folder:folder.and_then(clean_folder).unwrap_or_else(||"Recordings".into())})
        }
        pub fn plugin_record_label(circle:&str, space:&str, folder:&str, blend:bool, allowed:bool)->Option<String>{
            let label=format!("{circle} › {space} › {folder}");
            (!blend && allowed && units::length(&label)<=512).then_some(label)
        }
        /// The label alone cannot attest that the audience is unchanged.
        pub fn plugin_record_approved(approved:PluginRecordingDestination, current:Option<PluginRecordingDestination>)->bool{
            current.as_ref()==Some(&approved)
        }
        pub fn plugin_record_limit(size:i64, maximum:i64, quota:i64, used:i64)->Option<String>{
            if size<=0{return None;}
            let sealed=sealed_size(size,CHUNK);
            if maximum>0 && sealed>maximum {Some("large".into())}
            else if quota>0 && used.saturating_add(sealed)>quota {Some("full".into())}
            else {None}
        }
        pub fn plugin_record_menu(supported:bool, voice:Option<bool>, in_call:bool, finishing:bool, recording:bool)->String{
            match () {
                _ if !supported || voice.is_some_and(|enabled| !enabled || !in_call || finishing) => "none",
                _ if recording => "stop",
                _ if finishing => "list",
                _ => "start",
            }.into()
        }
        /// Check local eligibility before consulting the current circle.
        pub fn plugin_call_eligible(ended: bool, current: bool, paused: bool, calls: bool, development: bool, mode: Option<&str>) -> bool {
            !ended && current && !paused && calls && (!development || mode == Some("on"))
        }
        /// None keeps the provider untouched. Request state only on a rising edge.
        pub fn plugin_media_refresh(changed: bool, previous: bool, on: bool) -> Option<bool> {
            (changed || previous != on).then_some(on && !previous)
        }
        /// A pad key has three parts. Reject noncanonical numbers such as +1
        /// and 01, even if parsing would yield an index within the soundboard.
        pub fn plugin_pad_read(key: &str, own: bool, member: bool) -> Option<PluginPad> {
            if !(own || member) || units::length(key) > 71 {
                return None;
            }
            let (digest, number) = key.strip_prefix("pad:")?.split_once(':')?;
            let index = number.parse::<u32>().ok()?;
            if units::length(digest) != 64 || index.to_string() != number {
                return None;
            }
            Some(PluginPad { digest: digest.into(), index })
        }
        pub fn plugin_pad_key(digest: &str, index: i64, count: u32, active: bool, sounds: bool) -> Option<String> {
            (active && sounds && (0..i64::from(count)).contains(&index)).then(|| format!("pad:{digest}:{index}"))
        }
        pub fn plugin_music_access(state: PluginMusicState) -> PluginMusicAccess {
            let allowed = state.active && state.music;
            let choose = allowed && state.choose;
            let live = allowed && state.live;
            PluginMusicAccess {
                allowed, choose, live, mine: allowed && state.mine, controls: choose && live,
                start: state.dj && choose && state.supported && !state.starting && !state.live,
            }
        }
        pub fn plugin_music_move(access: PluginMusicAccess, position: i64) -> Option<i64> {
            (access.mine && access.choose && position > 0).then(|| position - 1)
        }
        pub fn plugin_music_remove(access: PluginMusicAccess, present: bool, allowed: bool) -> bool {
            access.choose && present && allowed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;

    #[test]
    fn recording_choices_replay_device_and_space_limits() {
        let data = Json::read(include_str!("../../vectors/plugin_record_v3.json")).unwrap();
        for row in data.get("targets").unwrap().list().unwrap() {
            let [spaces, chosen, expected] = row.list().unwrap() else { panic!() };
            let files: Vec<_> = spaces.list().unwrap().iter().map(|s| PluginRecordingSpace { seed: s.str().unwrap().into(), files: true }).collect();
            let target = plugin_record_target(files.clone(), chosen.str(), Some("../.."));
            assert_eq!(target.as_ref().map(|it| files[it.index as usize].seed.as_str()), expected.str());
            if let Some(it) = target {
                assert_eq!(it.folder, "Recordings");
            }
        }
        for row in data.get("bounds").unwrap().list().unwrap() {
            let [size, max, quota, expected] = row.list().unwrap() else { panic!() };
            assert_eq!(plugin_record_limit(size.int().unwrap(), max.int().unwrap(), quota.int().unwrap(), 100).as_deref(), expected.str());
        }
        for (i, row) in data.get("controls").unwrap().list().unwrap().iter().enumerate() {
            let bit = |n: usize| i & (1usize << n) != 0;
            let [header, menu] = row.list().unwrap() else { panic!() };
            assert_eq!(plugin_record_menu(bit(0), Some(bit(1)), bit(2), bit(3), bit(4)), header.str().unwrap());
            assert_eq!(plugin_record_menu(bit(0), None, false, bit(3), bit(4)), menu.str().unwrap());
        }
        let approved =
            PluginRecordingDestination { circle: "c".into(), space: "s".into(), folder: "f".into(), manifest: "one".into(), label: "same".into() };
        let changed = PluginRecordingDestination { manifest: "two".into(), ..approved.clone() };
        assert!(!plugin_record_approved(approved, Some(changed)));
        assert!(plugin_record_label("c", "s", &"a".repeat(512), false, true).is_none());
    }

    #[test]
    fn call_controls_follow_the_recorded_permissions_and_provider() {
        let data = Json::read(include_str!("../../vectors/plugin_tools_v3.json")).unwrap();
        for row in data.get("pads").unwrap().list().unwrap() {
            let [key, expected] = row.list().unwrap() else { panic!() };
            let key = key.str().unwrap();
            assert_eq!(plugin_pad_read(key, false, true).map(|p| i64::from(p.index)), expected.int());
            assert!(plugin_pad_read(key, false, false).is_none());
        }
        for i in 0usize..256 {
            let bit = |n: usize| i & (1usize << n) != 0;
            let access = plugin_music_access(PluginMusicState {
                active: bit(0),
                dj: bit(1),
                music: bit(2),
                choose: bit(3),
                supported: bit(4),
                starting: bit(5),
                live: bit(6),
                mine: bit(7),
            });
            let got = vec![access.allowed, access.choose, access.start, access.mine, access.live, access.controls];
            assert_eq!(Json::from(got), data.get("music").unwrap().list().unwrap()[i]);
            if i < 64 {
                let eligible = plugin_call_eligible(bit(0), bit(1), bit(2), bit(3), bit(4), bit(5).then_some("on"));
                assert_eq!(Some(eligible), data.get("calls").unwrap().list().unwrap()[i].bool());
            }
            if i < 8 {
                assert_eq!(plugin_media_refresh(bit(0), bit(1), bit(2)), data.get("changes").unwrap().list().unwrap()[i].bool());
            }
        }
        assert_eq!(plugin_pad_key("a", 1, 2, true, true).as_deref(), Some("pad:a:1"));
        assert!(plugin_pad_key("a", 2, 2, true, true).is_none());
        assert!(plugin_pad_key("a", -1, 2, true, true).is_none());
        assert!(plugin_pad_key("a", 0, 2, false, true).is_none());
    }
}
