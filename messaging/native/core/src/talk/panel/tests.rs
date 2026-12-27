use super::*;
use serde_json::{Value, json};

fn dart() -> Value {
    serde_json::from_str(include_str!("../../../vectors/call_choices_v1.json")).unwrap()
}

#[test]
fn audience_and_video_are_rechecked_at_the_tap() {
    let v = dart();
    for r in v["audience"].as_array().unwrap() {
        assert_eq!(r[4], controls_same_request(r[0].as_str(), r[1].as_str(), r[2].as_bool().unwrap(), r[3].as_bool().unwrap()));
    }
    for r in v["consent"].as_array().unwrap() {
        let b = |i: usize| r[i].as_bool().unwrap();
        let c = controls_consent(b(0), b(1), b(2), b(3));
        assert_eq!([b(4), b(5), b(6), b(7)], [c.ask, c.video, c.include, c.exclude]);
    }
    for r in v["record"].as_array().unwrap() {
        let b = |i: usize| r[i].as_bool().unwrap();
        let c = controls_recording(ControlsRecordingInput {
            space: "one",
            iso: "2026-12-26T22:31:05.999",
            video: false,
            people: 0,
            words: b(0),
            scribe: b(1),
            working: b(2),
            writable: true,
        });
        assert_eq!(c.transcribe, b(3));
        assert_eq!(c.file, "Recording one 2026-12-26T22.31.mp4");
    }
    assert_eq!(controls_closing(false, true), None);
    assert_eq!(controls_closing(false, false), Some(900));
}
#[test]
fn controls_and_capture() {
    let v = dart();
    let t = controls_timing();
    assert_eq!(v["timers"], json!([t.sample, t.readings, t.clock, t.hush, t.hide, crate::start::actions::page_headset(true, true, 2000).unwrap()]));
    for r in v["time"].as_array().unwrap() {
        let c = controls_clock(r[0].as_i64().unwrap(), r[1].as_i64().unwrap(), 2);
        assert_eq!(r[2], c.elapsed);
        assert_eq!(c.full, c.elapsed == 2_000_000);
    }
    for r in v["noise"].as_array().unwrap() {
        assert_eq!(r[3], controls_noise(r[0].as_bool().unwrap(), r[1].as_str().unwrap(), r[2].as_bool().unwrap()));
    }
}
#[test]
fn order_speakers_and_float() {
    let v = dart();
    let mut order = HashMap::<String, i64>::new();
    let mut next = 0;
    for r in v["picture"].as_array().unwrap() {
        let keys: Vec<String> = serde_json::from_value(r[0].clone()).unwrap();
        let items = keys.iter().map(|k| ControlsPicture { key: k.clone(), id: k.clone(), screen: false, before: order.get(k).copied() }).collect();
        let p = controls_order(items, next, None);
        assert_eq!(r[1], json!(p.ranks));
        assert_eq!(r[2], p.next);
        order = keys.into_iter().zip(p.ranks).collect();
        next = p.next;
    }
    let p = controls_speakers(
        vec!["gone".into(), "b".into(), "silence".into()],
        vec![ControlsLevel { id: "me".into(), level: 0.2 }, ControlsLevel { id: "b".into(), level: 0.7 }],
        0.1,
    );
    assert!(p.changed);
    assert_eq!(v["speaking"], json!(p.ids));
    let p = controls_float(Some("room"), Some("old"), Some("old".into()), true, false, true, false);
    assert!(p.show);
    assert!(p.closed.is_none());
    assert!(!controls_float(Some("room"), Some("room"), Some("room".into()), true, false, true, false).show);
    assert!(!controls_reopen(None, None, false, true));
}
