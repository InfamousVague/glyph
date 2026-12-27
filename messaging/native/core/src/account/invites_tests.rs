//! Invites that wait for a number, against what today's Dart did (`vectors/account_invites_v1.json`), and the rules, by name.
use super::invites::{Copy, Do, Invite, Taking, Waited, whom_for};
use super::profile::accounts::handle_key;
use super::testing::{bent, int, list, read, text};
use crate::crypto::{name_of, public_key, sign};
use crate::files::unhex;
use crate::json;
use crate::json::Json;
use crate::locks::tests::Dice;
use crate::time::HOUR;
use std::sync::LazyLock;

static RECORDED: LazyLock<Json> = LazyLock::new(|| read(include_str!("../../vectors/account_invites_v1.json").trim()));

fn recorded(name: &str) -> &'static [Json] {
    list(RECORDED.get(name).unwrap())
}

const NUMBER: &str = "+12125550123";

/// The one question that is asked now.
fn asked(it: &mut Taking) -> Option<Json> {
    match &it.todo()[..] {
        [] => None,
        [Do::Ask(ask)] => Some(ask.clone()),
        _ => panic!(),
    }
}
/// The copies that came, to be opened.
fn came(it: &mut Taking, copies: &[(&str, &str)]) -> Vec<Copy> {
    let one = |(id, copy): &(&str, &str)| json!({"i": *id, "b": *copy});
    it.heard(Some(&json!({"dir": "invites", "list": copies.iter().map(one).collect::<Vec<_>>()})));
    match it.todo().pop() {
        Some(Do::Open(all)) => all,
        None => vec![],
        _ => panic!(),
    }
}
/// A copy, opened for a number.
fn open(number: &str, copy: &str) -> Option<Waited> {
    let mut it = Taking::default();
    it.tick(Some(number), 0);
    it.todo();
    came(&mut it, &[("i", copy)]).pop()?.open().ok()
}

#[test]
fn an_invite_is_read_signed_and_opened_as_it_was() {
    for shape in recorded("shapes") {
        let [said, was] = list(shape) else { panic!() };
        assert_eq!(Invite::read(said).map(|it| it.to_json().to_string()).as_deref(), was.str(), "{said}");
    }
    for one in recorded("copies") {
        let [raw, own, was] = list(one) else { panic!() };
        assert_eq!(whom_for(&[text(raw)], own.str()).pop().as_deref(), was.str(), "{one}");
    }
    for one in recorded("sealed") {
        let [number, said, words, secret, _, copy, signer, tag, hash] = list(one) else { panic!() };
        let (number, invite) = (text(number), Invite::read(&read(text(said))).unwrap());
        assert_eq!(invite.words_to_sign(number), text(words));
        let opened = open(number, text(copy)).unwrap();
        assert_eq!((&opened.invite, opened.signer.as_deref()), (&invite, signer.str()));
        assert_eq!(open("+14155550199", text(copy)).map(|it| it.id), None);
        let secret = unhex(text(secret)).unwrap();
        let (key, signature) = (public_key(&secret).unwrap(), sign(&secret, invite.words_to_sign(number).as_bytes()).unwrap());
        let ours = invite.seal(number, Some((&key, &signature)));
        assert_eq!(ours.len(), invite.seal(number, Some((&key, &signature))).len());
        assert_eq!(open(number, &ours).unwrap().signer, name_of(&key));
        let [leave] = &invite.leave(&[(number, ours.clone())])[..] else { panic!() };
        assert_eq!(leave.to_string(), json!({"dir": "invite", "list": vec![json!({"h": text(hash), "b": ours, "t": text(tag)})]}).to_string());
    }
}

#[test]
fn what_waits_is_taken_as_it_was() {
    for one in recorded("takes") {
        let [number, answer, asks, log] = list(one) else { panic!() };
        let mut it = Taking::default();
        it.tick(number.str(), 0);
        let [first, rest @ ..] = list(asks) else { panic!() };
        assert_eq!(asked(&mut it).as_ref(), Some(first));
        it.heard(Some(answer).filter(|it| !it.is_null()));
        let mut dropped = None;
        for step in 0..2 {
            match it.todo().pop() {
                Some(Do::Open(all)) => it.opened(all.into_iter().map(Copy::open).collect()),
                Some(Do::Offer(all)) => {
                    assert_eq!(all.len(), list(log).len());
                    let mut held = vec![];
                    for (one, was) in all.iter().zip(list(log)) {
                        let kind = if one.invite.is_circle { "circle" } else { "space" };
                        let at = one.at.map_or(Json::Null, Into::into);
                        let signer = one.signer.as_deref().map_or(Json::Null, Into::into);
                        let [.., is_held] = list(was) else { panic!() };
                        let Invite { link, name, by, .. } = &one.invite;
                        assert_eq!(json!([kind, link.as_str(), name.as_str(), by.as_str(), at, signer, is_held.clone()]), *was);
                        held.extend(is_held.bool().unwrap().then_some(one.id.as_str()));
                    }
                    it.held(&held);
                }
                Some(Do::Ask(ask)) => dropped = Some(ask),
                None => assert!(step > 0 || list(log).is_empty()),
            }
        }
        dropped = dropped.or_else(|| asked(&mut it));
        assert_eq!(dropped.as_ref(), rest.first(), "relay order is part of the recorded request");
    }
}

#[test]
fn a_copy_is_left_once_for_each_whose_country_is_known() {
    for one in recorded("leaves") {
        let [who, own, link, asks, left] = list(one) else { panic!() };
        let numbers = whom_for(&list(who).iter().map(text).collect::<Vec<_>>(), own.str());
        assert_eq!(numbers.len() as i64, int(left));
        let invite = Invite { is_circle: true, link: text(link).into(), name: "The crew".into(), by: "Maya".into() };
        let copies: Vec<_> = numbers.iter().map(|it| (it.as_str(), "x".to_owned())).collect();
        let ours: Vec<Vec<_>> = invite
            .leave(&copies)
            .iter()
            .map(|ask| list(ask.get("list").unwrap()).iter().map(|it| [it.get_text("h"), it.get_text("t")]).collect())
            .collect();
        let theirs: Vec<Vec<_>> =
            list(asks).iter().map(|ask| list(ask).iter().map(|it| [0, 1].map(|n| list(it)[n].text().map(Into::into))).collect()).collect();
        assert_eq!(ours, theirs);
    }
}

#[test]
fn a_signature_fits_one_number_and_one_place() {
    let invite = Invite { is_circle: true, link: "https://satellite.im/join/#c.x".into(), name: "The crew".into(), by: "Maya".into() };
    let secret = [7; 32];
    let key = public_key(&secret).unwrap();
    let signature = sign(&secret, invite.words_to_sign(NUMBER).as_bytes()).unwrap();
    let signer = |invite: &Invite, number: &str| open(number, &invite.seal(number, Some((&key, &signature)))).unwrap().signer;
    assert_eq!(signer(&invite, NUMBER), name_of(&key));
    assert_eq!(signer(&invite, "+12125550124"), None);
    assert_eq!(signer(&Invite { name: "Another".into(), ..invite.clone() }, NUMBER), None);
    assert_eq!(open(NUMBER, &invite.seal(NUMBER, None)).unwrap().signer, None);
    // What leads out of the app is no invite, however well it is sealed; nor is one longer than the relay takes.
    let out = Invite { link: "https://example.com/join/#c.x".into(), ..invite.clone() };
    assert_eq!(open(NUMBER, &out.seal(NUMBER, None)), None);
    let long = Invite { name: "x".repeat(2000), ..invite.clone() };
    assert_eq!(open(NUMBER, &long.seal(NUMBER, None)), None);
}

#[test]
fn the_relay_is_asked_once_an_hour_for_the_number_proved() {
    let mut it = Taking::default();
    it.tick(None, 5);
    it.tick(Some("no number"), 5);
    assert_eq!((asked(&mut it), it.wake()), (None, None));
    it.tick(Some(NUMBER), 5);
    assert_eq!(asked(&mut it), Some(json!({"dir": "invites", "h": handle_key("phone", NUMBER)})));
    it.tick(Some(NUMBER), 5 + HOUR - 1);
    assert_eq!((asked(&mut it), it.wake()), (None, Some(5 + HOUR)));
    // Another number at once, and the same after an hour, whether or not that was answered.
    it.tick(Some("+442071838750"), 6);
    assert!(asked(&mut it).is_some());
    it.heard(None);
    it.tick(Some("+442071838750"), 6 + HOUR);
    assert!(asked(&mut it).is_some());
    // What wasn't asked for is not opened, and no more than a number can have.
    let blob = "AgAA";
    assert_eq!(came(&mut it, &[("i", blob); 90]).len(), 20);
    assert_eq!(came(&mut it, &[("i", blob); 3]).len(), 0);
}

#[test]
fn nothing_a_relay_gives_harms() {
    let mut dice = Dice(9);
    let answer = json!({"dir": "invites", "list": vec![json!({"i": "a", "b": "AgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA", "at": 5}), json!({"i": "b", "b": "x"})]});
    let invite = json!({"v": 1, "k": "circle", "l": "https://satellite.im/join/#c.x", "n": "a", "by": "b"});
    for n in 0..3000 {
        Invite::read(&bent(&invite, &mut dice));
        let mut it = Taking::default();
        it.tick(Some(NUMBER), 0);
        it.todo();
        it.heard(Some(&bent(&answer, &mut dice)));
        if let Some(Do::Open(all)) = it.todo().pop() {
            // Each takes its time.
            it.opened(all.into_iter().filter(|_| n % 50 == 0).map(Copy::open).collect());
        }
    }
}
