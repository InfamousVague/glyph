//! Desktop command entry. The prefix chooses the type of search except inside
//! a local collection. Enter follows the row already displayed on the device.
use super::query::SearchKind;
use crate::{
    calls,
    text::{is_gap, units},
    wire,
};
use unicode_segmentation::UnicodeSegmentation;

wire! {
    pub struct PaletteTyped {
        pub text: String,
        pub kind: SearchKind,
        pub scoped: bool,
        pub local: bool,
        pub panel: bool,
        pub pending: bool,
        pub filters: bool,
        pub collection: bool,
        pub plain: Option<String>,
    }
    pub struct PaletteInput {
        pub prefix: Option<SearchKind>,
        pub kind: SearchKind,
        pub original: String,
        pub query: String,
        pub plain: String,
        pub advanced: bool,
        pub choosing: bool,
        pub home: bool,
        pub contacts: bool,
        pub clear_read: bool,
    }
    pub struct PaletteAnswerPlan {
        pub newest: bool,
        pub keep: bool,
    }
    pub struct PalettePosition {
        pub cursor: i32,
        pub provisional: bool,
        pub windowed: bool,
    }
}

fn input(typed: PaletteTyped) -> PaletteInput {
    use SearchKind::*;
    let text = units::trim(&typed.text);
    let prefix = if typed.panel || typed.local {
        None
    } else {
        match text.graphemes(true).next() {
            Some("@") => Some(People),
            Some("#") => Some(Spaces),
            Some(">") => Some(Actions),
            _ => None,
        }
    };
    let kind = prefix.unwrap_or(typed.kind);
    let strip = if typed.local { kind == People && text.starts_with('@') } else { text.starts_with(['@', '#', '>']) };
    let original = if strip { text[1..].trim_start_matches(is_gap) } else { text }.to_owned();
    let plain = typed.plain.unwrap_or_else(|| original.clone());
    let choosing = typed.panel || typed.pending;
    let query = if choosing { String::new() } else { plain.clone() };
    let unrestricted = !choosing && !typed.filters && !typed.collection && !typed.scoped;
    let home = unrestricted && kind == All && query.is_empty();
    let contacts = unrestricted && matches!(kind, All | People);
    let advanced = !typed.local && matches!(kind, All | Messages | Files);
    let clear_read = !original.contains(':');
    PaletteInput { prefix, kind, original, query, plain, advanced, choosing, home, contacts, clear_read }
}

calls! {
    now {
        pub fn palette_input(typed: PaletteTyped) -> PaletteInput {
            input(typed)
        }
        pub fn palette_reload_delay() -> u32 {
            300
        }
        pub fn palette_kinds(scoped: bool, plugins: bool) -> Vec<SearchKind> {
            use SearchKind::*;
            SearchKind::ALL.iter().copied().filter(|&it| if scoped { matches!(it, All | Messages | Files) } else { it != Plugins || plugins }).collect()
        }
        pub fn palette_scope_kind(saved: Option<SearchKind>, local: Option<SearchKind>, files: bool) -> SearchKind {
            saved.or(local).unwrap_or(if files { SearchKind::Files } else { SearchKind::Messages })
        }
        pub fn palette_run(id: &str, ranking: bool, enabled: bool, present: bool, blocked: bool, same: bool) -> String {
            if ranking || !enabled || !present || blocked || !same {
                ""
            } else if id.starts_with("quick:") || id == "do:search-current" {
                "run"
            } else if id == "key:search" {
                "reset"
            } else {
                "close"
            }
            .into()
        }
        pub fn palette_answer(asked: Option<i64>, told: Option<i64>, received: i64, ranking: bool) -> Option<PaletteAnswerPlan> {
            let newest = asked? == received;
            (newest || told == Some(received)).then_some(PaletteAnswerPlan { newest, keep: !newest || !ranking })
        }
        pub fn palette_position(
            ids: Vec<String>,
            enabled: Vec<bool>,
            keep: Option<&str>,
            searching: bool,
            answer: bool,
            kind: SearchKind,
            choosing: bool,
        ) -> PalettePosition {
            let held = keep.and_then(|keep| ids.iter().zip(&enabled).position(|(id, on)| id == keep && *on));
            let cursor = held.or_else(|| enabled.iter().position(|on| *on)).map_or(-1, |i| i as i32);
            PalettePosition {
                cursor,
                provisional: held.is_none() && searching,
                windowed: answer && kind == SearchKind::Messages && !choosing && ids.len() > 16,
            }
        }
        pub fn palette_move(enabled: Vec<bool>, cursor: i32, delta: i32, edge: bool) -> Option<u32> {
            let mut next = if edge { if delta > 0 { -1 } else { 0 } } else { i64::from(cursor) };
            for _ in 0..enabled.len() {
                next = (next + i64::from(delta)).rem_euclid(enabled.len() as i64);
                if enabled[next as usize] {
                    return Some(next as u32);
                }
            }
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;
    #[test]
    fn recorded_prefixes_and_moves() {
        let data = Json::read(include_str!("../../vectors/command_preview_v1.json")).unwrap();
        for item in data.get("input").unwrap().list().unwrap() {
            let [text, kind, i, prefix, got, original, advanced] = item.list().unwrap() else { panic!() };
            let i = i.int().unwrap();
            let value = input(PaletteTyped {
                text: text.str().unwrap().into(),
                kind: SearchKind::ALL[kind.int().unwrap() as usize],
                scoped: i & 1 != 0,
                local: i & 1 != 0,
                panel: i & 2 != 0,
                pending: false,
                filters: false,
                collection: false,
                plain: None,
            });
            assert_eq!(value.prefix.map(|k| k as i64), prefix.int());
            assert_eq!(value.kind as i64, got.int().unwrap());
            assert_eq!(value.original, original.str().unwrap());
            assert_eq!(value.advanced, advanced.bool().unwrap());
        }
        for (i, moves) in data.get("moves").unwrap().list().unwrap().iter().enumerate() {
            let enabled = (0..4).map(|j| i & (1 << j) != 0).collect::<Vec<_>>();
            let mut values = moves.list().unwrap().iter();
            for edge in [false, true] {
                for delta in [-1, 1] {
                    for at in -1..4 {
                        assert_eq!(palette_move(enabled.clone(), at, delta, edge).map(i64::from), values.next().unwrap().int());
                    }
                }
            }
        }
    }
    #[test]
    fn do_not_open_stale_results() {
        assert!(palette_answer(Some(3), Some(2), 1, true).is_none());
        assert!(palette_answer(Some(3), Some(2), 2, true).unwrap().keep);
        assert!(!palette_answer(Some(3), Some(2), 3, true).unwrap().keep);
        assert_eq!(palette_run("quick:me", true, true, true, false, true), "");
        assert_eq!(palette_run("chat", false, true, false, false, true), "");
        assert_eq!(palette_run("chat", false, true, true, true, true), "");
        assert_eq!(palette_run("chat", false, true, true, false, false), "");
        assert_eq!(palette_run("chat", false, true, true, false, true), "close");
    }
}
