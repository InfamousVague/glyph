use super::*;

/// Two phones that have each other's key, each with how it stands with the other.
fn two(maya: Stands, sam: Stands) -> World {
    let mut world = World::new();
    for (id, friend, stands) in [("maya", "5550002222", maya), ("sam", "5550001111", sam)] {
        let node = world.add_with(id, "phone", vec![record(friend, stands)], []);
        world.all[node].phone = true;
    }
    (0..2).for_each(|it| world.open(it));
    world.wait(1000);
    world
}
fn stand(world: &World) -> (Stands, Stands) {
    (world.all[0].people[0].stands, world.all[1].people[0].stands)
}

#[test]
fn one_asks_and_the_other_says_yes() {
    let mut world = two(Stands::Nothing, Stands::Nothing);
    world.turn(0, |core| contact_add(core, 1, "+1 555 000 2222"));
    assert_eq!(world.all[0].did[&1], (true, None));
    world.wait(1000);
    assert_eq!(stand(&world), (Stands::Asked, Stands::Invited));
    assert_eq!(world.all[1].told, ["sound"]);
    world.turn(1, |core| contact_accept(core, "5550001111"));
    world.wait(1000);
    assert_eq!(stand(&world), (Stands::Yes, Stands::Yes));
    assert_eq!(world.all[0].told, ["sound"]);

    world.turn(0, |core| contact_remove(core, "5550002222"));
    world.wait(1000);
    assert_eq!(stand(&world), (Stands::Nothing, Stands::Nothing));
}

#[test]
fn a_no_ends_the_asking_and_two_who_ask_are_friends_at_once() {
    let mut world = two(Stands::Nothing, Stands::Nothing);
    world.turn(0, |core| contact_add(core, 1, "5550002222"));
    world.wait(1000);
    world.turn(1, |core| contact_decline(core, "5550001111"));
    world.wait(1000);
    assert_eq!(stand(&world), (Stands::Nothing, Stands::Nothing));

    world.turn(0, |core| contact_add(core, 2, "5550002222"));
    world.turn(1, |core| contact_add(core, 1, "5550001111"));
    world.wait(1000);
    assert_eq!(stand(&world), (Stands::Yes, Stands::Yes));
}

#[test]
fn an_asking_that_was_lost_is_said_again_as_the_app_opens() {
    let world = two(Stands::Asked, Stands::Nothing);
    assert_eq!(stand(&world), (Stands::Asked, Stands::Invited));
    // Whoever has said yes, and whose yes was lost, says it again to whoever asks again.
    let world = two(Stands::Asked, Stands::Yes);
    assert_eq!(stand(&world), (Stands::Yes, Stands::Yes));
}

#[test]
fn an_asking_waits_for_their_key() {
    let mut world = two(Stands::Nothing, Stands::Nothing);
    world.all[0].people[0].on = false;
    world.routes_changed(0);
    world.wait(1000);
    world.turn(0, |core| contact_add(core, 1, "5550002222"));
    world.wait(1000);
    assert_eq!((world.all[0].people[0].stands, &world.all[0].told[..]), (Stands::Want, &["key to 5550002222".to_owned()][..]));
    assert!(world.said(0, "friend").is_empty());
    world.all[0].people[0].on = true;
    world.routes_changed(0);
    world.wait(1000);
    assert_eq!(stand(&world), (Stands::Asked, Stands::Invited));
}

#[test]
fn whoever_writes_and_is_no_friend_here_is_told_so() {
    let mut world = two(Stands::Yes, Stands::Nothing);
    world.write(0, "5550002222", "hi");
    world.wait(1000);
    assert_eq!(world.all[1].rows.len(), 1, "their words are kept all the same");
    assert_eq!(world.all[0].people[0].stands, Stands::Nothing);

    // Someone no record names, as one whose keys were left behind: told once in a while, and never for anything but words.
    world.all[1].people.clear();
    world.routes_changed(1);
    world.all[0].people[0].stands = Stands::Yes;
    world.routes_changed(0);
    world.wait(1000);
    world.write(0, "5550002222", "still there?");
    world.wait(1000);
    assert_eq!(world.all[1].rows.len(), 1);
    assert_eq!(world.all[0].people[0].stands, Stands::Nothing);
    let ends = world.said(1, "friend").len();
    for said in [envelope(world.core(0), "text", json!({"t": "x"})), envelope(world.core(0), "friend", json!({"do": "ask"}))] {
        for _ in 0..20 {
            world.turn(1, |core| friends_heard(core, "sam-lost", false, None, Some("hub"), &said.write()));
        }
    }
    world.wait(1000);
    assert_eq!(world.said(1, "friend").len(), ends + 1);

    // A device that is not the phone has not all the records, and tells nobody.
    world.all[1].phone = false;
    world.open(1);
    world.wait(HOUR);
    let said = envelope(world.core(0), "text", json!({"t": "x"})).write();
    for _ in 0..3 {
        world.turn(1, |core| friends_heard(core, "sam-lost", false, None, Some("hub"), &said));
    }
    assert_eq!(world.said(1, "friend").len(), ends + 1);
}

#[test]
fn a_friend_by_username_stops_being_one_in_the_list_of_friends_alone() {
    let (mut world, maya, _, _) = World::of_three();
    world.wait(1000);
    for what in ["end", "no"] {
        let said = envelope(world.core(maya), "friend", json!({"do": what})).write();
        world.turn(maya, |core| friends_heard(core, "sam", false, None, Some("hub"), &said));
        assert_eq!(world.all[maya].people[0].stands, Stands::Yes);
    }
}

#[test]
fn records_that_were_read_before_an_act_are_read_again() {
    let mut world = two(Stands::Nothing, Stands::Nothing);
    let mut before = Out::default();
    FriendRecords { all: world.all[0].people.clone(), listed: Vec::new(), blocked: Vec::new() }.put(&mut before);
    let device = &mut world.all[0].device;
    device.turn(|core| standing::refresh(core, false));
    let reading = device.asked.pop().unwrap();
    device.turn(|core| contact_add(core, 1, "5550002222"));
    device.answer(reading.ticket, Some(&before.0));
    world.serve(0);
    assert_eq!(world.turn(0, |core| friends(core, true)).unwrap().people[0].stands, Stands::Asked);
}

#[test]
fn words_that_come_before_the_record_does_are_kept_for_it() {
    let mut world = two(Stands::Yes, Stands::Yes);
    let sam = std::mem::take(&mut world.all[1].people);
    world.routes_changed(1);
    world.wait(MINUTE);
    world.write(0, "5550002222", "early");
    // Their key has been taken in, and this part of the app not told.
    world.all[1].people = sam;
    world.wait(1000);
    assert_eq!(world.all[1].rows[0].0, "< 5550001111: early");
    assert_eq!(stand(&world), (Stands::Yes, Stands::Yes));
}

#[test]
fn an_install_belongs_to_one_person_whatever_two_records_say() {
    let mut people = standing::People::default();
    let one = |address: &str, stands| FriendRecord { id: Some("sam".into()), ..record(address, stands) };
    let off = FriendRecord { on: false, ..one("5550009999", Stands::Yes) };
    let mut whose = |all: &[&FriendRecord], phone| {
        let all = all.iter().map(|it| (*it).clone()).collect();
        people.take(FriendRecords { all, listed: Vec::new(), blocked: Vec::new() }, phone);
        people.address_of("sam").map(str::to_owned)
    };
    let (username, asked, yes) = (one("@sam", Stands::Yes), one("5550002222", Stands::Asked), one("5550003333", Stands::Yes));
    assert_eq!(whose(&[&off, &username, &asked], true).as_deref(), Some("@sam"));
    assert_eq!(whose(&[&off, &username, &yes], true).as_deref(), Some("5550003333"));
    assert_eq!(whose(&[&off, &username, &yes], false).as_deref(), Some("@sam"), "only the phone goes by numbers");
    assert_eq!(whose(&[&one("5550004444", Stands::Yes), &yes], true).as_deref(), Some("5550003333"));
    assert_eq!(whose(&[&off], true), None);
}

#[test]
fn a_number_is_one_however_it_is_written_and_a_username_is_never_one() {
    use standing::digits;
    assert_eq!(digits(" +1 (555) 000-2222"), "5550002222");
    assert_eq!(digits("555 000 2222"), "5550002222");
    assert_eq!(digits("@Sam5550002222"), "@sam5550002222");
    assert_eq!(digits("22000"), "22000");
    assert_eq!(digits("abc12345678@rcs.google.com"), "abc12345678@rcs.google.com");
}

#[test]
fn the_feed_says_everyone_once_and_then_who_changed() {
    let mut world = two(Stands::Nothing, Stands::Nothing);
    let all = world.turn(0, |core| friends(core, true)).unwrap();
    assert!(all.whole && all.offered && all.people[0].stands == Stands::Nothing);
    assert_eq!(all.people[0].installs, ["sam"]);
    assert_eq!(world.turn(0, |core| friends(core, false)), None);
    let now = world.turn(0, |core| {
        contact_add(core, 1, "5550002222");
        friends(core, false)
    });
    let now = now.unwrap();
    assert!(!now.whole && now.people.len() == 1 && now.people[0].stands == Stands::Asked);

    let mut people = standing::People::default();
    let records = |all: &[&str]| {
        let all = all.iter().map(|it| record(it, Stands::Yes)).collect();
        FriendRecords { all, listed: Vec::new(), blocked: Vec::new() }
    };
    let mut news = |all: &[&str]| {
        people.take(records(all), true);
        let news = people.news(false, true).map(|it| (it.people.into_iter().map(|it| it.address).collect::<Vec<_>>(), it.gone));
        people.settle(true);
        news
    };
    assert_eq!(news(&["@sam", "@ann"]), Some((vec!["@ann".into(), "@sam".into()], vec![])));
    assert_eq!(news(&["@sam", "@ann"]), Some((vec![], vec![])), "what else is in a record may be another");
    assert_eq!(news(&["@sam"]), Some((vec![], vec!["@ann".into()])));
}

#[test]
fn friends_are_offered_once_a_relay_has_answered() {
    let mut world = World::new();
    let maya = world.add("maya", "phone", &[]);
    world.all[maya].up = false;
    world.open(maya);
    world.wait(1000);
    let offered = |world: &mut World| world.turn(maya, |core| friends(core, true)).unwrap().offered;
    assert!(!offered(&mut world));
    // The first look finds none, and the next is not before ten minutes have gone.
    for _ in 0..5 {
        world.turn(maya, friends_look);
    }
    assert_eq!((world.all[maya].probes, offered(&mut world)), (1, false));
    world.wait(11 * MINUTE);
    world.turn(maya, friends_look);
    assert!(offered(&mut world));
    assert_eq!(world.kept(maya, "friends_seen"), "on");
    world.open(maya);
    assert!(offered(&mut world), "known from then on");
}
