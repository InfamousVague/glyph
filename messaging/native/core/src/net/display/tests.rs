use super::*;
use serde_json::{Value, json};
fn answers() -> Value {
    serde_json::from_str(include_str!("../../../vectors/route_screen_v1.json")).unwrap()
}

#[test]
fn connection_state_and_counts() {
    let dart = answers();
    let links = route_paths(
        [("same", "none"), ("first", "helper"), ("second", "direct"), ("same", "direct")]
            .map(|(id, path)| RoutePathItem { id: id.into(), path: path.into() })
            .into(),
    );
    assert_eq!(dart["direct"], json!([links.total, links.straight, links.helped]));
    for row in dart["states"].as_array().unwrap() {
        let result = route_headline(
            row[0].as_bool().unwrap(),
            row[1].as_bool().unwrap(),
            None,
            row[2].as_array().unwrap().iter().map(|m| m.as_str().unwrap()).collect(),
        );
        assert_eq!(Some(result.state), RouteHeadline::named(row[3].as_str().unwrap()));
        assert_eq!(row[4], result.ready);
    }
    for row in dart["ago"].as_array().unwrap() {
        let age = route_age(row[0].as_i64().unwrap(), true);
        assert_eq!(Some(age.unit), RouteAgeUnit::named(row[1].as_str().unwrap()));
        assert_eq!(row[2], age.value);
    }
    for row in dart["ports"].as_array().unwrap() {
        assert_eq!(row[1].as_i64(), route_port(row[0].as_str().unwrap()));
    }
    assert_eq!(route_tests(vec!["lan", "sms", "hub"], false), ["hub", "sms"]);
    assert_eq!(route_person("123456789", Some("  "), None, vec![]).name, "12345678");
}
#[test]
fn vpn_and_mask_actions() {
    let dart = answers();
    for row in dart["masks"].as_array().unwrap() {
        let f = |i: usize| row[i].as_bool().unwrap();
        let plan = route_mask(f(0), f(1), f(2), f(3));
        assert_eq!(row[4], plan.stuck);
        assert_eq!(row[5], plan.masked);
    }
    for row in dart["location"].as_array().unwrap() {
        let plan = vpn_place("custom", row[0].as_bool().unwrap().then_some("custom"), row[1].as_bool().unwrap(), None, None);
        assert_eq!(row[2], plan.disabled);
        assert_eq!(row[3], plan.select);
        assert_eq!(row[4], plan.quick);
    }
    for row in dart["packs"].as_array().unwrap() {
        let out = vpn_data_choices(true, vec![2], 10, row[0].as_bool().unwrap(), row[1].as_i64().unwrap());
        assert_eq!(row[2], out[0].price);
        assert_eq!(row[3], out[0].disabled);
    }
    assert!(vpn_data_choices(false, vec![1], 3, false, 4).is_empty());
}
#[test]
fn microphone_time_and_connection_flash() {
    for row in answers()["wait"].as_array().unwrap() {
        let f = |i: usize| row[i].as_bool().unwrap();
        assert_eq!(row[4], route_call_banner(f(0), false, f(1), f(2), f(3)).through);
    }
    let limit = crate::talk::call_patience() * 1000;
    assert_eq!(route_mic_delay(true, true, false, Some(limit - 1)), Some(50_001));
    assert_eq!(route_mic_delay(true, true, false, Some(limit)), None);
    assert_eq!(route_coming(false, true, Some("me"), vec!["me", "a", "b", "c"], vec!["a"], 1), 1);
}

#[test]
fn local_labels_and_order() {
    assert_eq!(route_contact(Some("  "), Some(" address ")).as_deref(), Some("address"));
    assert!(route_replacing(" old ", "old"));
    let plan = route_history(vec!["one", "two"], "one", 1, vec![1, 5, 2], true, true);
    assert_eq!(plan.prior, [1]);
    assert_eq!(plan.wrong, [2, 1, 0]);
}

#[test]
fn relay_map_order_and_filtered_roads() {
    let old: Value = serde_json::from_str(include_str!("../../../vectors/window_filters_v1.json")).unwrap();
    let codes = vec!["cea", "west", "east"];
    for r in old["map"].as_array().unwrap() {
        let edge = |a: &str, b: &str| RelayRoad { a: a.into(), b: b.into(), up: true, ms: None };
        let map = route_map(codes.clone(), r[0].as_str(), r[1].as_bool().unwrap(), vec![edge("cea", "west"), edge("west", "east")]);
        assert_eq!(r[2], json!(map.labels.iter().map(|i| codes[*i as usize]).collect::<Vec<_>>()));
        assert_eq!(r[3], json!(map.links.iter().map(|e| [e.a, e.b]).collect::<Vec<_>>()));
    }
}
