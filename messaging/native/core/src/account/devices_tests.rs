//! The account's devices against what today's Dart did (`vectors/account_devices_v1.json`): what is asked of the relay, what
//! its answers mean on every kind of device, who waits to be let in, and whom a person is warned of. Then the rules, by name.
use super::devices::*;
use super::entry::{ADDRESS, Do, WORDS};
use super::strangers::Strangers;
use super::testing::{bent, int, list, read, text};
use super::words::Words;
use crate::crypto::sign;
use crate::files::{hex, unhex};
use crate::json;
use crate::json::Json;
use crate::locks::tests::Dice;
use std::sync::LazyLock;

static RECORDED: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../vectors/account_devices_v1.json").trim()).unwrap());

fn recorded(name: &str) -> &'static Json {
    RECORDED.get(name).unwrap()
}
fn words() -> Words {
    Words::read(text(recorded("words"))).unwrap()
}

#[test]
fn the_relay_is_asked_as_it_was() {
    let (keys, by, own) = (words().keys(), text(recorded("by")), text(recorded("device")));
    let [first, second, removed, was_not_me_, deleted] = list(recorded("asked")) else { panic!() };
    let at = |it: &Json| Json::read(it.get_str("body").unwrap()).unwrap().get("at").unwrap().int().unwrap();
    for (was, ask) in [
        (first, super::devices::list(&keys, by, at(first))),
        (second, super::devices::list(&keys, by, at(second))),
        (removed, remove(&keys, by, &"cd".repeat(16), at(removed))),
        (was_not_me_, was_not_me(&keys, by, own, at(was_not_me_))),
        (deleted, delete(&keys, by, at(deleted))),
    ] {
        assert_eq!(ask.to_string(), was.to_string());
    }
    for one in list(recorded("read")) {
        let [given, read] = list(one) else { panic!("{one}") };
        let was = list(read).iter().map(|it| {
            let [number, name, platform, since, seen, here, hub] = list(it) else { panic!("{it}") };
            assert_eq!(here.bool(), Some(text(number) == own));
            let [number, name, platform, since, seen, hub] = [number, name, platform, since, seen, hub].map(|it| text(it).to_owned());
            Device { number, name, platform, since, seen, hub }
        });
        assert_eq!(Device::read_list(&json!({"list": given.clone()})), was.collect::<Vec<_>>());
    }
}

#[test]
fn a_removal_is_believed_as_it_was() {
    let (keys, own, joined) = (words().keys(), text(recorded("device")), int(recorded("joined")));
    for one in list(recorded("proofs")) {
        let [proof, believed] = list(one) else { panic!("{one}") };
        assert_eq!(is_removed(proof, keys.address(), own, joined), believed.bool().unwrap(), "{proof}");
    }
    // What this version signs is believed too, and only by the device it was signed for.
    let ask = remove(&keys, "x", own, joined);
    assert!(is_removed(&ask, &keys.address().to_lowercase(), own, joined));
    assert!(!is_removed(&ask, keys.address(), &new_number(), joined));
    let mut dice = Dice(4);
    for _ in 0..3000 {
        let odd = bent(&ask, &mut dice);
        assert!(!is_removed(&odd, keys.address(), own, joined) || (odd.get("body"), odd.get("sig")) == (ask.get("body"), ask.get("sig")), "{odd}");
    }
}

#[test]
fn each_answer_means_what_it_meant_to_each_kind_of_device() {
    let (address, own, joined) = (words().keys().address().to_owned(), text(recorded("device")), int(recorded("joined")));
    for one in list(recorded("checks")) {
        let [kind, cut_short, first, second, asked, was] = list(one) else { panic!("{one}") };
        let kind = match text(kind) {
            "phone" => Kind::Phone,
            "own" => Kind::Own,
            _ => Kind::Browser,
        };
        let before = cut_short.bool().unwrap().then(|| "ba".repeat(16));
        let mut it = Check { kind, address: address.clone(), number: own.into(), hub: String::new(), joined, before };
        let mut asks = vec![Json::from(it.ask().get_str("d").unwrap())];
        // No answer changes nothing.
        let mut standing = (!first.is_null()).then(|| it.heard(first));
        if let Some(Err(ask)) = &standing {
            asks.push(ask.get_str("d").unwrap().into());
            standing = (!second.is_null()).then(|| it.heard(second));
        }
        let standing = standing.map(Result::unwrap);
        if let Some(Standing::In { list: Some(number) }) = &standing {
            asks.push(vec![Json::from("add"), number.as_str().into()].into());
        }
        let stands = match standing {
            None | Some(Standing::In { .. } | Standing::Moved(_)) => "in",
            Some(Standing::Removed) => "removed",
            Some(Standing::Off) => "forgotten",
            Some(Standing::Unknown) => "unknown",
        };
        assert_eq!((stands, &asks[..]), (text(was), list(asked)), "{one}");
    }
    let mut it = Check { kind: Kind::Own, address, number: own.into(), hub: "ab".repeat(16), joined, before: None };
    assert_eq!(it.ask().get_str("h"), Some(&*"ab".repeat(16)));
    let moved = it.heard(&read(r#"{"known":false,"moved":{"move":{"v":1}}}"#));
    assert_eq!(moved, Ok(Standing::Moved(json!({"v": 1}))), "what the account signed for it is handed on");
}

#[test]
fn a_device_forgets_what_it_forgot() {
    let was = list(recorded("forgotten"));
    let [_, _, address] = list(&was[0]) else { panic!() };
    let me = list(was.iter().find(|it| list(it)[1].str() == Some("kept_not_for")).unwrap())[2].str().unwrap();
    let now = forgotten(text(address), me).into_iter().map(|one| match one {
        Do::Choose(name, value) => json!(["choice", name, value]),
        Do::Keep(name, value) => json!(["secret", name, value.as_str()]),
        _ => panic!(),
    });
    // The words of an account that was starting over were forgotten only where there were any.
    let now: Vec<_> = now.filter(|it| list(it)[1].str() != Some("recovery")).collect();
    assert_eq!(now, was);
    let all = forgotten("", me);
    assert!(matches!(&all[0], Do::Choose(ADDRESS, value) if value.is_empty()));
    assert!(all.iter().any(|it| matches!(it, Do::Keep(WORDS, value) if value.is_empty())));
}

#[test]
fn who_waits_to_be_let_in_is_told_as_it_was() {
    let (address, now) = (words().keys().address().to_owned(), int(recorded("now")));
    let mut it = SignIns::default();
    let mut waits = 0;
    for one in list(recorded("told")) {
        let [said, was] = list(one) else { panic!("{one}") };
        let changed = it.heard(said, Some(&address), now);
        let all: Vec<_> = it.waiting(now).map(|it| json!([&*it.request, it.by(), &*it.name, &*it.platform, it.at, it.until, it.code()])).collect();
        assert_eq!(all, list(was), "{said}");
        assert_eq!(changed, all.len() != waits);
        waits = all.len();
    }
    for one in list(recorded("went")) {
        assert_eq!(it.answer_to(text(&list(one)[0])), list(one)[1].bool(), "{one}");
    }
    let identity = unhex(text(recorded("identity"))).unwrap();
    let asking: Vec<_> = it.waiting(now).cloned().collect();
    for (was, (asking, ok)) in list(recorded("answers")).iter().zip([(&asking[0], true), (&asking[1], false)]) {
        let at = was.get("at").unwrap().int().unwrap();
        let signature = sign(&identity, asking.words_to_answer(&address, ok, at).as_bytes()).unwrap();
        assert_eq!(asking.answer(&address, ok, at, &signature).to_string(), was.to_string());
    }
    assert!(it.over(&asking[0].request) && !it.over(&asking[0].request) && it.waiting(now).count() == 1);
}

#[test]
fn who_waits_is_forgotten_in_time_and_no_flood_is_kept() {
    let ask = |request: usize, at: i64| json!({"dir": "acct-ask", "a": "0xab", "req": format!("r{request}"), "by": "b", "at": at});
    let mut it = SignIns::default();
    assert!(!it.heard(&ask(0, 0), None, 0) && !it.heard(&ask(0, 0), Some("0xcd"), 0), "of another account");
    for request in 0..100 {
        it.heard(&ask(request, 0), Some("0xAB"), 0);
        it.heard(&json!({"dir": "acct-go", "req": format!("q{request}"), "ok": true}), None, 0);
    }
    assert_eq!((it.waiting(0).count(), it.answer_to("q0"), it.answer_to("q99")), (32, None, Some(true)));
    assert_eq!((it.waiting(WAITS).count(), it.waiting(WAITS + 1).count()), (32, 0));
    assert!(it.heard(&ask(200, WAITS + 1), Some("0xAB"), WAITS + 1), "there is room again");
    for at in [i64::MIN, i64::MAX] {
        assert!(!it.heard(&ask(300, at), Some("0xAB"), 5));
    }
}

#[test]
fn whom_a_person_is_warned_of_is_as_it_was() {
    let mut warnings = 0;
    for run in list(recorded("strangers")) {
        let kept = |of: &Json, name: &str| of.get_text(name).unwrap_or_default();
        let started = run.get("started").unwrap();
        let mut linked = kept(started, "linked_hubs");
        let mut seen = kept(started, "acct_strangers");
        let mut it = Strangers::new(run.get_str("here").unwrap(), &seen, &linked, 0);
        // What makes no sense stays as it was until something is written.
        let mut wrote = false;
        for one in list(run.get("did").unwrap()) {
            let did = list(one);
            let (now, before) = (int(&did[1]), it.seen());
            match text(&did[0]) {
                "linked" => linked = it.linked(text(&did[2]), now).unwrap_or(linked),
                "mine" => it.is_mine(text(&did[2])),
                _ => {
                    let [heard, listed, asked, warned, all] = &did[2..7] else { panic!("{one}") };
                    if let Some(heard) = heard.map() {
                        let heard: Vec<_> = heard.0.iter().map(|(hub, at)| (hub.clone(), int(at))).collect();
                        let wants = it.wants_list(&heard, now);
                        assert_eq!(wants, int(asked) == 1, "{one}");
                        let device = |of: &Json| Device { hub: text(&list(of)[0]).into(), ..Device::default() };
                        let came = listed.list().map(|all| {
                            all.iter().filter(|it| !(list(it)[0].str() == Some("") && list(it)[1].bool() == Some(true))).map(device).collect()
                        });
                        let warn = match (wants, came) {
                            (true, None) => {
                                it.skip(now);
                                vec![]
                            }
                            (true, Some(came)) => {
                                it.listed(came, now);
                                it.look(&heard, now)
                            }
                            (false, _) => it.look(&heard, now),
                        };
                        assert_eq!(Json::from(warn.iter().map(|it| Json::from(&**it)).collect::<Vec<_>>()), *warned, "{one}");
                        warnings += warn.len();
                    }
                    assert_eq!(it.warned(), list(all).iter().map(text).collect::<Vec<_>>(), "{one}");
                }
            }
            if it.seen() != before {
                (seen, wrote) = (it.seen(), true);
            }
            if let Some(was) = did.last().filter(|it| it.map().is_some()) {
                assert_eq!(linked, kept(was, "linked_hubs"), "{one}");
                assert!(!wrote || seen == kept(was, "acct_strangers"), "{one}");
            }
        }
    }
    assert!(warnings > 50);
}

#[test]
fn a_stranger_is_warned_of_after_some_hours_and_a_newer_key() {
    let at = |halves: i64| 1000 + halves * 30 * 60_000;
    let (here, thief) = ("aa".repeat(16), "bb".repeat(16));
    let start = || {
        let mut it = Strangers::new(&here, "", "", at(0));
        assert!(it.wants_list(&[(thief.clone(), 1)], at(0)) && !it.wants_list(&[(here.clone(), 1)], at(0)));
        it.listed(vec![Device { hub: here.clone(), ..Device::default() }], at(0));
        assert!(it.look(&[(thief.clone(), 1)], at(0)).is_empty() && !it.wants_list(&[(thief.clone(), 1)], at(2) - 1));
        it
    };
    assert!(start().look(&[(thief.clone(), 1)], at(14)).is_empty(), "it makes no new keys");
    assert!(start().look(&[(thief.clone(), 2)], at(12) - 1).is_empty(), "it may still be signing in");
    let mut it = start();
    assert_eq!(it.look(&[(thief.clone(), 2)], at(12)), [&*thief]);
    assert!(it.look(&[(thief.clone(), 3)], at(14)).is_empty(), "once");
    assert_eq!((it.warned(), it.wake()), (vec![&*thief], at(15)));
    // What was kept is read back, by the version before this one too.
    let again = Strangers::new(&here, &it.seen(), "", at(0));
    assert_eq!((again.seen(), again.warned()), (it.seen(), it.warned()));
    it.is_mine(&thief);
    assert!(it.warned().is_empty());
    // A flood of made-up names is let go of again.
    for name in 0..200 {
        it.look(&[(format!("{name:032x}"), 1)], at(16) + name);
    }
    assert!(it.seen().len() < 32 * 120);
}

#[test]
fn answers_nobody_honest_gives_do_no_harm() {
    let mut dice = Dice(8);
    let keys = words().keys();
    let all = [
        read(&format!(r#"{{"known":false,"account":true,"removed":{{"body":"{{}}","sig":"{}"}},"moved":4}}"#, hex(&[1; 65]))),
        read(r#"{"list":[{"d":"a","h":4},4]}"#),
    ];
    let ask = json!({"dir": "acct-ask", "a": keys.address().to_lowercase(), "req": "r", "by": "b", "at": 5, "until": 9, "n": "n"});
    let mut waits = SignIns::default();
    for _ in 0..3000 {
        let odd = bent(&dice.one(&all), &mut dice);
        for kind in [Kind::Phone, Kind::Own] {
            let mut it = Check { kind, address: keys.address().into(), number: "a".into(), hub: String::new(), joined: 0, before: None };
            assert_ne!(it.heard(&odd), Ok(Standing::Removed), "nothing the account did not sign deletes anything");
        }
        Device::read_list(&odd);
        vouched(&odd);
        waits.heard(&bent(&ask, &mut dice), Some(keys.address()), 6);
        assert!(waits.waiting(6).count() <= 32);
    }
}

#[test]
fn an_earlier_device_number_survives_the_relay_round_trip() {
    use super::roster::{RosterHere, RosterState, roster_check};
    let keys = words().keys();
    let old = text(recorded("device"));
    let joined = int(recorded("joined"));
    let recovery = json!({"step":"made","oa":keys.address(),"od":old}).to_string();
    let number = new_number();
    let here = RosterHere { address: keys.address(), number: &number, hub: "", joined, browser: false, standalone: true };
    let first = roster_check(r#"{"known":false}"#, here.clone(), Some(&recovery));
    assert_eq!(first.state, RosterState::AskAgain);
    assert_eq!(first.number, old);
    assert_eq!(read(&first.value).get_str("d"), Some(old));
    let signed = remove(&keys, "other", old, joined);
    let reply = json!({"known":false,"account":true,"removed":signed}).to_string();
    let checked = roster_check(&reply, RosterHere { number: &first.number, ..here.clone() }, None);
    assert_eq!(checked.state, RosterState::Removed);
    let wrong = roster_check(&reply, RosterHere { number: &new_number(), ..here }, None);
    assert_eq!(wrong.state, RosterState::Off);
}
