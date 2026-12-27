use super::{at, list, number, text, yes};
use crate::json::Json;
use crate::shared_files::screen::*;
use std::sync::LazyLock;
static DATA: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/drop_panel_v1.json")).unwrap());

#[test]
fn only_selected_contacts_and_deliveries_in_original_order() {
    let indices = |v: &Json| list(v).iter().map(|i| number(i) as u32).collect::<Vec<_>>();
    for row in list(at(&DATA, "recipients")) {
        let [fixed, pin, signed, target, mine, buddies, visible] = list(row) else { panic!() };
        let friends =
            [("one", "yes"), ("one", "no"), ("two", "yes"), ("one", "yes")].into_iter().map(|(id, state)| DropBuddy { id, state }).collect();
        let shown = drop_recipients(fixed.str(), yes(pin), yes(signed), friends);
        assert_eq!(shown.mine, yes(mine));
        assert_eq!(shown.buddies, indices(buddies));
        assert_eq!(drop_target(fixed.str(), yes(pin), Some("me")).as_deref(), target.str());
        assert_eq!(drop_recent(fixed.str(), vec!["one", "two", "me", "one"]), indices(visible));
    }
    for row in list(at(&DATA, "minutes")) {
        let [delta, minutes] = list(row) else { panic!() };
        assert_eq!(drop_minutes(8000 + number(delta), 8000), number(minutes));
    }
}

#[test]
fn edited_pins_incomplete_selections_and_remote_attachments() {
    for (bits, row) in list(at(&DATA, "send")).iter().enumerate() {
        let [enabled, payload] = list(row) else { panic!() };
        let flag = |mask: usize| bits & mask != 0;
        let ready = drop_submit(flag(1), flag(2), flag(4).then_some("point"), if flag(8) { "point" } else { "edited" }, flag(16), flag(32));
        assert_eq!(ready, yes(enabled));
        let got = drop_payload(flag(2), flag(32), flag(64));
        assert_eq!(format!("{got:?}").to_lowercase(), text(payload));
    }
    for row in list(at(&DATA, "stage")) {
        let [live, count, action] = list(row) else { panic!() };
        let got = drop_stage(yes(live), number(count) as u32);
        assert_eq!(format!("{got:?}").to_lowercase(), text(action));
    }
    for (platform, content, owned) in [("android", true, false), ("ios", false, true), ("macos", false, false)] {
        assert_eq!(drop_picker(platform), DropPicker { photos: 5, files: 6, content, owned });
    }
}

#[test]
fn clipboard_uses_utf8_and_only_empty_text_falls_back_to_a_picture() {
    for row in list(at(&DATA, "paste")) {
        let [unit, n, action] = list(row) else { panic!() };
        let value = unit.str().map(|s| s.repeat(number(n) as usize));
        let got = drop_paste(value.as_deref());
        assert_eq!(format!("{got:?}").to_lowercase(), text(action));
    }
    assert_eq!(drop_input_limit(true), 64);
    assert_eq!(drop_input_limit(false), 16384);
}

#[test]
fn street_limits_nearby_camera_and_wrapped_longitude() {
    let old = DropPoint { lat: 0., lon: 0., area: true };
    for row in list(at(&DATA, "map")) {
        let [point, allowed, zoom, focus] = list(row) else { panic!() };
        let p = point.list().map(|a| DropPoint { lat: a[0].real().unwrap(), lon: a[1].real().unwrap(), area: yes(&a[2]) });
        let view = drop_street_view(p.clone(), Some(old.clone()));
        assert_eq!(view.allowed, yes(allowed));
        assert_eq!(view.zoom, number(zoom) as f64);
        assert_eq!(view.refocus, yes(focus));
        assert_eq!(drop_street_view(p.clone(), None).refocus, p.is_some());
    }
    for row in list(at(&DATA, "longitude")) {
        let [lon, expected] = list(row) else { panic!() };
        assert!((drop_longitude(lon.real().unwrap()) - expected.real().unwrap()).abs() < 1e-10);
    }
}
