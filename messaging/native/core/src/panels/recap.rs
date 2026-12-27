//! Dashboard panel snapshots. The host retains the live handles. All indices
//! returned here refer to the single snapshot supplied to that call.
use crate::{calls, text::units, time::DAY, wire};
use std::collections::HashSet;

pub mod launcher;
pub mod moments;
pub mod selection;

wire! {
    pub struct TileChoice {
        pub kind: String,
        pub network: String,
    }
    pub struct TileSettings {
        pub live: bool,
        pub upcoming: bool,
        pub groups: bool,
        pub rows: Vec<u32>,
        pub choices: Vec<u32>,
    }
    pub struct TileSearch {
        pub show: bool,
        pub results: Vec<u32>,
    }
    pub struct TileMark {
        pub apply: bool,
        pub next: Option<u32>,
    }
    pub struct TileSources {
        pub all: bool,
        pub excluded: bool,
    }
    pub struct TileThread {
        pub key: String,
        pub missed: bool,
    }
    pub struct TileTicks {
        pub missed: Vec<String>,
        pub ticked: Vec<String>,
    }
}

fn indices<T>(values: &[T], keep: impl Fn(&T) -> bool) -> Vec<u32> {
    values.iter().enumerate().filter_map(|(i, v)| keep(v).then_some(i as u32)).collect()
}

calls! {
    now {
        pub fn tile_projection(ids: Vec<&str>) -> Vec<u32> {
            indices(&ids, |id| {
                matches!(*id, "needsReply" | "feed" | "trending" | "followUps" | "media" | "linkEchoes" | "replyBranches" | "topicTides")
            })
        }
        pub fn tile_settings(id: &str, cards: Vec<TileChoice>, networks: Vec<&str>) -> TileSettings {
            let live = matches!(id, "live" | "seatingChart");
            let upcoming = id == "upcoming";
            let mut rows = vec![];
            let mut choices = vec![];
            let mut distinct = HashSet::new();
            if !live && !upcoming {
                let selected: HashSet<_> = networks.into_iter().collect();
                for (i, c) in cards.iter().enumerate() {
                    let matches = match id {
                        "circles" => c.kind == "circle",
                        "dms" => c.kind == "dm",
                        "chats" => c.kind == "chat",
                        _ => true,
                    };
                    if !matches {
                        continue;
                    }
                    distinct.insert(&c.network);
                    rows.push(i as u32);
                    if selected.is_empty() || selected.contains(c.network.as_str()) {
                        choices.push(i as u32);
                    }
                }
                return TileSettings { live, upcoming, groups: distinct.len() > 1 || !selected.is_empty(), rows, choices };
            }
            TileSettings { live, upcoming, groups: false, rows, choices }
        }
        pub fn tile_search(labels: Vec<&str>, query: &str, picker: bool) -> TileSearch {
            let q = if picker { units::trim(query) } else { query }.to_lowercase();
            TileSearch { show: labels.len() > if picker { 6 } else { 8 }, results: indices(&labels, |s| s.to_lowercase().contains(&q)) }
        }
        pub fn tile_source_search(count: u32, query: &str) -> bool {
            count > 8 || !units::trim(query).is_empty()
        }
        pub fn tile_trim(text: Option<&str>) -> Option<String> {
            text.map(|s| units::trim(s).into())
        }
        pub fn tile_weekly(running: bool, until: Option<i64>, now: i64) -> bool {
            // DateTime.isBefore includes the submillisecond part of the instant.
            until.is_none_or(|t| !running && t < now.saturating_sub(DAY * 1000))
        }
        pub fn tile_sources(shown: Vec<bool>) -> TileSources {
            TileSources { all: shown.iter().all(|v| *v), excluded: !shown.is_empty() && !shown.iter().any(|v| *v) }
        }
        pub fn tile_ticks(before: Vec<&str>, rows: Vec<TileThread>) -> TileTicks {
            let before: HashSet<_> = before.into_iter().collect();
            let mut missed = HashSet::new();
            let current = rows.iter().filter(|r| r.missed && missed.insert(&r.key)).map(|r| r.key.clone()).collect();
            let mut seen = HashSet::new();
            let ticked = rows
                .iter()
                .filter(|r| before.contains(r.key.as_str()) && !missed.contains(&r.key) && seen.insert(&r.key))
                .map(|r| r.key.clone())
                .collect();
            TileTicks { missed: current, ticked }
        }
        pub fn tile_mark(same_source: bool, same_pick: bool, selected: bool, ok: bool, marked: u32, unread: u32, position: i64) -> TileMark {
            let apply = same_source && same_pick && selected;
            let next = (apply && ok && marked == 1 && unread > 1).then(|| tile_step(position, 1, unread));
            TileMark { apply, next }
        }
        pub fn tile_step(position: i64, delta: i64, count: u32) -> u32 {
            position.wrapping_add(delta).rem_euclid(i64::from(count.max(1))) as u32
        }
        pub fn tile_summary(editing: bool, visible: Vec<bool>, brief: bool, mentions: bool) -> bool {
            !editing && (brief || mentions) && visible.contains(&true)
        }
        pub fn tile_reminder(messages: Vec<bool>, matches: Vec<bool>) -> Option<u32> {
            messages.into_iter().zip(matches).rposition(|(id, last)| id && last).map(|i| i as u32)
        }
    }
}

#[cfg(test)]
mod tests;
