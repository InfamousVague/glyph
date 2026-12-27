//! Answers captured from the composer, people drawer and Dial-Up transcript before switching them.
use super::*;
use serde_json::{Value, json};

fn answers() -> Value {
    serde_json::from_str(include_str!("../../../vectors/gathering_screen_v1.json")).unwrap()
}

#[test]
fn mentions_keep_the_first_position_and_best_install() {
    let writers = [("a", "A", 20), ("a", "", 30), ("b", "B", 10), ("e", "E", 25), ("f", "F", 28), ("g", "G", 28)]
        .map(|(id, name, at)| GatheringWriter { id: id.into(), name: name.into(), at })
        .to_vec();
    let known = [("a", "riley"), ("b", "riley"), ("c", "mine"), ("e", "same"), ("f", "same"), ("g", "same")]
        .map(|(id, user)| GatheringInstall { id: id.into(), username: Some(user.into()), here: id == "b" })
        .to_vec();
    let people = gathering_mentions(GatheringMentionsInput {
        me: "me",
        username: Some("mine"),
        members: ["me", "a", "d", "b", "ban", "c", "agent"].map(String::from).to_vec(),
        writers,
        circle: vec!["z".into(), "".into()],
        banned: vec!["ban".into()],
        installs: known,
        assistants: vec![
            GatheringAssistant { id: "agent".into(), answers: true, allowed: true },
            GatheringAssistant { id: "hidden".into(), answers: true, allowed: false },
        ],
    });
    let rows: Vec<_> = people.iter().map(|p| json!([p.id, p.here, p.last, p.written])).collect();
    assert_eq!(answers()["mentions"], json!(rows));
    assert_eq!(people.last().unwrap().assistant, Some(0));
}

#[test]
fn transcript_waits_for_the_first_list_and_remembers_two_hundred_changes() {
    let call = |ids: Vec<String>| gathering_people("me", Some("second"), true, true, ids, vec![]);
    let first = gathering_history(None, call(vec![]), true, true, 1);
    assert!(first.here.is_none());
    let before = gathering_history(Some(first), call(["me", "second", "c", "d", "e"].map(String::from).to_vec()), true, false, 2);
    assert!(before.events.is_empty());
    let after = gathering_history(Some(before), call(["a", "b", "c", "c"].map(String::from).to_vec()), true, false, 3);
    let rows: Vec<_> = after.events.iter().map(|e| json!([e.id, e.came])).collect();
    assert_eq!(answers()["arrivals"], json!(rows));
    let full = gathering_history(Some(after), call((0..210).map(|n| n.to_string()).collect()), true, false, 4);
    assert_eq!(full.events.len(), 200);
    assert_eq!(full.events.last().unwrap().id, "c");
}

#[test]
fn greetings_preserve_the_room_order_of_sixty_simultaneous_messages() {
    let feed = |greet| gathering_feed("general", None, None, greet, false, false, false);
    let on = feed(Some("general"));
    let off = feed(None);
    assert!(on.sorted && on.greet);
    assert!(!off.sorted && !off.greet);

    let room: Vec<u32> = (0..60).rev().collect();
    assert_eq!(gathering_rows(vec![10; 60], on.sorted), room);
    assert_eq!(gathering_rows(vec![10; 60], off.sorted), room);

    // The host appends notes after the messages. The tied note follows
    // the newer note and precedes the tied messages in newest-first order.
    let mut times = vec![10; 60];
    times.extend([9, 10, 11]);
    let expected: Vec<_> = [62, 61].into_iter().chain(room).chain([60]).collect();
    assert_eq!(gathering_rows(times, on.sorted), expected);
}

#[test]
fn lists_match_dart() {
    let dart = answers();
    assert_eq!(dart["rows"], json!(gathering_rows(vec![10, 15, 10, 10, 9, 3], true)));
    let names = ["amy", "bob", "Ann", "al", "Bob"].map(|name| GatheringName {
        id: name.into(),
        name: name.into(),
        voice: name == "Ann",
        here: name == "amy",
    });
    let roster = gathering_order(names.into(), None);
    assert_eq!(dart["names"], json!(roster.iter().map(|p| &p.id).collect::<Vec<_>>()));
    assert_eq!(roster.iter().map(|p| p.away).collect::<Vec<_>>(), [false, false, true, true, true]);
    for row in dart["role"].as_array().unwrap() {
        assert_eq!(row[1], gathering_new_role(row[0].as_i64().unwrap()).id);
    }
    for row in dart["about"].as_array().unwrap() {
        assert_eq!(row[1], gathering_about(row[0].as_str().unwrap()));
    }
    for row in dart["files"].as_array().unwrap() {
        assert_eq!(row[1], gathering_files(row[0].as_u64().unwrap() as u32));
    }
    assert_eq!(gathering_incoming("me", vec!["a", "me", "b"]), [2, 0]);
    assert_eq!(gathering_outgoing(vec![None, Some("other".into()), None], None), [2, 0]);
    assert!(!gathering_wave(259_200_001, 1, true, false, true));
    assert!(!gathering_image(true, false, 10, false, false, false));
    assert!(!gathering_role("admin", true, "member").edit);
    assert!(!gathering_role("new", true, "new").delete);
    assert_eq!(gathering_assign(false, 20, vec![30, 20, 10], vec!["admin", "moderator", "member"], false), [2]);
    assert_eq!(gathering_assign(true, 30, vec![30, 20, 10], vec!["admin", "moderator", "member"], true), [1, 2]);
}

#[test]
fn gathering_choices_match_chat_before_switch() {
    let old: Value = serde_json::from_str(include_str!("../../../vectors/gathering_choices_v3.json")).unwrap();
    for row in old["waves"].as_array().unwrap() {
        for mask in 0usize..8 {
            let allowed = gathering_wave(row[0].as_i64().unwrap(), 0, mask & 1 != 0, mask & 2 != 0, mask & 4 != 0);
            assert_eq!(row[mask + 1], allowed);
        }
    }
    for mask in 0usize..64 {
        let f = |bit: usize| mask & (1usize << bit) != 0;
        let feed = gathering_feed("x", f(2).then_some("x"), f(0).then_some("x"), f(1).then_some("x"), f(3), f(4), f(5));
        let controls = json!([
            gathering_invite(f(0).then_some(f(1)), f(2)),
            gathering_voice(f(0), f(1), f(2)),
            gathering_held(f(0), f(1), f(2), f(3)),
            format!("{:?}", gathering_attach(f(0), f(1))).to_lowercase(),
            feed.sorted,
            feed.loading,
        ]);
        assert_eq!(old["controls"][mask], controls);
        assert_eq!((feed.system, feed.greet, feed.welcome), (f(0), f(1), f(2)));
        let present = if f(0) { Some("Spoken") } else { f(1).then_some("") };
        let alias = gathering_alias(present, f(2).then_some("Written"))
            .or_else(|| gathering_alias(f(3).then_some("Seen"), None))
            .unwrap_or_else(|| gathering_fallback("123456789", if f(4) { "Someone" } else { "Known" }));
        assert_eq!(old["named"][mask], alias);
    }
    for row in old["threads"].as_array().unwrap() {
        assert_eq!(row[1], json!(gathering_thread(row[0].as_str(), "space/x/")));
    }
    let past = [("x", "A"), ("y", "B"), ("x", ""), ("y", "C")].map(|(id, name)| GatheringAlias { id: id.into(), name: name.into() });
    let written: HashMap<_, _> = gathering_written(past.into()).into_iter().map(|row| (row.id, row.name)).collect();
    assert_eq!(old["writers"], json!(written));
    let members = gathering_circle_members(vec!["b".into(), "a".into(), "b".into()], vec!["a".into(), "x".into()]);
    assert_eq!(old["members"], json!(members));
}
