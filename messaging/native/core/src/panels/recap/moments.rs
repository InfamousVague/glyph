//! Select versions and recipients before the dashboard draws its topic and
//! call panels. Neither transcripts nor recording paths are needed here.
use super::indices;
use crate::{calls, wire};
use std::{cmp::Reverse, collections::HashMap};

wire! {
    pub struct TileControlsInput {
        pub stacked: bool,
        pub rtl: bool,
        pub index: i64,
        pub count: i64,
        pub x: i64,
        pub y: i64,
        pub width: i64,
        pub height: i64,
        pub min_width: i64,
        pub min_height: i64,
        pub max_height: i64,
    }
    pub struct TileReference {
        pub version: String,
        pub provider: String,
        pub chat: String,
        pub at: i64,
        pub draft: bool,
    }
    pub struct TileChange {
        pub before: u32,
        pub after: u32,
        pub recipients: Vec<u32>,
        pub fallback: bool,
    }
    pub struct TileWork {
        pub known: bool,
        pub changed: bool,
    }
    pub struct TileRecording {
        pub mixed: bool,
        pub files: bool,
        pub reader: bool,
    }
    pub struct TileLine {
        pub who: String,
        pub start: i64,
        pub end: i64,
    }
    pub struct TileSpeaker {
        pub name: String,
        pub lines: Vec<u32>,
    }
    pub struct TileWeek {
        pub total: i64,
        pub done: i64,
        pub share: f64,
        pub percent: Option<u32>,
        pub issue: bool,
        pub unavailable: bool,
    }
    pub struct TileControls {
        pub up: bool,
        pub down: bool,
        pub left: bool,
        pub right: bool,
        pub wider: bool,
        pub narrower: bool,
        pub taller: bool,
        pub shorter: bool,
    }
}

// Dart maps keep the first position on replacement. A person can share
// several earlier messages in a single chat; the last one supplies its label.
fn put<K: std::hash::Hash + Eq>(seen: &mut HashMap<K, usize>, items: &mut Vec<u32>, key: K, i: u32) {
    if let Some(&index) = seen.get(&key) {
        items[index] = i;
    } else {
        seen.insert(key, items.len());
        items.push(i);
    }
}

calls! {
    now {
        pub fn tile_change(versions: Vec<&str>, sources: Vec<Option<TileReference>>, earlier: &str, later: &str) -> Option<TileChange> {
            let mut by_version = HashMap::new();
            let mut valid = vec![];
            for (i, (version, source)) in versions.into_iter().zip(&sources).enumerate() {
                if source.as_ref().is_some_and(|s| s.version == version) {
                    put(&mut by_version, &mut valid, version, i as u32);
                }
            }
            let before = valid[*by_version.get(earlier)?];
            let after = valid[*by_version.get(later)?];
            let cutoff = sources[after as usize].as_ref()?.at;
            let mut chats = HashMap::new();
            let mut recipients = vec![];
            for i in valid {
                let r = sources[i as usize].as_ref()?;
                if r.draft && r.at < cutoff {
                    put(&mut chats, &mut recipients, (&r.provider, &r.chat), i);
                }
            }
            let fallback = recipients.is_empty();
            if fallback {
                recipients.push(before);
            }
            Some(TileChange { before, after, recipients, fallback })
        }
        pub fn tile_changes(scoped: bool, items: bool, changed: Vec<bool>) -> Vec<u32> {
            if scoped || !items { vec![] } else { indices(&changed, |changed| *changed) }
        }
        pub fn tile_versions(active: bool, before: Option<&str>, after: Option<&str>, earlier: &str, later: &str) -> bool {
            active && before == Some(earlier) && after == Some(later)
        }
        pub fn tile_progress_only(previous: u32, now: Vec<TileWork>) -> bool {
            previous as usize == now.len() && now.iter().all(|r| r.known) && now.iter().any(|r| r.changed)
        }
        pub fn tile_recordings(rows: Vec<TileRecording>) -> Vec<u32> {
            indices(&rows, |r| !r.mixed && r.files && r.reader)
        }
        pub fn tile_playback(owner: bool, available: bool, reader: bool) -> bool {
            owner && available && reader
        }
        pub fn tile_rewind(owner: bool, network: bool) -> bool {
            owner && !network
        }
        pub fn tile_speakers(active: Option<&str>, lines: Vec<TileLine>) -> Vec<TileSpeaker> {
            let mut speakers: Vec<TileSpeaker> = vec![];
            for name in active.into_iter().chain(lines.iter().map(|l| l.who.as_str())) {
                if speakers.iter().any(|s| s.name == name) {
                    continue;
                }
                speakers.push(TileSpeaker { name: name.into(), lines: indices(&lines, |l| l.who == name && l.start < l.end) });
                if speakers.len() == 3 {
                    break;
                }
            }
            speakers
        }
        pub fn tile_depth(depths: Vec<u32>) -> Vec<u32> {
            let mut rows: Vec<_> = (0..depths.len() as u32).collect();
            rows.sort_by_key(|i| Reverse(depths[*i as usize]));
            rows
        }
        pub fn tile_recent(count: u32) -> Vec<u32> {
            (0..count.min(crate::recaps::asked::MOST as u32)).rev().collect()
        }
        pub fn tile_week(collecting: bool, total: i64, done: i64, gaps: bool, failure: bool, unavailable: bool) -> TileWeek {
            let total = if collecting { 0 } else { total };
            let done = if total == 0 { 0 } else { done };
            let share = if total == 0 { 0.0 } else { done as f64 / total as f64 };
            let percent = (total != 0).then(|| if total == done { 100 } else { (share * 100.0).round().clamp(0.0, 99.0) as u32 });
            let unavailable = unavailable && done < total;
            TileWeek { total, done, share, percent, issue: gaps || failure || unavailable, unavailable }
        }
        pub fn tile_partial(summarized: i64, total: i64) -> bool {
            summarized > 0 && summarized < total
        }
        pub fn tile_direct(group: bool, people: Option<u32>) -> bool {
            !group && people.is_none_or(|count| count == 1)
        }
        pub fn tile_summary_source(task: Option<&str>, thinking: bool, visible: bool, running: bool) -> String {
            if matches!(task, Some("prefetch" | "map" | "unread" | "manual" | "trial")) {
                "task"
            } else if thinking && task != Some("week") {
                "day"
            } else if visible && running {
                "week"
            } else {
                ""
            }
            .into()
        }
        pub fn tile_controls(input: TileControlsInput) -> TileControls {
            let TileControlsInput { stacked, rtl, index, count, x, y, width, height, min_width, min_height, max_height } = input;
            let end = x.saturating_add(width);
            TileControls {
                up: if stacked { index > 0 } else { y > 0 },
                down: !stacked || index < count.saturating_sub(1),
                left: !stacked && if rtl { end < 12 } else { x > 0 },
                right: !stacked && if rtl { x > 0 } else { end < 12 },
                wider: !stacked && width < 12,
                narrower: !stacked && width > min_width,
                taller: height < max_height,
                shorter: height > min_height,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn old() -> Value {
        serde_json::from_str(include_str!("../../../vectors/tldr_moments_v1.json")).unwrap()
    }

    #[test]
    fn missing_and_replaced_versions_never_offer_the_wrong_chat() {
        let sources = [("a", 1, true), ("b", 2, true), ("a", 3, true), ("c", 4, true), ("d", 1, false)]
            .map(|(chat, at, draft)| Some(TileReference { version: format!("{chat}{at}"), provider: "p".into(), chat: chat.into(), at, draft }));
        let versions = vec!["a1", "b2", "a3", "c4", "d1"];
        let plan = tile_change(versions.clone(), sources.to_vec(), "a1", "c4").unwrap();
        assert_eq!(json!(plan.recipients), old()["earlier"]);
        assert!(!plan.fallback);
        let plan = tile_change(versions.clone(), sources.to_vec(), "b2", "a1").unwrap();
        assert!(plan.fallback);
        assert_eq!(plan.recipients, [1]);
        assert!(tile_change(versions, sources.to_vec(), "a1", "edited").is_none());
        assert!(!tile_versions(true, Some("v1"), None, "v1", "v2"));
        assert_eq!(tile_changes(false, true, vec![true; 15]).len(), 15);
    }
    #[test]
    fn progress_speakers_and_access_match_the_dart_snapshot() {
        let same = TileWork { known: true, changed: false };
        let moved = TileWork { known: true, changed: true };
        let new = TileWork { known: false, changed: true };
        let progress =
            [vec![same.clone(), same.clone()], vec![same.clone(), moved.clone()], vec![moved], vec![new, same]].map(|v| tile_progress_only(2, v));
        assert_eq!(json!(progress), old()["progress"]);
        let lines =
            [("b", 0, 1), ("b", 10, 10), ("a", 1, 2), ("c", 2, 3), ("d", 3, 4)].map(|(who, start, end)| TileLine { who: who.into(), start, end });
        let speakers =
            [None, Some("d"), Some("a")].map(|a| tile_speakers(a, lines.to_vec()).into_iter().map(|s| (s.name, s.lines)).collect::<Vec<_>>());
        assert_eq!(json!(speakers), old()["speakers"]);
        assert!(!tile_playback(true, true, false));
        assert!(!tile_rewind(true, true));
        assert!(tile_recordings(vec![TileRecording { mixed: true, files: true, reader: true }]).is_empty());
    }
    #[test]
    fn progress_rounding_order_and_editor_controls() {
        let mut percentages = vec![];
        for total in [0, 1000] {
            for done in [0, 50, 65, 999, 1000] {
                percentages.push(tile_week(false, total, done, false, false, false).percent);
            }
        }
        assert_eq!(json!(percentages), old()["percent"]);
        assert!(!tile_week(true, 10, 9, false, false, true).issue);
        assert_eq!(tile_summary_source(Some("week"), true, true, true), "week");
        assert_eq!(json!(tile_depth(vec![1, 4, 3, 4, 5])), old()["depth"]);
        assert_eq!(json!([0, 2, 21].map(tile_recent)), old()["recent"]);
        let mut actions = vec![];
        for stacked in [true, false] {
            for rtl in [true, false] {
                for x in [0, 8] {
                    let c = tile_controls(TileControlsInput {
                        stacked,
                        rtl,
                        index: 0,
                        count: 1,
                        x,
                        y: x,
                        width: 4,
                        height: 2,
                        min_width: 3,
                        min_height: 2,
                        max_height: 3,
                    });
                    assert!(c.taller && !c.shorter);
                    actions.push([c.up, c.down, c.left, c.right, c.wider, c.narrower]);
                }
            }
        }
        assert_eq!(json!(actions), old()["editor"]);
    }
}
