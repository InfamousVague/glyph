//! Signing in by a picture code against what today's Dart did (`vectors/account_handover_v1.json`): each side with the other
//! one's own packets, and with everything that can happen to it in any order. Then the rules, by name.
use super::handover::*;
use super::testing::{bent, int, list, text};
use super::words::Words;
use crate::crypto::{BOUND, derive, hkdf, hmac, p256, public_key, seal, tests::fix, unseal};
use crate::files::{hex, unhex};
use crate::json;
use crate::json::Json;
use crate::locks::tests::Dice;
use crate::text::base64;
use std::sync::LazyLock;

static RECORDED: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../vectors/account_handover_v1.json").trim()).unwrap());
const RELAY: &str = "wss://relay.test/hub";

fn recorded(name: &str) -> &'static [Json] {
    list(RECORDED.get(name).unwrap())
}
fn bytes(of: &Json) -> Vec<u8> {
    unhex(text(of)).unwrap()
}

/// The other side of either, made here from what the code says and nothing of the code under test.
struct Other {
    own: Vec<u8>,
    secret: Vec<u8>,
    new: Vec<u8>,
    phone: Vec<u8>,
}

impl Other {
    fn room_key(&self) -> Vec<u8> {
        derive(&self.secret, "signin room key").to_vec()
    }
    fn key(&self) -> Vec<u8> {
        let mine = public_key(&self.own).unwrap();
        let both = p256::agree(&self.own, if mine == self.new { &self.phone } else { &self.new }).unwrap();
        hkdf(&both, &self.secret, &[b"ghost signin v1", &self.new[..], &self.phone].concat(), 32)
    }
    fn digits(&self) -> String {
        let four = derive(&self.key(), "signin digits");
        format!("{:06}", u32::from_be_bytes(four[..4].try_into().unwrap()) % 1_000_000)
    }
    fn packet(&self, said: &Json) -> Vec<u8> {
        seal(&self.room_key(), BOUND, said.to_string().as_bytes())
    }
    fn proof(&self, what: &str) -> Vec<u8> {
        self.packet(&json!({"t": what, "m": base64::encode(&hmac(&derive(&self.key(), "signin proof"), what.as_bytes()))}))
    }
    fn hello(&self) -> Vec<u8> {
        self.packet(&json!({"t": "hello", "k": base64::encode(&self.phone)}))
    }
    fn words(&self, words: &str) -> Vec<u8> {
        self.packet(&json!({"t": "words", "c": base64::encode(&seal(&derive(&self.key(), "signin words"), BOUND, words.as_bytes()))}))
    }
    /// What was said in the room, opened.
    fn open(&self, packet: &[u8]) -> Json {
        Json::read(str::from_utf8(&unseal(&self.room_key(), BOUND, packet).unwrap()).unwrap()).unwrap()
    }
    fn opened(&self, all: Vec<Do>) -> Vec<Json> {
        all.into_iter().filter_map(|one| if let Do::Say(packet) = one { Some(self.open(&packet)) } else { None }).collect()
    }
}

/// The phone to a new device's code.
fn phone_to(it: &NewDevice, own: Vec<u8>) -> Other {
    let both = base64::from_link(it.code().unwrap().split(':').nth(1).unwrap()).unwrap();
    let phone = public_key(&own).unwrap();
    Other { own, secret: both[33..].into(), new: both[..33].into(), phone }
}
/// The new device to a phone, which has read its code.
fn new_to(own: Vec<u8>, secret: Vec<u8>) -> (Other, Code) {
    let new = public_key(&own).unwrap();
    let code = format!("GHOSTSIGNIN1:{}:{RELAY}", base64::for_link(&[&new[..], &secret].concat()));
    (Other { own, secret, new, phone: vec![] }, Code::read(&code).unwrap())
}

#[test]
fn a_code_and_what_is_made_of_it_are_as_they_were() {
    for one in recorded("keys") {
        let [new, phone, secret, digits, words_key, ready, done, no, gone, code, room, token, room_key] = list(one) else { panic!("{one}") };
        fix(&[bytes(new), bytes(secret)].concat());
        let mut it = NewDevice::new(RELAY, 0);
        assert_eq!(it.code().unwrap().as_str(), text(code));
        assert!(matches!(&it.todo()[..], [Do::Join { room: r, token: t }] if r == text(room) && t.as_str() == text(token)));
        let other = phone_to(&it, bytes(phone));
        assert_eq!(hex(&other.room_key()), text(room_key));
        it.joined(true, 1);
        it.heard(&other.hello(), 2);
        assert_eq!((it.digits().as_deref(), &*other.digits()), (Some(text(digits)), text(digits)));
        assert_eq!(hex(&derive(&other.key(), "signin words")), text(words_key));
        for (what, proof) in [("ready", ready), ("done", done), ("no", no), ("gone", gone)] {
            assert_eq!(hex(&hmac(&derive(&other.key(), "signin proof"), what.as_bytes())), text(proof));
        }
    }
    for one in recorded("codes") {
        let [said, is_one, read] = list(one) else { panic!("{one}") };
        assert_eq!(
            (Code::is_one(text(said)), Code::read(text(said)).map(|it| it.text().to_string()).into()),
            (is_one.bool().unwrap(), read.clone()),
            "{said}"
        );
    }
}

#[test]
fn it_meets_the_other_side_as_it_is_today() {
    for one in recorded("met") {
        let packets: Vec<_> = list(one.get("heard").unwrap()).iter().map(|it| base64::decode(text(it)).unwrap()).collect();
        let words = one.get("words").unwrap().str();
        if let Some(new) = one.get("new") {
            fix(&[bytes(new), bytes(one.get("secret").unwrap())].concat());
            let mut it = NewDevice::new(RELAY, 0);
            it.joined(true, 0);
            packets.iter().enumerate().for_each(|(at, packet)| {
                it.heard(packet, at as i64);
                assert!(at > 0 || it.digits().as_deref() == one.get_str("digits"));
            });
            assert_eq!(it.phase(), if words.is_some() { Phase::Done } else { Phase::Refused });
            assert_eq!(it.words().map(|it| it.text().to_owned()).as_deref(), words);
            assert!(it.words().is_none() && it.code().is_none() && it.digits().is_none() && it.wake().is_none());
        } else {
            fix(&bytes(one.get("phone").unwrap()));
            let mut it = Phone::new(Code::read(one.get_str("code").unwrap()).unwrap(), Some("WSS://relay.test/hub/"), 0);
            assert_eq!(it.digits().as_deref(), one.get_str("digits"));
            it.joined(true, 0);
            it.heard(&packets[0], 1);
            if let Some(words) = words {
                assert!(it.approve(&Words::read(words).unwrap(), 2));
            }
            it.heard(&packets[1], 3);
            assert_eq!(it.phase(), if words.is_some() { Phase::Done } else { Phase::Refused });
        }
    }
}

/// Either side, for what both can do.
enum Side {
    New(NewDevice),
    Phone(Phone),
}

#[test]
fn whatever_happens_in_any_order_ends_as_it_did() {
    let mut dice = Dice(1);
    let mut ends = std::collections::BTreeSet::new();
    for run in recorded("runs") {
        let [who, steps] = list(run) else { panic!("{run}") };
        let first = text(&list(&list(steps)[0])[0]);
        let key = |dice: &mut Dice| (0..32).map(|_| dice.below(255) as u8).collect::<Vec<_>>();
        let (own, stranger) = (key(&mut dice), key(&mut dice));
        let (mut it, mut other) = match text(who) {
            "new" => {
                let it = NewDevice::new(RELAY, 0);
                let other = phone_to(&it, own);
                (Side::New(it), other)
            }
            _ => {
                let (other, code) = new_to(own, key(&mut dice));
                (Side::Phone(Phone::new(code, Some(if first == "elsewhere" { "wss://other.test/hub" } else { RELAY }), 0)), other)
            }
        };
        let words = Words::new();
        let mut did = vec![];
        for step in list(steps) {
            let [what, now, phase, said, joined, has_digits, got, _] = list(step) else { panic!("{step}") };
            let (what, now) = (text(what), int(now));
            let odd = |dice: &mut Dice, count: usize| (0..count).map(|_| dice.below(256) as u8).collect::<Vec<_>>();
            let packet = match what {
                "hello" => Some(other.hello()),
                "other hello" => Some(other.packet(&json!({"t": "hello", "k": base64::encode(&public_key(&stranger).unwrap())}))),
                "bad hello" => Some(other.packet(&json!({"t": "hello", "k": base64::encode(&[9; 33])}))),
                "words" => Some(other.words(words.text())),
                "wrong words" => Some(other.words("no words at all")),
                "bent words" => Some(other.packet(&json!({"t": "words", "c": base64::encode(&odd(&mut dice, 60))}))),
                "no name" => Some(other.packet(&json!({"x": 1}))),
                "noise" => Some(odd(&mut dice, 50)),
                "ready" | "done" | "no" | "gone" => Some(other.proof(what)),
                _ => what.strip_prefix("bad ").map(|what| other.packet(&json!({"t": what, "m": base64::encode(&odd(&mut dice, 32))}))),
            };
            match (&mut it, what) {
                (Side::New(it), "joined" | "down") => it.joined(what == "joined", now),
                (Side::Phone(it), "joined" | "down") => it.joined(what == "joined", now),
                (Side::New(it), "tick" | "long tick") => it.tick(now),
                (Side::Phone(it), "tick" | "long tick") => it.tick(now),
                (Side::New(it), "close") => it.close(),
                (Side::Phone(it), "close" | "refuse") => it.close(),
                (Side::Phone(it), "approve") => _ = it.approve(&words, now),
                (Side::New(it), _) => it.heard(&packet.unwrap(), now),
                (Side::Phone(_), "elsewhere") => {}
                (Side::Phone(it), _) => it.heard(&packet.unwrap(), now),
            }
            let all = match &mut it {
                Side::New(it) => it.todo(),
                Side::Phone(it) => it.todo(),
            };
            did.extend(all.iter().filter_map(|one| match one {
                Do::Join { .. } => Some("join"),
                Do::Leave => Some("leave"),
                Do::Say(_) => None,
            }));
            let told = other.opened(all);
            if let Some(hello) = told.iter().find_map(|it| it.get_str("k")) {
                other.phone = base64::decode(hello).unwrap();
            }
            let (is, digits) = match &it {
                Side::New(it) => (it.phase(), it.digits()),
                Side::Phone(it) => (it.phase(), it.digits()),
            };
            assert_eq!(format!("{is:?}").to_lowercase(), text(phase), "{step} of {run}");
            assert_eq!(told.iter().map(|it| it.get("t").unwrap()).collect::<Vec<_>>(), list(said).iter().collect::<Vec<_>>(), "{step} of {run}");
            assert_eq!(did.join(" "), text(joined), "{step} of {run}");
            assert_eq!(digits.is_some(), has_digits.bool().unwrap(), "{step} of {run}");
            if let Side::New(it) = &mut it
                && matches!(what, "words")
            {
                assert_eq!(it.words().is_some(), got.bool().unwrap() && is == Phase::Done && told.len() == 1, "{step} of {run}");
            }
            ends.insert(format!("{who}{is:?}"));
        }
    }
    assert!(ends.len() >= 14, "{ends:?}");
}

#[test]
fn a_code_is_good_for_two_minutes_and_one_phone() {
    let start = || {
        let mut it = NewDevice::new(RELAY, 1000);
        it.joined(true, 1000);
        let other = phone_to(&it, vec![3; 32]);
        (it, other)
    };
    let (mut it, other) = start();
    assert_eq!(it.wake(), Some(121_000));
    it.heard(&other.hello(), 120_999);
    it.heard(&other.words(Words::new().text()), 121_000);
    assert!(it.phase() == Phase::Expired && it.words().is_none(), "words that came too late are not taken");
    // Nor by a clock that was set back.
    let (mut it, other) = start();
    it.heard(&other.hello(), 999);
    assert_eq!(it.phase(), Phase::Expired);
    // What was said before opens nothing for whoever joins the room again with the code.
    let (mut it, other) = start();
    it.heard(&other.hello(), 1001);
    it.heard(&other.words(Words::new().text()), 1002);
    assert!(it.phase() == Phase::Done && it.words().is_some());
    it.todo();
    it.heard(&other.words(Words::new().text()), 1003);
    assert!(it.words().is_none() && it.todo().is_empty());
}

#[test]
fn the_words_go_to_nobody_who_did_not_prove_the_key() {
    let (mut other, code) = new_to(vec![5; 32], vec![6; 32]);
    let mut it = Phone::new(code, Some(RELAY), 0);
    let words = Words::new();
    assert!(!it.approve(&words, 1), "before the room is joined");
    it.joined(true, 1);
    other.phone = base64::decode(other.opened(it.todo())[0].get_str("k").unwrap()).unwrap();
    assert!(!it.approve(&words, 2), "before the other has answered");
    // Someone who read the code too, and has another key.
    let thief = Other { own: vec![8; 32], secret: other.secret.clone(), new: public_key(&[8; 32]).unwrap(), phone: other.phone.clone() };
    it.heard(&thief.proof("ready"), 3);
    assert!(!it.approve(&words, 4) && it.todo().is_empty());
    it.heard(&other.proof("ready"), 5);
    assert_eq!(it.digits().unwrap(), other.digits());
    assert_ne!(thief.digits(), other.digits());
    assert!(it.approve(&words, 6) && !it.approve(&words, 7), "once");
    let said = other.opened(it.todo());
    let sealed = base64::decode(said[0].get_str("c").unwrap()).unwrap();
    assert!(unseal(&derive(&thief.key(), "signin words"), BOUND, &sealed).is_none());
    assert_eq!(unseal(&derive(&other.key(), "signin words"), BOUND, &sealed).unwrap(), words.text().as_bytes());
}

#[test]
fn nothing_that_is_said_in_the_room_does_harm() {
    let mut dice = Dice(6);
    for _ in 0..400 {
        let mut it = NewDevice::new(RELAY, 0);
        it.joined(true, 0);
        let other = phone_to(&it, vec![3; 32]);
        let (new, code) = new_to(vec![4; 32], vec![5; 32]);
        let mut phone = Phone::new(code, None, 0);
        phone.joined(true, 0);
        for now in 0..4 {
            let said =
                [json!({"t": "hello", "k": base64::encode(&other.phone)}), json!({"t": "words", "c": "AAAA"}), json!({"t": "ready", "m": "AAAA"})];
            let said = bent(&dice.one(&said), &mut dice);
            it.heard(&other.packet(&said), now);
            phone.heard(&new.packet(&said), now);
            it.heard(&dice.bytes(90), now);
        }
        Code::read(&format!("GHOSTSIGNIN1:{}", String::from_utf8_lossy(&dice.bytes(120))));
        assert!(it.words().is_none() && phone.phase() == Phase::Waiting);
    }
}
