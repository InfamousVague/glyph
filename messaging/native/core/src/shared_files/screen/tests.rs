use super::*;
use cache::*;

#[test]
fn every_pair_of_saved_limits_has_the_recorded_result() {
    let rows = Json::read(include_str!("../../../vectors/file_limits_v1.json")).unwrap();
    let rows = rows.list().unwrap();
    for row in rows {
        let text = row.get("current").unwrap().to_string();
        let current = files_cache_read(&text).unwrap();
        assert_eq!(files_cache_write(current.clone()).unwrap(), text);
        let tighter = row.get("tightens").unwrap().list().unwrap();
        assert_eq!(tighter.len(), rows.len());
        for (next, expected) in rows.iter().zip(tighter) {
            let next = files_cache_read(&next.get("current").unwrap().to_string()).unwrap();
            assert_eq!(files_cache_tighter(current.clone(), next), expected.bool().unwrap());
        }
    }
    for invalid in [r#"{"version":1,"days":7}"#, r#"{"version":1,"limitMiB":1024,"days":1}"#, r#"{"version":2,"limitMiB":256,"days":7}"#] {
        assert!(files_cache_read(invalid).is_none());
    }
}

#[test]
fn orphans_first_then_oldest_skipping_busy_and_unrecognized_paths() {
    let id = "12".repeat(16);
    let names = [id.clone(), format!("{id}.chunks"), format!("{id}.stream"), format!("../{id}"), format!("{id}.new")];
    let slots = files_cache_slots(names.iter().map(String::as_str).collect(), false);
    assert_eq!(slots, vec![FileCacheSlot { id: id.clone(), stream: false }, FileCacheSlot { id, stream: true }]);
    let entry = |id: &str, stream, parts, modified, busy| FilesCacheEntry { id: id.repeat(32), stream, parts, modified, busy };
    let entries = vec![
        entry("b", false, 1, 20, false),
        entry("c", true, 1, 30, false),
        entry("b", true, 2, 20, false),
        entry("d", false, 1, 10, false),
        entry("a", false, 0, 0, true),
        entry("G", false, 0, 0, false),
    ];
    assert_eq!(files_cache_order(entries.clone(), None), vec![1, 3, 0, 2]);
    assert_eq!(files_cache_order(entries, Some(true)), vec![1, 2]);
    assert!(!files_cache_remove(false, 0, 0, None, None, None, 0));
    assert!(files_cache_remove(true, 1, 20, None, None, Some(10), 10));
    assert!(!files_cache_remove(false, 1, 20, None, Some(20), Some(10), 10));
    assert!(files_cache_remove(false, 1, 20, None, Some(20), Some(10), 11));
}

#[test]
fn only_the_exact_answer_releases_the_held_names_once() {
    let core = &mut Core::default();
    let here = vec!["here".to_owned()];
    let there = vec!["there".to_owned()];
    assert!(files_sync_start(core, 1).is_some());
    assert!(files_sync_start(core, 1).is_none());
    assert!(files_sync_over(core, 1, here.clone(), there.clone(), false).is_some());
    assert!(files_sync_review(core, 1).unwrap().wake.is_none());
    core.now = DAY;
    files_sync_changed(core, 1);
    assert!(files_sync_start(core, 1).is_none());
    assert!(!files_sync_decide(core, 1, there.clone(), here.clone(), true));
    assert!(files_sync_decide(core, 1, here, there, true));
    assert_eq!(files_sync_start(core, 1).unwrap().allow, ["here", "there"]);
    assert!(files_sync_over(core, 1, vec![], vec![], true).is_none());
    core.now += DAY;
    assert!(files_sync_start(core, 1).unwrap().allow.is_empty());
}

#[test]
fn attachment_limits_are_decided_before_a_copy() {
    let paths = vec!["content://a/name.jpg".into(); 6];
    assert_eq!(files_picks(paths.clone(), vec![], false, false, false).problem.as_deref(), Some("many"));
    let accepted = files_picks(paths, vec![], false, true, false);
    assert_eq!(accepted.picks.len(), 5);
    assert!(accepted.picks.iter().all(|v| v.copy));
    assert!(files_picks(vec!["a".into()], vec![(512 << 20) + 1], false, false, true).problem.is_some());
    assert_eq!(files_follow(Some("a/b/c"), "a/b", Some("d")).as_deref(), Some("d/c"));
    assert_eq!(files_follow(Some("a/b/c"), "a/bb", None).as_deref(), Some("a/b/c"));
}

#[test]
fn a_clipboard_read_expires_and_cannot_spend_a_new_grant() {
    let core = &mut Core::default();
    let first = drop_arm(core, true).unwrap();
    let second = drop_arm(core, true).unwrap();
    assert!(!drop_armed(core, first, true, true, true));
    assert!(drop_armed(core, second, true, true, false));
    core.now = 2 * MINUTE;
    assert!(!drop_armed(core, second, true, true, true));
    let third = drop_arm(core, true).unwrap();
    assert!(!drop_armed(core, third, true, false, false));
    assert!(!drop_armed(core, third, true, true, false));
    let url = "https://tile.openstreetmap.org/1/0/1.png";
    assert!(drop_tile(url, "GET", true).is_some());
    assert!(drop_tile(url, "GET", false).is_none());
    assert!(drop_tile(&format!("{url}?x"), "GET", true).is_none());
    assert!(drop_place(f64::NAN, 10.0, false).is_none());
}

#[test]
fn pins_coordinates_and_packet_slots_match_the_devices() {
    use super::super::engine::{drop_incoming, drop_slot, drop_valid_id};
    let cases = Json::read(include_str!("../../../vectors/drop_adapter_v1.json")).unwrap();
    let rows = |key| cases.get(key).unwrap().list().unwrap();
    for row in rows("pins") {
        let p = row.get("input").unwrap();
        let lat = p.get("lat").unwrap().real().unwrap();
        let lon = p.get("lon").unwrap().real().unwrap();
        assert_eq!(drop_point(lat, lon, false).is_some(), row.get("valid").unwrap().bool().unwrap());
        assert_eq!(drop_place(lat, lon, true), row.get_text("coarse"));
    }
    for row in rows("read") {
        let p = row.get("input").unwrap();
        assert_eq!(drop_read_point(&p.to_string()).is_some(), row.get("accepted").unwrap().bool().unwrap());
    }
    for row in rows("entered") {
        let p = drop_entered(row.get_str("text").unwrap());
        assert_eq!(p.and_then(|p| drop_place(p.lat, p.lon, p.area)), row.get_text("value"));
    }
    for row in rows("ids") {
        assert_eq!(drop_valid_id(row.get_str("text").unwrap()), row.get("ok").unwrap().bool().unwrap());
    }
    for row in rows("slots") {
        let packet = crate::json!({"op":row.get_str("op").unwrap(),"id":"id","d":"device"});
        assert_eq!(drop_slot("peer", &packet.to_string()), row.get_text("slot"));
    }
    let device = "a".repeat(32);
    assert_eq!(drop_incoming("drop.v1", true, true, 11, &device), Some(false));
    assert_eq!(drop_incoming("pin.v1", true, true, 0, &device), Some(true));
    assert!(drop_incoming("drop.v1", false, true, 0, &device).is_none());
    assert!(drop_incoming("drop.v1", true, false, 0, &device).is_none());
    assert!(drop_incoming("drop.v1", true, true, 12, &device).is_none());
}

#[test]
fn tile_headers_and_retention_boundaries() {
    assert_eq!(drop_tile_response(200, Some("image/png; charset=utf-8"), None), Some(true));
    assert_eq!(drop_tile_response(200, Some("image/png"), Some("private, No-Store")), Some(false));
    assert!(drop_tile_response(302, Some("image/png"), None).is_none());
    assert!(drop_tile_response(200, Some("text/plain"), None).is_none());
    let due = drop_tile_due(7 * DAY, Some(0), None);
    assert!(due.sweep && !due.read && !due.remove);
    assert!(drop_tile_due(7 * DAY + 1, Some(0), None).remove);
    assert!(drop_tile_due(7 * DAY - 1, Some(0), None).read);
}

#[test]
fn text_pages_short_previews_and_attachment_kinds() {
    let rows = Json::read(include_str!("../../../vectors/file_previews_v1.json")).unwrap();
    for row in rows.get("page").unwrap().list().unwrap() {
        let bytes = row.get("bytes").unwrap().list().unwrap().iter().map(|n| n.int().unwrap() as u8).collect::<Vec<_>>();
        let limit = row.get("limit").unwrap().int().unwrap() as u32;
        let result = files_text_page(&bytes, 123, limit, false);
        assert_eq!(result.is_none(), row.get("invalid").is_some());
        if let Some(page) = result {
            assert_eq!(page.text, row.get_str("text").unwrap());
            assert_eq!(page.next, row.get("next").unwrap().int());
            assert_eq!(files_text_page(&bytes, 123, limit, true).unwrap().text, row.get_str("preview").unwrap());
        }
    }
    for row in rows.get("sticker").unwrap().list().unwrap() {
        assert_eq!(files_sticker(row.get_str("name").unwrap()), row.get_text("type"));
    }
    assert_eq!(files_text_kind("README.MD", ""), Some(0));
    assert_eq!(files_text_kind("hello.txt", ""), Some(1));
    assert_eq!(files_text_kind("ledger.tsv", "text/plain"), Some(2));
    assert_eq!(files_text_kind("export", " Application/JSON ; charset=utf-8"), Some(2));
    assert!(files_text_kind("calendar.ics", "text/plain").is_none());
    assert!(files_text_kind("contacts", "text/directory").is_none());
    assert!(files_text_auto(false, false, 256 << 10));
    assert!(!files_text_auto(false, false, (256 << 10) + 1));
}
