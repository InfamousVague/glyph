//! The watch on names, with the relay's directory of [`World`].
use super::*;
use crate::json::Map;
use crate::people::name_watch::{Lookups, NameKind, signed_in};
use crate::running::_wake;
use crate::time::MINUTE;

fn watched(world: &World, i: usize) -> NamesWatched {
    names_watched(&world.phones[i].device.core)
}

fn own(world: &World) -> Option<(NameKind, String)> {
    watched(world, 0).own.map(|it| (it.kind, it.other))
}

/// Gives a username to somebody, or to nobody.
fn give(world: &mut World, name: &str, keys: Option<&Keys>) {
    let name = (name.to_owned(), String::new());
    match keys {
        Some(keys) => world.names.insert(name, keys.clone()),
        None => world.names.remove(&name),
    };
}

/// Friends who have usernames and no device, as one list.
fn many(world: &mut World, count: usize) -> String {
    let line = |i: usize| {
        let (keys, name) = (Keys::new(), format!("friend{i}"));
        give(world, &name, Some(&keys));
        json!({"u": name, "i": keys.id, "k": keys.key, "s": "yes", "a": 1})
    };
    Json::List((0..count).map(line).collect()).to_string()
}

/// Two friends on one relay, one of whom is away from now on.
fn one_away() -> World {
    let mut world = World::of(2);
    (0..2).for_each(|i| world.at_relay(i, HOME, 1));
    world.befriend(0, 1);
    world.wait(HOUR);
    world.phones[1].on = false;
    world
}

#[test]
fn a_name_that_leads_to_someone_else_is_told_of_only_once_it_led_to_the_friend() {
    let mut world = World::of(3);
    (0..3).for_each(|i| world.at_relay(i, HOME, 1));
    world.befriend(0, 1);
    world.befriend(0, 2);
    let (bnna, hers, other) = (world.id(1), world.phones[1].keys.clone(), Keys::new());
    give(&mut world, "bnna", Some(&other));
    world.phones[0].said.clear();
    world.wait(2 * DAY);
    let found = watched(&world, 0);
    let change = &found.friends[0].change;
    assert_eq!((found.friends.len(), found.watched, &*change.username, &change.other), (1, 2, "bnna", &other.id));
    let told = Vec::from_iter(world.phones[0].said.iter().filter(|it| it.1 == "name"));
    assert_eq!((told[0].0.as_str(), told[0].3), (&*bnna, Way::Every));
    // She is told by her friend, and finds out herself at her next sign-in.
    let told = watched(&world, 1).told;
    assert_eq!((told.len(), told[0].kind, told[0].by.as_ref()), (1, NameKind::Told, Some(&world.id(0))));
    assert_eq!(world.phones[1].notices.len(), 1);
    world.at_relay(1, "wss://relay.example.org/hub", 2);
    world.at_relay(1, HOME, 3);
    world.wait(HOUR);
    let change = watched(&world, 1).own.unwrap();
    assert_eq!((change.kind, &change.other), (NameKind::None, &other.id));
    assert_eq!(world.phones[1].notices.len(), 2);

    // It leads to her again, or to nobody, and that is all there was to it.
    for now in [Some(&hers), None] {
        give(&mut world, "bnna", Some(&other));
        world.wait(2 * DAY);
        assert_eq!(watched(&world, 0).friends.len(), 1);
        give(&mut world, "bnna", now);
        world.wait(2 * DAY);
        assert!(watched(&world, 0).friends.is_empty());
    }
    // At another relay her name never led to her: what it leads to there says nothing.
    give(&mut world, "bnna", Some(&other));
    (0..3).for_each(|i| world.at_relay(i, ELSEWHERE, 9));
    world.wait(3 * DAY);
    assert!(watched(&world, 0).friends.is_empty());
    assert_eq!(watched(&world, 1).own, None);
}

#[test]
fn of_a_friend_whose_name_was_never_theirs_nothing_is_said() {
    let mut world = World::of(1);
    world.at_relay(0, HOME, 1);
    let (holder, other) = (Keys::new(), Keys::new());
    give(&mut world, "holder", Some(&holder));
    let list = json!([json!({"u": "holder", "i": other.id.as_str(), "k": other.key.as_str(), "s": "yes", "a": 1})]).to_string();
    world.phones[0].turn(|core| friends_join(core, &list, "{}"));
    world.wait(3 * DAY);
    assert!(world.asked.iter().any(|it| it.1 == "holder"));
    assert!(watched(&world, 0).friends.is_empty() && world.phones[0].said.iter().all(|it| it.1 != "name"));
}

#[test]
fn a_friend_from_before_is_watched_once_a_lookup_led_to_them() {
    let mut world = World::of(1);
    world.at_relay(0, HOME, 1);
    let list = many(&mut world, 1);
    world.phones[0].turn(|core| friends_join(core, &list, "{}"));
    world.wait(DAY + HOUR);
    let other = Keys::new();
    give(&mut world, "friend0", Some(&other));
    world.wait(2 * DAY);
    assert_eq!(watched(&world, 0).friends.first().map(|it| &it.change.other), Some(&other.id));
}

#[test]
fn a_friend_under_a_new_name_is_followed_once_the_directory_agrees() {
    let mut world = World::of(2);
    (0..2).for_each(|i| world.at_relay(i, HOME, 1));
    world.befriend(0, 1);
    world.wait(HOUR);
    let (keys, other) = (world.phones[1].keys.clone(), Keys::new());
    let goes_by = |world: &mut World, name: &str| {
        world.phones[1].username = name.into();
        let mine = world.phones[1].mine();
        world.act(1, |core| people_mine(core, mine));
        world.act(1, friends_tell);
    };
    give(&mut world, "bnna.new", Some(&keys));
    give(&mut world, "bnna", Some(&other));
    goes_by(&mut world, "bnna.new");
    world.wait(3 * DAY);
    assert!(watched(&world, 0).friends.is_empty());
    let asked = world.asked.len();
    world.wait(DAY);
    assert_eq!(world.asked.len() - asked, 2, "each asks once a day about the other");
    // One that is somebody else's is not taken for hers.
    goes_by(&mut world, "bnna");
    give(&mut world, "bnna.new", Some(&other));
    world.wait(2 * DAY);
    assert_eq!(watched(&world, 0).friends[0].change.username, "bnna.new");
}

#[test]
fn whoever_was_just_looked_up_is_asked_about_a_day_later() {
    let mut world = one_away();
    world.asked.clear();
    let other = Keys::new();
    give(&mut world, "bnna", Some(&other));
    world.wait(DAY - HOUR - MINUTE);
    assert_eq!(world.asked, []);
    world.wait(2 * MINUTE);
    assert_eq!((world.asked.len(), &watched(&world, 0).friends[0].change.other), (1, &other.id));
}

#[test]
fn what_is_wrong_is_asked_about_again_a_day_later_whatever_the_devices_turn() {
    let mut world = one_away();
    let mine = MyProfile { device: 2, devices: 4, ..world.phones[0].mine() };
    world.act(0, |core| people_mine(core, mine));
    let until_shown = |world: &mut World| {
        give(world, "bnna", Some(&Keys::new()));
        let hours = (0..=4 * 24 + 1).find(|_| {
            world.wait(HOUR);
            !watched(world, 0).friends.is_empty()
        });
        hours.unwrap()
    };
    assert!(until_shown(&mut world) > 0);
    let asked = world.asked.len();
    world.wait(DAY);
    assert_eq!((world.asked.len() - asked, watched(&world, 0).friends.len()), (1, 1));
    give(&mut world, "bnna", None);
    world.wait(DAY);
    assert_eq!((world.asked.len() - asked, watched(&world, 0).friends.len()), (2, 0));
    // Of nobody who is no friend.
    until_shown(&mut world);
    let bnna = world.id(1);
    world.act(0, |core| friend_remove(core, 1, &bnna));
    world.wait(0);
    assert!(watched(&world, 0).friends.is_empty());
}

#[test]
fn lookups_are_spread_and_never_more_than_the_relay_answers() {
    let mut world = World::of(1);
    world.at_relay(0, HOME, 1);
    let friends = many(&mut world, 60);
    assert_eq!(world.phones[0].turn(|core| friends_join(core, &friends, "{}")), 60);
    let mut most = 0;
    world.asked.clear();
    for _ in 0..24 {
        let had = world.asked.len();
        world.wait(HOUR);
        most = most.max(world.asked.len() - had);
    }
    assert!(most <= 15, "{most} in one hour");
    assert_eq!(world.asked.len(), 61, "each friend once, and its own name");
    assert!(world.asked.is_sorted_by(|a, b| b.2 - a.2 >= MINUTE));
    // A relay that cannot be asked is asked again ten minutes later, and one that says it was too often after an hour.
    world.shut = true;
    let had = world.asked.len();
    world.wait(HOUR * 5);
    assert!((world.asked.len() - had) <= 30);
    (world.shut, world.too_many) = (false, true);
    let had = world.asked.len();
    world.wait(HOUR * 5);
    assert!((1..=5).contains(&(world.asked.len() - had)));
}

#[test]
fn a_device_that_is_never_on_for_long_comes_to_everyone() {
    let mut world = World::of(1);
    let friends = many(&mut world, 30);
    world.phones[0].turn(|core| friends_join(core, &friends, "{}"));
    // Some were asked about by a clock that was ahead.
    let ahead = Vec::from_iter(world.phones[0].friends.keys().take(5).map(|id| (id.clone(), Json::from(world.now + 9 * DAY))));
    let relays = vec![(HOME.to_owned(), json!({"c": Json::Map(Map(ahead))}))];
    let kept = json!({"me": world.id(0), "r": Json::Map(Map(relays))}).to_string();
    world.phones[0].turn(|core| core.keep("name_watch", kept));
    for _ in 0..10 {
        world.phones[0].restart();
        world.at_relay(0, HOME, 1);
        world.wait(10 * HOUR);
    }
    let asked = BTreeSet::from_iter(world.asked.iter().filter(|it| it.2 < NOON + 3 * DAY).map(|it| &it.1));
    assert_eq!(asked.len(), 31, "everyone within three days, and its own name");
}

#[test]
fn devices_of_an_account_share_the_days_between_them() {
    let mut world = World::of(1);
    let keys = world.phones[0].keys.clone();
    for _ in 1..3 {
        world.join(keys.clone(), "anna");
    }
    let friends = many(&mut world, 30);
    for i in 0..3 {
        world.at_relay(i, HOME, 1);
        world.phones[i].turn(|core| friends_join(core, &friends, "{}"));
        let mine = MyProfile { device: i as u32, devices: 3, ..world.phones[i].mine() };
        world.act(i, |core| people_mine(core, mine));
    }
    world.wait(6 * DAY + 2 * HOUR);
    for i in 0..30 {
        let name = format!("friend{i}");
        let asked = Vec::from_iter(world.asked.iter().filter(|it| it.1 == name));
        assert!(asked.len() >= 6 && asked.is_sorted_by(|a, b| (23 * HOUR..=25 * HOUR).contains(&(b.2 - a.2))), "{asked:?}");
        assert_eq!(BTreeSet::from_iter(asked.iter().map(|it| it.0)).len(), 3, "by each device in its turn");
    }
}

#[test]
fn lookups_are_shared_by_the_devices_and_a_third_is_left_to_the_watch() {
    let mut lookups = Lookups::default();
    let taken = |lookups: &mut Lookups, now: i64| (0..50).filter(|_| lookups.take(now)).count();
    assert_eq!(taken(&mut lookups, NOON), 20);
    assert_eq!(taken(&mut lookups, NOON + HOUR), 20, "in each hour");
    lookups = Lookups::default();
    lookups.share(3);
    assert_eq!(taken(&mut lookups, NOON), 7, "of ten");
    lookups.refused(NOON + 2 * HOUR);
    assert_eq!((taken(&mut lookups, NOON + 3 * HOUR - 1), taken(&mut lookups, NOON + 3 * HOUR)), (0, 7));
}

fn sign_in(world: &mut World) {
    world.wait(11 * MINUTE);
    world.act(0, signed_in);
    world.wait(2 * MINUTE);
}

#[test]
fn a_name_of_ones_own_that_was_lost_is_told_of_once_and_says_how() {
    let mut world = World::of(1);
    world.at_relay(0, HOME, 1);
    sign_in(&mut world);
    assert_eq!((own(&world), world.phones[0].notices.len()), (None, 0));
    let (mine, other) = (world.phones[0].keys.clone(), Keys::new());
    give(&mut world, "anna", Some(&other));
    (0..6).for_each(|_| sign_in(&mut world));
    assert_eq!((own(&world), world.phones[0].notices.len()), (Some((NameKind::None, other.id.clone())), 1));
    give(&mut world, "anna.new", Some(&mine));
    sign_in(&mut world);
    assert_eq!(own(&world), Some((NameKind::Changed, other.id.clone())));
    // Given up here too, nothing is wrong with it. Nor is it when nobody has it.
    let goes_by = |world: &mut World, name: &str| {
        world.phones[0].username = name.into();
        let mine = world.phones[0].mine();
        world.act(0, |core| people_mine(core, mine));
    };
    goes_by(&mut world, "");
    assert_eq!(own(&world), None);
    goes_by(&mut world, "anna");
    sign_in(&mut world);
    assert!(own(&world).is_some());
    give(&mut world, "anna", None);
    sign_in(&mut world);
    assert_eq!(own(&world), None);

    // The relay says that the account has it, and then that somebody else does.
    give(&mut world, "anna.new", None);
    give(&mut world, "anna", Some(&mine));
    world.wait(11 * MINUTE);
    world.phones[0].turn(signed_in);
    world.phones[0].turn(_wake);
    world.answer(0);
    give(&mut world, "anna", Some(&other));
    world.settle();
    assert_eq!(own(&world), Some((NameKind::Contradicts, other.id)));
}

#[test]
fn what_another_account_found_is_not_shown_and_its_name_is_known_as_the_old_keys() {
    let mut world = World::of(2);
    (0..2).for_each(|i| world.at_relay(i, HOME, 1));
    world.befriend(0, 1);
    sign_in(&mut world);
    let (mine, other) = (world.phones[0].keys.clone(), Keys::new());
    give(&mut world, "anna", Some(&other));
    sign_in(&mut world);
    let (bnna, said) = (world.id(1), json!({"u": "anna", "i": other.id.as_str()}).to_string());
    world.act(0, |core| person_said(core, &bnna, "name", &said, true));
    assert_eq!((own(&world).is_some(), watched(&world, 0).told.len()), (true, 1));
    // Somebody signs in with new keys, under the name that the relay still has for the old ones.
    world.phones[0].keys = Keys::new();
    world.phones[0].restart();
    world.at_relay(0, HOME, 1);
    assert_eq!((own(&world), watched(&world, 0).told.len()), (None, 0));
    give(&mut world, "anna", Some(&mine));
    sign_in(&mut world);
    assert_eq!(own(&world), Some((NameKind::Old, mine.id)));
}

#[test]
fn what_was_found_is_kept_until_it_is_known_whose_it_is() {
    let mut world = one_away();
    let (keys, kept) = (world.phones[0].keys.clone(), world.phones[0].device.kept("name_watch").to_owned());
    world.phones[0].keys = Keys { id: String::new(), key: String::new(), secret: Vec::new() };
    world.phones[0].restart();
    let relay = RelayHere { address: HOME.into(), dialled: HOME.into(), up: true, since: NOON };
    world.phones[0].turn(|core| relay_now(core, Some(relay)));
    world.wait(HOUR);
    assert_eq!(world.phones[0].device.kept("name_watch"), kept);
    world.phones[0].keys = keys;
    world.phones[0].restart();
    assert_eq!((own(&world), world.phones[0].device.kept("name_watch")), (None, &*kept));
}

#[test]
fn ones_own_name_is_asked_about_as_soon_as_a_lookup_under_way_is_over() {
    let mut world = one_away();
    let is_lookup = |world: &World| world.phones[0].device.asked.iter().any(|it| QUESTIONS[it.question as usize].name == "who_is");
    while !is_lookup(&world) {
        world.now = world.phones[0].device.wake.unwrap();
        world.phones[0].device.now = world.now;
        world.phones[0].turn(_wake);
    }
    world.asked.clear();
    world.phones[0].turn(signed_in);
    world.wait(2 * MINUTE);
    assert_eq!(world.asked.iter().map(|it| &*it.1).collect::<Vec<_>>(), ["bnna", "anna"]);
}

#[test]
fn only_a_friend_is_believed_about_ones_name_and_it_is_told_of_once_a_week() {
    let mut world = World::of(3);
    (0..3).for_each(|i| world.at_relay(i, HOME, 1));
    let (anna, bnna, cnna, stranger, other) = (world.id(0), world.id(1), world.id(2), Keys::new().id, Keys::new().id);
    world.befriend(0, 1);
    world.befriend(0, 2);
    let heard = |world: &mut World, from: &str, name: &str, other: &str, sealed: bool| {
        let said = json!({"u": name, "i": other, "at": world.now}).to_string();
        world.act(0, |core| person_said(core, from, "name", &said, sealed));
        (watched(world, 0).told.len(), world.phones[0].notices.len())
    };
    for (from, name, other, sealed) in
        [(&stranger, "anna", &*other, true), (&bnna, "someone", &*other, true), (&bnna, "anna", &*anna, true), (&bnna, "anna", &*other, false)]
    {
        assert_eq!(heard(&mut world, from, name, other, sealed), (0, 0));
    }
    assert_eq!(heard(&mut world, &bnna, "anna", "not a name", true), (0, 0));
    assert_eq!(heard(&mut world, &bnna, "@Anna", &other, true), (1, 1));
    // The same from another friend, and from her other device an hour later.
    assert_eq!(heard(&mut world, &cnna, "anna", &other, true), (2, 1));
    world.wait(HOUR);
    assert_eq!(heard(&mut world, &bnna, "anna", &other, true), (2, 1));
    world.wait(7 * DAY);
    assert_eq!(heard(&mut world, &cnna, "anna", &other, true), (1, 2));
}
