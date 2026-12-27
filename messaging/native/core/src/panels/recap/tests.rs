use super::*;
use serde_json::{Value, json};

fn old() -> Value {
    serde_json::from_str(include_str!("../../../vectors/tldr_sidebar_actions_v1.json")).unwrap()
}

#[test]
fn settings_and_projections_in_dart_order() {
    let old = old();
    let mut labels = vec![];
    for q in [" words ", "Words", ""] {
        for picker in [true, false] {
            labels.push(tile_search(vec!["Words", " Some", "Mixed WORDS"], q, picker).results);
        }
    }
    assert_eq!(json!(labels), old["labels"]);
    for picker in [true, false] {
        let threshold = if picker { 6 } else { 8 };
        assert!(!tile_search(vec![""; threshold], "", picker).show);
        assert!(tile_search(vec![""; threshold + 1], "", picker).show);
    }
    let cards = [("dm", "a"), ("chat", "a"), ("dm", "b")].map(|(kind, network)| TileChoice { kind: kind.into(), network: network.into() }).to_vec();
    let choices = [vec![], vec!["b"], vec!["c"]].map(|networks| {
        let p = tile_settings("dms", cards.clone(), networks);
        assert!(p.groups);
        assert_eq!(p.rows, [0, 2]);
        p.choices
    });
    assert_eq!(json!(choices), old["settings"]);
    assert!(!tile_settings("seatingChart", cards, vec!["a"]).groups);
    assert_eq!(
        json!(tile_projection(vec![
            "brief",
            "feed",
            "followUps",
            "mentions",
            "replyBranches",
            "topicTides",
            "linkEchoes",
            "trending",
            "media",
            "needsReply"
        ])),
        old["projections"]
    );
    assert_eq!(tile_trim(Some("  ")).as_deref(), Some(""));
    assert_eq!(tile_trim(None), None);
}

#[test]
fn weekly_and_source_gates_keep_empty_and_boundary_cases() {
    let old = old();
    let mut scans = vec![];
    for running in [false, true] {
        for delta in [-1, 0, 1] {
            scans.push(tile_weekly(running, Some(delta), DAY * 1000));
        }
    }
    assert_eq!(json!(scans), old["weekly"]);
    assert!(tile_weekly(false, None, 0));
    let sources = [vec![], vec![false], vec![false, true], vec![true]].map(|s| {
        let p = tile_sources(s);
        [p.all, p.excluded]
    });
    assert_eq!(json!(sources), old["sources"]);
    assert!(!tile_source_search(8, "  "));
    assert!(tile_source_search(1, "needle"));
    assert!(!tile_summary(true, vec![true], true, true));
    assert!(tile_summary(false, vec![false, true], false, true));
}

#[test]
fn read_acknowledgements_keep_the_selected_row() {
    let old = old();
    let mut marks = vec![];
    for ok in [false, true] {
        for marked in [1, 2] {
            for p in [-1, 0, 2] {
                marks.push(tile_mark(true, true, true, ok, marked, 3, p).next);
            }
        }
    }
    assert_eq!(json!(marks), old["marks"]);
    assert!(!tile_mark(false, true, true, true, 1, 3, 2).apply);
    assert!(!tile_mark(true, false, true, true, 1, 3, 2).apply);
    assert!(!tile_mark(true, true, false, true, 1, 3, 2).apply);
    let queue: Vec<_> = [-1, 0, 2].into_iter().flat_map(|i| [-1, 1].map(|d| tile_step(i, d, 3))).collect();
    assert_eq!(json!(queue), old["queue"]);
    let rows = ["b", "a", "b", "d"].map(|k| TileThread { key: k.into(), missed: k == "a" });
    let ticks = tile_ticks(vec!["a", "b", "c"], rows.to_vec());
    assert_eq!(json!(ticks.ticked), old["ticks"]);
    assert_eq!(ticks.missed, ["a"]);
    assert_eq!(tile_reminder(vec![true, false, true, false], vec![true, true, true, true]), Some(2));
}
