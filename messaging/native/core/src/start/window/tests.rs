use super::*;
use serde_json::{Value, json};

fn answers() -> Value {
    serde_json::from_str(include_str!("../../../vectors/window_history_v1.json")).unwrap()
}

#[test]
fn navigating_discards_the_correct_pages() {
    use WindowMove::*;
    let mut pages = Vec::<i64>::new();
    let mut h = window_history();
    for row in answers()["rows"].as_array().unwrap() {
        let by = row[1].as_i64().unwrap();
        let action = match row[0].as_str().unwrap() {
            "visit" => Visit,
            "drop" => Drop,
            "step" => Step,
            _ => Overlay,
        };
        let ch = window_move(h.count, h.at, if action == Overlay { by != 0 } else { h.over }, action, by, pages.get(h.at as usize) == Some(&by));
        pages.drain(ch.remove as usize..ch.end as usize);
        if ch.append {
            pages.push(by);
        }
        pages.drain(..ch.trim as usize);
        h = ch.history;
        assert_eq!(row[2], h.at);
        assert_eq!(row[3], h.count);
        assert_eq!(row[4], pages[h.at as usize]);
        assert_eq!(row[5], h.back);
        assert_eq!(row[6], h.forward);
        let ids = |keys: &[u32]| keys.iter().map(|&k| pages[k as usize]).collect::<Vec<_>>();
        assert_eq!(row[7], json!(ids(&h.before)));
        assert_eq!(row[8], json!(ids(&h.after)));
    }
    let ch = window_move(100, 99, false, Visit, 1, false);
    assert_eq!(ch.history.count, 100);
    assert_eq!(ch.trim, 1);
}

#[test]
fn desktop_and_phone_update_actions_match_existing_flow() {
    for row in answers()["gate"].as_array().unwrap() {
        let gate = window_gate(row[1].as_bool().unwrap(), row[0].as_str().unwrap(), true, false, row[2].as_bool().unwrap());
        assert_eq!(Some(gate.step), WindowUpdate::named(row[3].as_str().unwrap()));
    }
    assert!(!window_gate(false, "failed", true, true, true).request);
    assert!(!window_gate(false, "ready", true, false, false).request);
    assert!(window_gate(false, "checking", true, false, false).request);
    assert!(!window_launch(true, true).market);
}

#[test]
fn opening_pages_and_dates() {
    let dart = answers();
    for row in dart["land"].as_array().unwrap() {
        assert_eq!(
            row[4].as_i64(),
            window_land(row[0].as_bool().unwrap(), row[1].as_bool().unwrap(), row[2].as_bool().unwrap(), row[3].as_bool().unwrap())
        );
    }
    use WindowDay::*;
    for (row, kind) in dart["dates"].as_array().unwrap().iter().zip([Today, Today, Yesterday, Week, Year, Older]) {
        assert_eq!(window_day(row[0].as_i64().unwrap(), row[1].as_i64().unwrap(), row[2].as_bool().unwrap()), kind);
    }
    assert_eq!(window_day(0, DAY - 1, true), Today);
    assert_eq!(window_landing(true, 15, 15, false, false, true, true), WindowLanding::First);
    assert_eq!(window_landing(true, 16, 15, false, true, true, true), WindowLanding::Cancel);
    let row = |name: &str, channel, unread| WindowChannel { title: name.into(), workspace: Some("work".into()), channel, unread };
    assert_eq!(window_channel("work", vec![row("B", true, 0), row("A", true, 0)]), Some(1));
    assert_eq!(window_channel("work", vec![row("B", false, 1), row("A", true, 1)]), Some(0));
    let plan = window_rail(vec!["new", "settings", "plugins", "contacts", "connect"], true);
    assert_eq!(plan.rings, [4, 0]);
    assert_eq!(plan.tools, [2, 3]);
    assert_eq!(plan.bottom, [1]);
}

#[test]
fn previous_folder_keys_and_drops() {
    let v: Value = serde_json::from_str(include_str!("../../../vectors/window_placement_v1.json")).unwrap();
    for r in v["keys"].as_array().unwrap() {
        assert_eq!(r[2], window_folder_key(r[0] == "workspace", r[1].as_str().unwrap(), "A / b"));
    }
    for r in v["drop"].as_array().unwrap() {
        let b = |i: usize| r[i].as_bool().unwrap();
        let p = window_drop("target", r[4].as_str().unwrap(), b(0), b(1).then(|| "parent".into()), b(2), Some("first".into()), b(3));
        assert_eq!(json!([p.folder, p.before, p.after, p.combine]), json!([r[5], r[6], r[7], r[8]]));
    }
    for r in v["style"].as_array().unwrap() {
        let style = window_style(r[0].as_str().unwrap());
        assert_eq!(r[1], style.name);
        assert_eq!(r[2], style.unified);
    }
    let f = window_folder_stats(
        false,
        vec![WindowFolderItem { unread: 3, mentions: 1, open: false }, WindowFolderItem { unread: 7, mentions: 0, open: true }],
    );
    assert_eq!((f.unread, f.badge, f.holds), (10, 1, true));
    assert!(!window_drop_allowed(false, false, true, true));
    assert!(!window_drop_allowed(true, true, true, true));
}
#[test]
fn previous_hold_thresholds() {
    let v: Value = serde_json::from_str(include_str!("../../../vectors/window_placement_v1.json")).unwrap();
    let t = window_hold();
    assert_eq!(v["timing"], json!([t.wait, t.grow]));
    for r in v["effects"].as_array().unwrap() {
        let effect = window_effect(r[0].as_f64().unwrap());
        let name = match effect {
            Some(BubbleEffect::Loud) => Some("loud"),
            Some(BubbleEffect::Slam) => Some("slam"),
            _ => None,
        };
        assert_eq!(r[1], json!(name));
        assert_eq!(r[2], window_effect_words("ok", effect));
    }
}

#[test]
fn names_and_permission_filters() {
    let old: Value = serde_json::from_str(include_str!("../../../vectors/window_filters_v1.json")).unwrap();
    for r in old["title"].as_array().unwrap() {
        let title = |name: &str, circle, shown| WindowNamed { name: name.into(), circle, shown };
        let selected =
            window_title(vec![title("first", false, true), title(r[0].as_str().unwrap(), true, true), title("last", false, r[1].as_bool().unwrap())]);
        assert_eq!(r[2], selected.unwrap());
    }
    for r in old["rank"].as_array().unwrap() {
        assert_eq!(r[1], window_rank(r[0].as_i64().unwrap()).selected);
    }
    for r in old["mine"].as_array().unwrap() {
        let selected = window_last(serde_json::from_value(r[0].clone()).unwrap());
        assert_eq!(r[1], selected.map(i64::from).unwrap_or(-1));
    }
    for r in old["badge"].as_array().unwrap() {
        let p = window_agent(r[0].as_bool().unwrap(), r[3].as_bool().unwrap(), r[2].as_bool().unwrap(), r[1].as_bool());
        assert_eq!(r[4], p.revoke);
        assert_eq!(
            r[5],
            match p.status {
                WindowAgentStatus::Revoked => "revoked",
                WindowAgentStatus::Expired => "expired",
                WindowAgentStatus::Active => "active",
            }
        );
    }
    let comments = window_permissions(false, false, vec!["chat"]).into_iter().find(|p| p.name == "comment").unwrap();
    assert!(comments.covered && comments.checked);
    assert_eq!(window_permission(vec!["chat".into()], "chat", true), ["chat"]);
}
