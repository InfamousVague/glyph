use super::super::groups::*;
use super::*;

/// The local member and other members recorded with Group in v0.16.6.
#[test]
fn a_phone_group_excludes_its_own_rows() {
    for (flags, mine, others) in [
        (vec![], None, vec![]),
        (vec![false, false], None, vec![0, 1]),
        (vec![true], Some(0), vec![]),
        (vec![false, true, false, true], Some(1), vec![0, 2]),
    ] {
        let roll = phone_group_roll(flags);
        assert_eq!((roll.mine, roll.others), (mine, others));
    }
}

/// Phones that all have ann's number, as she has theirs.
fn phones(ids: &[&'static str], numbers: &[&str]) -> World {
    let mut world = World::new();
    for (n, id) in ids.iter().enumerate() {
        let known = if n == 0 { &numbers[1..] } else { &numbers[..1] };
        let node = world.add(id, "phone", known);
        world.all[node].phone = true;
    }
    (0..ids.len()).for_each(|node| world.open(node));
    world.wait(1000);
    world
}
const NUMBERS: [&str; 4] = ["5550001111", "5550002222", "5550003333", "5550004444"];
pub fn four() -> World {
    phones(&["maya", "sam", "ann", "dan"], &NUMBERS)
}

/// Does something as a person, and waits until everyone has heard of it.
pub fn does(world: &mut World, node: usize, what: impl FnOnce(&mut Core, u32)) -> (bool, Option<String>) {
    let ticket = world.all[node].did.len() as u32 + 1;
    world.turn(node, |core| what(core, ticket));
    world.wait(100);
    world.all[node].did[&ticket].clone()
}
pub fn made(world: &mut World, name: &str, numbers: &[&str]) -> String {
    let (went, id) = does(world, 0, |core, ticket| group_make(core, ticket, name, numbers.to_vec()));
    assert!(went);
    id.unwrap()
}
fn state(world: &World, node: usize, id: &str) -> (String, i64, bool, Vec<String>, Vec<String>) {
    let it = &world.all[node].groups[id];
    let ids = |admins: bool| it.members.iter().filter(|it| it.admin || !admins).map(|it| it.id.clone()).collect();
    (it.name.clone(), it.v, it.gone, ids(false), ids(true))
}
/// Gives a phone an envelope as if it had come from `from`.
fn comes(world: &mut World, node: usize, from: &str, body: Json) {
    let said = envelope(world.core(node), "group", body).write();
    assert!(world.turn(node, |core| friends_heard(core, from, false, None, Some("hub"), &said)));
}

#[test]
fn a_group_goes_as_it_did_in_the_version_before() {
    let recorded = Json::read(include_str!("../../../vectors/friends_v1.json")).unwrap().get("groups").unwrap().clone();
    let all = ["+15550001", "+15550002", "+15550003", "+15550004"];
    let ids = [
        "00000000000000000000000015550001",
        "00000000000000000000000015550002",
        "00000000000000000000000015550003",
        "00000000000000000000000015550004",
    ];
    let mut world = phones(&ids, &all);
    let id = made(&mut world, " Crew ", &all[1..3]);
    let _ = does(&mut world, 0, |core, ticket| group_send(core, ticket, &id, "hello"));
    let _ = does(&mut world, 2, |core, ticket| group_send(core, ticket, &id, "hi all"));
    let _ = does(&mut world, 0, |core, ticket| group_rename(core, ticket, &id, "The crew"));
    let _ = does(&mut world, 0, |core, ticket| group_add(core, ticket, &id, all[3]));
    let _ = does(&mut world, 0, |core, ticket| group_set_admin(core, ticket, &id, ids[1], true));
    let _ = does(&mut world, 1, |core, ticket| group_set_admin(core, ticket, &id, ids[1], false));
    let _ = does(&mut world, 1, |core, ticket| group_rename(core, ticket, &id, ""));
    let _ = does(&mut world, 0, |core, ticket| group_remove(core, ticket, &id, ids[2]));
    world.close(3);
    world.all[0].unreached.push(ids[3]);
    let _ = does(&mut world, 0, |core, ticket| group_send(core, ticket, &id, "owed to Dan"));
    let _ = does(&mut world, 0, |core, ticket| group_rename(core, ticket, &id, "Three"));
    let _ = does(&mut world, 1, |core, ticket| group_leave(core, ticket, &id));

    let theirs = recorded.get("id").unwrap().str().unwrap();
    for (node, number) in all.iter().enumerate() {
        let of = |key: &str| Json::read(&recorded.get(key).unwrap().get(number).unwrap().to_string().replace(theirs, &id)).unwrap();
        let sent: Vec<_> = of("sent")
            .list()
            .unwrap()
            .iter()
            .map(|it| (it.get("to").unwrap().str().unwrap().to_owned(), it.get("envelope").unwrap().get("b").unwrap().to_string()))
            .collect();
        let said: Vec<_> = world.said(node, "group").iter().map(|(to, it)| (to.to_string(), Json::Map(it.body.clone()).to_string())).collect();
        assert_eq!(said, sent, "{number}");
        assert_eq!(world.all[node].lines, of("lines").list().unwrap().iter().map(|it| it.str().unwrap().to_owned()).collect::<Vec<_>>());
        let kept = of("records");
        let (name, v, gone, members, admins) = state(&world, node, &id);
        assert_eq!((kept.get("name").unwrap().str().unwrap(), kept.get("v").unwrap().int()), (&*name, Some(v)));
        assert_eq!(is_true(kept.get("gone")), gone);
        assert_eq!(
            kept.get("members").unwrap().list().unwrap().iter().map(|it| it.get("i").unwrap().str().unwrap().to_owned()).collect::<Vec<_>>(),
            members
        );
        assert_eq!(kept.get("admins").unwrap().list().unwrap().iter().map(|it| it.str().unwrap().to_owned()).collect::<Vec<_>>(), admins);
    }
    // What is owed is kept as the version before keeps and reads it.
    let owed = |it: &str| {
        let one = |it: &Json| (it.map().unwrap().0.iter().map(|it| it.0.clone()).collect::<Vec<_>>(), it.get("to").cloned(), it.get("t").cloned());
        Json::read(it).unwrap().list().unwrap().iter().map(one).collect::<Vec<_>>()
    };
    assert_eq!(owed(world.kept(0, "groups_owed")), owed(recorded.get("owed").unwrap().str().unwrap()));
}

#[test]
fn what_a_member_was_not_handed_goes_in_order_once_they_are_reached() {
    let mut world = four();
    let id = made(&mut world, "Crew", &NUMBERS[1..]);
    world.all[0].unreached.push("dan");
    for words in ["one", "two"] {
        assert!(does(&mut world, 0, |core, ticket| group_send(core, ticket, &id, words)).0);
    }
    let _ = does(&mut world, 0, |core, ticket| group_rename(core, ticket, &id, "Twice"));
    let _ = does(&mut world, 0, |core, ticket| group_rename(core, ticket, &id, "Thrice"));
    let _ = does(&mut world, 0, |core, ticket| group_send(core, ticket, &id, "three"));
    assert!(world.all[0].rows.iter().all(|it| it.1 == ChatState::Sent));
    let before = world.all[3].lines.len();
    let names: Vec<_> = world.said(0, "group").iter().filter(|(to, _)| *to == "dan").map(|(_, it)| it.id.clone()).collect();
    // The app is closed meanwhile.
    world.open(0);
    world.wait(HOUR);
    world.all[0].unreached.clear();
    world.routes_changed(0);
    world.wait(1000);
    assert_eq!(world.all[3].lines[before..], ["maya: one", "maya: two", "* maya named the group \"Thrice\"", "maya: three"]);
    let said = world.said(0, "group");
    let again: Vec<_> = said[said.len() - 4..].iter().map(|it| it.1.id.clone()).collect();
    assert!([0, 1, 3].iter().all(|it| names.contains(&again[*it])), "each text under the name it first had");
    assert_eq!(world.kept(0, "groups_owed"), "[]");
}

#[test]
fn what_is_owed_never_goes_before_what_was_written_first() {
    let mut world = four();
    let id = made(&mut world, "Crew", &NUMBERS[1..2]);
    world.all[0].unreached.push("sam");
    for words in ["one", "two"] {
        // Ann is reached, so that it did not fail.
        let _ = does(&mut world, 0, |core, ticket| group_add(core, ticket, &id, NUMBERS[2]));
        let _ = does(&mut world, 0, |core, ticket| group_send(core, ticket, &id, words));
    }
    world.all[0].unreached.clear();
    let device = &mut world.all[0].device;
    device.turn(routes_changed);
    device.wait(1000, |_| {});
    // A route is up again just after the first was refused.
    for _ in 0..2 {
        let first = device.asked.pop().unwrap();
        assert!(device.asked.is_empty());
        let mut refused = Out::default();
        NetSent { sent: false, ..NetSent::lost() }.put(&mut refused);
        device.answer(first.ticket, Some(&refused.0));
        assert!(device.asked.is_empty(), "the rest waits behind it");
        device.turn(routes_changed);
        device.wait(1000, |_| {});
    }
    world.serve(0);
    world.wait(1000);
    let lines = &world.all[1].lines;
    assert_eq!(lines[lines.len() - 2..], ["maya: one", "maya: two"]);
}

#[test]
fn nothing_is_owed_for_ever_or_to_who_is_gone() {
    let mut world = four();
    let id = made(&mut world, "Crew", &NUMBERS[1..]);
    world.all[0].unreached.extend(["dan", "ann"]);
    let _ = does(&mut world, 0, |core, ticket| group_send(core, ticket, &id, "old"));
    let _ = does(&mut world, 0, |core, ticket| group_remove(core, ticket, &id, "ann"));
    world.all[0].unreached = vec!["dan"];
    world.routes_changed(0);
    world.wait(1000);
    assert_eq!(world.all[2].lines.last().unwrap(), "* maya removed you", "who was taken out learns of it, and of nothing else");
    assert!(!world.all[2].lines.contains(&"maya: old".into()));
    world.wait(8 * DAY);
    world.all[0].unreached.clear();
    world.routes_changed(0);
    world.wait(1000);
    assert!(!world.all[3].lines.contains(&"maya: old".into()));
    assert_eq!(world.kept(0, "groups_owed"), "[]");

    // Never more than so many, the oldest let go of.
    world.all[0].unreached.push("dan");
    for n in 0..310 {
        let _ = does(&mut world, 0, |core, ticket| group_send(core, ticket, &id, &format!("{n}")));
    }
    let owed = Json::read(world.kept(0, "groups_owed")).unwrap();
    assert_eq!((owed.list().unwrap().len(), owed.list().unwrap()[0].get("t").unwrap().str()), (300, Some("10")));
}

#[test]
fn what_nobody_took_has_failed_and_is_the_persons_to_send_again() {
    let mut world = four();
    let id = made(&mut world, "Crew", &NUMBERS[1..3]);
    world.all[0].unreached.extend(["sam", "ann"]);
    assert_eq!(does(&mut world, 0, |core, ticket| group_send(core, ticket, &id, "alone")), (true, None));
    assert_eq!(world.all[0].rows.last().unwrap().1, ChatState::Failed);
    assert_eq!(world.kept(0, "groups_owed"), "");
    // The phone sleeps before it is heard that it kept the words.
    world.all[0].unreached.clear();
    world.all[0].sleeps = 1;
    assert_eq!(does(&mut world, 0, |core, ticket| group_send(core, ticket, &id, "slept in between")), (true, None));
    assert_eq!(world.all[0].rows[1..], [("slept in between".into(), ChatState::Sent)]);
    world.go(0, false);
    let rows = world.all[0].rows.len();
    assert_eq!(does(&mut world, 0, |core, ticket| group_send(core, ticket, &id, "down")), (false, None));
    assert_eq!(world.all[0].rows.len(), rows, "with no route it is not kept as sent this way");
}

#[test]
fn a_group_is_changed_by_its_admins_alone_and_only_forward() {
    let mut world = four();
    let id = made(&mut world, "Crew", &NUMBERS[1..3]);
    for (node, what) in [(1, "Only an admin of the group can change it"), (3, "Not in that group")] {
        for said in [
            does(&mut world, node, |core, ticket| group_rename(core, ticket, &id, "Mine")),
            does(&mut world, node, |core, ticket| group_add(core, ticket, &id, NUMBERS[0])),
            does(&mut world, node, |core, ticket| group_remove(core, ticket, &id, "ann")),
            does(&mut world, node, |core, ticket| group_set_admin(core, ticket, &id, "sam", true)),
        ] {
            assert_eq!(said, (false, Some(what.into())));
        }
    }
    let (kept, lines, told) = (state(&world, 1, &id), world.all[1].lines.len(), world.all[1].told.len());
    let list = |ids: &[&str]| ids.iter().map(|it| json!({"i": *it, "k": format!("key-of-{it}"), "a": ""})).collect::<Vec<_>>();
    let is = |v: i64, members: &[&str], admins: &[&str]| {
        let s = json!({"name": "Taken", "v": v, "members": list(members), "admins": admins.iter().map(|it| (*it).into()).collect::<Vec<Json>>()});
        json!({"g": id.as_str(), "do": "state", "s": s})
    };
    for (from, body) in [
        ("ann", is(9, &["maya", "sam", "ann"], &["ann"])),
        ("maya", is(1, &["maya", "sam", "ann"], &["maya"])),
        ("maya", is(9, &["sam", "ann"], &["maya"])),
        ("maya", is(9, &["maya", "sam", "ann"], &["ann"])),
        ("maya", is(9, &[], &["maya"])),
        ("dan", json!({"g": id.as_str(), "do": "text", "t": "not one of you"})),
        ("dan", json!({"g": id.as_str(), "do": "leave"})),
        ("dan", json!({"g": id.as_str(), "do": "typing", "on": true})),
    ] {
        comes(&mut world, 1, from, body);
    }
    assert_eq!((state(&world, 1, &id), world.all[1].lines.len(), world.all[1].told.len()), (kept, lines, told));
    comes(&mut world, 1, "maya", is(2, &["maya", "sam", "ann"], &["maya"]));
    assert_eq!((state(&world, 1, &id).0.as_str(), world.all[1].lines.len()), ("Taken", lines + 1));
}

#[test]
fn a_group_is_joined_only_where_a_friend_asks_for_it() {
    let mut world = four();
    // Ann and Sam are no friends of each other.
    let s = |v: i64| {
        let member = |it: &str| json!({"i": it, "k": format!("key-of-{it}"), "a": ""});
        json!({"name": "Hello", "v": v, "members": vec![member("ann"), member("sam")], "admins": vec!["ann".to_owned()]})
    };
    let id = "0123456789abcdef0123456789abcdef";
    comes(&mut world, 1, "ann", json!({"g": id, "do": "state", "s": s(1)}));
    assert!(world.all[1].groups.is_empty() && world.all[1].lines.is_empty());
    // Maya has them both, and is one of them.
    for id in ["short", "0123456789ABCDEF0123456789ABCDEF", "0123456789abcdef0123456789abcdeg", ""] {
        comes(&mut world, 0, "ann", json!({"g": id, "do": "state", "s": s(1)}));
    }
    comes(&mut world, 0, "ann", json!({"g": id, "do": "state", "s": s(1)}));
    assert!(world.all[0].groups.is_empty(), "one she is not in is none of hers");
    let members: Vec<_> = (0..51)
        .map(|n| json!({"i": if n == 0 { "ann".into() } else if n == 1 { "maya".into() } else { format!("{n}") }, "k": "k", "a": ""}))
        .collect();
    let of = |n: usize| {
        let state = json!({"name": "", "v": 1, "members": members[..n].to_vec(), "admins": vec!["ann".to_owned()]});
        json!({"g": id, "do": "state", "s": state})
    };
    comes(&mut world, 0, "ann", of(51));
    assert!(world.all[0].groups.is_empty());
    comes(&mut world, 0, "ann", of(50));
    assert_eq!(world.all[0].lines, ["* ann added you to a group"]);
    assert!(world.all[0].told.contains(&"sound".into()));
    let ann = world.all[0].groups[id].members[0].clone();
    assert_eq!(ann.address, "5550003333", "who sent it knows their own number least");
}

#[test]
fn a_group_has_its_limits_and_what_changes_nothing_says_nothing() {
    let mut world = four();
    assert_eq!(does(&mut world, 0, |core, ticket| group_make(core, ticket, "", vec![])), (false, Some("A group needs someone in it".into())));
    let many: Vec<_> = (0..50).map(|n| format!("55511{n:05}")).collect();
    let many: Vec<_> = many.iter().map(String::as_str).collect();
    assert_eq!(does(&mut world, 0, |core, ticket| group_make(core, ticket, "", many.clone())), (false, Some("A group can have 50 people".into())));
    let id = made(&mut world, "", &many[..49]);
    assert_eq!(world.all[0].lines, ["* You made the group"]);
    assert_eq!(does(&mut world, 0, |core, ticket| group_add(core, ticket, &id, NUMBERS[1])), (false, Some("A group can have 50 people".into())));

    let id = made(&mut world, "Crew", &NUMBERS[1..3]);
    let (v, lines) = (state(&world, 0, &id).1, world.all[0].lines.len());
    for said in [
        does(&mut world, 0, |core, ticket| group_rename(core, ticket, &id, " Crew ")),
        does(&mut world, 0, |core, ticket| group_add(core, ticket, &id, NUMBERS[1])),
        does(&mut world, 0, |core, ticket| group_remove(core, ticket, &id, "maya")),
        does(&mut world, 0, |core, ticket| group_remove(core, ticket, &id, "nobody")),
        does(&mut world, 0, |core, ticket| group_set_admin(core, ticket, &id, "maya", false)),
        does(&mut world, 0, |core, ticket| group_set_admin(core, ticket, &id, "sam", false)),
    ] {
        assert_eq!(said, (true, None));
    }
    assert_eq!((state(&world, 0, &id).1, world.all[0].lines.len()), (v, lines));
}

#[test]
fn where_the_last_admin_leaves_every_phone_makes_the_same_member_one() {
    let mut world = four();
    let id = made(&mut world, "Crew", &NUMBERS[1..]);
    assert!(does(&mut world, 0, |core, ticket| group_leave(core, ticket, &id)).0);
    for node in 1..4 {
        let (_, v, gone, members, admins) = state(&world, node, &id);
        assert_eq!((v, gone, members, admins), (1, false, vec!["sam".into(), "ann".into(), "dan".into()], vec!["ann".to_owned()]));
        assert_eq!(world.all[node].lines.last().unwrap(), "* maya left");
    }
    assert!(state(&world, 0, &id).2);
    // The new admin can go on from there, and one who left can be asked back.
    assert!(does(&mut world, 2, |core, ticket| group_add(core, ticket, &id, NUMBERS[0])).0);
    assert_eq!(world.all[0].lines.last().unwrap(), "* ann added you to \"Crew\"");
    assert!(!state(&world, 0, &id).2);
}

#[test]
fn members_who_are_away_are_woken_and_typing_is_only_for_who_is_there() {
    let mut world = four();
    let id = made(&mut world, "Crew", &NUMBERS[1..3]);
    world.close(1);
    let _ = does(&mut world, 0, |core, ticket| group_send(core, ticket, &id, "hello"));
    assert_eq!(world.all[0].told, ["wake sam at 5550002222"]);
    world.turn(2, |core| group_types(core, &id, true));
    world.wait(100);
    assert_eq!(world.all[0].told.last().unwrap(), "ann types true in a group");
    assert!(world.said(2, "group").iter().all(|(_, it)| !it.ack));
    // Sam and Ann are strangers but for the group, and no record gives Ann a number for him.
    let _ = does(&mut world, 2, |core, ticket| group_send(core, ticket, &id, "and hello"));
    assert!(world.all[2].told.iter().all(|it| !it.starts_with("wake")));
}
