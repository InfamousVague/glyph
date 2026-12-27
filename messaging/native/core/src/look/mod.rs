//! Choices worn over a built-in look, and the portable files the editor reads.
pub mod activity;
pub mod css;
pub mod desktop;
pub mod host;
pub mod launch;
pub mod log;
pub mod memory;
pub(crate) mod meter;
pub mod profile;
pub mod review;
pub mod usage;
use crate::json::Json;
use crate::text::units;
use crate::{calls, json, wire};

wire! {
    /// Slot numbers let Flutter retain exact MemoryImage byte identities. No file name or photograph crosses on a hit.
    pub struct LookPictureInsert {
        pub slot: u32,
        pub order: Vec<u8>,
        pub evicted: Vec<u8>,
    }
    pub struct LookColours {
        pub name:String, pub dark:bool, pub paper:u32, pub surface:u32, pub ink:u32, pub accent:u32, pub font:Option<String>,
    }
    pub struct LookImport {
        pub colours:Option<LookColours>,pub problem:Option<String>,pub css:Option<String>,pub unknown_font:bool,pub clipped:bool,
    }
    pub struct LookChoice {
        pub built_in:String,pub default_look:String,pub custom:String,pub bubble:String,pub before:String,
    }
    pub struct LookChange { pub key:String,pub value:String,pub quiet:bool }
    pub struct LookPreset {
        pub name:String, pub family:String, pub keyboard:String, pub forced:Option<String>, pub direct:bool,
        pub pack_key:String, pub packs:Vec<String>,
    }
    pub struct LookPicker {
        pub themes:Vec<String>, pub offered:Vec<String>, pub retired:Vec<String>,
    }
}

pub(crate) const LOOKS: &[&str] = &["ghost", "porcelain", "surroundings", "poolTile", "blackCherry", "rose", "orbit", "mist", "lamplight", "sharp"];
const RETIRED: &[&str] = &["phosphor", "dialup", "runestone"];

pub(crate) fn family(name: &str) -> &str {
    if matches!(name, "mist" | "lamplight") { "ghost" } else { name }
}

pub(crate) fn packs(name: &str) -> Vec<&'static str> {
    LOOKS.iter().copied().filter(|&p| p != name && family(p) == name).collect()
}

pub(crate) fn pack_key(name: &str) -> String {
    format!("look_pack_{name}")
}

fn preset(name: &str) -> LookPreset {
    let (name, keyboard, forced, direct) = match name {
        "porcelain" | "poolTile" => (name, "blue", Some("light"), true),
        "surroundings" | "orbit" => (name, "silver", Some("dark"), true),
        "blackCherry" => (name, "pink", Some("dark"), true),
        "rose" => (name, "pink", Some("light"), true),
        "mist" => (name, "ghost", Some("light"), false),
        "lamplight" => (name, "orange", Some("dark"), false),
        "sharp" => (name, "ghost", None, false),
        _ => ("ghost", "white", None, true),
    };
    LookPreset {
        name: name.into(),
        family: family(name).into(),
        keyboard: keyboard.into(),
        forced: forced.map(String::from),
        direct,
        pack_key: pack_key(name),
        packs: packs(name).into_iter().map(String::from).collect(),
    }
}

fn change(key: &str, value: &str, quiet: bool) -> LookChange {
    LookChange { key: key.into(), value: value.into(), quiet }
}

fn pack(look: &LookPreset) -> LookChange {
    change(&pack_key(&look.family), if look.family == look.name { "" } else { &look.name }, true)
}

/// The legacy picker and the settings store must write the same ordered changes.
pub(crate) fn changes(current: &str, chosen: &str, bubble: &str, before: &str, custom: bool, action: &str, value: &str) -> Vec<LookChange> {
    let old = preset(current);
    let displayed = if bubble.is_empty() { if old.name == "orbit" { "theme" } else { "white" } } else { bubble };
    let mut out = Vec::new();
    match action {
        "settle" if RETIRED.contains(&chosen) => {
            out.push(change("theme_bubble", "white", false));
            out.push(change("look", "ghost", false));
            if bubble == "theme" && !custom {
                out.push(change("bubble", before, false));
            }
        }
        "preset" => {
            let new = preset(value);
            if old.name == new.name {
                if chosen.is_empty() {
                    out.push(change("look", &new.name, true));
                }
                return out;
            }
            if old.name == "ghost" && displayed != "theme" {
                out.push(change("bubble_before_look", displayed, false));
            }
            out.extend([pack(&old), pack(&new), change("theme_bubble", &new.keyboard, false), change("look", &new.name, false)]);
            if new.name != "ghost" && bubble != "theme" {
                out.push(change("bubble", "theme", false));
            } else if new.name == "ghost" && bubble == "theme" {
                out.push(change("bubble", before, false));
            }
        }
        _ => {}
    }
    out
}

fn read(text: &str) -> Result<LookImport, &'static str> {
    let raw = Json::read(text).ok_or("file")?;
    if raw.get("ghostlook").and_then(Json::int).ok_or("file")? > 1 {
        return Err("newer");
    }
    let fields = raw.get("colours").and_then(Json::map).ok_or("missing")?;
    let name = units::trim(raw.get_str("name").ok_or("missing")?);
    let dark = raw.get("dark").and_then(Json::bool).ok_or("missing")?;
    let rgb = |key: &str| {
        let digits = fields.get(key).and_then(Json::str).and_then(|s| s.strip_prefix('#')).ok_or("colour")?;
        if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("colour");
        }
        Ok(0xff000000 | u32::from_str_radix(digits, 16).map_err(|_| "colour")?)
    };
    let font = raw.get_str("font").filter(|s| !s.is_empty());
    let face = font.filter(|s| matches!(*s, "arimo" | "readable" | "mono"));
    let colours = LookColours {
        name: name.into(),
        dark,
        paper: rgb("background")?,
        surface: rgb("surface")?,
        ink: rgb("text")?,
        accent: rgb("accent")?,
        font: face.map(String::from),
    };
    if name.chars().any(|c| c.is_ascii_control()) {
        return Err("control");
    }
    if name.is_empty() {
        return Err("name");
    }
    if name.len() > 40 {
        return Err("long");
    }
    let css = raw.get_str("css").filter(|s| !units::trim(s).is_empty());
    Ok(LookImport {
        colours: Some(colours),
        problem: None,
        css: css.map(css::look_css_text),
        unknown_font: font != face,
        clipped: css.is_some_and(|s| units::length(s) > css::LIMIT),
    })
}

calls! {
    now {
        /// The base64 decoder in released builds accepts URL-safe letters and percent-escaped padding.
        pub fn look_picture_bytes(text: &str) -> Option<Vec<u8>> {
            if text.contains('%') {
                return crate::text::base64::decode(&text.replace("%3D","=").replace("%3d","="));
            }
            crate::text::base64::decode(text)
        }

        /// The most recently displayed handle is retained longest.
        pub fn look_picture_hit(order: &[u8], slot: u32) -> Vec<u8> {
            let mut order = order.to_vec();
            if let Some(index) = order.iter().position(|&i| u32::from(i) == slot) {
                let last = order.remove(index);
                order.push(last);
            }
            order
        }

        /// Bound each cache by both count and bytes. Keep even a very large newest picture so the next frame can reuse it.
        pub fn look_picture_insert(files: bool, order: &[u8], costs: Vec<i64>, key: i64, bytes: i64) -> LookPictureInsert {
            let count = if files { 4 } else { 96 };
            let mut total = key.saturating_add(bytes);
            let mut keep = 0;
            for cost in costs.iter().rev().take(count - 1) {
                total = total.saturating_add(*cost);
                if total > 16 << 20 { break; }
                keep += 1;
            }
            let (evicted, retained) = order.split_at(order.len().saturating_sub(keep));
            let slot = (0..=u8::MAX).find(|i|!retained.contains(i)).unwrap();
            let mut order = retained.to_vec();
            order.push(slot);
            LookPictureInsert { slot:u32::from(slot), order, evicted:evicted.to_vec() }
        }

        /// The presets in picker order, including each family's textures.
        pub fn look_presets()->Vec<LookPreset> {
            LOOKS.iter().map(|name|preset(name)).collect()
        }
        /// All the looks in the picker and the smaller set offered directly in Appearance.
        pub fn look_picker() -> LookPicker {
            let all = look_presets();
            LookPicker {
                themes:all.iter().filter(|p|p.direct).map(|p|p.name.clone()).collect(),
                offered:all.iter().filter(|p|p.family==p.name).map(|p|p.name.clone()).collect(),
                retired:RETIRED.iter().copied().map(Into::into).collect(),
            }
        }
        /// A missing or foreign texture falls back to the selected family.
        pub fn look_last(name: &str, kept: &str) -> String {
            if packs(name).contains(&kept) {kept.into()} else {preset(name).name}
        }
        /// Changes in the order in which the keyboard and the screens should see them.
        pub fn look_choose(state:LookChoice,action:&str,value:&str)->Vec<LookChange> {
            let current = if state.built_in.is_empty(){&state.default_look}else{&state.built_in};
            changes(current, &state.built_in, &state.bubble, &state.before, !state.custom.is_empty(), action, value)
        }
        /// Read a .uplinklook or an older .ghostlook. Colours still pass through the theme's contrast check.
        pub fn look_import(text:&str)->LookImport {
            read(text).unwrap_or_else(|why|LookImport{colours:None,problem:Some(why.into()),css:None,unknown_font:false,clipped:false})
        }
        /// The complete .uplinklook text, including its indentation.
        pub fn look_export(theme:LookColours,css:Option<&str>)->String {
            let hex=|v:u32|format!("#{:06X}",v & 0xffffff);
            let colours=json!({"background":hex(theme.paper),"surface":hex(theme.surface),"text":hex(theme.ink),"accent":hex(theme.accent)});
            let file=json!({"ghostlook":1,"name":units::trim(&theme.name),"dark":theme.dark,"colours":colours}).and("font",theme.font)
                .and("css",css.filter(|s|!units::trim(s).is_empty()).map(css::look_css_text));
            let mut text = String::new();
            crate::api::export::pretty(&file, &mut text, 0);
            text
        }
        /// A suggested file name, without directories or control characters.
        pub fn look_filename(name:&str)->String {
            let safe:String=name.chars().filter(|c|c.is_ascii_alphanumeric()||matches!(c,' '|'_'|'-')).collect();
            let plain=safe.split_whitespace().collect::<Vec<_>>().join(" ");
            format!("{}.uplinklook",if plain.is_empty() {"My look"} else {&plain})
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_files_keep_their_colours_and_skip_an_unknown_font() {
        let raw = r##"{"ghostlook":1,"name":" Night ","dark":true,"colours":{"background":"#070809","surface":"#222222","text":"#eeeeee","accent":"#12CD56"},"font":"later"}"##;
        let file = look_import(raw);
        assert!(file.unknown_font);
        let theme = file.colours.unwrap();
        assert_eq!(theme.name, "Night");
        assert_eq!(theme.paper, 0xff070809);
        assert_eq!(look_import(&look_export(theme.clone(), None)).colours, Some(theme));
        assert_eq!(look_import(&raw.replace("#070809", "#+70809")).problem.as_deref(), Some("colour"));
    }
    #[test]
    fn the_keyboard_gets_the_colour_before_the_look() {
        let state = LookChoice {
            built_in: "ghost".into(),
            default_look: "orbit".into(),
            custom: String::new(),
            bubble: "pink".into(),
            before: "blue".into(),
        };
        let got = look_choose(state, "preset", "lamplight");
        assert_eq!(got[0], change("bubble_before_look", "pink", false));
        assert_eq!(got[2], change("look_pack_ghost", "lamplight", true));
        assert_eq!(got[3], change("theme_bubble", "orange", false));
        assert_eq!(got[5], change("bubble", "theme", false));
    }
}

#[cfg(test)]
mod picture_tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn recorded_picture_bytes_and_handles() {
        let cases = Json::read(include_str!("../../vectors/look_pictures_v1.json")).unwrap();
        for files in [true, false] {
            let mut handles = HashMap::<u8, (&str, i64)>::new();
            let mut order = vec![];
            for case in cases.list().unwrap() {
                let row = case.list().unwrap();
                if row[0].str() == Some("decode") {
                    let expected = row[2].list().map(|bytes| bytes.iter().map(|n| n.int().unwrap() as u8).collect::<Vec<u8>>());
                    assert_eq!(look_picture_bytes(row[1].str().unwrap()), expected);
                    continue;
                }
                if row[1].bool() != Some(files) {
                    continue;
                }
                let key = row[2].str().unwrap();
                let hit = handles.iter().find(|(_, h)| h.0 == key).map(|(&i, _)| i);
                assert_eq!(hit.is_some(), row[4].bool().unwrap());
                if let Some(slot) = hit {
                    order = look_picture_hit(&order, slot.into());
                } else {
                    let bytes = row[3].int().unwrap();
                    let length = units::length(key) as i64;
                    let costs = order.iter().map(|i| handles[i].1).collect();
                    let result = look_picture_insert(files, &order, costs, length, bytes);
                    for id in result.evicted {
                        handles.remove(&id);
                    }
                    handles.insert(result.slot as u8, (key, length + bytes));
                    order = result.order;
                }
                assert_eq!(handles.len(), order.len());
                assert_eq!(order.len() as i64, row[5].int().unwrap());
                assert_eq!(handles[&order[0]].0, row[6].str().unwrap());
                assert_eq!(handles[order.last().unwrap()].0, row[7].str().unwrap());
            }
        }
    }
}
