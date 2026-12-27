//! A circle's small picture travels with the record. Decide when the full
//! file is worth requesting before asking the host to open it.
use super::SpaceKind;
use super::record::{LONGEST_BANNER, LONGEST_PICTURE};
use crate::text::{base64, is_gap};
use crate::{calls, names, wire};

names! {
    pub enum CircleImage { StandIn, Animated, Full }
}
wire! {
    pub struct CircleArtPlan {
        pub name: String,
        pub shape: f64,
        pub full: u32,
        pub most: u32,
        pub lighter: u32,
        pub widths: Vec<u32>,
        pub round: bool,
        pub qualities: Vec<u32>,
        pub upload_ms: i64,
    }
    pub struct CirclePreview {
        pub bytes: Option<Vec<u8>>,
        pub sharp: u32,
        pub evict: bool,
    }
}

calls! {
    now {
        pub fn circle_space_kinds(files: bool, browser: bool) -> Vec<SpaceKind> {
            let mut offered = vec![SpaceKind::Voice, SpaceKind::Text];
            if files {
                offered.push(SpaceKind::Files);
            }
            if !browser {
                offered.push(SpaceKind::Open);
            }
            offered
        }
        pub fn circle_artwork(banner: bool) -> CircleArtPlan {
            let most = if banner { LONGEST_BANNER } else { LONGEST_PICTURE } as u32;
            CircleArtPlan {
                name: if banner { "banner" } else { "picture" }.into(),
                shape: if banner { 3.0 } else { 1.0 },
                full: if banner { 3840 } else { 2048 },
                most,
                lighter: most / 3,
                widths: if banner { vec![480, 420, 360, 300, 240, 192, 150, 120] } else { vec![256, 224, 192, 160, 128, 96, 72, 56, 40] },
                round: !banner,
                qualities: vec![84, 74, 64, 54],
                upload_ms: 2 * crate::time::MINUTE,
            }
        }
        pub fn circle_picture_reason(words: &str) -> String {
            ["Exception: ", "Bad state: ", "StateError: ", "FilesError: "]
                .into_iter()
                .find_map(|p| words.strip_prefix(p))
                .unwrap_or(words)
                .trim_end_matches(|c| c == '.' || is_gap(c))
                .into()
        }
        pub fn circle_picture_name(path: &str) -> String {
            path.rsplit(['/', '\\']).next().unwrap_or_default().into()
        }
        pub fn circle_art_retry(refused: bool, lighter: Option<String>) -> Option<String> {
            lighter.filter(|_| refused)
        }
        /// Read a PNG IHDR or the first JPEG start of frame, skipping
        /// tables and restart markers. A short or broken header gives no width.
        pub fn circle_picture_width(bytes: &[u8]) -> Option<u32> {
            if bytes.len() >= 24 && bytes.starts_with(b"\x89PNG") {
                return Some(u32::from_be_bytes(bytes[16..20].try_into().ok()?));
            }
            let mut rest = bytes.strip_prefix(&[0xff, 0xd8])?;
            while rest.len() >= 9 {
                let step = match (rest[0], rest[1]) {
                    (0xff, 0xff) => 1,
                    (0xff, 0x01 | 0xd0..=0xd9) => 2,
                    (0xff, 0xc0..=0xcf) if !matches!(rest[1], 0xc4 | 0xc8 | 0xcc) => {
                        return Some(u16::from_be_bytes([rest[7], rest[8]]) as u32);
                    }
                    (0xff, _) => 2 + u16::from_be_bytes([rest[2], rest[3]]) as usize,
                    _ => 1,
                };
                rest = rest.get(step..)?;
            }
            None
        }
        pub fn circle_preview(encoded: &str, cached: u32) -> CirclePreview {
            let bytes = base64::decode(encoded);
            let sharp = bytes.as_deref().and_then(circle_picture_width).filter(|w| *w > 0).unwrap_or(160);
            CirclePreview { bytes, sharp, evict: cached >= 32 }
        }
        pub fn circle_image_mode(name: &str, size: f64, pixels: f64, sharp: f64, play: Option<bool>, ticking: bool, motion: bool) -> CircleImage {
            let ending = crate::shared_files::engine::kept_ending(name);
            if ending.len() < name.len() && matches!(ending.to_ascii_lowercase().as_str(), ".apng" | ".gif" | ".webp") {
                if play.unwrap_or(size >= 64.) && ticking && motion { CircleImage::Animated } else { CircleImage::StandIn }
            } else if pixels <= sharp {
                CircleImage::StandIn
            } else {
                CircleImage::Full
            }
        }
        pub fn circle_full_allowed(size: i64) -> bool {
            size <= 32 * 1024 * 1024
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn from_dart_before_switch() {
        let cases: Value = serde_json::from_str(include_str!("../../vectors/circle_artwork_v1.json")).unwrap();
        for row in cases["sizes"].as_array().unwrap() {
            let plan = circle_artwork(row[0].as_bool().unwrap());
            assert_eq!(json!([plan.shape, plan.full, plan.most, plan.widths]), json!([row[1], row[2], row[3], row[4]]));
            assert_eq!(plan.lighter, plan.most / 3);
        }
        for row in cases["width"].as_array().unwrap() {
            let preview = circle_preview(row[0].as_str().unwrap(), 32);
            assert!(preview.evict);
            assert_eq!(json!(circle_picture_width(&preview.bytes.unwrap())), row[1]);
            assert_eq!(preview.sharp as u64, row[1].as_u64().filter(|w| *w > 0).unwrap_or(160));
        }
        for row in cases["mode"].as_array().unwrap() {
            let mode = if circle_full_allowed(row[6].as_i64().unwrap()) {
                circle_image_mode(
                    row[0].as_str().unwrap(),
                    row[1].as_f64().unwrap(),
                    row[2].as_f64().unwrap(),
                    160.,
                    row[3].as_bool(),
                    row[4].as_bool().unwrap(),
                    row[5].as_bool().unwrap(),
                )
            } else {
                CircleImage::StandIn
            };
            assert_eq!(
                match mode {
                    CircleImage::StandIn => "standIn",
                    CircleImage::Full => "full",
                    CircleImage::Animated => "animated",
                },
                row[7],
                "{row}"
            );
        }
        for row in cases["names"].as_array().unwrap() {
            assert_eq!(circle_picture_name(row[0].as_str().unwrap()), row[1]);
        }
        for row in cases["why"].as_array().unwrap() {
            assert_eq!(circle_picture_reason(row[0].as_str().unwrap()), row[1]);
        }
        for row in cases["kinds"].as_array().unwrap() {
            let kinds = circle_space_kinds(row[0].as_bool().unwrap(), row[1].as_bool().unwrap());
            assert_eq!(json!(kinds.iter().map(|k| format!("{k:?}").to_lowercase()).collect::<Vec<_>>()), row[2]);
        }
        for row in cases["retry"].as_array().unwrap() {
            assert_eq!(json!(circle_art_retry(row[0].as_bool().unwrap(), row[1].as_str().map(str::to_owned))), row[2]);
        }
    }
    #[test]
    fn unreadable_preview_uses_the_old_limit() {
        let bad = circle_preview("not a picture", 31);
        assert!(bad.bytes.is_none() && !bad.evict && bad.sharp == 160);
    }
}
