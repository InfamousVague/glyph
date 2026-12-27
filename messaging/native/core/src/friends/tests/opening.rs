use super::super::groups::*;
use super::groups::{does, four, made};
use super::*;
use crate::chats::chats_end;

/// Lets what a device could not answer be answered again.
fn can_again(world: &mut World, node: usize) {
    world.all[node].cannot.clear();
    world.wait(MINUTE);
}

#[test]
fn what_comes_before_the_records_were_read_waits_for_them() {
    let (mut world, maya, _, sam) = World::of_three();
    world.wait(5000);
    world.close(sam);
    world.all[sam].phone = true;
    world.write(maya, "@sam", "early");
    world.all[sam].cannot = vec!["friend_records"];
    world.open(sam);
    world.wait(30 * SECOND);
    assert_eq!(world.shown(sam, "@maya"), [""; 0]);
    assert!(world.said(sam, "friend").is_empty(), "nobody is told that they are no friend");
    can_again(&mut world, sam);
    assert_eq!(world.shown(sam, "@maya"), ["< early"]);
    assert_eq!(world.shown(maya, "@sam"), ["> early Delivered"]);
}

#[test]
fn a_friend_is_not_told_off_by_records_that_could_not_be_read_again() {
    let (mut world, maya, _, sam) = World::of_three();
    world.all[sam].phone = true;
    world.all[sam].people = vec![record("@ann", Stands::Yes)];
    world.open(sam);
    world.wait(5000);
    // They are friends since a moment ago, and the phone can't say so yet.
    world.all[sam].people.push(record("@maya", Stands::Yes));
    world.all[sam].cannot = vec!["friend_records"];
    for words in ["one", "two"] {
        world.write(maya, "@sam", words);
        world.wait(1000);
    }
    assert!(world.said(sam, "friend").is_empty());
    can_again(&mut world, sam);
    assert!(world.said(sam, "friend").is_empty());
    assert_eq!(world.shown(sam, "@maya"), ["< one", "< two"]);
}

#[test]
fn a_group_is_what_the_phone_says_it_is_and_nothing_before_that() {
    let mut world = four();
    let id = made(&mut world, "Hike", &["5550002222", "5550003333"]);
    world.all[0].unreached = vec!["ann"];
    does(&mut world, 0, |core, ticket| group_send(core, ticket, &id, "owed"));
    does(&mut world, 1, |core, ticket| group_send(core, ticket, &id, "here"));
    let owed = world.kept(0, "groups_owed").to_owned();
    world.close(0);
    does(&mut world, 1, |core, ticket| group_send(core, ticket, &id, "meanwhile"));
    world.all[0].cannot = vec!["groups_kept"];
    world.all[0].unreached.clear();
    let lines = world.all[0].lines.len();
    world.open(0);
    world.wait(10 * SECOND);
    world.routes_changed(0);
    world.wait(5 * SECOND);
    assert_eq!(world.kept(0, "groups_owed"), owed, "what is owed is not dropped with a group that is not known yet");
    assert_eq!(world.all[0].lines.len(), lines);
    can_again(&mut world, 0);
    assert_eq!(world.kept(0, "groups_owed"), "[]");
    assert_eq!(world.all[0].lines[lines..], ["sam: meanwhile"]);
    assert_eq!(world.all[2].lines.last().unwrap(), "maya: owed");
}

#[test]
fn an_act_in_a_group_is_over_where_groups_end_before_it_is() {
    let mut world = four();
    let id = made(&mut world, "Hike", &["5550002222"]);
    let node = &mut world.all[0];
    let before = node.did.len();
    // The routes have the words, and the phone a name.
    node.device.asked.clear();
    for (ticket, what) in [(90, "send"), (91, "leave"), (92, "rename")] {
        node.device.turn(|core| match what {
            "send" => group_send(core, ticket, &id, "bye"),
            "leave" => group_leave(core, ticket, &id),
            _ => group_rename(core, ticket, &id, "Walk"),
        });
        let texts = |it: &Asked| QUESTIONS[it.question as usize].name == "group_text_out";
        if let Some(at) = node.device.asked.iter().position(texts) {
            let asked = node.device.asked.remove(at);
            node.device.answer(asked.ticket, Some(&1i64.to_le_bytes()));
        }
    }
    node.device.turn(groups_end);
    world.serve(0);
    assert_eq!(world.all[0].did.len(), before + 3);
}

#[test]
fn friends_are_known_while_the_conversations_are_not_open() {
    let (mut world, maya, _, sam) = World::of_three();
    world.wait(5000);
    world.on_disk(sam, "closed");
    world.open(sam);
    world.write(maya, "@sam", "before");
    world.wait(1000);
    world.way = |_| None;
    world.write(sam, "@maya", "mine");
    world.turn(sam, chats_end);
    world.way = |_| Some(20);
    world.write(maya, "@sam", "meanwhile");
    world.turn(sam, |core| friends_read(core, "s:seed", 5));
    world.wait(HOUR);
    // It can begin so too, as where the disk is full.
    let routes = world.routes(sam);
    world.turn(sam, |core| friends_begin(core, true, routes));
    for address in ["@maya", NOTES] {
        let ticket = world.write(sam, address, "nowhere to keep it");
        assert_eq!(world.all[sam].did[&ticket], (false, None));
    }
    world.routes_changed(sam);
    world.wait(HOUR);
    assert!(world.core(sam).friends.people.is_friend("maya"));
    // A friend by number is heard, and written to, as the phone keeps that.
    world.all[sam].people[0].address = "5550001111".into();
    world.routes_changed(sam);
    world.wait(1000);
    world.write(maya, "@sam", "by number");
    world.wait(1000);
    world.write(sam, "5550001111", "and back");
    world.wait(1000);
    let rows = [("< 5550001111: meanwhile", ChatState::Received), ("< 5550001111: by number", ChatState::Received)];
    let rows = rows.into_iter().chain([("> 5550001111: and back", ChatState::Delivered)]).map(|(words, state)| (words.to_owned(), state));
    assert_eq!(world.all[sam].rows, rows.collect::<Vec<_>>());
    // What an older version would look for is still there.
    assert!(world.kept(sam, "friends_out").contains("mine"));
    world.all[sam].people[0].address = "@maya".into();
    world.routes_changed(sam);
    world.wait(1000);
    let file = world.all[sam].file.clone().unwrap();
    world.turn(sam, |core| crate::chats::chats_begin(core, file.to_str(), None, 0, None, None, false)).unwrap();
    world.wait(MINUTE);
    assert_eq!(world.shown(sam, "@maya"), ["< before", "> mine Delivered"]);
    assert_eq!(world.shown(maya, "@sam").len(), 5);
    assert!(world.said(sam, "mine-read").last().unwrap().1.body.get("r").unwrap().get("s:seed").is_some());
}

#[test]
fn what_an_older_version_sent_and_nobody_answered_goes_again() {
    let (mut world, maya, _, sam) = World::of_three();
    world.wait(5000);
    world.on_disk(maya, "went back");
    world.open(maya);
    for words in ["one", "two"] {
        world.write(maya, "@sam", words);
        world.wait(1000);
    }
    let (thread, rows) = world.turn(maya, |core| {
        let thread = chat_with(core, "@sam");
        (thread, chat_rows(core, thread, 0))
    });
    // It never had those two, and gave their numbers to what it sent.
    let sent: Vec<_> = rows.iter().rev().map(|row| (row.id, format!("there {}", row.id), world.now)).collect();
    world.close(maya);
    let kept = sent.iter().map(|(id, words, at)| json!({"i": *id, "b": words.as_str(), "t": *at, "o": true, "s": "sent", "m": words.as_str()}));
    let old = json!({"next": sent[1].0 + 1, "threads": vec![json!({"id": thread, "a": "@sam", "rows": Json::from(kept.collect::<Vec<_>>())})]});
    std::fs::write(world.all[maya].file.as_ref().unwrap().with_extension("old"), old.to_string()).unwrap();
    let waits = sent
        .iter()
        .map(|(id, words, at)| json!({"i": words.as_str(), "a": "@sam", "d": "sam", "w": words.as_str(), "r": *id, "f": *at, "n": *at, "t": 1}));
    world.all[maya].device.know("friends_out", &Json::from(waits.collect::<Vec<_>>()).to_string());
    world.open(maya);
    world.wait(MINUTE);
    let both = |mark: &str, came: &str| sent.iter().map(|(_, words, _)| format!("{mark} {words}{came}")).collect::<Vec<_>>();
    assert_eq!(world.shown(sam, "@maya")[2..], both("<", ""));
    assert_eq!(world.shown(maya, "@sam")[2..], both(">", " Delivered"));
    assert_eq!(world.kept(maya, "friends_out"), "[]");
}

#[test]
fn whoever_waits_for_what_became_of_words_is_told_as_they_are_let_go() {
    for (ticket, ends) in [chats_end, friends_end, friends_forget].into_iter().enumerate() {
        let (mut world, maya, _, sam) = World::of_three();
        world.wait(5000);
        let node = &mut world.all[maya];
        node.device.now = world.now;
        node.device.turn(|core| friend_send(core, ticket as u32, "@sam", "kept", None));
        // The routes have it, and say nothing before that.
        let asked = node.device.asked.pop().unwrap();
        world.turn(maya, ends);
        assert_eq!(world.all[maya].did[&(ticket as u32)], (true, None));
        assert!(world.answer(maya, &asked, &mut Out::default()));
        world.open(maya);
        world.wait(MINUTE);
        assert_eq!(world.shown(maya, "@sam"), ["> kept Delivered"]);
        assert_eq!(world.shown(sam, "@maya"), ["< kept"]);
    }
}

#[test]
fn what_an_account_asked_for_is_not_noted_once_it_is_signed_out_of() {
    let mut world = World::new();
    let maya = world.add("maya", "phone", &["@sam"]);
    world.all[maya].up = false;
    world.open(maya);
    let node = &mut world.all[maya];
    let routes = Routes { up: true, relay: "wss://one.test".into(), device: Some("phone".into()) };
    node.device.turn(|core| friends_routes(core, routes));
    node.device.wait(SETTLES, |_| {});
    // The records are read, and its askings are on their way.
    let asked = std::mem::take(&mut node.device.asked);
    let mut later = Vec::new();
    for asked in asked {
        let mut out = Out::default();
        node.answer(QUESTIONS[asked.question as usize].name, &mut In::new(&asked.given), &mut out);
        node.device.answer(asked.ticket, Some(&out.0));
        later.append(&mut node.device.asked);
    }
    assert!(later.len() >= 2);
    world.turn(maya, friends_forget);
    world.all[maya].up = true;
    for asked in later {
        let mut out = Out::default();
        assert!(world.answer(maya, &asked, &mut out));
        world.all[maya].device.answer(asked.ticket, Some(&out.0));
    }
    for name in ["history_n", "history_tries", "history_last", "since_asks", "since_last"] {
        assert_eq!(world.kept(maya, name), "", "{name}");
    }
}
