//! Where an account lives: its record, a move to another relay, its own room, who started over, the nearest relay and a
//! circle's when all of Uplink's are away. A test is the relay, and says what one says.
use super::*;
use crate::net::fallback::{FallbackNow, circle_hop_holds, fallback, fallback_begin, fallback_said};
use crate::net::homes::{HomesNow, WhoThere, friend_gone, friend_lives, homes, homes_begin, homes_ensure, homes_move, whois};
use crate::net::moves::{AllMoved, MoveTook, StartedOver, move_chosen, moved, moves_begin, moves_heard};
use crate::net::outside::{RelayOfCircle, RelaysOfCircle};
use crate::net::own::{OwnHow, OwnSend, names_of, own_begin, own_room, own_send};
use crate::net::using::*;
use crate::net::visits::relay_visit;
use crate::relays::address::Hosted;
use crate::relays::choice::{HOME, OFFICIAL, Shown};
use crate::relays::here::RelayInUse;
use crate::signed::home_check;
use crate::time::SECOND;
use std::sync::{Arc, Mutex};

const HERE: &str = "wss://here.test/hub";
const THERE: &str = "wss://there.test/hub";

impl Phone {
    /// On the relay at `url`, as the account's home, with nothing said there yet.
    fn at_home(who: u8, url: &str) -> Self {
        let mut phone = Self::new(who, 0x11, &[]);
        phone.lives(url);
        phone
    }

    fn lives(&mut self, url: &str) {
        let (me, key) = (self.me.clone(), public_key(&self.own).unwrap());
        self.turn(|core| {
            homes_begin(core, &me, &key, None);
            moves_begin(core);
        });
        self.uses(url);
    }

    /// Goes on in a new run of the app, from what is kept.
    fn again(&mut self, url: &str) {
        self.begin();
        self.told();
        self.lives(url);
    }

    /// The dial of this link that is under way.
    fn dialled(&mut self, link: Option<u32>) -> (u32, u32, String) {
        let is = |it: &Told| matches!(it, Told::Dial(of, ..) if link.is_none_or(|link| link == *of));
        let at = self.told.iter().position(is).unwrap_or_else(|| panic!("no dial in {:?}", self.told));
        let Told::Dial(link, line, url) = self.told.remove(at) else { unreachable!() };
        (link, line, url)
    }

    fn hears(&mut self, link: u32, line: u32, what: Json) {
        let words = what.to_string();
        self.turn(|core| link_heard(core, link, line, vec![LinkHeard { words: true, what: words.as_bytes() }]));
    }

    /// The relay that a link dialled takes it in. Gives what the relay was told as this device signed in, and what it is
    /// heard by.
    fn is_let_in(&mut self, link: Option<u32>, held: i64) -> (u32, u32, String) {
        self.is_let_in_with(link, json!({"ok": true, "held": held, "shared": true}))
    }

    fn is_let_in_with(&mut self, link: Option<u32>, welcome: Json) -> (u32, u32, String) {
        let (link, line, url) = self.dialled(link);
        let host = url.trim_start_matches("wss://").trim_end_matches("/hub").to_owned();
        self.turn(|core| link_opened(core, link, line, None));
        let relay = relay_card(&url);
        self.hears(link, line, json!({"hello": "ab".repeat(32), "v2": true, "relay": relay, "host": host}));
        self.hears(link, line, welcome);
        (link, line, url)
    }

    /// What was said to a relay, as JSON, since this was last asked: of records alone.
    fn records(&mut self, link: u32) -> Vec<Json> {
        let is = |it: &mut Told| matches!(it, Told::Say(of, _, words) if *of == link && words.contains(r#""dir":"home"#));
        let all = self.told.extract_if(.., is);
        all.map(|it| if let Told::Say(_, _, words) = it { Json::read(&words).unwrap() } else { unreachable!() }).collect()
    }

    fn home(&self) -> HomesNow {
        homes(&self.it.core, true).unwrap()
    }
}

/// What a relay at `url` says it is, one that passes messages on to others.
fn relay_card(url: &str) -> Json {
    let (own, id) = someone(99);
    json!({"id": id, "key": base64::encode(&public_key(&own).unwrap()), "url": url, "fed": true})
}

/// A record of an account's, made elsewhere.
fn record(who: u8, homes: &[&str], count: u32, at: i64) -> String {
    let (own, _) = someone(who);
    let homes = homes.iter().map(|it| (*it).into()).collect();
    let it = crate::signed::HomeRecord::unsigned(public_key(&own).unwrap().try_into().unwrap(), homes, count, at).unwrap();
    let signature = sign(&own, &it.words_to_sign()).unwrap().try_into().unwrap();
    crate::signed::HomeRecord { signature, ..it }.to_json().to_string()
}

fn names(said: &Json) -> Vec<String> {
    let homes = said.get("rec").unwrap().get("h").unwrap().list().unwrap();
    homes.iter().map(|it| it.str().unwrap().into()).collect()
}

fn count(said: &Json) -> i64 {
    said.get("rec").unwrap().get("n").unwrap().int().unwrap()
}

#[test]
fn an_account_says_where_it_lives_and_again_before_that_runs_out() {
    let mut phone = Phone::at_home(1, HERE);
    let (link, line, _) = phone.is_let_in(None, 0);
    let said = phone.records(link);
    assert_eq!((said.len(), names(&said[0]), count(&said[0])), (1, vec![HERE.to_owned()], NOW / 1000));
    let mine = phone.home().mine.unwrap();
    assert!(home_check(&mine.json, NOW, Some(&phone.me), None).is_some() && !phone.home().unsigned);

    // The same record will do on the next connection, which is told before anything else.
    phone.again(HERE);
    phone.is_let_in(Some(link), 0);
    let said = phone.records(link);
    assert_eq!((said.len(), count(&said[0])), (1, NOW / 1000));
    phone.wait(10 * DAY);
    phone.turn(|core| homes_ensure(core, 4));
    assert!(phone.told.contains(&Told::HomesDone(4)));
    let said = phone.records(link);
    assert_eq!((said.len(), count(&said[0])), (1, NOW / 1000 + 10 * 24 * 3600));

    // A device on another relay is named too, and this relay's word of a newer record is asked for, and held to the key.
    let other = record(1, &[THERE], 2_000_000_000, phone.it.now);
    phone.hears(link, line, json!({"dir": "home", "a": &*phone.me.clone(), "ok": true, "n": 2_000_000_000}));
    assert_eq!(phone.records(link)[0].get_str("dir"), Some("home?"));
    let forged = record(3, &[THERE], 2_000_000_001, phone.it.now);
    for rec in [&forged, &other] {
        phone.hears(link, line, json!({"dir": "home?", "a": &*phone.me.clone(), "rec": Json::read(rec).unwrap()}));
    }
    let said = phone.records(link);
    assert_eq!((said.len(), names(&said[0]), count(&said[0])), (1, vec![HERE.to_owned(), THERE.to_owned()], 2_000_000_001));
    // As long as that device goes on saying so.
    phone.wait(31 * DAY);
    phone.turn(|core| homes_ensure(core, 5));
    assert_eq!(names(&phone.records(link)[0]), [HERE]);
}

#[test]
fn what_is_signed_when_another_account_is_here_already_is_not_its_record() {
    let mut phone = Phone::at_home(1, HERE);
    phone.is_let_in(None, 0);
    phone.wait(10 * DAY);
    phone.signs = false;
    phone.turn(|core| homes_ensure(core, 4));
    let Told::Sign(_, message) = phone.told.pop().unwrap() else { panic!("nothing to sign") };
    let (next, name) = someone(2);
    phone.turn(|core| homes_begin(core, &name, &public_key(&next).unwrap(), None));
    let kept = phone.it.kept.clone();
    let ticket = phone.waits.pop().unwrap();
    phone.it.answer(ticket, Some(&bytes(sign(&phone.own, &message).unwrap())));
    phone.hear();
    assert_eq!((phone.home().mine.map(|it| it.name), &phone.it.kept), (None, &kept));
}

#[test]
fn a_record_that_the_relay_is_too_busy_for_is_given_again() {
    let mut phone = Phone::at_home(1, HERE);
    let (link, line, _) = phone.is_let_in(None, 0);
    phone.records(link);
    let me = phone.me.clone();
    for wait in [3, 6, 9, 12, 15] {
        phone.hears(link, line, json!({"dir": "home", "a": &*me, "ok": false, "err": "busy"}));
        phone.wait(wait * SECOND - 1);
        assert_eq!(phone.records(link).len(), 0);
        phone.wait(1);
        assert_eq!(phone.records(link).len(), 1);
    }
    phone.hears(link, line, json!({"dir": "home", "a": &*me, "ok": false, "err": "busy"}));
    phone.wait(HOUR);
    assert_eq!(phone.records(link).len(), 0);
    // One older than what the relay has is made anew.
    phone.hears(link, line, json!({"dir": "home", "a": &*me, "ok": false, "err": "old"}));
    assert_eq!(count(&phone.records(link)[0]), (NOW + 45 * SECOND + HOUR) / 1000);
}

#[test]
fn the_relay_is_told_where_friends_live_who_are_on_another() {
    let mut phone = Phone::at_home(1, HERE);
    let (near, far) = (record(2, &[HERE], 5, NOW), record(3, &[THERE], 5, NOW));
    phone.turn(|core| [&near, &far].into_iter().for_each(|it| friend_lives(core, &Json::read(it).unwrap())));
    let (link, line, _) = phone.is_let_in(None, 0);
    let who = |said: &[Json]| said.iter().map(|it| it.get("rec").unwrap().get_str("a").unwrap().to_owned()).collect::<Vec<_>>();
    let said = phone.records(link);
    assert_eq!(who(&said), [someone(3).1, someone(1).1]);
    // Those that the relay is too busy for come again in the order it said so.
    for these in [[3, 1], [1, 3]] {
        let these = these.map(|it| someone(it).1);
        for (ok, wait) in [(false, 3 * SECOND), (true, 0)] {
            these.iter().for_each(|who| phone.hears(link, line, json!({"dir": "home", "a": &**who, "ok": ok, "n": 1, "err": "busy"})));
            phone.wait(wait);
        }
        assert_eq!(who(&phone.records(link)), these);
    }
    // It only kept something here for one who lives elsewhere: it is told again, though not all the time.
    let him = someone(3).1;
    let keeps_it = |phone: &mut Phone, number| {
        phone.turn(|core| link_send(core, link, number, &him, b"packet", false));
        phone.hears(link, line, json!({"ack": i64::from(number), "here": false}));
        phone.records(link).len()
    };
    assert_eq!((keeps_it(&mut phone, 1), keeps_it(&mut phone, 2)), (1, 0));
    phone.wait(MINUTE);
    assert_eq!(keeps_it(&mut phone, 3), 1);
    phone.turn(|core| friend_gone(core, &him));
    phone.wait(MINUTE);
    assert_eq!(keeps_it(&mut phone, 4), 0);
}

#[test]
fn a_move_is_told_to_the_new_relay_then_to_the_old_and_then_to_friends() {
    let mut phone = Phone::at_home(1, HERE);
    let (link, line, _) = phone.is_let_in(None, 0);
    phone.records(link);
    phone.turn(|core| homes_move(core, 9, THERE, THERE, Some("a phrase")));
    phone.records(link).is_empty().then_some(()).expect("the old one is not told yet");
    let (own, there, url) = phone.is_let_in(None, 1);
    assert!(own != link && url == THERE);
    let given = phone.records(own);
    assert_eq!(names(&given[0]), [THERE]);
    // Another run never uses its count again.
    assert_eq!(phone.it.kept["net_home_n"], count(&given[0]).to_string());
    // It has more for this account than it answered yet.
    let me = phone.me.clone();
    phone.hears(own, there, json!({"dir": "home", "a": &*me, "ok": true, "n": NOW / 1000 + 1}));
    assert_eq!(phone.records(link).len(), 0);
    let mut packet = vec![1; 1 + 16 + 40];
    packet[0] = 1;
    phone.turn(|core| link_heard(core, own, there, vec![LinkHeard { words: false, what: &packet }]));
    assert!(phone.told.contains(&Told::Close(own, there)), "{:?}", phone.told);
    let said = phone.records(link);
    assert_eq!((said.len(), names(&said[0])), (1, vec![THERE.to_owned()]));
    assert!(!phone.told.contains(&Told::HomesDone(9)));
    phone.hears(link, line, json!({"dir": "home", "a": &*me, "ok": true, "n": NOW / 1000 + 1}));
    assert!(phone.told.contains(&Told::HomesDone(9)));
    // Until it is there no record is made that would take the move back.
    phone.turn(|core| homes_ensure(core, 10));
    assert_eq!(phone.records(link).len(), 0);
    phone.uses(THERE);
    phone.is_let_in(Some(link), 0);
    assert_eq!(phone.records(link).iter().map(names).collect::<Vec<_>>(), [[THERE]]);

    // One that is not there, and an old one that says nothing, hold it up for a while alone.
    phone.told();
    phone.turn(|core| homes_move(core, 11, HERE, HERE, None));
    let (own, dial, _) = phone.dialled(None);
    phone.turn(|core| link_failed(core, own, dial, "nobody is there"));
    assert_eq!(names(&phone.records(link)[0]), [HERE]);
    phone.wait(4 * SECOND);
    assert!(phone.told.contains(&Told::HomesDone(11)));
}

#[test]
fn a_relay_that_is_left_has_its_time_again_after_it_was_busy() {
    let mut phone = Phone::at_home(1, HERE);
    let (link, line, _) = phone.is_let_in(None, 0);
    phone.turn(|core| homes_move(core, 9, THERE, THERE, None));
    let (own, dial, _) = phone.dialled(None);
    phone.turn(|core| link_failed(core, own, dial, "nobody is there"));
    phone.records(link);
    phone.wait(3 * SECOND);
    let me = phone.me.clone();
    phone.hears(link, line, json!({"dir": "home", "a": &*me, "ok": false, "err": "busy"}));
    phone.wait(3 * SECOND);
    assert_eq!(phone.records(link).len(), 1);
    phone.wait(4 * SECOND - 1);
    assert!(!phone.told.contains(&Told::HomesDone(9)));
    phone.wait(1);
    assert!(phone.told.contains(&Told::HomesDone(9)));
}

#[test]
fn who_has_a_username_elsewhere_is_asked_of_the_own_relay_first() {
    let mut phone = Phone::at_home(1, HERE);
    let (link, line, _) = phone.is_let_in(None, 0);
    let said = Arc::new(Mutex::new(None));
    let ask = |phone: &mut Phone, host: &str, through| {
        phone.told();
        let said = said.clone();
        let then = Box::new(move |_: &mut Core, it| *said.lock().unwrap() = Some(it));
        phone.turn(|core| whois(core, "maya", host, through, then));
    };
    let said = || said.lock().unwrap().take().unwrap();
    let no = |why: &str| Err(why.to_owned());
    let (maya, her) = someone(2);
    let key = base64::encode(&public_key(&maya).unwrap());
    let home = Json::read(&record(2, &[THERE], 5, NOW)).unwrap();
    ask(&mut phone, "there.test", false);
    assert!(matches!(&phone.told[..], [Told::Say(1, _, words)] if words == r#"{"dir":"whois","name":"maya","at":"there.test"}"#), "{:?}", phone.told);
    let found = json!({"dir": "whois", "name": "maya", "at": "there.test", "id": &*her, "key": &*key, "home": home.clone(), "here": false});
    phone.hears(link, line, found);
    let home = crate::signed::HomeRecord::read(&home);
    assert_eq!(said(), Ok(Some(WhoThere { id: her, key, home, here: false, talks: true })));
    ask(&mut phone, "there.test", false);
    phone.hears(link, line, json!({"dir": "whois", "name": "maya", "at": "there.test", "none": true}));
    assert_eq!(said(), Ok(None));
    // It passes nothing on to that one; and it does not know, so that one is asked itself, or nobody where that is not
    // wanted.
    for (why, words) in [("off", "Your relay doesn't pass messages to there.test."), ("refused", "there.test doesn't take messages from your relay.")]
    {
        ask(&mut phone, "there.test", false);
        phone.hears(link, line, json!({"dir": "whois", "name": "maya", "at": "there.test", "why": why}));
        assert_eq!(said(), no(words));
    }
    ask(&mut phone, "there.test", false);
    phone.hears(link, line, json!({"dir": "err", "about": "whois", "at": "there.test", "err": "Too many lookups."}));
    assert_eq!(said(), no("Too many lookups."));
    ask(&mut phone, "there.test", true);
    phone.wait(12 * SECOND);
    assert_eq!(said(), no("there.test can't be asked through your relay just now."));
    ask(&mut phone, "there.test", false);
    phone.hears(link, line, json!({"dir": "whois", "name": "maya", "at": "there.test", "why": "silent"}));
    let (own, dial, url) = phone.dialled(None);
    assert_eq!(url, THERE);
    phone.turn(|core| link_failed(core, own, dial, "no way"));
    assert_eq!(said(), no("That relay couldn't be reached."));
    ask(&mut phone, "not a host", false);
    assert_eq!(said(), no("\"not a host\" isn't a relay's address."));
    ask(&mut phone, "10.0.0.1", false);
    assert_eq!(said(), no("\"10.0.0.1\" isn't a relay this app can ask: a relay's address is a name on the internet, on the usual port."));
    // One that is still asked for hears so where the account's relay is another from now on.
    ask(&mut phone, "there.test", false);
    phone.lives(HERE);
    assert_eq!(said(), no("That relay closed the connection."));
}

#[test]
fn a_relay_that_is_visited_is_given_nothing() {
    let mut phone = Phone::new(1, 0x11, &[]);
    let visit = |phone: &mut Phone| {
        phone.told();
        phone.turn(|core| relay_visit(core, 7, THERE, 8 * SECOND));
        assert_eq!(phone.told(), [Told::Dial(7, 0, THERE.into())]);
    };
    let met = |phone: &Phone| if let Some(Told::Met(7, met)) = phone.told.last() { met.clone() } else { panic!("{:?}", phone.told) };
    visit(&mut phone);
    phone.it.now += 40;
    phone.turn(|core| link_opened(core, 7, 0, None));
    phone.hears(7, 0, json!({"hello": "ab".repeat(32), "v2": true, "relay": relay_card(THERE), "pass": true}));
    let it = met(&phone);
    assert_eq!((it.took, it.why, it.asks_pass, it.relay.unwrap().talks), (40, None, true, true));
    assert_eq!(phone.told()[..1], [Told::Close(7, 0)]);
    visit(&mut phone);
    phone.turn(|core| link_failed(core, 7, 0, "no route to it"));
    assert_eq!((met(&phone).why, met(&phone).said.as_deref()), (Some(RelayWhy::Unreached), Some("no route to it")));
    visit(&mut phone);
    phone.turn(|core| link_opened(core, 7, 0, None));
    phone.wait(8 * SECOND);
    assert_eq!(met(&phone).why, Some(RelayWhy::NoRelay));
    // What still comes is for nobody.
    phone.hears(7, 0, json!({"hello": "ab"}));
}

#[test]
fn the_first_move_of_an_account_stands_until_another_contests_it() {
    let mut phone = Phone::new(1, 0x11, &[]);
    phone.it.feed(1, feed!(moved));
    phone.it.seen.clear();
    let hear = |phone: &mut Phone, said: &str| phone.turn(|core| moves_heard(core, vec![said], None, false))[0];
    let seen = |phone: &mut Phone| shown::<AllMoved>(&phone.it.seen.pop().unwrap());
    let id = |n| someone(n).1;
    assert_eq!(hear(&mut phone, &move_of(2, 3, NOW + 11 * MINUTE)), MoveTook::Refused);
    assert_eq!(hear(&mut phone, "{}"), MoveTook::Refused);
    assert_eq!(phone.turn(|core| moves_heard(core, vec![&move_of(2, 3, NOW)], Some(&id(4)), false)), [MoveTook::Refused]);
    assert_eq!(hear(&mut phone, &move_of(2, 3, NOW)), MoveTook::First);
    assert_eq!(hear(&mut phone, &move_of(2, 3, NOW + 1)), MoveTook::Repeat);
    assert_eq!(hear(&mut phone, &move_of(3, 4, NOW)), MoveTook::First);
    let all = seen(&mut phone);
    let is = |it: &StartedOver| (it.old.clone(), it.next.clone(), it.now.clone());
    assert!(!all.whole);
    assert_eq!(all.moved.iter().map(is).collect::<Vec<_>>(), [(id(2), Some(id(3)), Some(id(4))), (id(3), Some(id(4)), Some(id(4)))]);
    assert_eq!(all.moved[0].key.as_deref(), Some(&public_key(&someone(4).0).unwrap()[..]));
    // Nobody goes on as one that is nobody any more, itself among them.
    assert_eq!(hear(&mut phone, &move_of(5, 2, NOW)), MoveTook::Refused);
    assert_eq!(hear(&mut phone, &move_of(4, 2, NOW)), MoveTook::Refused);
    phone.it.now += 5;
    assert_eq!(hear(&mut phone, &move_of(3, 6, NOW)), MoveTook::Contested);
    let all = seen(&mut phone);
    assert_eq!(all.moved.iter().map(is).collect::<Vec<_>>(), [(id(2), Some(id(3)), None), (id(3), None, None)]);
    assert_eq!((all.moved[1].claims.len(), all.moved[1].heard_at, all.moved[1].contested_at), (2, NOW, NOW + 5));
    assert!(!phone.turn(|core| move_chosen(core, &id(3), &id(9))) && phone.turn(|core| move_chosen(core, &id(3), &id(6))));
    let before = moved(&phone.it.core, true).unwrap();
    assert_eq!(before.moved.iter().map(is).collect::<Vec<_>>(), [(id(2), Some(id(3)), Some(id(6))), (id(3), Some(id(6)), Some(id(6)))]);
    phone.begin();
    phone.turn(moves_begin);
    assert_eq!(moved(&phone.it.core, true).unwrap(), before);
    // A loop has no end that could be anybody.
    for n in 20..36 {
        hear(&mut phone, &move_of(n, n + 1, NOW));
    }
    let far = moved(&phone.it.core, true).unwrap().moved.into_iter().find(|it| it.old == id(20)).unwrap();
    assert_eq!((far.next, far.now), (Some(id(21)), None));
    // Whoever has an old key can say that it moved to as many as they like.
    for n in 40..70 {
        hear(&mut phone, &move_of(20, n, NOW));
    }
    let far = moved(&phone.it.core, true).unwrap().moved.into_iter().find(|it| it.old == id(20)).unwrap();
    assert_eq!(far.claims.len(), 16);
}

/// The account's own room, on a relay that keeps it.
fn in_own_room(phone: &mut Phone, line: u32) -> String {
    phone.turn(|core| own_begin(core, Some(1), &[7; 32], "phone", None));
    let room = own_room(&phone.it.core, true).unwrap().room;
    is_in(phone, line, &room);
    room
}

/// The relay lets this device into the room it asks for. Gives the number of the join.
fn let_in(phone: &mut Phone, line: u32, room: &str) -> u32 {
    let joins = |it: &Told| if let Told::Say(1, _, words) = it { Json::read(words)?.get("replay")?.int() } else { None };
    let tag = phone.told.iter().rev().find_map(joins).unwrap();
    phone.hears(1, line, json!({"room": room, "ok": true, "members": Json::List(vec![]), "replay": tag, "at": phone.it.now, "count": 0}));
    tag as u32
}

/// The same, where the room has nothing for it.
fn is_in(phone: &mut Phone, line: u32, room: &str) -> u32 {
    let tag = let_in(phone, line, room);
    all_handed(phone, line, room, tag);
    tag
}

/// That was all the room had for this device.
fn all_handed(phone: &mut Phone, line: u32, room: &str, tag: u32) {
    let end = [&[10], &unhex(room).unwrap()[..], &tag.to_be_bytes()].concat();
    phone.turn(|core| link_heard(core, 1, line, vec![LinkHeard { words: false, what: &end }]));
}

#[test]
fn a_link_keeps_how_far_a_room_was_handed_over_where_it_is_to_keep_anything() {
    for keeps in [true, false] {
        let mut phone = Phone::new(1, 0x11, &[]);
        let (me, key) = (phone.me.clone(), public_key(&phone.own).unwrap());
        phone.turn(|core| {
            link_make(core, LinkAbout { link: 1, url: HERE, id: &me, key: &key, device: "phone", keeps, pace: None });
            link_start(core, 1);
        });
        let (_, line, _) = phone.is_let_in(None, 0);
        let (room, token) = ("ab".repeat(16), "cd".repeat(32));
        let join = |ro| LinkJoin { room: &room, token: &token, ro, circle: None, recover: false, own: false };
        // Never one whose list of who may write in it can't be read.
        phone.told();
        phone.turn(|core| link_join(core, 1, join(Some("no list"))));
        assert_eq!(phone.told(), []);
        phone.turn(|core| link_join(core, 1, join(None)));
        let tag = is_in(&mut phone, line, &room);
        phone.turn(|core| link_room_kept(core, 1, &room, tag));
        assert_eq!(phone.it.kept.keys().map(|it| &**it).collect::<Vec<_>>(), [format!("hub_room_at|{HERE}|{room}")][..usize::from(keeps)]);
    }
}

/// What was put into the room: whether it is kept, and what it is.
fn put(phone: &mut Phone, line: u32) -> Vec<Vec<u8>> {
    let is = |it: &mut Told| matches!(it, Told::SayBytes(1, ..));
    let all: Vec<_> = phone.told.extract_if(.., is).collect();
    all.into_iter().map(|it| if let Told::SayBytes(_, on, what) = it { (on == line).then_some(what).unwrap() } else { unreachable!() }).collect()
}

fn kept_there(phone: &mut Phone, line: u32, said: &[u8]) {
    let tag = i64::from(u32::from_be_bytes(said[17..21].try_into().unwrap()));
    phone.hears(1, line, json!({"receipt": tag, "kept": true}));
}

#[test]
fn the_accounts_devices_meet_in_a_room_of_its_own() {
    let mut phone = Phone::at_home(1, HERE);
    let (_, line, _) = phone.is_let_in(None, 0);
    phone.told();
    let room = in_own_room(&mut phone, line);
    let now = own_room(&phone.it.core, true).unwrap();
    assert!(now.joined && !now.handing && now.heard.is_empty(), "{now:?}");
    // It says that it is here, and the others that they are; a device that nobody heard of yet is not sent to.
    let hello = put(&mut phone, line);
    assert_eq!(hello.len(), 1);
    kept_there(&mut phone, line, &hello[0]);
    let send = |phone: &mut Phone, number, id: &str, room, room_only| {
        let envelope = words(id, NOW).write();
        phone.turn(|core| own_send(core, OwnSend { number, key: &[7; 32], envelope: &envelope, relay_only: true, room, room_only }));
    };
    send(&mut phone, 1, "m1", Some(OwnHow::Kept), true);
    assert_eq!(tried(phone.sent(1).unwrap()), ["NoOwnRoom"]);

    let frame = |device: &str, packet: &[u8]| [&[1, device.len() as u8], device.as_bytes(), packet].concat();
    let from = |phone: &mut Phone, who: &str, frame: &[u8]| {
        let bytes = [&[2], &unhex(&room).unwrap()[..], &unhex(who).unwrap()[..], frame].concat();
        phone.turn(|core| link_heard(core, 1, line, vec![LinkHeard { words: false, what: &bytes }]));
    };
    let others = |phone: &Phone| own_room(&phone.it.core, true).unwrap().heard.into_iter().map(|it| it.device).collect::<Vec<_>>();
    let me = phone.me.clone();
    from(&mut phone, &someone(2).1, &frame("desk", b"packet"));
    from(&mut phone, &me, &frame("phone", b"packet"));
    from(&mut phone, &me, &frame("", b"packet"));
    assert!(others(&phone).is_empty());
    from(&mut phone, &me, &frame("desk", b"packet"));
    assert_eq!(others(&phone), ["desk"]);
    // It is told that this one is here, though not within a minute of the last time.
    assert_eq!(put(&mut phone, line).len(), 0);
    // What the room is to keep is put there once.
    send(&mut phone, 2, "m2", Some(OwnHow::Kept), true);
    send(&mut phone, 3, "m2", Some(OwnHow::Kept), true);
    let all = put(&mut phone, line);
    assert_eq!((all.len(), phone.sent(2)), (1, None));
    kept_there(&mut phone, line, &all[0]);
    assert!([2, 3].iter().all(|it| phone.sent(*it).is_some_and(|it| it.held && it.via.as_deref() == Some("own"))));
    phone.told();
    send(&mut phone, 4, "m2", Some(OwnHow::Kept), true);
    assert!(phone.sent(4).unwrap().held && put(&mut phone, line).is_empty());
    // One the room doesn't say it keeps is not.
    send(&mut phone, 5, "m3", Some(OwnHow::Kept), true);
    phone.wait(5 * SECOND);
    assert_eq!(tried(phone.sent(5).unwrap()), ["own: NotKept"]);
    // Nor is what nobody wrote, which is for those that are there.
    phone.told();
    let envelope = Envelope { kind: "typing".into(), ..words("t1", NOW) }.write();
    let room = Some(OwnHow::Kept);
    phone.turn(|core| own_send(core, OwnSend { number: 6, key: &[7; 32], envelope: &envelope, relay_only: true, room, room_only: true }));
    assert!(phone.sent(6).is_some_and(|it| it.via.is_some() && !it.held));
    assert_eq!(put(&mut phone, line).iter().map(|it| it[0]).collect::<Vec<_>>(), [2]);
    // Nothing for anyone else ever goes there.
    phone.send(7, &someone(2).1, &words("m4", NOW), |it| (it.sealed, it.only) = (false, Some(vec!["own".into(), "own-live".into()])));
    assert_eq!(tried(phone.sent(7).unwrap()), ["NoRoute"]);
    // Which device it was is known in the next run too.
    phone.again(HERE);
    phone.is_let_in(Some(1), 0);
    phone.told();
    in_own_room(&mut phone, line);
    assert_eq!((others(&phone), put(&mut phone, line).len()), (vec!["desk".to_owned()], 0));
    // One that has not been heard for 60 days is not counted on.
    phone.wait(61 * DAY);
    phone.turn(|core| own_begin(core, Some(1), &[7; 32], "phone", None));
    assert!(others(&phone).is_empty());
    phone.turn(|core| own_begin(core, None, &[], "", None));
    assert_eq!(own_room(&phone.it.core, true).unwrap().room, "");
}

#[test]
fn a_room_that_the_relay_keeps_for_itself_is_not_said_to_keep_anything_for_the_others() {
    let mut phone = Phone::at_home(1, HERE);
    let (_, line, _) = phone.is_let_in_with(None, json!({"ok": true, "held": 0, "shared": true, "rooms": ""}));
    let room = in_own_room(&mut phone, line);
    let frame = [&[2], &unhex(&room).unwrap()[..], &unhex(&phone.me).unwrap()[..], &[1, 4], b"desk", b"packet"].concat();
    phone.turn(|core| link_heard(core, 1, line, vec![LinkHeard { words: false, what: &frame }]));
    for (number, how, went) in [(1, OwnHow::Kept, false), (2, OwnHow::Live, true)] {
        phone.told();
        let envelope = words(&format!("m{number}"), NOW).write();
        phone.turn(|core| own_send(core, OwnSend { number, key: &[7; 32], envelope: &envelope, relay_only: true, room: Some(how), room_only: true }));
        assert_eq!((phone.sent(number).unwrap().via.is_some(), put(&mut phone, line).len()), (went, usize::from(went)));
    }
}

#[test]
fn a_room_that_does_not_keep_that_a_device_is_here_is_told_so_again_after_a_while() {
    let mut phone = Phone::at_home(1, HERE);
    let (_, line, _) = phone.is_let_in(None, 0);
    let room = in_own_room(&mut phone, line);
    assert_eq!(put(&mut phone, line).len(), 1);
    phone.wait(5 * SECOND);
    let other = someone(2).1;
    for _ in 0..2 {
        phone.hears(1, line, json!({"room": &*room, "came": &*other}));
        phone.hears(1, line, json!({"room": &*room, "went": &*other}));
    }
    assert_eq!(put(&mut phone, line).len(), 0);
    for minutes in [1, 2] {
        phone.wait(minutes * MINUTE);
        assert_eq!(put(&mut phone, line).len(), 1);
        phone.wait(5 * SECOND);
    }
}

#[test]
fn the_accounts_own_room_is_the_same_for_all_its_devices_and_versions() {
    let key: [u8; 32] = std::array::from_fn(|i| i as u8);
    let (room, token, base) = names_of(&key, &[4; 65]);
    assert_eq!((&*base, &*room), ("afbe25bf1b070fdd63e88157d8de7b47", "4d3ceaa12cec189f2311fe23bab0b3d0"));
    assert_eq!(token, "eccb91fde09d7832e16566c345b0d54563c515d6df104330a88de1dbe5e3522b");
}

/// Answers for all of Uplink's relays that were asked: `near` milliseconds for the one in Toronto, and 200 for the others;
/// with none, nothing.
fn measured(phone: &mut Phone, near: Option<i64>) -> usize {
    let is = |it: &mut Told| matches!(it, Told::Measure(_));
    let hubs: Vec<_> = phone.told.extract_if(.., is).flat_map(|it| if let Told::Measure(hubs) = it { hubs } else { unreachable!() }).collect();
    hubs.iter().for_each(|hub| phone.turn(|core| said_of(core, &[hub], near)));
    hubs.len()
}

/// They answered, the one in Toronto after `near`; or none did.
fn said_of(core: &mut Core, hubs: &[&str], near: Option<i64>) {
    let mesh = format!(r#"{{"links":[{{"url":"{HOME}","up":true,"ms":10}}]}}"#);
    let how = if near.is_some() { RelayMeasure::Took } else { RelayMeasure::Silent };
    let of = |hub| if hub == TORONTO { near.unwrap_or(0) } else { 200 };
    relays_measured(core, hubs.iter().map(|hub| RelayMeasured { hub, how, ms: of(*hub), mesh: &mesh }).collect());
}

const TORONTO: &str = "wss://yto.deepspaceshipping.co/hub";

fn uses(phone: &Phone) -> Vec<(&str, RelayUse, &str)> {
    phone.told.iter().filter_map(|it| if let Told::Use(hub, why, circle) = it { Some((&**hub, *why, &**circle)) } else { None }).collect()
}

#[test]
fn the_app_moves_to_the_nearest_relay_unless_it_may_not() {
    let mut phone = Phone::at_home(1, HOME);
    phone.told();
    phone.turn(|core| relays_begin(core, true));
    phone.wait(8 * SECOND);
    assert_eq!(measured(&mut phone, Some(20)), 20);
    assert_eq!(uses(&phone), [(TORONTO, RelayUse::Nearer, "")]);
    for may in [may(false, false), may(true, true), None] {
        phone.uses(HOME);
        phone.told();
        phone.may = may;
        phone.wait(15 * MINUTE);
        assert_eq!((measured(&mut phone, Some(20)), uses(&phone)), (0, vec![]));
    }
    // A call that began while they were asked.
    phone.may = may(true, false);
    phone.turn(relays_look);
    phone.may = may(true, true);
    assert_eq!((measured(&mut phone, Some(20)), uses(&phone)), (20, vec![]));
    // The person chose another while it was asked whether it may.
    phone.may = may(true, false);
    phone.wait(MINUTE);
    phone.turn(relays_look);
    phone.told();
    let all: Vec<_> = OFFICIAL.iter().map(|it| it.hub()).collect();
    phone.it.turn(|core| said_of(core, &all.iter().map(|it| &**it).collect::<Vec<_>>(), Some(20)));
    phone.uses(THERE);
    assert!(phone.told.contains(&Told::MayMove) && uses(&phone).is_empty());
    phone.uses(HOME);
    let relays = relays(&phone.it.core, true).unwrap();
    assert_eq!((relays.relays.len(), relays.relays.iter().find(|it| it.hub == TORONTO).unwrap().ms), (20, Some(20)));
}

#[test]
fn a_relay_of_the_persons_own_is_added_and_shown() {
    let mut phone = Phone::at_home(1, HOME);
    phone.turn(|core| relays_begin(core, false));
    phone.told();
    phone.it.feed(1, feed!(relays));
    phone.it.seen.clear();
    for (typed, why) in [("satellite.im", RelayNotAdded::Official), ("", RelayNotAdded::NoAddress)] {
        phone.turn(|core| relay_add(core, 1, typed));
        assert_eq!(phone.told(), [Told::Added(1, Some(why), None, None)]);
    }
    phone.turn(|core| relay_add(core, 2, "there.test"));
    let (link, line, _) = phone.dialled(None);
    phone.turn(|core| link_failed(core, link, line, "no way"));
    assert_eq!(phone.told().last(), Some(&Told::Added(2, Some(RelayNotAdded::NoAnswer), Some(RelayWhy::Unreached), Some("no way".into()))));
    phone.turn(|core| relay_add(core, 3, "there.test"));
    let (link, line, _) = phone.dialled(None);
    phone.turn(|core| link_opened(core, link, line, None));
    let place = json!({"city": "Oslo", "lat": 59.9, "lon": 10.7});
    phone.hears(link, line, json!({"hello": "ab".repeat(32), "v2": true, "relay": relay_card(THERE), "place": place}));
    assert_eq!(phone.told().last(), Some(&Told::Added(3, None, None, None)));
    let seen = shown::<RelaysNow>(&phone.it.seen.pop().unwrap());
    assert_eq!(seen.added, Some(vec![THERE.to_owned()]));
    assert!(matches!(&seen.relays[..], [it] if it.up && it.talks && it.place.as_ref().is_some_and(|it| it.city == "Oslo")), "{:?}", seen.relays);
    assert_eq!(phone.it.kept["net_relays"], format!(r#"["{THERE}"]"#));
    phone.turn(|core| relays_shown(core, Shown::InUse));
    assert_eq!(phone.told(), [Told::Measure(vec![HOME.into()])]);
    phone.turn(|core| relay_remove(core, THERE));
    assert_eq!(shown::<RelaysNow>(&phone.it.seen.pop().unwrap()).added, Some(vec![]));
}

fn keeper(n: u8) -> RelayOfCircle {
    let name = someone(n).1;
    let address = Hosted { relay: name.clone(), node: None, via: Some(HOME.into()) }.to_string();
    RelayOfCircle { address, name, host: someone(n + 50).1, direct: hex(&sha256(&[n])) }
}

/// In a circle that these keep relays for, with nobody of Uplink's answering for half a minute.
fn cut_off(keepers: &[u8]) -> Phone {
    let mut phone = Phone::at_home(1, HOME);
    let circle = RelaysOfCircle { circle: "c1".into(), name: "Book club".into(), relays: keepers.iter().map(|it| keeper(*it)).collect() };
    phone.circles.circles = vec![circle];
    phone.turn(|core| {
        relays_begin(core, false);
        fallback_begin(core);
    });
    let (link, line, _) = phone.dialled(None);
    phone.turn(|core| link_failed(core, link, line, "nobody"));
    for _ in 0..4 {
        assert!(!phone.told.iter().any(|it| matches!(it, Told::AskCircle(_))));
        phone.wait(10 * SECOND);
        assert_eq!(measured(&mut phone, None), 20);
    }
    phone
}

fn on(phone: &Phone) -> Option<crate::net::fallback::OnCircle> {
    let Some(FallbackNow { on }) = fallback(&phone.it.core, true) else { panic!() };
    on
}

#[test]
fn a_circles_relays_carry_the_app_until_uplinks_are_back() {
    let mut phone = cut_off(&[2, 3]);
    assert!(uses(&phone).is_empty() && phone.told.contains(&Told::AskCircle("Book club".into())));
    phone.told();
    phone.turn(|core| fallback_said(core, Some(true)));
    let Some(Told::Hop(Some(hop))) = phone.told.iter().find(|it| matches!(it, Told::Hop(_))).cloned() else { panic!("{:?}", phone.told) };
    let (to, via) = if hop.relay == keeper(3).name { (keeper(3), keeper(2)) } else { (keeper(2), keeper(3)) };
    assert_eq!((&hop.url, &hop.relay, &hop.target, &hop.via), (&to.address, &to.name, &to.direct, &via.direct));
    assert_eq!(uses(&phone), [(&*to.address, RelayUse::OverHop, "Book club")]);
    let now = on(&phone).unwrap();
    assert_eq!((&now.to, &now.via, &*now.from, &*now.circle), (&to.address, &via.address, HOME, "c1"));
    assert!(circle_hop_holds(hop.clone(), phone.circles.clone()));
    let without = CirclesReach { circles: vec![], ..phone.circles.clone() };
    assert!(!circle_hop_holds(hop.clone(), without) && !circle_hop_holds(hop, CirclesReach { direct: false, ..phone.circles.clone() }));
    // It stays as long as that relay is up and none of Uplink's answers.
    phone.is_let_in(Some(1), 0);
    phone.told();
    phone.wait(20 * SECOND);
    measured(&mut phone, None);
    assert!(uses(&phone).is_empty() && on(&phone).is_some());
    phone.wait(10 * SECOND);
    measured(&mut phone, Some(20));
    assert_eq!(uses(&phone), [(HOME, RelayUse::Back, "")]);
    assert!(on(&phone).is_none() && phone.told.contains(&Told::Hop(None)) && phone.it.kept["net_circle_fallback"].is_empty());
}

#[test]
fn an_app_that_starts_anew_does_not_stay_on_a_circles_relay_that_it_reached_by_a_hop() {
    let mut phone = cut_off(&[2, 3]);
    phone.turn(|core| fallback_said(core, Some(true)));
    let to = on(&phone).unwrap().to;
    phone.again(&to);
    phone.turn(|core| {
        relays_begin(core, false);
        fallback_begin(core);
    });
    assert_eq!(on(&phone).unwrap().to, to);
    phone.told();
    phone.wait(10 * SECOND);
    measured(&mut phone, None);
    assert_eq!(uses(&phone), [(HOME, RelayUse::Back, "")]);
}

#[test]
fn a_circles_only_relay_is_reached_straight_where_the_person_says_so() {
    let mut phone = cut_off(&[2]);
    assert!(phone.told.contains(&Told::AskCircle("Book club".into())));
    phone.turn(|core| fallback_said(core, Some(false)));
    phone.wait(MINUTE);
    phone.told.retain(|it| !matches!(it, Told::AskCircle(_)));
    measured(&mut phone, None);
    assert!(uses(&phone).is_empty() && !phone.told.iter().any(|it| matches!(it, Told::AskCircle(_))));

    let mut phone = cut_off(&[2]);
    phone.told();
    phone.turn(|core| fallback_said(core, Some(true)));
    let straight = format!("ghost-relay://{}?n={}", keeper(2).name, keeper(2).direct);
    assert_eq!(uses(&phone), [(&*straight, RelayUse::Straight, "Book club")]);
    // It is there in the next run too, and leaves as soon as the grant is withdrawn.
    phone.again(&straight);
    phone.turn(|core| {
        relays_begin(core, false);
        fallback_begin(core);
    });
    assert_eq!(on(&phone).unwrap().to, straight);
    phone.is_let_in(Some(1), 0);
    phone.circles.circles[0].relays.clear();
    phone.told();
    phone.wait(10 * SECOND);
    assert_eq!(uses(&phone), [(HOME, RelayUse::Back, "")]);
}

#[test]
fn it_is_never_gone_to_a_circles_relays_in_a_call_or_after_the_grant_went() {
    let mut phone = cut_off(&[2]);
    for calls in [may(true, true), None] {
        phone.told();
        phone.may = calls;
        phone.turn(|core| fallback_said(core, Some(true)));
        assert!(uses(&phone).is_empty());
        phone.may = may(true, false);
        phone.wait(10 * SECOND);
        measured(&mut phone, None);
        assert_eq!(asks(&phone), 1);
    }
    phone.circles.circles[0].relays[0].direct.clear();
    phone.turn(|core| fallback_said(core, Some(true)));
    assert!(uses(&phone).is_empty() && on(&phone).is_none());
    // Nor from a relay of the person's own, nor where no circle has one.
    let mut phone = Phone::at_home(1, HERE);
    phone.turn(fallback_begin);
    phone.wait(HOUR);
    assert!(!phone.told.contains(&Told::Circles) && phone.it.core.net.fallback.wake().is_none());
}

#[test]
fn where_no_circle_has_a_relay_only_the_one_in_use_is_asked() {
    let mut phone = Phone::at_home(1, HOME);
    let looks = |phone: &mut Phone, times| -> Vec<usize> {
        let look = |phone: &mut Phone| {
            phone.wait(10 * SECOND);
            measured(phone, None)
        };
        (0..times).map(|_| look(phone)).collect()
    };
    phone.turn(|core| {
        relays_begin(core, false);
        fallback_begin(core);
    });
    assert_eq!(looks(&mut phone, 12), [0; 12]);
    phone.turn(|core| relays_shown(core, Shown::InUse));
    measured(&mut phone, None);
    assert!(looks(&mut phone, 60).iter().all(|it| *it == 1) && on(&phone).is_none());
    // One is given to a circle: they are away for half a minute from when all of them were asked first.
    let circle = RelaysOfCircle { circle: "c1".into(), name: "Book club".into(), relays: vec![keeper(2)] };
    phone.circles.circles = vec![circle];
    phone.told();
    assert_eq!((looks(&mut phone, 3), asks(&phone)), (vec![20; 3], 0));
    assert_eq!((looks(&mut phone, 1), asks(&phone)), (vec![20], 1));
}

fn asks(phone: &Phone) -> usize {
    phone.told.iter().filter(|it| matches!(it, Told::AskCircle(_))).count()
}

#[test]
fn a_no_holds_until_uplinks_relays_have_been_back() {
    let mut phone = cut_off(&[2]);
    phone.turn(|core| fallback_said(core, Some(false)));
    phone.told();
    phone.wait(10 * SECOND);
    measured(&mut phone, Some(20));
    for asked in [0, 0, 0, 1] {
        phone.wait(10 * SECOND);
        measured(&mut phone, None);
        assert_eq!(asks(&phone), asked);
    }
}

#[test]
fn a_circle_with_two_relays_is_not_reached_without_a_hop() {
    let mut phone = cut_off(&[2, 3]);
    phone.turn(|core| fallback_said(core, None));
    assert!(uses(&phone).is_empty());
    phone.told();
    phone.circles.direct = false;
    phone.wait(10 * SECOND);
    measured(&mut phone, None);
    // Nor are two that are one device's, which would see both who comes and where they go.
    phone.circles.direct = true;
    phone.circles.circles[0].relays[1].direct = keeper(2).direct;
    phone.wait(10 * SECOND);
    measured(&mut phone, None);
    // Nor is one whose keeper lets nobody straight in.
    phone.circles.circles[0].relays.pop();
    phone.circles.circles[0].relays[0].direct.clear();
    phone.wait(10 * SECOND);
    measured(&mut phone, None);
    assert!(asks(&phone) == 0 && uses(&phone).is_empty());
}

#[test]
fn the_way_back_waits_for_a_call_and_is_tried_again() {
    let mut phone = cut_off(&[2]);
    phone.turn(|core| fallback_said(core, Some(true)));
    phone.is_let_in(None, 0);
    phone.told();
    phone.may = may(true, true);
    phone.wait(10 * SECOND);
    measured(&mut phone, Some(20));
    assert!(uses(&phone).is_empty() && on(&phone).is_some());
    phone.may = may(true, false);
    phone.went = Some(false);
    phone.wait(10 * SECOND);
    measured(&mut phone, Some(20));
    assert!(uses(&phone) == [(HOME, RelayUse::Back, "")] && on(&phone).is_some());
    phone.went = Some(true);
    phone.wait(10 * SECOND);
    // The one it left is still away: another of Uplink's will do.
    phone.told.retain(|it| !matches!(it, Told::Use(..)));
    phone.turn(|core| {
        let all: Vec<_> = OFFICIAL.iter().map(|it| it.hub()).collect();
        let how = |hub: &str| if hub == TORONTO { RelayMeasure::Took } else { RelayMeasure::Silent };
        relays_measured(core, all.iter().map(|hub| RelayMeasured { hub, how: how(hub), ms: 5, mesh: "" }).collect());
    });
    assert!(uses(&phone) == [(TORONTO, RelayUse::Back, "")] && on(&phone).is_none());
}

#[test]
fn a_circles_relay_is_left_again_though_the_app_never_said_that_it_moved_there() {
    let mut phone = cut_off(&[2]);
    phone.went = None;
    phone.turn(|core| fallback_said(core, Some(true)));
    assert!(on(&phone).is_some());
    phone.is_let_in(Some(1), 0);
    phone.told();
    phone.went = Some(true);
    phone.wait(10 * SECOND);
    measured(&mut phone, Some(20));
    assert_eq!(uses(&phone), [(HOME, RelayUse::Back, "")]);
}

#[test]
fn a_relay_chosen_by_hand_ends_the_stay_on_a_circles() {
    let mut phone = cut_off(&[2]);
    phone.turn(|core| fallback_said(core, Some(true)));
    phone.is_let_in(None, 0);
    phone.uses(THERE);
    phone.told();
    phone.wait(MINUTE);
    assert!(on(&phone).is_none() && uses(&phone).is_empty() && phone.it.kept["net_circle_fallback"].is_empty());
}

#[test]
fn a_relay_is_the_one_in_use_by_any_of_its_names() {
    let id = "0f".repeat(16);
    let here = RelayInUse { url: HOME, id: Some(&id), own: Some(HOME), via: None };
    assert_eq!([[HOME], [TORONTO], [THERE]].map(|it| here.is_any(it)), [true, false, false]);
    // Uplink's first has several names, whether or not it says one of them itself.
    let names = ["satellite.im", "gogho.st", "www.gogho.st", "deepspaceshipping.co", "ghost-sms.com"].map(|it| format!("wss://{it}/hub"));
    for (url, own) in names.iter().flat_map(|url| [(url, None), (url, Some(HOME))]) {
        let here = RelayInUse { url, id: None, own, via: None };
        assert!(names.iter().all(|it| here.is(it)) && !here.is(THERE) && !here.is(TORONTO), "{url}");
    }
}

#[test]
fn the_own_room_goes_on_from_there_only_once_what_it_handed_over_is_taken() {
    let (mut phone, mut desk) = (Phone::at_home(1, HERE), Phone::at_home(1, HERE));
    let there = desk.is_let_in(None, 0).1;
    let room = in_own_room(&mut desk, there);
    put(&mut desk, there);
    let body = Map(vec![
        ("a".into(), "@ben".into()),
        ("t".into(), "hi".into()),
        ("i".into(), "c1".into()),
        ("at".into(), NOW.into()),
        ("o".into(), true.into()),
    ]);
    let envelope = Envelope { kind: "mine".into(), body, ..words("e1", NOW) }.write();
    desk.turn(|core| {
        own_send(core, OwnSend { number: 1, key: &[7; 32], envelope: &envelope, relay_only: true, room: Some(OwnHow::Live), room_only: true })
    });
    let copy = put(&mut desk, there).remove(0).split_off(17);

    let me = phone.me.clone();
    phone.turn(|core| {
        net_keys(core, false, vec![NetKey { who: &me, key: Some(&[7; 32]) }]);
        own_begin(core, Some(1), &[7; 32], "phone", None);
    });
    let line = phone.is_let_in(None, 0).1;
    let tag = let_in(&mut phone, line, &room);
    let frame = [&[2], &unhex(&room).unwrap()[..], &unhex(&phone.me).unwrap(), &[1, 4], b"desk", &copy[7..]].concat();
    phone.turn(|core| link_heard(core, 1, line, vec![LinkHeard { words: false, what: &frame }]));
    all_handed(&mut phone, line, &room, tag);
    let goes_on = |phone: &Phone| phone.it.kept.keys().any(|it| it.starts_with("own_room_at|"));
    assert!(!goes_on(&phone) && own_room(&phone.it.core, true).unwrap().handing);
    phone.has_friends(&[2]);
    assert!(goes_on(&phone) && !own_room(&phone.it.core, true).unwrap().handing);
    assert_eq!(phone.chat("@ben").len(), 1);
}
