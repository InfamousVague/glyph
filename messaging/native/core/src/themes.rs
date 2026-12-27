//! A custom look is four opaque RGB colours, a name in UTF-8 and an optional face.
use crate::patterns;
use crate::text::{base64, units};
use crate::{calls, wire};

patterns! { CODE = r"GT[12][A-Za-z0-9_-]{18,80}"; }

const FONTS: [&str; 3] = ["arimo", "readable", "mono"];
const NAME: usize = 40;

struct Theme {
    name: String,
    dark: bool,
    colours: [[u8; 3]; 4],
    face: u8,
}

fn lightness(rgb: [u8; 3]) -> f64 {
    let [r, g, b] = rgb.map(|channel| {
        let s = f64::from(channel) / 255.0;
        if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    });
    r * 0.2126 + g * 0.7152 + b * 0.0722
}

fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (x, y) = (lightness(a), lightness(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

impl Theme {
    fn read(text: &str) -> Option<Self> {
        let code = &text[CODE.first(text)?];
        let bytes = base64::from_link(&code[3..])?;
        if !(14..=13 + NAME).contains(&bytes.len()) {
            return None;
        }
        let face = bytes[0] >> 1;
        if (face != 0) != code.starts_with("GT2") || usize::from(face) > FONTS.len() {
            return None;
        }
        let raw = std::str::from_utf8(&bytes[13..]).ok()?;
        if raw.chars().any(|c| c < ' ' || c == '\x7f') {
            return None;
        }
        let name = units::trim(raw);
        let colours = std::array::from_fn(|i| {
            let at = 1 + 3 * i;
            [bytes[at], bytes[at + 1], bytes[at + 2]]
        });
        let [paper, surface, ink, _] = colours;
        if name.is_empty() || contrast(ink, paper) < 3.0 || contrast(ink, surface) < 3.0 {
            return None;
        }
        Some(Self { name: name.into(), dark: bytes[0] & 1 != 0, colours, face })
    }

    fn font(&self) -> Option<&'static str> {
        Some(FONTS[usize::from(self.face.checked_sub(1)?)])
    }

    fn code(&self) -> String {
        let mark = if self.face == 0 { "GT1" } else { "GT2" };
        let mut bytes = vec![u8::from(self.dark) | self.face << 1];
        bytes.extend(self.colours.into_iter().flatten());
        bytes.extend(units::trim(&self.name).bytes().take(NAME));
        format!("{mark}{}", base64::for_link(&bytes))
    }

    fn on_accent(&self) -> [u8; 3] {
        let light = [255; 3];
        let dark = [22, 24, 29];
        let accent = self.colours[3];
        if contrast(accent, light) >= contrast(accent, dark) { light } else { dark }
    }
}

wire! {
    pub struct ThemeColours {
        pub name: String,
        pub dark: bool,
        pub paper: u32,
        pub surface: u32,
        pub ink: u32,
        pub accent: u32,
        pub font: Option<String>,
    }
    pub struct ThemeDetails {
        pub code: String,
        pub problem: Option<String>,
        pub on_accent: u32,
    }
    pub struct ThemeChoice {
        pub used: Option<String>,
        pub before: Option<String>,
        pub bubble: Option<String>,
    }
}

fn rgb(c: u32) -> [u8; 3] {
    let [_, r, g, b] = c.to_be_bytes();
    [r, g, b]
}

fn opaque([r, g, b]: [u8; 3]) -> u32 {
    u32::from_be_bytes([255, r, g, b])
}

impl Theme {
    fn shown(&self) -> ThemeColours {
        let [paper, surface, ink, accent] = self.colours.map(opaque);
        ThemeColours { name: self.name.clone(), dark: self.dark, paper, surface, ink, accent, font: self.font().map(str::to_owned) }
    }
}

fn saved(raw: &str) -> Vec<Theme> {
    let list = serde_json::from_str::<Vec<serde_json::Value>>(raw).unwrap_or_default();
    list.iter().filter_map(|value| Theme::read(value.as_str()?)).collect()
}

calls! {
    now {
        pub fn theme_details(look: ThemeColours) -> ThemeDetails {
            let face = FONTS.iter().position(|f| Some(*f) == look.font.as_deref()).map_or(0, |i| i as u8 + 1);
            let colours = [look.paper, look.surface, look.ink, look.accent].map(rgb);
            let [paper, surface, ink, _] = colours;
            let name = units::trim(&look.name);
            let problem = if name.is_empty() { Some("empty") }
                else if face == 0 && look.font.is_some() { Some("font") }
                else if name.len() > NAME { Some("length") }
                else if contrast(ink, paper) < 3.0 { Some("paper") }
                else if contrast(ink, surface) < 3.0 { Some("surface") }
                else { None };
            let theme = Theme { name: look.name, dark: look.dark, colours, face };
            ThemeDetails { code: theme.code(), problem: problem.map(str::to_owned), on_accent: opaque(theme.on_accent()) }
        }
        pub fn theme_read(text: &str) -> Option<ThemeColours> {
            Some(Theme::read(text)?.shown())
        }
        pub fn theme_saved(raw: &str) -> Vec<ThemeColours> {
            saved(raw).iter().map(Theme::shown).collect()
        }
        /// A local edit can replace an existing code. Shared edits only add or remove a valid code.
        pub fn theme_edit(raw: &str, code: &str, replacing: Option<&str>, add: bool, shared: bool) -> Option<String> {
            let mut codes: Vec<_> = saved(raw).iter().map(Theme::code).collect();
            let value = if shared { Theme::read(code)?.code() } else { code.to_owned() };
            let present = codes.contains(&value);
            if shared && present == add { return None; }
            if !add {
                codes.retain(|s| s != &value);
            } else if let Some(previous) = codes.iter_mut().find(|s| Some(s.as_str()) == replacing) {
                *previous = value;
            } else if !present {
                codes.push(value);
            }
            serde_json::to_string(&codes).ok()
        }
        pub fn theme_choose(used: &str, next: Option<&str>, ghost: bool, bubble: &str, before: &str) -> ThemeChoice {
            let was = Theme::read(used).is_some();
            let (used, before, bubble) = if let Some(code) = next {
                (Some(code.to_owned()), (!was && bubble != "theme").then(|| bubble.to_owned()), (bubble != "theme").then(|| "theme".into()))
            } else if was {
                (Some(String::new()), None, (ghost && bubble == "theme").then(|| before.to_owned()))
            } else {
                (None, None, None)
            };
            ThemeChoice { used, before, bubble }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;

    #[test]
    fn share_codes() {
        let cases = Json::read(include_str!("../vectors/small_v1.json")).unwrap();
        for row in cases.get("looks").unwrap().list().unwrap() {
            let row = row.list().unwrap();
            let bytes = row[1].list().unwrap().iter().map(|b| b.int().unwrap() as u8).collect::<Vec<_>>();
            let code = format!("{}{}", row[0].str().unwrap(), base64::for_link(&bytes));
            let read = Theme::read(&format!("Try this ({code})."));
            assert_eq!(read.as_ref().map(|t| t.name.as_str()), row[2].str());
            assert_eq!(read.as_ref().and_then(Theme::font), row[3].str());
            if let Some(theme) = read {
                assert_eq!(theme.code(), code);
                if theme.name == "Dusk" {
                    assert_eq!(theme.on_accent(), [22, 24, 29]);
                }
            }
        }
    }
}
