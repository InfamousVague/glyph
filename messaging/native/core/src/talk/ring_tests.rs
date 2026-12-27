//! What the app did as friends called and were called, and as a call was worked from another device, replayed
//! (`vectors/calls_ringing_v1.json`), and each rule by itself.
use super::elsewhere::{self, Command, Elsewhere, Stands};
use super::names::Channel;
use super::ringing::{Came, Do, Friend, Line, NoCall, Ring, Rings, Tone, What};
use super::tests::Dice;
use crate::circles::record::SpaceKind as Kind;
use crate::json;
use crate::json::Json;
use std::sync::LazyLock;

static FILE: LazyLock<Json> = LazyLock::new(|| {
    let mut text = include_str!("../../vectors/calls_ringing_v1.json").to_owned();
    for letter in "0123456789abcdef".chars() {
        text = text.replace(&format!("\"{letter}*64\""), &format!("\"{}\"", letter.to_string().repeat(64)));
    }
    Json::read(&text).unwrap()
});

fn row(j: &Json) -> &[Json] {
    j.list().unwrap()
}
fn word(j: &Json) -> &str {
    j.str().unwrap()
}
fn int(j: &Json) -> i64 {
    j.int().unwrap()
}
fn yes(j: &Json) -> bool {
    j.bool().unwrap()
}

/// Friends as the recording has them. Pat only asked to be one.
fn friend(id: &str) -> Option<Friend> {
    let name = [("maya", "Maya Chen"), ("sam", "Sam")].iter().find(|it| it.0 == id)?.1;
    Some(Friend { id: id.into(), name: name.into(), reachable: true, apart: false })
}
fn no_group(_: &str) -> Option<String> {
    None
}
/// What the conversation said of a call before the core gave a code for it.
fn said(line: Line, video: bool) -> String {
    let call = if video { "video call" } else { "call" };
    match line {
        Line::Missed => format!("Missed {call}"),
        Line::OtherRelay => format!("Missed {call} · calls don't reach another relay yet"),
        Line::NoAnswer => format!("No answer · {call}"),
        Line::Declined => format!("Declined · {call}"),
        Line::Cancelled => format!("Cancelled {call}"),
    }
}
/// What was done that others see.
fn seen(done: Vec<Do>) -> Vec<Json> {
    let mut all: Vec<Json> = done
        .into_iter()
        .filter_map(|one| match one {
            Do::Send { to, body, .. } => Some(Json::List(vec!["send".into(), to.into(), body])),
            Do::Mine(body) => Some(Json::List(vec!["mine".into(), body])),
            Do::Note { friend, line, video } => Some(json!(["note", format!("@{friend}"), said(line, video)])),
            _ => None,
        })
        .collect();
    // What goes to one and what goes to another have no order between them.
    all.sort_by_key(ToString::to_string);
    all
}

#[test]
fn friends_call_and_are_called_as_ever() {
    for afternoon in row(FILE.get("friends").unwrap()) {
        let mut it = Rings::new("nora", None, 0);
        for step in row(afternoon) {
            let [ms, what, did, top, calling, waiting] = row(step) else { panic!() };
            let (now, what) = (int(ms), row(what));
            it.tick(now);
            let mut done = it.todo();
            match word(&what[0]) {
                "call" => {
                    let mut to = friend(word(&what[1])).unwrap();
                    to.reachable = yes(&what[3]);
                    if it.call(&to, yes(&what[2]), now).is_ok() {
                        let Some(Do::Join(channel, video)) = it.todo().into_iter().find(|one| matches!(one, Do::Join(..))) else { panic!() };
                        assert_eq!(video, yes(&what[2]));
                        it.joining(&channel, now);
                        let number = row(did).iter().find_map(|one| row(one).get(2)?.get("i")?.str()).unwrap();
                        crate::crypto::tests::fix(&crate::files::unhex(number).unwrap());
                        it.came_in(&channel.room(), "Me", now);
                        it.sent(yes(&what[4]), now);
                    }
                }
                "met" => it.met(word(&what[1]), now),
                "left" => it.left(word(&what[1]), now),
                "received" => {
                    let [_, from, mine, age, body] = what else { panic!() };
                    let came = Came { from: word(from), mine: yes(mine), at: now - int(age), body };
                    it.received(&came, friend(word(from)).as_ref(), no_group, now);
                }
                "dismiss" => it.dismiss(word(&what[1]), now),
                "answer" => {
                    it.answer(word(&what[1]), now);
                    let channel = it.top().unwrap().channel.clone();
                    it.joining(&channel, now);
                }
                "offer" => it.offer(Channel::read(&what[1]).unwrap(), "Someone", now),
                _ => {}
            }
            done.extend(it.todo());
            // Told to leave a call, this device does.
            let leave = done.iter().find_map(|one| if let Do::Leave(room) = one { Some(room.clone()) } else { None });
            if let Some(room) = leave {
                it.left(&room, now);
                done.extend(it.todo());
            }
            let mut expected = row(did).to_vec();
            expected.sort_by_key(ToString::to_string);
            assert_eq!(seen(done), expected, "{step}");
            let is = it.top().map(|ring| match &ring.what {
                What::Friend { call, .. } => call.as_str(),
                _ => &ring.channel.seed,
            });
            assert_eq!(is, top.str(), "{step}");
            let waits = it.waiting().map(|it| json!([it.friend.as_str(), it.video, it.rings_out()]));
            assert_eq!(waits.unwrap_or(Json::Null), *waiting, "{step}");
            assert_eq!(it.waiting().is_some_and(|it| it.rings_out()), !calling.is_null(), "{step}");
        }
    }
}

#[test]
fn a_call_on_another_device_is_shown_and_worked_as_ever() {
    const START: i64 = 5_000_000;
    for run in row(FILE.get("elsewhere").unwrap()) {
        let mut it = Elsewhere::new("me", "Mac", START);
        for step in row(run) {
            let [ms, what, did, shown, there] = row(step) else { panic!() };
            let (now, what) = (START + int(ms), row(what));
            while let Some(at) = it.wake().filter(|at| *at <= now) {
                it.tick(at);
            }
            match word(&what[0]) {
                "stands" => {
                    let is = |it: &[Json]| Stands {
                        channel: Channel::read_whole(&it[0]).unwrap(),
                        muted: yes(&it[1]),
                        deafened: yes(&it[2]),
                        locked: yes(&it[3]),
                        volume: int(&it[4]),
                    };
                    it.stands((what.len() > 1).then(|| is(&what[1..])), now);
                }
                "received" => it.received(&Came { from: "nora", mine: yes(&what[1]), at: int(&what[2]), body: &what[3] }, now),
                "ask" => it.ask(word(&what[1]), Command::named(word(&what[2])).unwrap(), int(&what[3])),
                "hide" => it.hide(word(&what[1])),
                "moved" => it.moved_here(word(&what[1]), word(&what[2])),
                _ => {}
            }
            let word_of = |what: Command| ["mute", "deafen", "volume", "leave"][what as usize];
            let done: Vec<Json> = it
                .todo()
                .into_iter()
                .filter_map(|one| match one {
                    elsewhere::Do::Say { body, live } => Some(Json::List(vec![body, live.into()])),
                    elsewhere::Do::Turn(what, to) => Some(json!([word_of(what), to])),
                    elsewhere::Do::Changed => None,
                })
                .collect();
            assert_eq!(Json::List(done), *did, "{step}");
            // The app looked for calls that went quiet every ten seconds, and the core forgets each in its time.
            let fresh = |one: &&Json| int(ms) - int(&row(one)[7]) <= 55_000;
            let told: Vec<Json> = row(there).iter().filter(fresh).cloned().collect();
            let all = it.there.iter().map(|it| {
                let name = if it.name.is_empty() { "other device" } else { &it.name };
                let [muted, deafened, locked] = [it.is.muted, it.is.deafened, it.is.locked].map(i64::from);
                json!([it.device.as_str(), name, it.is.channel.name.as_str(), muted, deafened, it.is.volume, locked, it.heard - START])
            });
            let mut all: Vec<Json> = all.collect();
            let by_device = |one: &Json| word(&row(one)[0]).to_owned();
            all.sort_by_key(by_device);
            let mut sorted = told.clone();
            sorted.sort_by_key(by_device);
            assert_eq!(all, sorted, "{step}");
            if told.len() == row(there).len() {
                let on_top = it.shown().map(|it| json!([it.device.as_str(), it.is.channel.name.as_str()]));
                assert_eq!(on_top.unwrap_or(Json::Null), *shown, "{step}");
            }
        }
    }
}

// Each rule by itself.

fn maya() -> Friend {
    friend("maya").unwrap()
}
fn heard(it: &mut Rings, from: &str, body: Json, now: i64) -> Vec<Do> {
    let group = |id: &str| (id == "team").then(|| "Team".to_owned());
    it.received(&Came { from, mine: from == "nora", at: now, body: &body }, friend(from).as_ref(), group, now);
    it.todo()
}
fn call(number: &str) -> Json {
    json!({"t": "call", "i": number, "v": false})
}
fn space(letter: &str, kind: Kind) -> Channel {
    Channel { seed: letter.repeat(64), mine: false, kind, ..Channel::new("Space", "", kind) }
}
fn channel_with_maya() -> Channel {
    Channel::of_friends("nora", "maya", "Maya Chen")
}

#[test]
fn a_friend_is_rung_only_once_this_device_is_in_the_call() {
    let mut it = Rings::new("nora", None, 0);
    it.call(&maya(), true, 0).unwrap();
    let channel = channel_with_maya();
    assert_eq!(it.todo(), [Do::Join(channel.clone(), true), Do::Changed]);
    it.joining(&channel, 10);
    assert!(it.todo().is_empty() && it.waiting().unwrap().rings_out());
    it.came_in(&channel.room(), "Nora", 20);
    let sends = |one: &Do| matches!(one, Do::Send { to, rings: true, .. } if to == "maya");
    assert!(it.todo().iter().any(sends) && it.wake().is_none());
    // Nothing is heard before the ring is on its way.
    it.sent(true, 30);
    assert_eq!(it.todo(), [Do::Loop(Tone::Out), Do::Changed]);
    assert_eq!(it.wake(), Some(35_030));
}

#[test]
fn a_ring_that_could_not_be_sent_leaves_nobody_waiting_in_the_call() {
    let mut it = Rings::new("nora", None, 0);
    it.call(&maya(), false, 0).unwrap();
    let room = channel_with_maya().room();
    it.came_in(&room, "Nora", 0);
    it.todo();
    it.sent(false, 5);
    assert_eq!(it.todo(), [Do::Leave(room), Do::Unreached("maya".into()), Do::Changed]);
    assert!(it.waiting().is_none());
    let there = |apart, reachable| Friend { apart, reachable, ..maya() };
    assert_eq!(it.call(&there(true, true), false, 0), Err(NoCall::OtherRelay));
    assert_eq!((it.call(&there(false, false), false, 0), it.todo()), (Err(NoCall::Unreachable), vec![]));
}

#[test]
fn one_who_hangs_up_while_the_ring_is_on_its_way_calls_it_off_too() {
    let mut it = Rings::new("nora", None, 0);
    it.call(&maya(), false, 0).unwrap();
    let room = channel_with_maya().room();
    it.came_in(&room, "Nora", 0);
    it.todo();
    it.left(&room, 1);
    let done = it.todo();
    assert!(matches!(&done[0], Do::Send { body, .. } if body.get("t") == Some(&"cancel".into())), "{done:?}");
    it.sent(true, 2);
    assert!(it.todo().is_empty() && it.waiting().is_none());
}

#[test]
fn a_call_rings_for_35_seconds_and_a_group_for_30_and_neither_is_heard_for_longer() {
    let mut it = Rings::new("nora", None, 0);
    assert_eq!(heard(&mut it, "maya", call("1"), 0), [Do::Loop(Tone::In), Do::Changed]);
    assert_eq!(it.wake(), Some(30_000));
    it.tick(30_000);
    assert_eq!((it.todo(), it.wake()), (vec![Do::Stop(Tone::In)], Some(35_000)));
    it.tick(35_000);
    assert_eq!(it.todo(), [Do::Note { friend: "maya".into(), line: Line::Missed, video: false }, Do::Changed]);

    heard(&mut it, "sam", json!({"t": "ring", "g": "team", "n": "Sam"}), 40_000);
    assert_eq!(it.top().map(|ring| (ring.name.as_str(), &ring.channel)), Some(("Sam", &Channel::of_group("team", "Team"))));
    assert_eq!(heard(&mut it, "sam", json!({"t": "ring", "g": "strangers", "n": "Sam"}), 40_000), []);
    it.tick(70_000);
    // A group's call that nobody took is no missed one.
    assert_eq!(it.todo(), [Do::Stop(Tone::In), Do::Changed]);
}

#[test]
fn a_call_that_comes_a_little_late_rings_all_the_same() {
    let came = |after: i64| {
        let mut it = Rings::new("me", None, 0);
        let body = call("one");
        it.received(&Came { from: "maya", mine: false, at: 0, body: &body }, Some(&maya()), no_group, after);
        it.top().is_some()
    };
    assert!(came(65_000) && !came(65_001));
}

#[test]
fn a_second_call_does_not_make_the_first_forgotten() {
    let mut it = Rings::new("nora", None, 0);
    heard(&mut it, "maya", call("1"), 0);
    heard(&mut it, "sam", call("2"), 10_000);
    let on_top = |it: &Rings| it.top().map(|ring| ring.name.clone());
    assert_eq!(on_top(&it).as_deref(), Some("Sam"));
    heard(&mut it, "sam", json!({"t": "cancel", "i": "2"}), 11_000);
    assert_eq!(on_top(&it).as_deref(), Some("Maya Chen"));
    // Only who calls can call it off, and only this account's own device says that it was answered.
    assert_eq!(heard(&mut it, "sam", json!({"t": "cancel", "i": "1"}), 12_000), []);
    assert_eq!(heard(&mut it, "maya", json!({"t": "answered", "i": "1"}), 12_000), []);
    assert_eq!(heard(&mut it, "nora", json!({"t": "answered", "i": "1"}), 12_000), [Do::Stop(Tone::In), Do::Changed]);
}

#[test]
fn two_who_call_each_other_at_once_are_in_the_same_call() {
    let mut it = Rings::new("nora", None, 0);
    let channel = channel_with_maya();
    it.call(&maya(), false, 0).unwrap();
    it.joining(&channel, 0);
    it.came_in(&channel.room(), "Nora", 0);
    it.sent(true, 0);
    it.todo();
    // Nothing to answer here, and the other devices of this account stop ringing.
    assert_eq!(heard(&mut it, "maya", call("1"), 5), [Do::Mine(json!({"t": "answered", "i": "1"}))]);
    it.met(&channel.room(), 6);
    assert_eq!((it.todo(), it.wake()), (vec![Do::Stop(Tone::Out), Do::Changed], None));
}

#[test]
fn a_space_that_is_offered_waits_a_month_and_gives_way_to_a_call() {
    let mut it = Rings::new("nora", None, 0);
    it.offer(space("a", Kind::Text), "Someone", 0);
    it.offer(space("b", Kind::Voice), "Someone", 1);
    let kept = it.todo().into_iter().rev().find_map(|one| if let Do::Keep(kept) = one { Some(kept) } else { None }).unwrap();
    let seed = |it: &Rings| it.top().map(|ring| ring.channel.seed[..1].to_owned());
    assert_eq!(seed(&it).as_deref(), Some("a"));
    heard(&mut it, "maya", call("1"), 2);
    assert!(matches!(it.top().unwrap().what, What::Friend { .. }));
    heard(&mut it, "maya", json!({"t": "cancel", "i": "1"}), 3);
    // Put off, it is not raised again before the next start.
    it.dismiss(&"a".repeat(64), 4);
    assert_eq!(seed(&it).as_deref(), Some("b"));
    it.dismiss(&"b".repeat(64), 5);
    assert_eq!(seed(&it), None);

    let month = 30 * 24 * 60 * 60 * 1000;
    assert_eq!(seed(&Rings::new("nora", Some(&kept), month)).as_deref(), Some("b"));
    let mut it = Rings::new("nora", Some(&kept), 10);
    it.todo();
    // A space with no call in it is taken, and one with a call is come into as well.
    it.answer(&"a".repeat(64), 11);
    let done = it.todo();
    assert!(done.contains(&Do::Take(space("a", Kind::Text))) && !done.iter().any(|one| matches!(one, Do::Join(..))), "{done:?}");
    it.answer(&"b".repeat(64), 12);
    assert!(it.todo().contains(&Do::Join(space("b", Kind::Voice), false)) && it.top().is_none());
}

#[test]
fn a_space_a_friend_shares_shows_under_a_call_and_never_for_the_call_one_is_in() {
    let mut it = Rings::new("nora", None, 0);
    let share = |letter: &str| json!({"t": "channel", "s": letter.repeat(64), "n": "Space", "m": 1});
    heard(&mut it, "maya", call("1"), 0);
    assert_eq!(heard(&mut it, "sam", share("a"), 1), [Do::Take(space("a", Kind::Voice))]);
    heard(&mut it, "sam", share("b"), 2);
    heard(&mut it, "maya", json!({"t": "cancel", "i": "1"}), 3);
    let is = Ring { channel: space("b", Kind::Voice), name: "Sam".into(), at: 2, what: What::Shared };
    assert_eq!(it.top(), Some(&is));
    assert_eq!(heard(&mut it, "pat", share("c"), 4), []);
    it.joining(&space("b", Kind::Voice), 5);
    heard(&mut it, "sam", share("b"), 6);
    assert_eq!(it.top(), None);
}

#[test]
fn a_call_that_went_to_another_device_can_be_brought_back_for_ten_minutes() {
    let mut it = Rings::new("nora", None, 0);
    let (lounge, other) = (space("a", Kind::Voice), space("b", Kind::Voice));
    it.moved_away(lounge.clone(), 0);
    it.emptied(&other.room(), 1);
    assert_eq!((it.moved(), it.wake()), (Some(&lounge), Some(600_000)));
    it.tick(600_000);
    assert_eq!(it.moved(), None);
    it.moved_away(lounge.clone(), 0);
    it.emptied(&lounge.room(), 1);
    assert_eq!(it.moved(), None);
    it.moved_away(lounge.clone(), 0);
    it.moved_noted(1);
    assert_eq!(it.moved(), None);
    it.moved_away(lounge, 0);
    it.joining(&other, 1);
    assert_eq!(it.moved(), None);
}

#[test]
fn a_groups_call_is_heard_here_until_someone_comes() {
    let mut it = Rings::new("nora", None, 0);
    let room = Channel::of_group("team", "").room();
    it.call_group("team", &["maya".into(), "nora".into()], "Nora");
    let ring = Do::Send { to: "maya".into(), body: json!({"t": "ring", "g": "team", "n": "Nora"}), rings: false };
    assert_eq!(it.todo(), [ring]);
    it.group_rung("team", 0, 0);
    assert_eq!(it.todo(), []);
    for (ended, by) in [(0, "met"), (1, "left"), (30_000, "time")] {
        it.group_rung("team", 1, 0);
        assert_eq!(it.todo(), [Do::Loop(Tone::Out)]);
        match by {
            "met" => it.met(&room, ended),
            "left" => it.left(&room, ended),
            _ => it.tick(ended),
        }
        assert_eq!(it.todo(), [Do::Stop(Tone::Out)], "{by}");
    }
}

#[test]
fn nothing_that_comes_breaks_the_list_of_rings() {
    let mut dice = Dice(5);
    let (mut rings, mut away) = (Rings::new("me", None, 0), Elsewhere::new("here", "Mac", 0));
    let mut now = 0;
    for _ in 0..30_000 {
        now += dice.below(9_000) as i64;
        let mut body = dice.json(&["t", "i", "v", "g", "n", "c", "s", "o", "k", "d", "to", "e", "m", "f", "l", "at"], 2);
        let Json::Map(to) = &mut body else { return };
        to.set("t", dice.one(&["call", "cancel", "decline", "answered", "ring", "channel", "rcs", "rcq", "rcc"]));
        for (key, one) in [("d", "there"), ("to", "here"), ("s", &"ab".repeat(32)), ("n", "Lounge"), ("i", "one")] {
            if dice.below(2) == 0 {
                to.set(key, one);
            }
        }
        match dice.below(4) {
            0 => to.set("c", space("c", Kind::Voice).whole_json()),
            1 => to.set("c", dice.one(&["mute", "deafen", "volume", "leave"])),
            _ => {}
        }
        let from = dice.one(&["maya", "leo", "stranger", "me"]);
        let came = Came { from, mine: from == "me", at: dice.one(&[now, 0, i64::MIN, i64::MAX, now - 70_000]), body: &body };
        rings.received(&came, friend(from).as_ref(), |id| (id.len() < 5).then(|| id.into()), now);
        away.received(&came, now);
        match dice.below(8) {
            0 => _ = rings.call(&maya(), true, now),
            1 => rings.sent(dice.below(2) == 0, now),
            2 => rings.offer(space(dice.one(&["a", "b", "c"]), Kind::Voice), "Leo", now),
            _ => {}
        }
        for _ in 0..100 {
            let Some(at) = rings.wake().into_iter().chain(away.wake()).min().filter(|at| *at <= now) else { break };
            rings.tick(at);
            away.tick(at);
        }
        assert!(rings.wake().is_none_or(|at| at > now) && away.wake().is_none_or(|at| at > now));
        assert!(rings.todo().len() < 50 && away.todo().len() < 50 && away.there.len() < 12);
        rings.top();
        away.shown();
        // What was kept may have been spoilt too.
        let offer = |dice: &mut Dice| json!({"c": space("d", Kind::Voice).json(), "f": "Leo", "at": dice.one(&[now, 0, i64::MIN, i64::MAX])});
        let mut kept = Rings::new("me", Some(&json!([offer(&mut dice), body, offer(&mut dice)])), now);
        kept.tick(now);
        assert!(kept.wake().is_none_or(|at| at > now));
    }
}

fn stands() -> Stands {
    Stands { channel: space("c", Kind::Voice), muted: false, deafened: false, locked: false, volume: 100 }
}

#[test]
fn a_call_on_another_device_is_said_every_20_seconds_and_believed_for_55() {
    let mut mac = Elsewhere::new("mac", "Mac", 0);
    mac.stands(Some(stands()), 60_000);
    let mut said = Vec::new();
    while let Some(at) = mac.wake().filter(|at| *at <= 100_000) {
        mac.tick(at);
        said.extend(mac.todo().into_iter().filter_map(|one| match one {
            elsewhere::Do::Say { body, live } if word(body.get("t").unwrap()) == "rcs" => Some((at, live, body)),
            _ => None,
        }));
    }
    assert_eq!(said.iter().map(|it| (it.0, it.1)).collect::<Vec<_>>(), [(60_150, false), (80_150, true)]);

    let mut phone = Elsewhere::new("phone", "Phone", 0);
    let mut hears = |mine, at| {
        phone.received(&Came { from: "me", mine, at, body: &said[0].2 }, at);
        phone.shown().cloned()
    };
    assert_eq!(hears(false, 0), None);
    assert_eq!(hears(true, 1_000).map(|it| (it.name, it.is.channel.seed)), Some(("Mac".into(), "c".repeat(64))));
    phone.tick(56_000);
    assert!(phone.shown().is_some());
    phone.tick(56_001);
    assert!(phone.shown().is_none());
    // Back at the relay, it asks which of the others are in a call.
    phone.todo();
    phone.back();
    assert_eq!(phone.todo(), [elsewhere::Do::Say { body: json!({"t": "rcq", "d": "phone"}), live: true }]);
}

#[test]
fn a_device_does_what_it_alone_is_asked_and_only_by_the_accounts_own() {
    let mut phone = Elsewhere::new("phone", "Phone", 0);
    phone.ask("mac", Command::Mute, 1);
    let Some(elsewhere::Do::Say { body, live: false }) = phone.todo().pop() else { panic!() };
    let does = |device: &str, mine: bool, here: Option<Stands>| {
        let mut it = Elsewhere::new(device, "x", 0);
        it.stands(here, 0);
        it.todo();
        it.received(&Came { from: "me", mine, at: 1, body: &body }, 1);
        it.todo()
    };
    assert_eq!(does("mac", true, Some(stands())), [elsewhere::Do::Turn(Command::Mute, 1)]);
    assert_eq!(does("mac", false, Some(stands())), []);
    assert_eq!(does("mac", true, None), []);
    assert_eq!(does("tablet", true, Some(stands())), []);
}
