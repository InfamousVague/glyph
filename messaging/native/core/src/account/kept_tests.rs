//! What today's Dart asked the relay, and what it made of each answer (`vectors/account_kept_v1.json`), done again here;
//! then the rules a recording doesn't show, and answers nobody honest gives.
use super::edge;
use super::kept::*;
use super::rows::same;
use crate::crypto::{tests::fix, words_seed};
use crate::files::{hex, unhex};
use crate::json;
use crate::json::{Json, Map};
use crate::text::base64;
use std::sync::LazyLock;

/// Or a longer recording by the same recorder, where one is named.
static RECORDED: LazyLock<Json> = LazyLock::new(|| {
    let more = std::env::var("ACCOUNT_KEPT").map(|path| std::fs::read_to_string(path).unwrap());
    Json::read(more.as_deref().unwrap_or(include_str!("../../vectors/account_kept_v1.json")).trim()).unwrap()
});

fn at(name: &str) -> &'static Json {
    RECORDED.get(name).unwrap()
}
fn list(it: &Json) -> &[Json] {
    it.list().unwrap()
}
fn text(it: &Json) -> &str {
    it.str().unwrap()
}
fn blob() -> Vec<u8> {
    unhex(text(at("blob_key"))).unwrap()
}
fn map(it: Json) -> Map {
    it.map().unwrap().clone()
}

#[test]
fn the_keys_are_the_same() {
    let seed = words_seed(text(at("words")), "");
    assert_eq!(hex(&blob_key(&seed)), text(at("blob_key")));
    assert_eq!(hex(&mine_key(&seed)), text(at("mine_key")));
    for (slot, key) in list(at("slot_keys")).iter().enumerate() {
        assert_eq!(hex(&slot_key(&blob(), slot as u8)), text(key));
    }
    assert_eq!(seen_name(&blob()), text(at("seen_name")));
    assert_eq!(hex(&lists_key(&"a1".repeat(32)).unwrap()), text(at("lists_key")));
    assert_eq!(Some(NEEDED_FROM), at("needed_from").int());
    fix(&base64::decode(text(at("sealed"))).unwrap()[..12]);
    assert_eq!(sealed(&blob(), &json!({"v": 1_i64, "é": "🚀"})), text(at("sealed")), "to the byte");
}

/// This device, what it has of each thing and what it knows.
struct Device {
    lists: Held,
    blob: Held,
    slots: Vec<Held>,
    key: ListsKey,
    seen: Seen,
    relay: String,
    now: i64,
    lost: bool,
}

/// What was asked and answered in one step, in order.
struct Relay<'a>(std::slice::Iter<'a, Json>, std::slice::Iter<'a, Json>);

impl Relay<'_> {
    /// Asks as it was asked then, and is given the same answer: none where the relay said no.
    fn answer(&mut self, mut ask: Json) -> Result<&Json, String> {
        if let Json::Map(ask) = &mut ask
            && let Some(sealed) = ask.get("blob").and_then(Json::str)
        {
            let lists = ["a1", "b2"].map(|half| lists_key(&half.repeat(32)).unwrap());
            let keys = [blob()].into_iter().chain(lists).chain((0..6).map(|slot| slot_key(&blob(), slot)));
            let clear = keys.filter_map(|key| opened(&key, sealed)).next().unwrap();
            ask.set("blob", String::from_utf8(clear).unwrap());
        }
        assert_eq!(Some(&ask), self.0.next());
        self.1.next().filter(|answer| answer.get("dir") != Some(&"err".into())).ok_or("said".into())
    }
}

fn why(not: KeptNot) -> String {
    format!("{not:?}").to_lowercase()
}

impl Device {
    fn read_blob(&mut self, relay: &mut Relay) -> Result<Option<Map>, String> {
        let answer = relay.answer(self.blob.ask(Some(0)))?;
        let it = self.blob.blob(answer, &blob(), &mut self.seen, &self.relay, self.now);
        self.lost = if it == Err(KeptNot::Gap) { self.lost } else { it == Err(KeptNot::Lost) };
        it.map_err(why)
    }
    fn write_blob(&mut self, relay: &mut Relay, whole: &Map, from_read: bool) -> Result<Json, String> {
        let mut to = self.blob.write_blob(whole, from_read, &blob(), &self.seen, Some(0));
        if to == Err(KeptNot::Unread) {
            self.read_blob(relay)?;
            to = self.blob.write_blob(whole, from_read, &blob(), &self.seen, Some(0));
        }
        let (ask, n) = to.map_err(why)?;
        self.blob.blob_written(relay.answer(ask)?, n, &mut self.seen, &self.relay).map_err(why)?;
        Ok(Json::Null)
    }
    fn step(&mut self, op: &[Json], relay: &mut Relay) -> Result<Json, String> {
        let or_null = |it: Option<Map>| it.map_or(Json::Null, Json::from);
        let slot = |op: &Json| op.int().unwrap() as usize;
        match text(&op[0]) {
            "lists" => self.lists.lists(relay.answer(self.lists.ask(Some(0)))?, &mut self.key).map(or_null).map_err(why),
            "keep" => {
                let ask = self.lists.write(None, self.key.seal(&op[1]).unwrap(), Some(0));
                self.lists.written(relay.answer(ask)?).map_err(why)?;
                self.key.right();
                Ok(Json::Null)
            }
            "blob" => self.read_blob(relay).map(or_null),
            "blob-keep" => self.write_blob(relay, op[1].map().unwrap(), op[2].bool().unwrap()),
            "slot" => {
                let held = &mut self.slots[slot(&op[1])];
                held.slot(relay.answer(held.ask(Some(0)))?, &slot_key(&blob(), slot(&op[1]) as u8)).map(Json::from).map_err(why)
            }
            "slot-write" => {
                let held = &mut self.slots[slot(&op[1])];
                let ask = held.write(op[2].str(), sealed(&slot_key(&blob(), slot(&op[1]) as u8), &op[3]), Some(0));
                held.written(relay.answer(ask)?).map(|()| Json::Null).map_err(why)
            }
            "take" => Ok(self.key.take(text(&op[1])).into()),
            "edge" => {
                let thing = Thing::numbered(op[1].int().unwrap()).unwrap();
                let key = match thing {
                    Thing::Lists => lists_key(&self.key.own).unwrap(),
                    Thing::Blob => blob(),
                    Thing::Slot(slot) => slot_key(&blob(), slot),
                };
                let copy = edge::copy(relay.answer(edge::ask(thing, 0))?, thing, &key).map_err(why)?;
                Ok(copy.map_or(Json::Null, |(which, it)| Json::List(vec![which.into(), it.into()])))
            }
            "recover" => {
                let home = self.read_blob(relay)?;
                let changed = |part: &str| list(&op[3])[usize::from(part == "callsign")].int().unwrap();
                match edge::recovered(home.as_ref(), op[1].map().unwrap(), op[2].bool().unwrap(), changed).map_err(why)? {
                    Some(next) => self.write_blob(relay, &next, true),
                    None => Ok(Json::Null),
                }
            }
            "theirs" => Ok(Json::Null),
            _ => {
                self.relay = text(&op[1]).into();
                self.now = NEEDED_FROM - i64::from(op[2].bool() == Some(false));
                if op[3].bool() == Some(true) {
                    let [lists, blob] = [Thing::Lists, Thing::Blob].map(Held::new);
                    (self.lists, self.blob, self.slots) = (lists, blob, slots());
                }
                Ok(Json::Null)
            }
        }
    }
}

fn slots() -> Vec<Held> {
    (0..6).map(|slot| Held::new(Thing::Slot(slot))).collect()
}

/// What the Dart said of a satellite's blob names the plugins and the profile even where it has none.
fn no_nulls(it: &Json) -> Json {
    match it {
        Json::Map(it) => Map(it.0.iter().filter(|(_, one)| !one.is_null()).cloned().collect()).into(),
        Json::List(it) => Json::List(it.iter().map(no_nulls).collect()),
        _ => it.clone(),
    }
}

#[test]
fn it_is_asked_and_understood_as_it_was() {
    for (at, run) in list(at("runs")).iter().enumerate() {
        let mut it = Device {
            lists: Held::new(Thing::Lists),
            blob: Held::new(Thing::Blob),
            slots: slots(),
            key: ListsKey::new(&"a1".repeat(32), text(run.get("before").unwrap())),
            seen: Seen::default(),
            relay: "wss://one".into(),
            now: NEEDED_FROM - 1,
            lost: false,
        };
        for step in list(run.get("steps").unwrap()) {
            let [op, asked, answers, said, kept, good, lost] = list(step) else { panic!("{step}") };
            let mut relay = Relay(list(asked).iter(), list(answers).iter());
            let now = match it.step(list(op), &mut relay) {
                Ok(value) => value,
                Err(why) => why.into(),
            };
            let then = said.get("ok").unwrap_or(said);
            assert!(same(&no_nulls(&now), &no_nulls(then)), "{at}: {now} is not {step}");
            assert!(relay.0.next().is_none(), "{at}: {step}");
            let n = if it.seen.n > 0 { it.seen.n.to_string() } else { String::new() };
            assert_eq!(json!([it.key.own.as_str(), it.key.before.as_str(), n, it.seen.at.as_str()]), *kept, "{at}: {step}");
            assert_eq!((it.key.good().is_some(), it.lost), (good.bool().unwrap(), lost.bool().unwrap()), "{at}: {step}");
        }
    }
}

fn answer(rev: &str, blob: Option<String>) -> Json {
    json!({"rev": rev, "epoch": "e", "durable": true, "blob": blob.map_or(Json::Null, Json::from)})
}
fn whole(n: i64) -> Json {
    json!({"v": 1_i64, "n": n, "x": "y"})
}

#[test]
fn the_relay_means_a_thing_by_its_number() {
    let slots = (0..6).map(Thing::Slot);
    for (index, thing) in [Thing::Lists, Thing::Blob].into_iter().chain(slots).enumerate() {
        assert_eq!(Thing::numbered(index as i64), Some(thing));
        assert_eq!(thing.index(), index as i64);
    }
    for odd in [8, -1, i64::MIN, i64::MAX] {
        assert_eq!(Thing::numbered(odd), None);
    }
}

#[test]
fn a_blob_older_than_one_seen_is_refused() {
    let (key, mut seen) = (blob(), Seen { n: 7, at: "a".into() });
    let mut read = |it: &Json, now| Held::new(Thing::Blob).blob(&answer("3", Some(sealed(&key, it))), &key, &mut seen, "a", now);
    assert_eq!(read(&whole(6), 0), Err(KeptNot::Old));
    assert_eq!(read(&whole(7), 0), Ok(Some(map(whole(7)))));
    // One that says no number was written by an older version, and is taken until all of them say one.
    assert!(read(&json!({"v": 1_i64}), NEEDED_FROM - 1).is_ok());
    assert_eq!(read(&json!({"v": 1_i64}), NEEDED_FROM), Err(KeptNot::Old));
    assert!(read(&whole(9), NEEDED_FROM).is_ok());
    assert_eq!(seen, Seen { n: 9, at: "a".into() });
}

#[test]
fn that_nothing_is_kept_is_not_believed_where_something_was_seen() {
    let mut seen = Seen { n: 7, at: "a".into() };
    let mut read = |relay| Held::new(Thing::Blob).blob(&answer("0", None), &blob(), &mut seen, relay, 0);
    assert_eq!(read("a"), Err(KeptNot::Lost));
    assert_eq!(read("b"), Ok(None), "nothing is kept yet at a relay moved to");
}

#[test]
fn the_blob_is_written_over_what_was_read_and_nothing_else() {
    let (key, mut seen, mut held) = (blob(), Seen { n: 7, at: "a".into() }, Held::new(Thing::Blob));
    let to = |held: &Held, seen: &Seen, n, from_read| held.write_blob(&map(whole(n)), from_read, &blob(), seen, None).map(|(_, n)| n);
    assert_eq!(to(&held, &seen, 7, true), Err(KeptNot::Conflict));
    assert_eq!(to(&held, &seen, 7, false), Err(KeptNot::Unread));
    held.blob(&answer("3", Some(sealed(&key, &whole(8)))), &key, &mut seen, "a", 0).unwrap();
    assert_eq!(to(&held, &seen, 7, false), Err(KeptNot::Conflict), "it was written meanwhile");
    assert_eq!(to(&held, &seen, 7, true), Err(KeptNot::Conflict));
    assert_eq!(to(&held, &seen, 8, true), Ok(9));
    assert_eq!(seen.n, 8, "the number is seen only once the relay has it");
    held.blob_written(&json!({"ok": true, "rev": "4", "epoch": "e"}), 9, &mut seen, "a").unwrap();
    assert_eq!(seen.n, 9);
    assert_eq!(to(&held, &seen, 9, true), Err(KeptNot::Conflict), "what was read is out of date");
    assert_eq!(held.ask(None), json!({"dir": "curl-kept", "v": 2_i64}), "and is read whole again");
    // One made of nothing goes above all that was seen.
    assert_eq!(held.write_blob(&Map::default(), false, &key, &seen, None).unwrap().1, 10);
}

#[test]
fn a_slot_is_read_for_what_it_is() {
    let key = slot_key(&blob(), 5);
    let read = |answer: Json| Held::new(Thing::Slot(5)).slot(&answer, &key);
    assert_eq!(read(answer("0", None)), Ok(Map::default()));
    assert_eq!(read(answer("4", None)), Err(KeptNot::Unreadable), "written once, and gone");
    assert_eq!(read(answer("4", Some(sealed(&key, &json!({"v": 2_i64}))))), Err(KeptNot::Newer));
    assert_eq!(read(answer("4", Some(sealed(&slot_key(&blob(), 4), &whole(1))))), Err(KeptNot::Unreadable), "another slot's");
    assert_eq!(read(json!({"rev": "0", "epoch": "e"})), Err(KeptNot::Passing));
    let mut held = Held::new(Thing::Slot(5));
    assert_eq!(held.written(&json!({"rev": "0"})), Err(KeptNot::Refused));
    assert_eq!(held.written(&json!({"ok": true, "rev": "1"})), Err(KeptNot::Passing));
}

#[test]
fn a_device_makes_a_key_for_its_lists_only_where_they_are_its_own() {
    let ready = |me, not_for, lent| ListsKey::default().ready(me, not_for, lent);
    assert!(ready("me", "", false) && ready("me", "another", false) && ready("", "", false));
    assert!(!ready("me", "me", false), "they are the account's it has left");
    assert!(!ready("me", "", true), "or its phone's");
    let mut key = ListsKey::new(&"a1".repeat(32), "");
    assert!(key.ready("me", "me", true) && key.own == "a1".repeat(32), "one it has stays");
}

#[test]
fn a_key_that_opens_the_lists_is_not_given_up() {
    let (own, other) = ("a1".repeat(32), "b2".repeat(32));
    let lists = |half: &str| answer("1", Some(sealed(&lists_key(half).unwrap(), &whole(1))));
    let read = |key: &mut ListsKey, answer: &Json| Held::new(Thing::Lists).lists(answer, key);
    let mut key = ListsKey::new(&own, "");
    assert!(!key.take("b2") && !key.take(&"B2".repeat(32)) && !key.take(&own));
    // Another's that opens nothing is given up for the one from before.
    assert!(key.take(&other));
    assert!(read(&mut key, &lists(&own)).is_ok());
    assert_eq!((key.own.as_str(), key.good()), (own.as_str(), Some(own.as_str())));
    assert!(!key.take(&other));
    assert_eq!(read(&mut key, &lists(&"c3".repeat(32))), Err(KeptNot::Unreadable));
    assert!(key.good().is_none() && key.take(&other));
}

#[test]
fn what_a_satellite_has_newer_is_taken_back_and_nothing_else() {
    let read = |text: &str| map(Json::read(text).unwrap());
    let home = read(concat!(
        r#"{"v":1,"n":4,"entries":{"s":1},"plugins":{"v":1,"z":2,"list":{"a":{"on":true,"at":5,"z":1},"b":{"on":false,"#,
        r#""at":5},"c":{"on":true,"at":5,"ver":"1.9.0"}}},"profile":{"words":{"t":5},"z":1}}"#
    ));
    let edge = read(concat!(
        r#"{"plugins":{"v":1,"list":{"a":{"on":false,"at":5},"b":{"on":true,"at":5,"z":3},"c":{"on":true,"at":5,"#,
        r#""ver":"1.10.0"},"performance":{"on":true,"at":9},"A":{"on":true,"at":9}}},"profile":{"words":{"t":6},"#,
        r#""callsign":{"t":6,"key":"orbit-x"},"more":{"t":9}},"entries":{"s":2}}"#
    ));
    let next = edge::recovered(Some(&home), &edge, true, |_| 0).unwrap().unwrap();
    let want = concat!(
        r#"{"v":1,"entries":{"s":1},"n":4,"plugins":{"v":1,"z":2,"list":{"a":{"on":true,"at":5,"z":1},"b":{"on":true,"#,
        r#""at":5,"z":3},"c":{"on":true,"at":5,"ver":"1.10.0"}}},"profile":{"words":{"t":6},"z":1}}"#
    );
    assert_eq!(Json::from(next.clone()).to_string(), want);
    assert_eq!(edge::recovered(Some(&next), &edge, true, |_| 0), Ok(None), "and only once");
    assert_eq!(edge::recovered(Some(&next), &home, true, |_| 0), Ok(None));
    assert_eq!(edge::recovered(Some(&home), &edge, false, |_| 6), Ok(None), "this device has as new a profile");
    assert_eq!(edge::recovered(Some(&read(r#"{"v":2}"#)), &edge, true, |_| 0), Err(KeptNot::Newer));
}

#[test]
fn a_satellites_copy_is_read_without_the_sign_ins() {
    let blob = json!({"v": 1_i64, "n": 4_i64, "entries": json!({"s": "secret"}), "plugins": 1_i64, "profile": 2_i64});
    let read = |answer: Json| edge::copy(&answer, Thing::Blob, &self::blob());
    let want = map(json!({"v": 1_i64, "plugins": 1_i64, "profile": 2_i64}));
    assert_eq!(read(answer("4", Some(sealed(&self::blob(), &blob)))), Ok(Some(("e:4".into(), want))));
    assert_eq!(read(answer("0", None)), Ok(None));
    assert_eq!(read(answer("4", None)), Err(KeptNot::Unreadable));
}

/// An answer made of odd things. Nothing is ever read of it, nothing falls over, and what was seen stays seen.
#[test]
fn an_odd_answer_is_refused() {
    let mut dice: u64 = 5;
    let mut below = |n: usize| {
        dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (dice >> 33) as usize % n
    };
    let key = blob();
    let bad = |what: &[u8]| Json::from(base64::encode(&crate::crypto::seal(&key, crate::crypto::BOUND, what)));
    let deep = "[".repeat(5000);
    let odd = [
        Json::Null,
        true.into(),
        Json::Int(i64::MIN),
        Json::Real(1.5),
        "".into(),
        "0".into(),
        "é".into(),
        "AAAA".into(),
        Json::Halves(vec![0xd800]),
        json!([1_i64]),
        json!({"v": 1_i64}),
        bad(b""),
        bad(b"[1]"),
        bad(&[0x7b, 0xff]),
        bad(deep.as_bytes()),
        bad(br#"{"v":1"#),
    ];
    for _ in 0..4000 {
        let names = ["rev", "epoch", "blob", "durable", "unchanged", "ok", "number"];
        let answer: Json = Map(names.iter().filter_map(|name| Some(((*name).into(), odd.get(below(odd.len() + 3))?.clone()))).collect()).into();
        let mut seen = Seen { n: 3, at: "a".into() };
        let mut held = [Thing::Lists, Thing::Blob, Thing::Slot(0)].map(Held::new);
        assert!(held[1].blob(&answer, &key, &mut seen, "a", 0).is_err(), "{answer}");
        assert!(matches!(held[0].lists(&answer, &mut ListsKey::new("odd", "é")), Ok(None) | Err(_)));
        assert!(held[2].slot(&answer, &key).is_ok_and(|it| it.0.is_empty()) || held[2].slot(&answer, &key).is_err());
        assert!(!matches!(edge::copy(&answer, Thing::Blob, &key), Ok(Some(_))));
        held.iter_mut().for_each(|held| drop((held.written(&answer), held.ask(None), held.write(None, String::new(), None))));
        assert_eq!(seen.n, 3);
        let _ = edge::recovered(answer.map(), answer.map().unwrap(), true, |_| 0);
    }
}
