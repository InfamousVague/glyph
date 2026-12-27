use super::{at, list, number, text, yes};
use crate::json::Json;
use crate::shared_files::screen::*;
use std::sync::LazyLock;
static DATA: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/file_pane_v1.json")).unwrap());

#[test]
fn legacy_views_search_and_loading() {
    let initial =
        FilePaneState { preference: None, local: "grid", sort: "size", query: "", ready: false, empty: true, loading: false, offline: false };
    for row in list(at(&DATA, "pane")) {
        let [preference, q, index, sort, words] = list(row) else { panic!() };
        let got = files_pane(FilePaneState { preference: preference.str(), query: text(q), ..initial.clone() });
        assert_eq!(got.view, ["columns", "grid", "activity"][number(index) as usize]);
        assert_eq!(got.words, text(words));
        assert_eq!(got.sort, if text(sort) == "size" { 3 } else { 0 });
    }
    let mut uploads = vec![];
    for (bits, expected) in list(at(&DATA, "loads")).iter().enumerate() {
        let flag = |mask: usize| bits & mask != 0;
        let got = files_pane(FilePaneState { ready: flag(1), empty: flag(2), loading: flag(4), offline: flag(8), ..initial.clone() });
        assert_eq!(got.unread, yes(expected));
        uploads.push(FilePaneUpload { seed: if flag(1) { "a" } else { "b" }, up: flag(2), chat: flag(4) });
    }
    let visible = files_visible_uploads("a", uploads);
    let expected = list(at(&DATA, "uploads")).iter().enumerate().filter_map(|(i, b)| yes(b).then_some(i as u32)).collect::<Vec<_>>();
    assert_eq!(visible, expected);
}

#[test]
fn permissions_navigation_and_owned_copies_are_rechecked_after_picking() {
    for row in list(at(&DATA, "pick")) {
        let [chosen, current, allowed, present, expected] = list(row) else { panic!() };
        let decision = files_pick_result(chosen.str(), current.str(), yes(allowed), yes(present));
        assert_eq!(format!("{decision:?}").to_lowercase(), text(expected));
    }
    for row in list(at(&DATA, "groups")) {
        let [copies, expected] = list(row) else { panic!() };
        let copies = list(copies).iter().map(yes).collect::<Vec<_>>();
        let groups = files_pick_groups(copies.clone(), false);
        assert_eq!(groups.len(), list(expected).len());
        for (group, row) in groups.iter().zip(list(expected)) {
            let [owned, indices] = list(row) else { panic!() };
            assert_eq!(group.owned, yes(owned));
            assert_eq!(group.indices, list(indices).iter().map(|i| number(i) as u32).collect::<Vec<_>>());
        }
        assert_eq!(files_pick_groups(copies, true), groups.into_iter().filter(|g| g.owned).collect::<Vec<_>>());
    }
}

#[test]
fn limited_roles_can_still_stop_existing_sync() {
    for (bits, row) in list(at(&DATA, "sync")).iter().enumerate() {
        let [eligible, offer] = list(row) else { panic!() };
        let flag = |mask: usize| bits & mask != 0;
        let choose = |chosen| files_sync_option(flag(1), flag(2), flag(4), if flag(8) { "files" } else { "chat" }, flag(16), chosen);
        assert_eq!(choose(None) == FileSyncOption::Inspect, yes(eligible));
        assert_eq!(choose(Some(flag(32))) == FileSyncOption::Offer, yes(offer));
    }
    assert!(files_can_nest(None));
    assert!(!files_can_nest(Some("a/b/c/d/e/f/g/h")));
}
