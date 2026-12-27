//! The keys kept under each command, in the order in which they are heard.
use crate::json::{Json, Map};
use crate::{calls, json, wire};

const PRIMARY: u32 = 1;
const SHIFT: u32 = 2;
const ALT: u32 = 4;
const CONTROL: u32 = 8;

// Logical key ids are part of the saved format.
const DEFAULTS: &[(&str, i64, u32)] = &[
    ("pushToTalk", 0x00000000060, 0),
    ("toggleMute", 0x0000000006d, PRIMARY | SHIFT),
    ("toggleDeafen", 0x00000000064, PRIMARY | SHIFT),
    ("leaveCall", 0x00000000065, PRIMARY | SHIFT),
    ("miniWindow", 0x0000000006f, PRIMARY | SHIFT),
    ("newChat", 0x0000000006e, PRIMARY),
    ("search", 0x00000000066, PRIMARY),
    ("messages", 0x00000000031, PRIMARY),
    ("contacts", 0x00000000032, PRIMARY),
    ("archive", 0x00000000033, PRIMARY),
    ("voice", 0x00000000034, PRIMARY),
    ("settings", 0x0000000002c, PRIMARY),
    ("receiveDrop", 0x0000000006a, PRIMARY | SHIFT),
    ("plugins", 0x00000000035, PRIMARY),
    ("closePage", 0x00000000077, PRIMARY),
    ("toggleSidebar", 0x0000000005c, PRIMARY),
    ("shortcuts", 0x0000000002f, PRIMARY),
    ("back", 0x0000000005b, PRIMARY),
    ("forward", 0x0000000005d, PRIMARY),
    ("quickSwitch", 0x0000000006b, PRIMARY),
    ("nextChat", 0x00100000301, ALT),
    ("previousChat", 0x00100000304, ALT),
    ("markRead", 0x00000000072, PRIMARY | SHIFT),
    ("bold", 0x00000000062, PRIMARY),
    ("italic", 0x00000000069, PRIMARY),
    ("code", 0x00000000065, PRIMARY),
    ("strike", 0x00000000078, PRIMARY | SHIFT),
    ("spoiler", 0x00000000070, PRIMARY | SHIFT),
    ("quote", 0x00000000062, PRIMARY | SHIFT),
];

wire! {
    pub struct ShortcutKey {
        pub key: i64, pub primary: bool, pub shift: bool, pub alt: bool, pub control: bool,
    }
    pub struct ShortcutRow {
        pub name: String, pub usual: ShortcutKey, pub bound: Option<ShortcutKey>, pub changed: bool,
        pub offered: bool, pub typing: bool, pub marker: Option<String>,
    }
    pub struct ShortcutList { pub rows: Vec<ShortcutRow>, pub kept: String }
    pub struct ShortcutDevice { pub calls: bool, pub mini: bool, pub browser: bool }
    pub struct KeyStroke {
        pub key: i64, pub meta: bool, pub ctrl: bool, pub shift: bool, pub alt: bool, pub mac: bool,
    }
    /// The requested action, the sound's settings and what is already playing.
    pub struct SoundRequest<'a> {
        pub sound: &'a str,
        pub motion: &'a str,
        pub quiet: &'a str,
        pub on: bool,
        pub enabled: bool,
        pub previewing: Option<&'a str>,
        pub looping: Option<&'a str>,
        pub action: &'a str,
    }
    pub struct SoundMotionChange { pub write:bool, pub restart:bool }
    pub struct SoundPlan {
        pub motion: String, pub quiet: i64, pub loud: bool, pub volume: f64,
        pub play: bool, pub preview: bool, pub stop_preview: bool, pub stop_loop: bool, pub start_loop: bool,
    }
    pub struct StayUp { pub names: Vec<String>, pub calls: bool, pub tell: bool }
    pub struct FirstOpening {
        pub open: bool, pub skip: bool, pub first: bool, pub mark_version: bool, pub ask_name: bool,
    }
}

impl ShortcutKey {
    fn chord(&self) -> bool {
        self.primary || self.alt || self.control
    }

    fn new(key: i64, mods: u32) -> Self {
        Self { key, primary: mods & PRIMARY != 0, shift: mods & SHIFT != 0, alt: mods & ALT != 0, control: mods & CONTROL != 0 }
    }

    fn read(one: &Json) -> Option<Self> {
        let held = |name| one.get(name).is_some_and(Json::is_one);
        Some(Self { key: one.get("k")?.int()?, primary: held("p"), shift: held("s"), alt: held("a"), control: held("c") })
    }

    fn kept(&self) -> Json {
        json!({"k":self.key})
            .and("p", self.primary.then_some(1))
            .and("s", self.shift.then_some(1))
            .and("a", self.alt.then_some(1))
            .and("c", self.control.then_some(1))
    }
}

fn chosen(kept: &str) -> Map {
    let mut out = Map::default();
    let raw = Json::read(kept).unwrap_or_default();
    for &(name, _, _) in DEFAULTS {
        let old = if name == "plugins" { "marketplace" } else { name };
        if let Some(one) = raw.get(name).or_else(|| raw.get(old)) {
            out.set(name, ShortcutKey::read(one).map(|b| b.kept()));
        }
    }
    out
}

fn marker(name: &str) -> Option<&'static str> {
    match name {
        "bold" => Some("**"),
        "italic" => Some("*"),
        "code" => Some("`"),
        "strike" => Some("~~"),
        "spoiler" => Some("||"),
        _ => None,
    }
}

fn rows(kept: &Map, device: &ShortcutDevice) -> Vec<ShortcutRow> {
    DEFAULTS
        .iter()
        .map(|&(name, key, mods)| {
            let usual = ShortcutKey::new(key, mods);
            let bound = kept.get(name).map_or_else(|| Some(usual.clone()), ShortcutKey::read);
            let offered = match name {
                "miniWindow" => device.mini,
                "pushToTalk" | "toggleMute" | "toggleDeafen" | "leaveCall" => device.calls,
                "plugins" => !device.browser,
                _ => true,
            };
            let marker = marker(name);
            let typing = bound.as_ref().is_some_and(ShortcutKey::chord);
            ShortcutRow {
                name: name.into(),
                changed: bound.as_ref() != Some(&usual),
                usual,
                bound,
                offered,
                typing,
                marker: marker.map(String::from),
            }
        })
        .collect()
}

impl KeyStroke {
    fn matches(&self, binding: &ShortcutKey) -> bool {
        let enter = |key| matches!(key, 0x0010000000d | 0x0020000020d);
        (self.key == binding.key || (enter(self.key) && enter(binding.key)))
            && self.meta == (self.mac && binding.primary)
            && self.ctrl == (if self.mac { binding.control } else { binding.primary })
            && self.shift == binding.shift
            && self.alt == binding.alt
    }
}

wire! {

    pub struct SoundFinish { pub preview:bool, pub clear_preview:bool, pub clear_loop:bool }

}

calls! {
    now {

        /// Logical key ids are stable across the platform adapters.
        pub fn shortcut_capture(stroke:KeyStroke) -> Option<ShortcutKey> {
            match stroke.key {
                0x00100000104 | 0x00100000106 | 0x00200000100..=0x00200000107 |
                0x002000001f0 | 0x002000001f2 | 0x002000001f4 | 0x002000001f6 => None,
                _ => Some(shortcut_pressed(stroke)),
            }
        }
        pub fn shortcut_chord(key:ShortcutKey) -> bool { key.chord() }
        pub fn shortcut_format(name:&str) -> Option<String> {
            match name { "quote"=>Some(String::new()), _=>marker(name).map(Into::into) }
        }
        pub fn sound_asset(motion:&str, sound:&str) -> String {
            if motion=="bounce" { sound.into() } else {format!("{motion}/{sound}")}
        }
        pub fn sound_motion_change(value:&str,motion:&str,playing:Option<&str>) -> SoundMotionChange {
            let write = value != motion;
            SoundMotionChange { write, restart:write && playing.is_some() }
        }
        pub fn sound_stop_preview(playing:Option<&str>,callsign:bool) -> bool { playing.is_some() || callsign }
        pub fn sound_stop_loop(playing:Option<&str>,only:Option<&str>) -> bool {
            playing.is_some() && (only.is_none() || playing==only)
        }
        pub fn sound_finish(current:bool,preview:bool,ring:bool,success:bool) -> SoundFinish {
            SoundFinish { preview:current && preview && success,
                clear_preview:current && preview && !success, clear_loop:current && ring && !success }
        }
        pub fn sound_ready(current:bool,preview:bool,ring:bool) -> Option<String> {
            if !current && (preview || ring) {return None;}
            Some(if preview {"resumePreview"} else {"play"}.into())
        }

        pub fn shortcut_pressed(stroke: KeyStroke) -> ShortcutKey {
            ShortcutKey { key: stroke.key, primary: if stroke.mac { stroke.meta } else { stroke.ctrl },
                shift: stroke.shift, alt: stroke.alt, control: stroke.mac && stroke.ctrl }
        }
        pub fn shortcut_matches(stroke: KeyStroke, binding: ShortcutKey) -> bool {
            stroke.matches(&binding)
        }
        pub fn shortcut_command(kept: &str, device: ShortcutDevice, stroke: KeyStroke, typing: bool) -> Option<String> {
            rows(&chosen(kept), &device).into_iter().find(|r| {
                r.offered && (!typing || r.typing) && r.bound.as_ref().is_some_and(|b| stroke.matches(b))
            }).map(|r| r.name)
        }
        pub fn shortcut_used(kept: &str, device: ShortcutDevice, binding: ShortcutKey, except: Option<&str>) -> Option<String> {
            rows(&chosen(kept), &device).into_iter()
                .find(|r| Some(r.name.as_str()) != except && r.bound.as_ref() == Some(&binding)).map(|r| r.name)
        }
        pub fn shortcut_read(text: &str) -> Option<ShortcutKey> { ShortcutKey::read(&Json::read(text)?) }
        pub fn shortcut_write(binding: ShortcutKey) -> String { binding.kept().to_string() }

        /// A table for the keyboard. An empty name only reads it. Resetting an empty name removes all overrides.
        pub fn shortcut_list(kept:&str, device:ShortcutDevice, name:&str, binding:Option<ShortcutKey>, reset:bool) -> ShortcutList {
            let mut choices = chosen(kept);
            if name.is_empty() && reset {
                choices=Map::default();
            } else if let Some(&(_,key,mods))=DEFAULTS.iter().find(|&&(c,_,_)|c==name) {
                let next=if reset { choices.remove(name); Some(ShortcutKey::new(key,mods)) } else { binding };
                if next.is_some() && let Some(other)=rows(&choices,&device).iter().find(|c|c.name!=name && c.bound==next) {
                    choices.set(&other.name,Json::Null);
                }
                if !reset { choices.set(name,next.map(|b|b.kept())); }
            }
            ShortcutList{rows:rows(&choices,&device),kept:Json::Map(choices).to_string()}
        }
        /// What the system already does on these keys.
        pub fn shortcut_reserved(binding:ShortcutKey,mac:bool) -> Option<String> {
            let b=binding;
            if !b.primary || b.alt || b.control { return None; }
            let key=u8::try_from(b.key).ok()?;
            Some(match (key,b.shift) {
                (b'z',true)=>"redo", (b'y',false) if !mac=>"redo",
                (b'c',false)=>"copy",(b'v',false)=>"paste",(b'x',false)=>"cut",(b'a',false)=>"all",
                (b'z',false)=>"undo",(b'q',false)=>"quit",_=>return None,
            }.into())
        }
        /// The conversation on either side, including when none has been opened yet.
        pub fn shortcut_step(length:i64,at:i64,by:i64) -> i64 {
            let last=length.saturating_sub(1).max(0);
            if at<0 { if by>0 {0} else {last} } else {at.saturating_add(by).clamp(0,last)}
        }
        /// A preview can play a disabled sound, but cannot talk over a ring.
        pub fn sound_plan(request: SoundRequest) -> SoundPlan {
            let SoundRequest { sound, motion, quiet, on, enabled, previewing, looping, action } = request;
            let quiet=quiet.trim().parse::<i64>().unwrap_or(33).clamp(0,100);
            let motion=match motion {"center"|"orbit"=>motion,_=>"bounce"}.into();
            let loud=matches!(sound,"new-message"|"incoming-call");
            let volume=if loud {1.0} else {quiet as f64/100.0};
            let audible=on && volume>0.0;
            let preview=matches!(action, "preview" | "callsign") && looping.is_none() && audible;
            let replace=action=="loop" && looping!=Some(sound);
            let muted=|what:&str| !on || (!enabled && sound==what) || (quiet==0 && !matches!(what,"new-message"|"incoming-call"));
            SoundPlan {motion,quiet,loud,volume,play:audible && (enabled || action=="resumePreview"),
                preview:preview && (action=="callsign" || previewing!=Some(sound)),
                stop_preview:preview || replace || (action=="change" && previewing.is_some_and(muted)),
                stop_loop:replace || (action=="change" && looping.is_some_and(muted)),
                start_loop:replace && audible && enabled}
        }
        /// Reasons for the Android service. A different order alone does not restart it.
        pub fn stay_running(networks:Vec<String>, signing:Option<String>, calls:bool, before:Option<Vec<String>>, rang:bool) -> StayUp {
            let mut names=networks;
            if let Some(name)=signing && !names.contains(&name) { names.push(name); }
            let set=|list:Vec<String>| list.into_iter().collect::<std::collections::HashSet<_>>();
            let tell=before.map_or(!names.is_empty()||calls,|was| calls!=rang || set(was)!=set(names.clone()));
            StayUp{names,calls,tell}
        }
        /// A phone part way through setting up texts must return to that setup.
        pub fn first_opening(usable:bool, skipped:bool, setup:bool, onboarded:bool, seen:bool, due:bool, named:bool) -> FirstOpening {
            let skip=!usable && !skipped && !setup;
            FirstOpening{open:usable||skipped||skip,skip,first:!onboarded,mark_version:!seen,ask_name:due && !named}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typing_keeps_single_keys_and_both_enters_match() {
        let device = ShortcutDevice { calls: true, mini: true, browser: false };
        let mut event = KeyStroke { key: 96, meta: false, ctrl: false, alt: false, shift: false, mac: true };
        assert_eq!(shortcut_command("{}", device.clone(), event.clone(), true), None);
        assert_eq!(shortcut_command("{}", device, event.clone(), false).as_deref(), Some("pushToTalk"));
        event.key = 0x0020000020d;
        event.meta = true;
        assert!(event.matches(&ShortcutKey::new(0x0010000000d, PRIMARY)));
    }

    #[test]
    fn a_callsign_previews_a_disabled_sound_at_the_chosen_volume() {
        let request = SoundRequest {
            sound: "notification",
            motion: "bounce",
            quiet: "50",
            on: true,
            enabled: false,
            previewing: None,
            looping: None,
            action: "callsign",
        };
        let plan = sound_plan(request.clone());
        assert!(plan.preview);
        assert_eq!(plan.volume, 0.5);
        assert!(!sound_plan(SoundRequest { quiet: "0", ..request }).preview);
    }

    fn keys(text: &str, name: &str, b: Option<ShortcutKey>, reset: bool) -> ShortcutList {
        shortcut_list(text, ShortcutDevice { calls: true, mini: false, browser: false }, name, b, reset)
    }
    #[test]
    fn an_unbound_marketplace_stays_unbound_until_reset() {
        let old = keys(r#"{"marketplace":null,"search":{"k":53,"p":1}}"#, "", None, false);
        assert_eq!(old.kept, r#"{"search":{"k":53,"p":1},"plugins":null}"#);
        let restored = keys(&old.kept, "plugins", None, true);
        assert_eq!(restored.kept, r#"{"search":null}"#);
        assert_eq!(keys(&restored.kept, "", None, true).kept, "{}");
        assert_eq!(keys("{}", "search", Some(ShortcutKey::new(107, PRIMARY)), false).kept, r#"{"quickSwitch":null,"search":{"k":107,"p":1}}"#);
    }
    #[test]
    fn rings_take_priority_over_previews() {
        let plan = sound_plan(SoundRequest {
            sound: "mute",
            motion: "",
            quiet: "0",
            on: true,
            enabled: true,
            previewing: Some("mute"),
            looping: Some("incoming-call"),
            action: "change",
        });
        assert!(plan.stop_preview && !plan.stop_loop && !plan.play);
        let request = SoundRequest {
            sound: "mute",
            motion: "orbit",
            quiet: "34",
            on: true,
            enabled: true,
            previewing: None,
            looping: Some("outgoing-call"),
            action: "preview",
        };
        assert!(!sound_plan(request.clone()).preview);
        assert!(sound_plan(SoundRequest { enabled: false, looping: None, ..request }).preview);
    }

    #[test]
    fn unfinished_text_setup_blocks_first_opening() {
        assert!(!first_opening(false, false, true, false, false, false, false).open);
    }

    #[test]
    fn reordering_networks_does_not_restart_the_service() {
        assert!(!stay_running(vec!["b".into()], Some("a".into()), false, Some(vec!["a".into(), "b".into()]), false).tell);
    }
}

#[test]
fn recording_a_key_and_stopping_a_ring() {
    let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/device_adapters_v1.json")).unwrap();
    for row in cases["chords"].as_array().unwrap() {
        let b = |i: usize| row[i].as_bool().unwrap();
        let key = ShortcutKey { key: 42, primary: b(0), alt: b(1), control: b(2), shift: true };
        assert_eq!(shortcut_chord(key), b(3));
    }
    for row in cases["motion"].as_array().unwrap() {
        let next = sound_motion_change(row[0].as_str().unwrap(), row[1].as_str().unwrap(), row[2].as_str());
        assert_eq!(next.write, row[3].as_bool().unwrap());
        assert_eq!(next.restart, row[4].as_bool().unwrap());
    }
    for row in cases["previewStop"].as_array().unwrap() {
        assert_eq!(sound_stop_preview(row[0].as_str(), row[1].as_bool().unwrap()), row[2].as_bool().unwrap());
    }
    for row in cases["stop"].as_array().unwrap() {
        assert_eq!(sound_stop_loop(row[0].as_str(), row[1].as_str()), row[2].as_bool().unwrap());
    }
    assert_eq!(sound_ready(false, false, true), None);
    assert_eq!(sound_ready(false, false, false).as_deref(), Some("play"));
    assert!(!sound_finish(false, true, true, false).clear_loop);
}
