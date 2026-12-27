//! Installed home widgets need only their selected data sources. Tap handlers
//! resolve against a fresh, authorized snapshot after the local inbox hydrates.
use super::indices;
use crate::{calls, panels::live::LiveRoom, text::units, wire};
use std::collections::HashSet;

wire! {
    pub struct TileBoot {
        pub load: bool,
        pub clear: bool,
    }
    pub struct TileWait {
        pub tries: u32,
        pub delay: u32,
        pub dashboard: bool,
    }
    pub struct TileFetch {
        pub drafts: bool,
        pub lounge: bool,
        pub next: bool,
        pub networks: bool,
        pub followups: bool,
        pub changes: bool,
        pub rewind: bool,
    }
    pub struct TileMessage {
        pub kind: String,
        pub missed: bool,
        pub network: String,
    }
    pub struct TileNetwork {
        pub id: String,
        pub enabled: bool,
        pub soon: bool,
    }
    pub struct TileNetworks {
        pub ready: Vec<u32>,
        pub ids: Vec<String>,
    }
    pub struct TileDrafts {
        pub local: bool,
        pub stored: bool,
    }
    pub struct TileFavorite {
        pub accepts: bool,
        pub pinned: bool,
    }
    pub struct TileSchedule {
        pub included: bool,
        pub stuck: bool,
    }
}

calls! {
    now {
        pub fn tile_boot(installed: bool, locked: bool, previews: bool, active: bool) -> TileBoot {
            let load = installed && !locked && previews;
            TileBoot { load, clear: !load && (active || installed) }
        }
        pub fn tile_publish(same_owner: bool, locked: bool, previews: bool) -> bool {
            same_owner && !locked && previews
        }
        pub fn tile_wait(id: &str) -> TileWait {
            TileWait { tries: 20, delay: 150, dashboard: id == "dashboard" }
        }
        pub fn tile_ready(reading: bool, permitted: bool) -> bool {
            !reading && permitted
        }
        pub fn tile_fetch(kinds: Vec<&str>, owner: bool) -> TileFetch {
            TileFetch {
                drafts: kinds.contains(&"drafts"),
                lounge: kinds.contains(&"lounge"),
                next: kinds.contains(&"next"),
                networks: kinds.contains(&"networks"),
                followups: kinds.contains(&"followups"),
                changes: kinds.contains(&"changes"),
                rewind: owner && kinds.contains(&"rewind"),
            }
        }
        pub fn tile_messages(rows: Vec<TileMessage>, unread: Option<&str>, network: Option<&str>) -> Vec<u32> {
            indices(&rows, |r| unread.is_none_or(|kind| r.kind == kind && r.missed) && network.is_none_or(|id| r.network == id))
        }
        pub fn tile_networks(networks: Vec<TileNetwork>, cards: Vec<&str>) -> TileNetworks {
            let ready = indices(&networks, |n| n.enabled && !n.soon);
            // As in the host map, duplicate network IDs retain the first position
            // while the last adapter for that ID receives the tap.
            let mut seen = HashSet::new();
            let ids = std::iter::once("uplink")
                .chain(ready.iter().map(|i| networks[*i as usize].id.as_str()))
                .chain(cards.contains(&"text").then_some("text"))
                .filter(|id| seen.insert(*id))
                .map(String::from)
                .collect();
            TileNetworks { ready, ids }
        }
        pub fn tile_schedule(rows: Vec<TileSchedule>) -> Vec<u32> {
            indices(&rows, |r| !r.stuck && r.included)
        }
        pub fn tile_quiet(visible: Vec<bool>) -> Vec<u32> {
            indices(&visible, |shown| !*shown)
        }
        pub fn tile_spaces(rooms: Vec<LiveRoom>) -> Vec<u32> {
            indices(&rooms, LiveRoom::allowed)
        }
        pub fn tile_drafts(local: Option<&str>, stored: Option<&str>) -> TileDrafts {
            TileDrafts {
                local: local.is_some_and(|s| !units::trim(s).is_empty()),
                stored: stored != local && stored.is_some_and(|s| !units::trim(s).is_empty()),
            }
        }
        pub fn tile_copies(local: Option<&str>, stored: Option<&str>, texts: Vec<&str>) -> Vec<u32> {
            indices(&texts, |text| Some(*text) != local && Some(*text) != stored)
        }
        pub fn tile_favorites(rows: Vec<TileFavorite>, configured: bool) -> Vec<u32> {
            indices(&rows, |r| r.accepts && (configured || r.pinned))
        }
        pub fn tile_replies(texts: Vec<String>) -> Vec<String> {
            texts.into_iter().take(3).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn old() -> Value {
        serde_json::from_str(include_str!("../../../vectors/tldr_launcher_actions_v1.json")).unwrap()
    }

    #[test]
    fn cached_data_and_cold_start() {
        let mut access = vec![];
        for owner in [true, false] {
            for locked in [true, false] {
                for preview in [true, false] {
                    access.push(tile_publish(owner, locked, preview));
                }
            }
        }
        assert_eq!(json!(access), old()["access"]);
        for active in [true, false] {
            assert_eq!(tile_boot(false, false, true, active), TileBoot { load: false, clear: active });
            assert!(tile_boot(true, true, true, active).clear);
            assert!(tile_boot(true, false, true, active).load);
        }
        let mut steps = vec![];
        for current in [true, false] {
            for id in ["dashboard", "chat"] {
                let wait = tile_wait(id);
                assert_eq!(json!(wait.tries * wait.delay), old()["fallbackMs"]);
                for ready in [true, false] {
                    steps.push(if !current {
                        "wait"
                    } else if wait.dashboard {
                        "finish"
                    } else if tile_ready(!ready, true) {
                        "read"
                    } else {
                        "wait"
                    });
                }
            }
        }
        assert_eq!(json!(steps), old()["wait"]);
        assert!(!tile_ready(false, false));
        assert!(!tile_fetch(vec!["rewind"], false).rewind);
        assert!(tile_fetch(vec!["rewind"], true).rewind);
    }

    #[test]
    fn network_and_unread_destinations() {
        let nets =
            ["alpha", "uplink", "beta", "disabled", "soon"].map(|id| TileNetwork { id: id.into(), enabled: id != "disabled", soon: id == "soon" });
        let rows = [("dm", true, "alpha"), ("dm", false, "text"), ("circle", true, "alpha")].map(|(kind, missed, network)| TileMessage {
            kind: kind.into(),
            missed,
            network: network.into(),
        });
        let view = tile_networks(nets.to_vec(), rows.iter().map(|r| r.network.as_str()).collect());
        assert_eq!(view.ready, [0, 1, 2]);
        assert_eq!(json!(view.ids), old()["networks"]);
        assert_eq!(json!(tile_messages(rows.to_vec(), Some("dm"), None)), old()["unread"]);
        assert_eq!(json!(tile_messages(rows.to_vec(), None, Some("alpha"))), old()["recent"]);
        assert_eq!(tile_schedule(vec![TileSchedule { included: true, stuck: true }, TileSchedule { included: true, stuck: false }]), [1]);
    }

    #[test]
    fn favorites_and_drafts_preserve_original_whitespace() {
        let mut drafts = vec![];
        for local in [None, Some("one"), Some(" ")] {
            for stored in [Some("one"), Some("two")] {
                let d = tile_drafts(local, stored);
                drafts.push(json!([d.local, d.stored, tile_copies(local, stored, vec!["one", "two", " one", ""])]));
            }
        }
        assert_eq!(json!(drafts), old()["drafts"]);
        let mut favorites = vec![];
        for configured in [true, false] {
            for accepts in [true, false] {
                for pinned in [true, false] {
                    favorites.push(!tile_favorites(vec![TileFavorite { accepts, pinned }], configured).is_empty());
                }
            }
        }
        assert_eq!(json!(favorites), old()["favorites"]);
        assert_eq!(tile_replies(vec![String::new(); 4]).len(), 3);
    }
}
