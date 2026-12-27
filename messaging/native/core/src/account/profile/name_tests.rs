//! Usernames, numbers and lookups against what today's Dart did (`vectors/account_names_v1.json`), and then the rules, by name.
use super::accounts::{handle_key, is_handle, number, shown};
use super::call_sign::notes;
use super::lookups;
use super::lookups::{Badges, Budget, Lookups, Who};
use super::usernames::{Do, NAME, RELAY, Usernames, Why, is_one_directory, name_key};
use crate::account::testing::{bent, int, list, read, text};
use crate::crypto::{name_of, public_key};
use crate::json;
use crate::json::Json;
use crate::locks::tests::Dice;
use crate::money::names::{CONTRACT, Holder, Holding, Verdict};
use crate::relays::choice::HOME;
use crate::signed::is_username;
use crate::text::base64;
use std::collections::{BTreeMap, VecDeque};
use std::sync::LazyLock;

static RECORDED: LazyLock<Json> = LazyLock::new(|| read(include_str!("../../../vectors/account_names_v1.json").trim()));

fn recorded(name: &str) -> &'static [Json] {
    list(RECORDED.get(name).unwrap())
}

#[test]
fn names_and_numbers_are_as_they_were() {
    for was in recorded("numbers") {
        let [typed, tidy, fits, seen] = list(was) else { panic!("{was}") };
        let it = number(text(typed));
        assert_eq!(it.as_deref(), Some(text(tidy)).filter(|_| fits.bool().unwrap()), "{typed}");
        assert!(it.is_none_or(|it| shown(&it) == text(seen)));
    }
    for was in recorded("handles") {
        let [network, handle, fits, key] = list(was) else { panic!("{was}") };
        assert_eq!(
            (is_handle(text(network), text(handle)), handle_key(text(network), text(handle))),
            (fits.bool().unwrap(), text(key).into()),
            "{was}"
        );
    }
    for was in recorded("usernames") {
        let [name, fits, key] = list(was) else { panic!("{was}") };
        assert_eq!((is_username(text(name)), name_key(text(name))), (fits.bool().unwrap(), text(key).into()));
    }
    for was in recorded("directories") {
        let [a, b, is_one] = list(was) else { panic!("{was}") };
        assert_eq!(is_one_directory(text(a), text(b)), is_one.bool().unwrap(), "{was}");
    }
}

/// What a device keeps, as it stands after what was done.
fn keep(kept: &mut BTreeMap<String, String>, done: Vec<Do>) -> Vec<Do> {
    let (keeps, rest): (Vec<_>, Vec<_>) = done.into_iter().partition(|it| matches!(it, Do::Keep(..)));
    for one in keeps {
        let Do::Keep(name, value) = one else { unreachable!() };
        kept.insert(name.into(), value);
    }
    rest
}

#[test]
fn a_username_follows_its_person_as_it_did() {
    for run in recorded("runs") {
        let [started, steps] = list(run) else { panic!() };
        let mut kept: BTreeMap<String, String> = started.members().iter().map(|(name, it)| (name.clone(), text(it).into())).collect();
        let mut names = Usernames::new([2; 33], text(&list(&list(steps)[0])[1]), |name| kept.get(name).cloned().unwrap_or_default());
        for step in list(steps) {
            let [did, _, talk, went, state, taken] = list(step) else { panic!() };
            match text(&list(did)[0]) {
                "greeted" => names.greeted(text(&list(did)[1]), 0),
                "claim" => names.claim(text(&list(did)[1]), 0),
                _ => names.release(0),
            }
            let mut talk: VecDeque<_> = list(talk).iter().collect();
            let mut ended = None;
            loop {
                let rest = keep(&mut kept, names.todo());
                if rest.is_empty() {
                    break;
                }
                for one in rest {
                    match one {
                        Do::Ask(ask) => match talk.pop_front_if(|it| list(it)[0] == ask) {
                            Some(it) => names.heard(Some(&list(it)[1]).filter(|it| !it.is_null()), 0),
                            // Whether the name is on the chain, which was not recorded: no.
                            None => {
                                assert_eq!(ask, json!({"dir": "name"}), "{step}");
                                names.heard(Some(&ask), 0);
                            }
                        },
                        Do::Ended(it) => ended = Some(it),
                        other => panic!("{other:?}"),
                    }
                }
            }
            assert!(talk.is_empty(), "{step}");
            let expected = match went {
                Json::Null => None,
                it if it.bool() == Some(true) => Some(Ok(())),
                it => Some(Err(match it.str() {
                    Some("taken") => Why::Taken,
                    Some("unfit") => Why::Unfit,
                    Some("no") => Why::Unreachable,
                    _ => Why::Refused,
                })),
            };
            // A release that failed was not said why.
            assert!(ended == expected || ended == Some(Err(Why::Unreachable)) && expected == Some(Err(Why::Refused)), "{step}: {ended:?}");
            let has = |it: &BTreeMap<String, String>| {
                it.iter().filter(|it| !it.1.is_empty()).map(|(name, it)| (name.clone(), it.clone())).collect::<Vec<_>>()
            };
            assert_eq!(has(&kept), has(&state.members().iter().map(|(name, it)| (name.clone(), text(it).into())).collect()), "{step}");
            assert_eq!(names.taken().map_or(Json::Null, |(name, relay)| json!([name, relay])), *taken);
        }
    }
}

#[test]
fn lookups_are_counted_as_they_were() {
    for run in recorded("budgets") {
        let [devices, each, mine, steps] = list(run) else { panic!() };
        let devices = int(devices) as usize;
        assert_eq!([Budget::most(devices, true), Budget::most(devices, false)].map(|it| it as i64), [int(each), int(mine)]);
        let mut budget = Budget::default();
        for step in list(steps) {
            let [now, what, did, next, watching, until, frees] = list(step) else { panic!() };
            let now = int(now);
            let took = match text(what) {
                "refused" => {
                    budget.refused(now);
                    None
                }
                "clear" => {
                    budget = Budget::default();
                    None
                }
                what => Some(budget.take(devices, what == "watch", now)),
            };
            assert_eq!(took, did.bool(), "{step}");
            assert_eq!((budget.next(devices, false, now), budget.next(devices, true, now)), (int(next), int(watching)), "{step}");
            assert_eq!((budget.refused_until(now), budget.frees_by(now)), (until.int(), frees.int()), "{step}");
        }
    }
}

#[test]
fn badges_are_asked_for_as_they_were() {
    for run in recorded("badges") {
        let mut badges = Badges::default();
        for step in list(run) {
            let [who, seen, asked] = list(step) else { panic!() };
            for (who, seen) in list(who).iter().zip(list(seen)) {
                assert_eq!(badges.of(text(&list(who)[0]), list(who)[1].str().unwrap_or_default(), 5), seen.bool(), "{who}");
            }
            for was in list(asked) {
                let [ids, names, yes, yes_names] = list(was) else { panic!() };
                assert_eq!(badges.ask().unwrap(), json!({"dir": "badges", "ids": ids.clone(), "names": names.clone()}));
                assert_eq!(badges.ask(), None, "one at a time");
                badges.heard(Some(&json!({"ids": yes.clone(), "names": yes_names.clone()})), 5);
            }
            assert_eq!(badges.ask(), None);
        }
    }
}

// --- the rules

const NOW: i64 = 1_765_000_000_000;
const OTHER: &str = "wss://one.test/hub";

fn key() -> [u8; 33] {
    public_key(&[7; 32]).unwrap().try_into().unwrap()
}
fn names(username: &str, relay: &str) -> Usernames {
    let kept = |name: &str| match name {
        NAME => username.into(),
        RELAY => relay.into(),
        _ => String::new(),
    };
    Usernames::new(key(), relay, kept)
}
/// What a relay says of a name on the chain, with its own words in it.
fn chain(name: &str, says: &str) -> Json {
    let words = format!(r#""contract":"{}","chainId":10143,{says}"#, CONTRACT.to_lowercase());
    read(&format!(r#"{{"dir":"name","k":"{}","chain":{{{words}}}}}"#, name_key(name)))
}

#[test]
fn a_name_held_long_enough_goes_on_the_chain() {
    let mut it = names("maya", HOME);
    it.greeted(HOME, NOW);
    assert_eq!(it.todo(), [Do::Ask(json!({"dir": "name"}))]);
    it.heard(Some(&chain("maya", r#""ready":true,"nonce":90"#)), NOW);
    assert_eq!(it.todo(), [Do::AskChain]);
    it.holds(Some(&Holding { name: None, nonce: 3 }), NOW);
    let [Do::Sign(words)] = &it.todo()[..] else { panic!() };
    assert_eq!(words.last_chunk::<16>().unwrap()[..8], 3u64.to_be_bytes(), "the chain's nonce, not the relay's");
    it.signed(Some(&[1, 2, 3]), NOW);
    let until = NOW / 1000 + 3600;
    assert_eq!(it.todo(), [Do::Ask(json!({"dir": "name-chain", "op": "claim", "deadline": until, "sig": "AQID"}))]);
    it.heard(Some(&json!({"ok": true})), NOW);
    assert_eq!((it.on_chain(), it.wake()), (Some("sending"), Some(NOW + 30_000)));
    // It is asked after, for as long as it takes and no longer.
    it.todo();
    let mut asked = 0;
    while let Some(at) = it.wake() {
        it.tick(at);
        asked += it.todo().len();
        it.heard(Some(&chain("maya", r#""pending":true"#)), at);
        it.todo();
        assert!(asked <= 20);
    }
    assert_eq!((asked, it.on_chain()), (20, Some("sending")));
    it.told(&json!({"state": "done", "op": "claim"}), NOW);
    assert_eq!(it.on_chain(), Some("on"));
}

#[test]
fn nothing_is_signed_for_a_name_that_isnt_this_devices() {
    let ready = r#""ready":true"#;
    let foreign = chain("maya", ready).to_string().replace("10143", "1");
    let other = chain("maya", ready).to_string().replace("0x0", "0x1");
    for said in [chain("zoe", ready), read(&foreign), read(&other), chain("maya", r#""ready":false"#), json!({"dir": "name"})] {
        let mut it = names("maya", HOME);
        it.greeted(HOME, NOW);
        it.todo();
        it.heard(Some(&said), NOW);
        assert!(it.todo().iter().all(|it| matches!(it, Do::Keep(..))), "{said}");
    }
    // Nor while the identity has another there, or while that can't be read.
    for held in [Some(Holding { name: Some(name_key("zoe")), nonce: 1 }), Some(Holding { name: Some(name_key("maya")), nonce: 1 }), None] {
        let mut it = names("maya", HOME);
        it.greeted(HOME, NOW);
        it.heard(Some(&chain("maya", ready)), NOW);
        it.todo();
        it.holds(held.as_ref(), NOW);
        assert!(it.todo().iter().all(|it| matches!(it, Do::Keep(..))));
    }
}

#[test]
fn a_name_on_the_chain_is_let_go_with_a_signature() {
    let mut it = names("maya", HOME);
    it.claim("@Zoe", NOW);
    it.todo();
    it.heard(Some(&chain("maya", r#""on":true,"nonce":4"#)), NOW);
    let [Do::Sign(words)] = &it.todo()[..] else { panic!() };
    assert!(words.windows(33).any(|it| it == key()));
    it.signed(Some(&[1]), NOW);
    let until = NOW / 1000 + 3600;
    let off = format!(r#"{{"dir":"claim","name":"zoe","chain":{{"deadline":{until},"sig":"AQ=="}}}}"#);
    assert_eq!(it.todo(), [Do::Ask(read(&off))]);
    it.heard(Some(&json!({"ok": true})), NOW);
    assert_eq!((it.todo(), it.name()), (vec![Do::Keep(NAME, "zoe".into()), Do::Ended(Ok(()))], "zoe"));
    // The name one has is not given up for itself.
    it.claim("zoe", NOW);
    assert_eq!(it.todo(), [Do::Ask(json!({"dir": "claim", "name": "zoe"}))]);
    // Another relay takes this device in: what was asked has no answer any more.
    it.greeted(OTHER, NOW);
    assert_eq!(it.todo()[0], Do::Ended(Err(Why::Unreachable)));
}

#[test]
fn a_name_with_hate_in_it_is_not_asked_for() {
    let mut it = names("", HOME);
    it.claim("hitler", NOW);
    assert_eq!(it.todo(), [Do::Ended(Err(Why::Unfit))]);
}

fn who(seed: u8) -> (Who, Holder) {
    let key = public_key(&[seed; 32]).unwrap();
    let id = name_of(&key).unwrap();
    (Who { id: id.clone(), key: base64::encode(&key) }, Holder { id, key, since: None })
}
fn found(who: &Who) -> Json {
    json!({"dir": "whois", "name": "maya", "id": who.id.as_str(), "key": who.key.as_str()})
}

#[test]
fn the_chain_is_right_where_the_relay_says_another() {
    let ((maya, holder), (other, _)) = (who(3), who(4));
    let mut it = Lookups::default();
    it.look_up("@Maya");
    it.look_up("maya");
    it.look_up("zoe");
    assert_eq!(it.todo(), [lookups::Do::Ask(json!({"dir": "whois", "name": "maya"}))]);
    it.heard(Some(&found(&other)), NOW);
    let [lookups::Do::Compare { name, id, .. }] = &it.todo()[..] else { panic!() };
    assert_eq!((name, id), (&name_key("maya"), &other.id));
    it.compared(Verdict::Differs(holder.clone()), NOW);
    let next = lookups::Do::Ask(json!({"dir": "whois", "name": "zoe"}));
    assert_eq!(it.todo(), [lookups::Do::Found("maya".into(), Some(Some(maya.clone()))), next]);
    // Nobody has it, and then the chain's word counts for a while.
    it.heard(Some(&json!({"dir": "whois", "name": "zoe", "none": true})), NOW);
    it.compared(Verdict::NotThere, NOW);
    assert_eq!(it.todo()[1], lookups::Do::Found("zoe".into(), Some(None)));
    it.look_up("maya");
    it.heard(Some(&found(&other)), NOW + 9 * 60_000);
    assert_eq!(it.todo()[1], lookups::Do::Found("maya".into(), Some(Some(maya))));
    assert_eq!(it.on_chain("maya"), Some(&Verdict::Differs(holder)));
    it.look_up("maya");
    it.heard(Some(&found(&other)), NOW + 11 * 60_000);
    assert!(matches!(it.todo()[1], lookups::Do::Compare { .. }));
}

#[test]
fn only_an_answer_to_the_name_asked_counts() {
    let ((maya, _), (other, _)) = (who(3), who(4));
    let mixed = Who { id: maya.id.clone(), key: other.key };
    let mut no = vec![None, Some(found(&mixed)), Some(json!({"dir": "whois", "err": "Too many lookups."}))];
    let with = |key: &str, one: Json| {
        let mut it = found(&maya).into_map();
        it.set(key, one);
        Some(it.into())
    };
    no.extend([with("name", "zoe".into()), with("at", "one.test".into())]);
    for answer in no {
        let mut it = Lookups::default();
        it.look_up("maya");
        it.heard(answer.as_ref(), NOW);
        assert_eq!(it.todo()[1..], [lookups::Do::Found("maya".into(), None)], "{answer:?}");
    }
    // A name that two new keys claim is nobody's, and what is said of a move is passed on.
    let mut it = Lookups::default();
    it.look_up("maya");
    it.heard(Some(&read(r#"{"name":"maya","contested":true,"moves":[{"a":1},{"a":2}]}"#)), NOW);
    assert_eq!(it.todo()[1..], [lookups::Do::Moved(vec![json!({"a": 1}), json!({"a": 2})]), lookups::Do::Found("maya".into(), Some(None))]);
}

#[test]
fn a_relay_that_says_nothing_is_left_alone_for_a_while() {
    let mut it = Badges::default();
    assert_eq!(it.of("a", "Maya", NOW), None);
    assert!(it.ask().is_some());
    it.heard(None, NOW);
    assert_eq!((it.of("a", "Maya", NOW + 29_000), it.ask()), (None, None));
    assert_eq!((it.of("a", "Maya", NOW + 30_000), it.ask().is_some()), (None, true));
    it.heard(Some(&read(r#"{"ids":[],"names":["MAYA"]}"#)), NOW + 30_000);
    assert_eq!([it.of("a", "maya", NOW + 40_000), it.of("a", "", NOW + 40_000)], [Some(true), Some(false)]);
    assert_eq!(it.of("a", "maya", NOW + 30_001 + 30 * 60_000), None, "an answer gets old");
}

#[test]
fn what_no_relay_says_harms_nobody() {
    let mut dice = Dice(8);
    let good =
        [chain("maya", r#""ready":true,"nonce":90"#), chain("maya", r#""on":true,"nonce":4"#), json!({"dir": "claim", "ok": true}), found(&who(3).0)];
    let (mut it, mut lookups, mut badges) = (names("maya", OTHER), Lookups::default(), Badges::default());
    for n in 0..4000 {
        match dice.below(8) {
            0 => it.greeted(dice.one(&[HOME, OTHER, "", "x"]), n),
            1 => it.claim(dice.one(&["maya", "zoe", "\u{202e}"]), n),
            2 => it.release(n),
            3 => it.signed(Some(&dice.bytes(80)), n),
            4 => it.holds(Some(&Holding { name: None, nonce: u64::MAX }), n),
            5 => it.told(&bent(&json!({"state": "done", "op": "claim"}), &mut dice), n),
            6 => it.tick(n),
            _ => {}
        }
        it.heard(Some(&bent(&dice.one(&good), &mut dice)), n);
        lookups.look_up(dice.one(&["maya", "zoe"]));
        lookups.heard(Some(&bent(&dice.one(&good), &mut dice)), n);
        lookups.compared(Verdict::Unknown, n);
        badges.of("a", "maya", n);
        badges.ask();
        badges.heard(Some(&bent(&read(r#"{"ids":["a"],"names":["maya",5]}"#), &mut dice)), n);
        notes(dice.one(&["00000", "39999", "\u{e9}000", ""]));
        assert!(it.todo().len() + lookups.todo().len() < 200);
    }
}
