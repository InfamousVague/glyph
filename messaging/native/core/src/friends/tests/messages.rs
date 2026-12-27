use super::*;

#[test]
fn what_one_writes_is_on_every_device_of_both() {
    let (mut world, maya, mac, sam) = World::of_three();
    let sams_mac = world.add("sam", "mac", &["@maya"]);
    world.open(sams_mac);
    world.wait(5000);
    let ticket = world.write(maya, "@sam", "hello");
    world.wait(1000);
    assert_eq!(world.all[maya].did[&ticket], (true, None));
    assert_eq!(world.shown(maya, "@sam"), ["> hello Delivered"]);
    assert_eq!(world.shown(mac, "@sam"), ["> hello Sent"]);
    for one in [sam, sams_mac] {
        assert_eq!(world.shown(one, "@maya"), ["< hello"]);
        assert!(world.unread(one, "@maya"));
        assert_eq!(world.all[one].told, ["notice hello 01234"], "once, with their tune");
    }
    // One name and one time for the message, wherever it is.
    let said = world.said(maya, "text");
    assert_eq!(said.len(), 1);
    let (id, at) = (said[0].1.id.clone(), said[0].1.at);
    let copy = world.said(maya, "mine")[0].1.clone();
    assert_eq!((says(&copy.body, "i").as_deref(), number(copy.body.get("at"))), (Some(&*id), Some(at)));
    assert_ne!(copy.id, id);
    for node in 0..4 {
        let with = if node < 2 { "@sam" } else { "@maya" };
        assert_eq!(world.words(node, with)[0].1, at);
        assert_eq!(world.kept(node, "friends_in"), id);
    }
    // A copy is passed on once, and not again by who took it so.
    assert_eq!(world.said(mac, "mine").len(), 1);
    assert_eq!(world.kept(maya, "friends_out"), "[]");
    assert_eq!(world.kept(maya, "copies_out"), "");
}

#[test]
fn reading_it_on_one_device_reads_it_on_all_and_only_forward() {
    let (mut world, maya, mac, sam) = World::of_three();
    world.wait(5000);
    world.write(sam, "@maya", "one");
    world.wait(1000);
    world.write(sam, "@maya", "two");
    world.wait(1000);
    assert!(world.unread(maya, "@sam") && world.unread(mac, "@sam"));
    world.read(mac, "@sam");
    world.wait(1000);
    assert!(!world.unread(maya, "@sam"));
    assert!(world.all[maya].told.contains(&"notice gone".into()));
    // An older mark, late, moves nothing back.
    let first = world.words(maya, "@sam")[0].1;
    let at = |world: &mut World, node| world.core(node).chats.read_marks().map(|it| it.1).collect::<Vec<_>>();
    let before = at(&mut world, maya);
    let old = envelope(world.core(mac), marks::MARKS, json!({"r": json!({"@sam": first})}));
    world.turn(maya, |core| friends_heard(core, "maya", true, Some("hub-maya-mac"), Some("hub"), &old.write()));
    assert_eq!(at(&mut world, maya), before);
    assert_eq!(world.kept(mac, "read_out"), "");
}

#[test]
fn what_the_relay_keeps_waits_an_hour_and_fails_after_three_days() {
    let (mut world, maya, _, sam) = World::of_three();
    world.wait(5000);
    world.close(sam);
    world.waits = true;
    world.write(maya, "@sam", "are you there");
    world.wait(500);
    assert_eq!(world.shown(maya, "@sam"), ["> are you there Sent"]);
    // The person's own sending goes on as one that was sent; the first that goes again finds that the relay keeps it.
    world.wait(DAY);
    let sent = world.said(maya, "text").len();
    assert!((24..=27).contains(&sent), "{sent} in a day");
    world.wait(2 * DAY + HOUR);
    assert_eq!(world.shown(maya, "@sam"), ["> are you there Failed"]);
    let sent = world.said(maya, "text").len();
    world.wait(DAY);
    assert_eq!(world.said(maya, "text").len(), sent, "it goes no more");
    // The relay hands it over all the same, and what is said of it then is taken.
    world.open(sam);
    world.wait(1000);
    assert_eq!(world.shown(sam, "@maya"), ["< are you there"], "once, though it was sent so often");
    assert_eq!(world.shown(maya, "@sam"), ["> are you there Delivered"]);
}

#[test]
fn what_is_lost_goes_again_later_and_later_under_the_name_it_had() {
    let (mut world, maya, _, sam) = World::of_three();
    world.wait(5000);
    world.way = |letter| (!letter.is("text")).then_some(20);
    world.write(maya, "@sam", "lost");
    world.wait(30 * MINUTE);
    let mut times = Vec::new();
    let said: Vec<_> = world.said(maya, "text").into_iter().map(|(_, it)| (it.id.clone(), it.at)).collect();
    assert!(said.iter().all(|it| *it == said[0]), "one name and one time");
    times.push(said.len());
    // 20 s, 40, 80, 160 and then every five minutes: at 20, 60, 140, 300, 600, 900, 1200, 1500 and 1800.
    assert!((9..=10).contains(&times[0]), "{times:?}");
    world.way = |_| Some(20);
    world.wait(6 * MINUTE);
    assert_eq!(world.shown(maya, "@sam"), ["> lost Delivered"]);
    assert_eq!(world.shown(sam, "@maya"), ["< lost"]);
}

#[test]
fn an_answer_that_is_lost_makes_nothing_twice() {
    let (mut world, maya, mac, sam) = World::of_three();
    world.wait(5000);
    world.way = |letter| letter.ack.is_none().then_some(20);
    world.write(maya, "@sam", "once");
    world.wait(5 * MINUTE);
    assert!(world.said(maya, "text").len() > 2);
    for (node, with) in [(sam, "@maya"), (mac, "@sam")] {
        assert_eq!(world.shown(node, with).len(), 1);
    }
    assert_eq!(world.all[sam].told.len(), 1);
}

#[test]
fn what_no_route_takes_is_taken_back_and_the_person_is_told_why() {
    let (mut world, maya, _, _) = World::of_three();
    world.wait(5000);
    for (refuses, why) in [
        ("hub: relay: too many waiting for them", Some("relay: too many waiting for them")),
        ("hub: the relay could not be reached", None),
        ("mesh: nobody near", None),
    ] {
        world.refuses = Some(refuses);
        let ticket = world.write(maya, "@sam", "not now");
        assert_eq!(world.all[maya].did[&ticket], (false, why.map(Into::into)));
        assert!(world.shown(maya, "@sam").is_empty());
        assert_eq!(world.kept(maya, "friends_out"), "[]");
    }
    world.refuses = None;
    // With no route up, or to no friend, it is not sent this way at all.
    world.go(maya, false);
    world.write(maya, "@sam", "down");
    world.go(maya, true);
    world.write(maya, "@nobody", "who");
    assert!(world.all[maya].did.values().all(|it| !it.0));
    assert!(world.shown(maya, "@sam").is_empty());
}

#[test]
fn the_app_may_end_between_any_two_things_it_keeps() {
    let (mut world, maya, _, sam) = World::of_three();
    world.close(maya);
    world.on_disk(maya, "between");
    world.open(maya);
    world.wait(5000);
    world.close(sam);
    world.write(maya, "@sam", "kept");
    // The app ends once the conversations are kept, before its choices are.
    world.all[maya].device.know("friends_out", "[]");
    world.all[maya].device.know("copies_out", "");
    world.open(maya);
    world.open(sam);
    world.wait(MINUTE);
    assert_eq!(world.shown(maya, "@sam"), ["> kept Delivered"]);
    assert_eq!(world.shown(sam, "@maya"), ["< kept"]);
    assert_eq!(world.core(maya).chats.on_the_way(), [""; 0]);

    // And the other way about: an older version sends what it finds in the choices, and what it had done is not done again.
    world.close(sam);
    world.write(maya, "@sam", "answered");
    let waiting = world.kept(maya, "friends_out").to_owned();
    world.open(sam);
    world.wait(1000);
    assert_eq!(world.shown(maya, "@sam").last().unwrap(), "> answered Delivered");
    world.all[maya].device.know("friends_out", &waiting);
    let before = world.said(maya, "text").len();
    world.open(maya);
    world.wait(MINUTE);
    assert_eq!(world.said(maya, "text").len(), before);
    assert_eq!(world.kept(maya, "friends_out"), "[]");
}

#[test]
fn what_waited_when_the_app_closed_goes_as_it_opens() {
    let (mut world, maya, mac, sam) = World::of_three();
    world.wait(5000);
    world.way = |_| None;
    world.write(maya, "@sam", "still here");
    world.wait(1000);
    world.close(maya);
    world.wait(DAY);
    world.way = |_| Some(20);
    world.open(maya);
    world.wait(1000);
    assert_eq!(world.shown(maya, "@sam"), ["> still here Delivered"]);
    assert_eq!(world.shown(sam, "@maya"), ["< still here"]);
    assert_eq!(world.shown(mac, "@sam"), ["> still here Sent"]);
}

#[test]
fn a_rush_does_not_write_out_all_that_waits_for_each_message() {
    let (mut world, maya, mac, sam) = World::of_three();
    world.wait(5000);
    world.close(sam);
    world.close(mac);
    let count = |world: &World, name: &str| Json::read(world.kept(maya, name)).and_then(|it| it.list().map(<[_]>::len)).unwrap_or(0);
    let mut written = 0;
    for n in 0..100 {
        let before = world.kept(maya, "friends_out").to_owned();
        world.write(maya, "@sam", &format!("rush {n}"));
        written += i32::from(world.kept(maya, "friends_out") != before);
    }
    assert!((SHORT as i32..SHORT as i32 + 10).contains(&written), "{written}: those of a short list, and hardly one more");
    // All of them are written out before the second is over, and whatever is left when it stops.
    world.wait(1000);
    assert_eq!((count(&world, "friends_out"), world.kept(maya, "copies_out")), (100, ""));
    for n in 100..110 {
        world.write(maya, "@sam", &format!("rush {n}"));
    }
    world.turn(maya, friends_end);
    assert_eq!(count(&world, "friends_out"), 110);

    // Those to a number are kept nowhere else.
    let phone = world.add("ben", "phone", &["5550001111"]);
    world.all[phone].phone = true;
    world.open(phone);
    for n in 0..30 {
        world.write(phone, "5550001111", &format!("by number {n}"));
        assert_eq!(Json::read(world.kept(phone, "friends_out")).unwrap().list().unwrap().len(), n + 1);
    }
}

#[test]
fn a_friend_by_number_has_their_messages_with_the_phones_own() {
    let mut world = World::new();
    let maya = world.add("maya", "phone", &["+1 (555) 000-2222"]);
    let sam = world.add("sam", "phone", &["5550001111"]);
    for it in [maya, sam] {
        world.all[it].phone = true;
        world.open(it);
    }
    world.on_disk(sam, "by-number");
    world.open(sam);
    world.wait(1000);
    world.write(maya, "5550002222", "by number");
    world.wait(1000);
    assert_eq!(world.all[maya].rows, [("> 5550002222: by number".into(), ChatState::Delivered)]);
    assert_eq!(world.all[sam].rows, [("< 5550001111: by number".into(), ChatState::Received)]);
    assert!(world.said(maya, "mine").is_empty(), "the account's other devices have the phone for those");
    let once_more = world.said(maya, "text")[0].1.write();
    for _ in 0..2 {
        world.turn(sam, |core| friends_heard(core, "maya", false, None, Some("hub"), &once_more));
        assert_eq!(world.all[sam].rows.len(), 1);
        world.open(sam);
    }

    // The phone sleeps before it is heard that it kept what was written: by the routes all the same, and not as a text too.
    world.all[maya].sleeps = 1;
    let ticket = world.write(maya, "5550002222", "slept in between");
    world.wait(1000);
    assert!(world.all[maya].did[&ticket].0);
    assert_eq!(world.all[maya].rows.split_off(1), [("> 5550002222: slept in between".into(), ChatState::Delivered)]);
    assert_eq!(world.all[sam].rows.pop().unwrap().0, "< 5550001111: slept in between");
    world.all[maya].sleeps = 2;
    let ticket = world.write(maya, "5550002222", "can't be kept");
    assert!(!world.all[maya].did[&ticket].0);
    world.all[maya].rows.truncate(1);

    // The phone's disk is full, and the app closed before it is not: their app has been told that it came.
    world.all[sam].full = 4;
    world.write(maya, "5550002222", "kept in the end");
    world.wait(3000);
    world.write(maya, "5550002222", "and this");
    world.wait(100);
    assert_eq!(world.all[maya].rows[1].1, ChatState::Delivered);
    assert_eq!(world.all[sam].rows.len(), 1);
    world.close(sam);
    world.wait(HOUR);
    world.open(sam);
    world.wait(MINUTE);
    let mut rows: Vec<_> = world.all[sam].rows[1..].iter().map(|it| it.0.as_str()).collect();
    rows.sort_unstable();
    assert_eq!(rows, ["< 5550001111: and this", "< 5550001111: kept in the end"]);
    assert_eq!(world.core(sam).chats.on_the_way(), [""; 0]);
}

#[test]
fn a_wake_goes_to_the_number_a_record_has_and_seldom() {
    let mut world = World::new();
    let maya = world.add("maya", "phone", &["5550002222", "@ann"]);
    let sam = world.add("sam", "phone", &["5550001111"]);
    let ann = world.add("ann", "phone", &["@maya"]);
    world.all[maya].phone = true;
    world.open(maya);
    let wakes = |world: &World| world.all[maya].told.iter().filter(|it| it.starts_with("wake")).cloned().collect::<Vec<_>>();
    for words in ["one", "two", "three"] {
        world.write(maya, "5550002222", words);
        world.write(maya, "@ann", words);
    }
    assert_eq!(wakes(&world), ["wake sam at 5550002222"], "a username has no number to wake");
    world.wait(11 * MINUTE);
    world.write(maya, "5550002222", "four");
    assert_eq!(wakes(&world).len(), 2);
    let _ = (sam, ann);
}

#[test]
fn typing_goes_to_who_is_there_and_is_not_kept() {
    let (mut world, maya, _, sam) = World::of_three();
    world.wait(5000);
    world.turn(maya, |core| friend_types(core, "@sam", true, Some(true)));
    world.turn(maya, |core| friend_types(core, "@sam", false, None));
    world.turn(maya, |core| friend_types(core, "@nobody", true, None));
    world.wait(1000);
    assert_eq!(world.all[sam].told, ["@maya types true Some(true)", "@maya types false None"]);
    let said = world.said(maya, "typing");
    assert_eq!(said.len(), 2);
    assert!(said.iter().all(|(_, it)| !it.ack));
}

#[test]
fn a_note_is_on_the_accounts_devices_and_nowhere_else() {
    let (mut world, maya, mac, _) = World::of_three();
    world.wait(5000);
    world.write(maya, NOTES, "milk");
    world.wait(1000);
    assert_eq!(world.shown(maya, NOTES), ["> milk Delivered"]);
    assert_eq!(world.shown(mac, NOTES), ["> milk Sent"]);
    assert!(world.said(maya, "text").is_empty());
}

#[test]
fn what_a_blocked_person_wrote_is_not_taken_from_another_device() {
    let (mut world, maya, mac, sam) = World::of_three();
    world.all[mac].blocked = vec!["@Sam".into()];
    world.all[mac].people.clear();
    world.routes_changed(mac);
    world.wait(5000);
    world.write(sam, "@maya", "hello?");
    world.wait(1000);
    world.write(maya, "@sam", "bye");
    world.wait(1000);
    assert_eq!(world.shown(maya, "@sam"), ["< hello?", "> bye Delivered"]);
    assert_eq!(world.shown(mac, "@sam"), ["> bye Sent"]);
}

#[test]
fn what_is_sealed_for_a_key_that_is_nobodys_now_has_failed() {
    let (mut world, maya, _, sam) = World::of_three();
    world.wait(5000);
    world.close(sam);
    world.write(maya, "@sam", "for the old phone");
    // While no key of theirs is known it waits.
    world.all[maya].people[0].on = false;
    world.routes_changed(maya);
    let said = world.said(maya, "text").len();
    world.wait(HOUR);
    assert_eq!(world.said(maya, "text").len(), said);
    assert_eq!(world.shown(maya, "@sam"), ["> for the old phone Sent"]);
    world.all[maya].people[0].on = true;
    world.all[maya].people[0].id = Some("sam-again".into());
    world.routes_changed(maya);
    world.wait(1000);
    assert_eq!(world.shown(maya, "@sam"), ["> for the old phone Failed"]);
    let to: Vec<_> = world.said(maya, "text").iter().map(|(to, _)| to.to_string()).collect();
    assert!(to.iter().all(|to| to == "sam"), "it never goes to another key");
}

#[test]
fn a_peer_that_lost_it_is_given_it_again_and_no_other_is() {
    let (mut world, maya, _, sam) = World::of_three();
    world.wait(5000);
    world.close(sam);
    world.write(maya, "@sam", "again");
    let said = world.said(maya, "text")[0].1.clone();
    let mut held = |to: &str, id: &str| world.turn(maya, |core| friends_held_for(core, to, id));
    assert_eq!(held("sam", &said.id).as_deref().and_then(Envelope::read), Some(said.clone()));
    assert_eq!(held("ann", &said.id), None);
    assert_eq!(held("sam", "another"), None);
}

#[test]
fn what_went_as_the_computer_slept_is_not_taken_back() {
    let (mut world, maya, _, sam) = World::of_three();
    world.wait(5000);
    // The routes have it, and their answer comes an hour later.
    let node = &mut world.all[maya];
    node.device.now = world.now;
    node.device.turn(|core| friend_send(core, 1, "@sam", "good night", None));
    let asked = node.device.asked.pop().unwrap();
    world.now += HOUR;
    world.all[maya].device.asked.clear();
    world.turn(maya, crate::running::_wake);
    assert_eq!(world.all[maya].did[&1], (true, None));
    world.serve(maya);
    let mut out = Out::default();
    assert!(world.answer(maya, &asked, &mut out));
    world.all[maya].device.answer(asked.ticket, Some(&out.0));
    world.wait(MINUTE);
    assert_eq!(world.shown(maya, "@sam"), ["> good night Delivered"]);
    assert_eq!(world.shown(sam, "@maya"), ["< good night"]);
}

#[test]
fn what_is_read_before_friends_are_begun_is_told_once_they_are() {
    let (mut world, maya, mac, sam) = World::of_three();
    world.wait(5000);
    world.write(sam, "@maya", "hello");
    world.wait(1000);
    world.turn(mac, friends_end);
    world.read(mac, "@sam");
    assert_eq!(world.kept(mac, "read_out"), "");
    let routes = Routes { up: false, ..world.routes(mac) };
    world.turn(mac, |core| friends_begin(core, false, routes));
    assert_ne!(world.kept(mac, "read_out"), "", "it is not lost if the app closes now");
    world.routes_changed(mac);
    world.wait(1000);
    assert!(!world.unread(maya, "@sam"));
    assert_eq!(world.kept(mac, "read_out"), "");
}

#[test]
fn the_first_retry_waits_twenty_seconds_from_the_route_answer() {
    let (mut world, maya, _, _) = World::of_three();
    world.wait(5000);
    world.way = |_| None;
    let start = world.now;
    let device = &mut world.all[maya].device;
    device.now = start;
    device.turn(|core| friend_send(core, 1, "@sam", "hello", None));
    world.now += 12_000;
    world.serve(maya);
    let waiting = Json::read(world.kept(maya, "friends_out")).unwrap();
    let next = waiting.list().unwrap()[0].get("n").unwrap().int().unwrap();
    assert_eq!(next, world.now + 20_000);
    assert_eq!(world.said(maya, "text")[0].1.at, start);
}

#[test]
fn a_call_sign_goes_to_the_friend_and_only_incoming_copies() {
    let (mut world, maya, _, sam) = World::of_three();
    world.wait(5000);
    world.write(maya, "@sam", "hello");
    world.wait(1000);
    assert_eq!(world.said(maya, "text")[0].1.says("cs"), Some("01234"));
    assert_eq!(world.said(maya, "mine")[0].1.says("cs"), None);
    assert_eq!(world.said(sam, "mine")[0].1.says("cs"), Some("01234"));
}

#[test]
fn a_saved_copy_that_no_longer_fits_is_left_to_history() {
    let mut world = World::new();
    let old = json!([json!({"a": "@sam", "t": "x".repeat(crate::packets::PACKET), "i": "legacy", "at": T0, "o": true})]);
    let phone = world.add_with("maya", "phone", vec![], [("copies_out", old.to_string().as_str())]);
    world.open(phone);
    world.wait(1000);
    assert!(world.said(phone, "mine").is_empty());
    assert!(world.kept(phone, "copies_out").is_empty());
}

#[test]
fn copies_have_a_final_attempt_after_the_wait_is_over() {
    let body = json!({"i": "message", "a": "@sam", "t": "hello", "o": true, "at": T0});
    let first = T0 - 30 * MINUTE + 5000;
    let kept = json!([json!({"e": "copy", "b": body, "f": first, "h": first, "n": 1, "x": T0})]).to_string();
    let mut device = Device::new([("copies_out", kept.as_str())]);
    device.now = T0;
    device.turn(|core| {
        copies::load(core);
        copies::look(core, true);
    });
    let mut out = Out::default();
    NetSent { sent: true, ..NetSent::lost() }.put(&mut out);
    let sent = device.asked.pop().unwrap();
    device.now += 10_000;
    device.answer(sent.ticket, Some(&out.0));
    assert!(!device.kept("copies_out").is_empty(), "the retry began before the wait was over");
    device.turn(|core| copies::look(core, true));
    let last = device.asked.pop().unwrap();
    device.answer(last.ticket, Some(&out.0));
    assert!(device.kept("copies_out").is_empty());
}

#[test]
fn the_first_send_of_a_legacy_fresh_copy_counts_once() {
    // The old, unwrapped shape used n for a fresh incoming copy.
    let kept = json!([json!({"i": "message", "a": "@sam", "t": "hello", "at": T0, "o": false, "n": 1})]).to_string();
    let mut device = Device::new([("copies_out", kept.as_str())]);
    device.now = T0;
    device.turn(|core| {
        copies::load(core);
        copies::look(core, true);
    });
    let sent = device.asked.pop().unwrap();
    let mut out = Out::default();
    NetSent { sent: true, ..NetSent::lost() }.put(&mut out);
    device.answer(sent.ticket, Some(&out.0));
    let list = Json::read(device.kept("copies_out")).unwrap();
    let copy = &list.list().unwrap()[0];
    assert_eq!(number(copy.get("n")), Some(1));
    assert_eq!(number(copy.get("x")), Some(T0 + 20_000));
    assert_eq!(number(copy.get("b").unwrap().get("n")), Some(1));
}
