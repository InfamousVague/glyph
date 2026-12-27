use super::*;
use serde_json::{Value, json};

fn dart() -> Value {
    serde_json::from_str(include_str!("../../../vectors/interface_choices_v1.json")).unwrap()
}

#[test]
fn names_and_menus() {
    let dart = dart();
    for row in dart["faces"].as_array().unwrap() {
        let text = row[0].as_str().unwrap();
        assert_eq!(row[1], face_shade(text, 12));
        assert_eq!(row[2], face_letters(text));
    }
    let rows = menu_rows(serde_json::from_value(dart["menu"][0].clone()).unwrap());
    assert_eq!(dart["menu"][1], json!(rows.into_iter().map(|r| r.indexes).collect::<Vec<_>>()));
    for row in dart["keys"].as_array().unwrap() {
        assert_eq!(row[2], menu_next(row[0].as_i64().unwrap(), 3, row[1].as_bool().unwrap()));
    }
    for row in dart["times"].as_array().unwrap() {
        let us = row[0].as_i64().unwrap() * 1000;
        assert_eq!(row[1], menu_press(true, us));
        assert_eq!(row[2], menu_press(false, us));
    }
    assert_eq!(menu_next(-1, 0, true), -1);
}

#[test]
fn spaces_and_thread_follow() {
    let dart = dart();
    for row in dart["roles"].as_array().unwrap() {
        assert_eq!(row[2], page_can_invite(row[0].as_bool().unwrap(), row[1].as_bool()));
    }
    for row in dart["auto"].as_array().unwrap() {
        let item = PageReview { answered: row[1].as_bool().unwrap(), asking: row[2].as_bool().unwrap() };
        assert_eq!(row[3], page_moderation(false, vec![], row[0].as_bool().unwrap(), vec![item]).ask);
    }
    for row in dart["follow"].as_array().unwrap() {
        let last = if row[1].as_bool().unwrap() { "me" } else { "peer" };
        let plan = page_thread(PageThreadInput {
            previous: 0,
            going: row[0].as_u64().unwrap() as u32,
            replies: 1,
            last: Some(last),
            me: "me",
            editing: Some("gone"),
            ids: vec!["reply"],
            foot: row[2].as_bool().unwrap(),
        });
        assert_eq!(row[3], plan.follow);
        assert!(plan.stop_editing);
    }
    let room = |id: &str| PageModeratorRoom { seed: id.into(), text: true, voice: false };
    let plan = page_moderator_rooms(vec![room("added"), room("kept"), room("other"), room("added")], vec!["kept".into(), "old".into()]);
    assert_eq!(plan.release, ["old"]);
    assert_eq!(plan.hold, [3, 2]);
    assert_eq!(page_note_plugin("builtin", vec![], vec!["builtin"], true), None);
    let list = page_call_list(vec![
        PageCallMember { video: false, music: false },
        PageCallMember { video: true, music: false },
        PageCallMember { video: false, music: true },
    ]);
    assert_eq!(list.count, 2);
    assert_eq!(list.videos, [1]);
    assert_eq!(list.others, [1]);
}

#[test]
fn composer_and_menu_gates() {
    let v: Value = serde_json::from_str(include_str!("../../../vectors/interface_gates_v1.json")).unwrap();
    for row in v["draft"].as_array().unwrap() {
        let b = |i: usize| row[i].as_bool().unwrap();
        let s = row[0].as_str().unwrap();
        let input = page_input(s, b(1), true, false);
        assert_eq!((input.command, input.escaped), (b(4), b(5)));
        let buttons = page_composer(PageComposerInput {
            text: s,
            editing: b(1),
            files: b(2),
            picked: b(2),
            waiting: b(3),
            command: input.command,
            later: true,
            polls: false,
            pick: false,
            images: false,
        });
        assert_eq!((buttons.send, buttons.something, buttons.later), (b(6), b(7), b(8)));
    }
    for row in v["message"].as_array().unwrap() {
        let b = |i: usize| row[i].as_bool().unwrap();
        assert_eq!(page_message(true, true, b(1), b(2), b(0), false, false).remove, b(3));
    }
    for row in v["file"].as_array().unwrap() {
        let b = |i: usize| row[i].as_bool().unwrap();
        let plan = page_upload(b(0), b(1), b(2));
        assert_eq!((plan.menu, plan.retry), (b(3), b(4)));
    }
    assert!(!page_can_vault(false, true, true, false));
    assert!(!page_can_vault(false, false, true, true));
    assert!(!page_can_enter(false, true, true));
}
#[test]
fn launch_and_screen_priority() {
    let v: Value = serde_json::from_str(include_str!("../../../vectors/interface_gates_v1.json")).unwrap();
    for row in v["launch"].as_array().unwrap() {
        let b = |i: usize| row[i].as_bool().unwrap();
        let next = page_intro(PageIntroInput {
            returning: b(0),
            started: b(1),
            ended: false,
            phone: false,
            locked: b(2),
            calling: false,
            current: true,
            resumed: b(3),
        });
        assert_eq!(
            row[4],
            match next {
                PageIntro::Next => "next",
                PageIntro::Show => "show",
                PageIntro::Stop => "stop",
            }
        );
    }
    let t = page_timers();
    assert_eq!(v["timing"], json!([t.welcome, t.hold, t.slow, t.play, t.skip, t.stage]));
    for row in v["screen"].as_array().unwrap() {
        let video = row[1].as_bool().unwrap();
        let items = vec![PageVideo { id: "other".into(), video, screen: false }, PageVideo { id: "screen".into(), video: true, screen: true }];
        let plan = page_stage(items.clone(), row[0].as_str(), row[2].as_bool().unwrap().then_some("screen"), video);
        let shown = if plan.local { Some("me") } else { plan.remote.map(|i| items[i as usize].id.as_str()) };
        assert_eq!(row[3], json!(shown));
    }
}

#[test]
fn a_late_result_respects_the_releases_draft_boundary() {
    let recorded: Value = serde_json::from_str(include_str!("../../../vectors/rooms_draft_v1.json")).unwrap();
    for row in recorded.as_array().unwrap() {
        let change = row[0].as_str().unwrap();
        let before = PageDraftPlace { room: "one", actor: "me", thread: None };
        let mut after = before.clone();
        match change {
            "room" => after.room = "two",
            "actor" => after.actor = "next",
            "thread" => after.thread = Some("root"),
            _ => {}
        }
        let changed = page_draft_change(before, after);
        assert_eq!(row[3], changed);
        let current = if changed || change == "next" { 2 } else { 1 };
        assert_eq!(row[4], page_floor_restore(row[1].as_bool().unwrap(), row[2].as_bool().unwrap(), 1, current));
    }
}
