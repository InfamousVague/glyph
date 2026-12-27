//! Input events for a chord. The computer supplies the platform, drives the socket and waits for key repeat.
use super::modifier;
use crate::json::Json;
use crate::text::units;
use crate::{calls, json, wire};

wire! {
    pub struct BrowserChord {
        pub error:Option<String>, pub down:Vec<String>, pub repeat:Option<String>, pub up:Vec<String>,
    }
}

struct Key {
    name: String,
    code: String,
    vk: i64,
    text: Option<String>,
}
impl Key {
    fn event(&self, kind: &str, mask: i64) -> Json {
        json!({"type":kind,"key":self.name.as_str(),"code":self.code.as_str(),"windowsVirtualKeyCode":self.vk,"modifiers":mask})
    }
}

fn key(name: &str) -> Option<Key> {
    let lower = name.to_ascii_lowercase();
    let named = match lower.as_str() {
        "enter" | "return" => Some(("Enter", "Enter", 13, Some("\r"))),
        "tab" => Some(("Tab", "Tab", 9, None)),
        "escape" | "esc" => Some(("Escape", "Escape", 27, None)),
        "backspace" => Some(("Backspace", "Backspace", 8, None)),
        "delete" | "del" => Some(("Delete", "Delete", 46, None)),
        "arrowup" | "up" => Some(("ArrowUp", "ArrowUp", 38, None)),
        "arrowdown" | "down" => Some(("ArrowDown", "ArrowDown", 40, None)),
        "arrowleft" | "left" => Some(("ArrowLeft", "ArrowLeft", 37, None)),
        "arrowright" | "right" => Some(("ArrowRight", "ArrowRight", 39, None)),
        "home" => Some(("Home", "Home", 36, None)),
        "end" => Some(("End", "End", 35, None)),
        "pageup" | "page_up" => Some(("PageUp", "PageUp", 33, None)),
        "pagedown" | "page_down" => Some(("PageDown", "PageDown", 34, None)),
        "insert" => Some(("Insert", "Insert", 45, None)),
        "space" | "spacebar" => Some((" ", "Space", 32, Some(" "))),
        "capslock" => Some(("CapsLock", "CapsLock", 20, None)),
        "shift" => Some(("Shift", "ShiftLeft", 16, None)),
        "ctrl" | "control" => Some(("Control", "ControlLeft", 17, None)),
        "alt" | "option" | "opt" => Some(("Alt", "AltLeft", 18, None)),
        "meta" | "cmd" | "command" | "super" | "win" | "windows" => Some(("Meta", "MetaLeft", 91, None)),
        _ => None,
    };
    if let Some((name, code, vk, text)) = named {
        return Some(Key { name: name.into(), code: code.into(), vk, text: text.map(String::from) });
    }
    if let Some(f) = lower.strip_prefix('f').and_then(|s| s.parse::<i64>().ok()).filter(|f| (1..=12).contains(f) && lower == format!("f{f}")) {
        return Some(Key { name: format!("F{f}"), code: format!("F{f}"), vk: 111 + f, text: None });
    }
    let mut chars = name.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let (code, vk) = if c.is_ascii_alphabetic() {
        let cap = c.to_ascii_uppercase();
        (format!("Key{cap}"), cap as i64)
    } else if c.is_ascii_digit() {
        (format!("Digit{c}"), c as i64)
    } else {
        let (code, vk) = match name {
            "-" => ("Minus", 189),
            "=" => ("Equal", 187),
            "[" => ("BracketLeft", 219),
            "]" => ("BracketRight", 221),
            "\\" => ("Backslash", 220),
            ";" => ("Semicolon", 186),
            "'" => ("Quote", 222),
            "," => ("Comma", 188),
            "." => ("Period", 190),
            "/" => ("Slash", 191),
            "`" => ("Backquote", 192),
            " " => ("Space", 32),
            _ => ("", 0),
        };
        (code.into(), vk)
    };
    Some(Key { name: name.into(), code, vk, text: Some(name.into()) })
}

fn events(chord: &str, mac: bool) -> BrowserChord {
    let mut plan = BrowserChord { error: None, down: vec![], repeat: None, up: vec![] };
    let trimmed = units::trim(chord);
    if trimmed.is_empty() {
        return plan;
    }
    let mut parts = if trimmed == "+" {
        vec!["+"]
    } else if let Some(rest) = trimmed.strip_suffix("++") {
        rest.split('+').chain(["+"]).collect()
    } else {
        trimmed.split('+').collect()
    };
    let name = units::trim(parts.pop().unwrap_or_default());
    let mut held = vec![];
    let mut mods = 0;
    for part in parts {
        let Some((bit, k)) = modifier(part).zip(key(units::trim(part))) else {
            plan.error = Some(format!("Error: \"{part}\" in \"{chord}\" is not a modifier; use ctrl, shift, alt or meta."));
            return plan;
        };
        mods |= bit;
        held.push((bit, k));
    }
    let Some(mut k) = key(name) else {
        plan.error = Some(format!(
            "Error: \"{name}\" is not a key this browser knows. Use names such as Enter, Tab, Escape, Backspace, Delete, ArrowDown, PageDown, Home, F5 or a single character."
        ));
        return plan;
    };
    if mods & 8 != 0 && k.text.as_ref().is_some_and(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_lowercase()) {
        k.name.make_ascii_uppercase();
        k.text = Some(k.name.clone());
    }
    let mut command = None;
    if mods & 6 != 0 && k.code.starts_with("Key") {
        if mac {
            command = match k.code.as_str() {
                "KeyA" => Some("selectAll"),
                "KeyC" => Some("copy"),
                "KeyX" => Some("cut"),
                "KeyV" => Some("paste"),
                "KeyZ" if mods & 8 == 0 => Some("undo"),
                "KeyZ" | "KeyY" => Some("redo"),
                _ => None,
            };
        } else if mods & 4 != 0 {
            mods = (mods & !4) | 2;
        }
    }
    if mods & 7 != 0 {
        k.text = None;
    }
    let mut mask = 0;
    for (bit, h) in &held {
        mask |= *bit;
        plan.down.push(h.event("rawKeyDown", mask).to_string());
    }
    let event = k
        .event(if k.text.is_some() { "keyDown" } else { "rawKeyDown" }, mods)
        .and("text", k.text.as_deref())
        .and("unmodifiedText", k.text.as_deref());
    plan.repeat = Some(event.clone().and("autoRepeat", Some(true)).to_string());
    plan.down.push(event.and("commands", command.map(|c| vec![c])).to_string());
    plan.up.push(k.event("keyUp", mods).to_string());
    for (bit, h) in held.into_iter().rev() {
        mask &= !bit;
        plan.up.push(h.event("keyUp", mask).to_string());
    }
    plan
}

calls! {
    now {
        /// Ordered key events, with a separate repeat that does not replay editing commands.
        pub fn driver_chord(chord:&str,mac:bool)->BrowserChord{events(chord,mac)}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn browser_keys() {
        let redo = events("cmd+shift+z", true);
        assert!(redo.down[2].contains("redo"));
        assert!(!redo.repeat.unwrap().contains("commands"));
        assert!(redo.up[2].contains("\"modifiers\":0"));
        assert!(events("cmd+c", false).down[1].contains("\"modifiers\":2"));
        assert!(events("ctrl++", false).down[1].contains("\"key\":\"+\""));
        assert!(events("f12", false).down[0].contains("\"F12\""));
        assert!(events("shift+unknown", false).down.is_empty());
    }
}
