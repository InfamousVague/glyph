//! Whispers in calls of three, replayed step by step (`vectors/calls_whispers_v1.json`), and each rule by itself.
use super::session::{Do, Session, Way};
use super::tests::Dice;
use super::whispers::{Act, Gate, Kind, Packet, pair, words};
use crate::crypto::{name_of, new_key, public_key, sha256, sign};
use crate::files::{hex, unhex};
use crate::json;
use crate::json::Json;
use crate::text::base64;
use std::collections::HashMap;

const ROOM: &str = "0123456789abcdef0123456789abcdef";

fn row(j: &Json) -> &[Json] {
    j.list().unwrap()
}
fn word(j: &Json) -> &str {
    j.str().unwrap()
}
fn number(j: &Json) -> u32 {
    j.int().unwrap() as u32
}
fn yes(j: &Json) -> bool {
    j.bool().unwrap()
}
fn file() -> Json {
    let file = std::env::var("WHISPERS").unwrap_or(concat!(env!("CARGO_MANIFEST_DIR"), "/vectors/calls_whispers_v1.json").into());
    Json::read(&std::fs::read_to_string(file).unwrap()).unwrap()
}

/// Someone with an account, and the key of one join.
struct Other {
    account: Vec<u8>,
    once: Vec<u8>,
    id: String,
}

impl Other {
    fn new() -> Self {
        let account = new_key();
        Self { once: new_key(), id: name_of(&public_key(&account).unwrap()).unwrap(), account }
    }
    fn card(&self) -> String {
        let key = public_key(&self.once).unwrap();
        let signed = sign(&self.account, &words(ROOM, &key)).unwrap();
        base64::encode(&[public_key(&self.account).unwrap(), key, signed].concat())
    }
}

/// A device in a call with some others, each with a card and a connection.
struct Call {
    it: Session,
    account: Vec<u8>,
    others: Vec<Other>,
    /// The connection to each of them.
    lines: HashMap<String, u32>,
    card: String,
}

impl Call {
    fn new(others: usize, live_mic: bool, now: i64) -> Self {
        let me = Other::new();
        let mut it = Session::new(&me.id, &public_key(&me.account).unwrap(), ROOM, "Me", None);
        (it.whispers.able, it.whispers.live_mic) = (true, live_mic);
        it.enter(false, false, now);
        it.started(now);
        let others: Vec<Other> = (0..others).map(|_| Other::new()).collect();
        it.entered(&others.iter().map(|it| it.id.clone()).collect::<Vec<_>>(), now);
        Self { it, account: me.account, others, lines: HashMap::new(), card: String::new() }
    }
    fn whole(others: usize, now: i64) -> Self {
        let mut call = Self::new(others, false, now);
        call.run();
        for at in 0..others {
            call.shows_card(at, &call.others[at].card(), now);
            call.way(at, Way::Through, now);
        }
        call.run();
        call
    }
    fn shows_card(&mut self, at: usize, card: &str, now: i64) {
        let id = self.others[at].id.clone();
        self.it.heard(&id, &json!({"t": "me", "n": "x", "wh1": card}), now);
    }
    fn way(&mut self, at: usize, way: Way, now: i64) {
        let line = self.lines[&self.others[at].id];
        self.it.way(line, way, now);
    }
    fn hears(&mut self, at: usize, kind: Kind, whisper: u32, seq: u32, pcm: usize, now: i64) {
        let (id, me) = (self.others[at].id.clone(), self.it.me.clone());
        let pair = pair(&me, ROOM, &self.card, &self.others[at].once).unwrap();
        let body = Packet { kind, whisper, seq, pcm: vec![0; pcm] }.seal(&pair, &id, &me).unwrap();
        self.it.heard(&id, &json!({"t": "wh", "to": me.as_str(), "b": body}), now);
    }
    /// What was done: said to one of the others, to everyone, and with the whispers' sound.
    fn run(&mut self) -> (Vec<(usize, Packet)>, Vec<Json>, Vec<Act>) {
        let (mut aside, mut said, mut acts) = (Vec::new(), Vec::new(), Vec::new());
        let mut out = self.it.todo();
        while !out.is_empty() {
            for one in out {
                match one {
                    Do::Whisper(Act::Sign(words)) => self.it.signed(&sign(&self.account, &words).unwrap()),
                    Do::Whisper(act) => acts.push(act),
                    Do::Connect { number, to, .. } => _ = self.lines.insert(to, number),
                    Do::Say(what) if what.get("t") == Some(&"me".into()) => {
                        if let Some(card) = what.get("wh1") {
                            self.card = word(card).into();
                        }
                        said.push(json!(["me", yes(what.get("m").unwrap()), what.get("wh1").is_some()]));
                    }
                    Do::SayTo(to, what) => {
                        let at = self.others.iter().position(|it| it.id == to).unwrap();
                        let pair = pair(&self.it.me, ROOM, &self.card, &self.others[at].once).unwrap();
                        let packet = Packet::open(word(what.get("b").unwrap()), &pair, &self.it.me, &to).unwrap();
                        aside.push((at, packet));
                    }
                    _ => {}
                }
            }
            out = self.it.todo();
        }
        (aside, said, acts)
    }
}

fn act_word(act: &Act) -> String {
    match act {
        Act::Gate(_, to) => format!("gate {}", *to as usize),
        Act::Listen(_) => "listen".into(),
        Act::Hush(_) => "hush".into(),
        Act::Read(_) => "read".into(),
        Act::Play { pcm, .. } => format!("play {}", pcm.len()),
        Act::Sign(_) => "sign".into(),
    }
}

/// All there is, in the order of the recording as far as it is in that.
fn in_order<T>(mut all: Vec<T>, recorded: &[Json], is: impl Fn(&T, &Json) -> bool) -> Vec<T> {
    let mut out: Vec<T> = recorded.iter().filter_map(|one| all.iter().position(|it| is(it, one)).map(|at| all.remove(at))).collect();
    out.append(&mut all);
    out
}

fn replay(steps: &[Json]) {
    const NAMES: [&str; 2] = ["a", "b"];
    let at = |name: &Json| NAMES.iter().position(|one| *one == word(name)).unwrap();
    let mut call = Call::new(2, yes(&row(&row(&steps[0])[1])[1]), 0);
    // This device's presses have numbers of their own in the recording, as have the things its sound was to do.
    let (mut presses, mut acts, mut off) = (Vec::<u32>::new(), Vec::<Act>::new(), false);
    for (nth, step) in steps.iter().enumerate() {
        let [ms, what, said, did, view] = row(step) else { panic!() };
        let (now, what) = (ms.int().unwrap(), row(what));
        let (mut aside, mut told, mut done) = call.run();
        while let Some(at) = call.it.wake().filter(|at| *at <= now) {
            call.it.tick(at);
            let more = call.run();
            aside.extend(more.0);
            told.extend(more.1);
            done.extend(more.2);
        }
        let press = |presses: &[u32], j: &Json| presses.get((number(j) as usize).wrapping_sub(1)).copied().unwrap_or_default();
        match word(&what[0]) {
            "card" => {
                let card = if yes(&what[2]) { call.others[at(&what[1])].card() } else { "none".into() };
                call.shows_card(at(&what[1]), &card, now);
            }
            "way" => call.way(at(&what[1]), Way::named(word(&what[2])).unwrap(), now),
            "press" => presses.extend(call.it.press(&call.others[at(&what[1])].id.clone(), now)),
            "toggle" => {
                let had = call.it.whispers.stand().to.is_some();
                call.it.toggle(&call.others[at(&what[1])].id.clone(), now);
                presses.extend(call.it.whispers.pressed().filter(|_| !had));
            }
            "hold" => call.it.hold(press(&presses, &what[1]), now),
            "release" => call.it.release(press(&presses, &what[1]), now),
            "cancel" => call.it.cancel(press(&presses, &what[1]), now),
            "to room" => call.it.back_to_room(now),
            "interrupt" => call.it.interrupt(now),
            "away" => call.it.put_away(yes(&what[1]), now),
            "mute" => call.it.mute(yes(&what[1]), true, now),
            "deafen" => call.it.deafen(yes(&what[1]), now),
            "unheard" => call.it.unheard(row(&what[1]).iter().map(|name| call.others[at(name)].id.clone()).collect(), now),
            "whisper" => {
                let kind = Kind::ALL[number(&what[2]) as usize];
                let ours = matches!(kind, Kind::Ready | Kind::Ack | Kind::Reject);
                let whisper = if ours { press(&presses, &what[3]) } else { number(&what[3]) };
                call.hears(at(&what[1]), kind, whisper, number(&what[4]), number(&what[5]) as usize, now);
            }
            "did" => {
                let to = what[2].int().unwrap();
                match acts[number(&what[1]) as usize - 1] {
                    Act::Read(number) => call.it.mic_read(number, (to >= 0).then(|| vec![0; to as usize]), now),
                    Act::Play { whisper, seq, .. } => call.it.played(whisper, seq, to > 0, now),
                    Act::Gate(number, _) | Act::Listen(number) | Act::Hush(number) => call.it.did(number, to > 0, now),
                    Act::Sign(_) => unreachable!(),
                }
            }
            "leave" => call.it.leave(false, now),
            "enter" | "wait" => {}
            other => panic!("{other}"),
        }
        let more = call.run();
        aside.extend(more.0);
        told.extend(more.1);
        done.extend(more.2);
        let left = word(&what[0]) == "leave";
        // The app opened the gate for the next call only once the player had closed: whoever has the sound sees to that.
        done.pop_if(|act| left && matches!(act, Act::Gate(_, Gate::Room)));
        if word(&what[0]) == "wait" {
            // Two times that are up at one moment have no order.
            done = in_order(done, row(did), |act, one| *one == act_word(act).into());
            aside = in_order(aside, row(said), |(to, it), one| row(one)[..2] == [NAMES[*to].into(), (it.kind as i64).into()]);
        }
        let mut words: Vec<Json> = done.iter().map(|act| act_word(act).into()).collect();
        if call.it.mic_off != off {
            off = !off;
            words.push(format!("muted {off}").into());
        }
        acts.extend(done);
        assert_eq!(Json::List(words), *did, "step {nth}: {step}");
        // To one and to all have no order between them.
        let ours = |it: &Packet| !matches!(it.kind, Kind::Ready | Kind::Ack | Kind::Reject);
        let whispers = aside.iter().map(|(to, it)| {
            let whisper = if ours(it) { presses.iter().position(|one| *one == it.whisper).unwrap() as u32 + 1 } else { it.whisper };
            json!([NAMES[*to], it.kind as i64, i64::from(whisper), i64::from(it.seq), it.pcm.len() as i64])
        });
        let is_me = |one: &&Json| row(one)[0] == "me".into();
        let (all, one): (Vec<_>, Vec<_>) = row(said).iter().partition(is_me);
        assert_eq!(whispers.collect::<Vec<_>>(), one.into_iter().cloned().collect::<Vec<_>>(), "step {nth}: {step}");
        assert_eq!(told, all.into_iter().cloned().collect::<Vec<_>>(), "step {nth}: {step}");
        if left {
            break;
        }
        let name = |id: Option<&str>| id.map_or(Json::Null, |id| NAMES[call.others.iter().position(|it| it.id == id).unwrap()].into());
        let is = call.it.whispers.stand();
        let now = Json::List(vec![
            name(is.to),
            is.talking.into(),
            is.hands_free.into(),
            is.failed.into(),
            name(is.from),
            is.blocked.into(),
            is.interrupted.into(),
            is.returned.into(),
        ]);
        assert_eq!(now, *view, "step {nth}: {step}");
    }
}

#[test]
fn whispers_go_as_ever() {
    for (at, call) in row(file().get("calls").unwrap()).iter().enumerate() {
        println!("call {at}");
        replay(row(call));
    }
}

#[test]
fn the_apps_cards_and_packets_open_here() {
    let file = file();
    let it = file.get("sealed").unwrap();
    let text = |key| word(it.get(key).unwrap());
    let own = unhex(text("own")).unwrap();
    let with = pair(text("from"), text("room"), text("card"), &own).unwrap();
    for one in row(it.get("packets").unwrap()) {
        let [body, is] = row(one) else { panic!() };
        let opened = Packet::open(word(body), &with, text("from"), text("me"));
        let opened = opened.map(|it| json!([it.kind as i64, i64::from(it.whisper), i64::from(it.seq), hex(&sha256(&it.pcm))]));
        assert_eq!(opened.unwrap_or(Json::Null), *is);
    }
    // A card is good for whose it is and in its call, and a packet for whom it was sealed.
    assert_eq!(pair(text("me"), text("room"), text("card"), &own), None);
    assert_eq!(pair(text("from"), "another room", text("card"), &own), None);
    let body = word(&row(&row(it.get("packets").unwrap())[0])[0]);
    assert_eq!(Packet::open(body, &with, text("me"), text("from")), None);
}

// Each rule by itself.

impl Call {
    fn id(&self, at: usize) -> String {
        self.others[at].id.clone()
    }
    /// Does what is to be done, all of it well, and says what that was.
    fn well(&mut self, now: i64) -> (Vec<(usize, Packet)>, Vec<String>) {
        let (mut aside, mut did) = (Vec::new(), Vec::new());
        loop {
            let (more, _, acts) = self.run();
            aside.extend(more);
            if acts.is_empty() {
                return (aside, did);
            }
            for act in acts {
                did.push(act_word(&act));
                match act {
                    Act::Gate(number, _) | Act::Listen(number) | Act::Hush(number) => self.it.did(number, true, now),
                    Act::Play { whisper, seq, .. } => self.it.played(whisper, seq, true, now),
                    _ => {}
                }
            }
        }
    }
    /// The next piece of what the microphone hears.
    fn talks(&mut self, now: i64) -> (Vec<(usize, Packet)>, Vec<String>) {
        self.it.tick(now);
        for act in self.run().2 {
            if let Act::Read(number) = act {
                self.it.mic_read(number, Some(vec![1; 320]), now);
            }
        }
        self.well(now)
    }
    /// This device whispers to someone, who hears it, and the first words are to come.
    fn whispers_to(&mut self, at: usize, now: i64) -> u32 {
        let number = self.it.press(&self.id(at), now).unwrap();
        self.it.hold(number, now);
        self.well(now);
        self.hears(at, Kind::Ready, number, 0, 0, now);
        self.well(now);
        number
    }
}
fn kinds(all: &[(usize, Packet)]) -> Vec<(usize, Kind)> {
    all.iter().map(|(at, it)| (*at, it.kind)).collect()
}

#[test]
fn the_room_hears_nothing_from_before_a_whisper_until_after_it() {
    let mut call = Call::whole(2, 0);
    let number = call.it.press(&call.id(0), 10).unwrap();
    assert!(call.it.mic_off && call.it.is_mic_off() && call.it.whispers.stand().blocked);
    assert_eq!(call.well(10), (vec![], vec!["gate 1".into()]));
    call.it.hold(number, 200);
    let (aside, _) = call.well(200);
    assert_eq!(kinds(&aside), [(0, Kind::Request)]);
    call.hears(0, Kind::Ready, number, 0, 0, 210);
    assert_eq!(call.well(210).1, ["gate 2"]);
    // What the microphone still had was said to the room before.
    assert_eq!((call.talks(250), call.it.whispers.stand().talking), ((vec![], vec![]), true));
    assert_eq!(kinds(&call.talks(290).0), [(0, Kind::Audio)]);
    call.it.release(number, 300);
    let (aside, did) = call.well(300);
    assert_eq!((kinds(&aside), did), (vec![(0, Kind::End)], vec!["gate 1".into()]));
    call.it.tick(549);
    assert!(call.well(549).1.is_empty() && call.it.mic_off);
    call.it.tick(550);
    let [Act::Gate(gate, Gate::Room)] = call.run().2[..] else { panic!() };
    assert!(call.it.mic_off);
    call.it.did(gate, true, 551);
    assert!(!call.it.mic_off && call.it.whispers.stand().returned);
}

#[test]
fn whatever_goes_wrong_leaves_the_microphone_closed_to_the_room() {
    // Nobody answers, the one whispered to goes, their way breaks, or the gate does not open.
    let wrong: [fn(&mut Call, u32); 5] = [
        |call, _| call.it.tick(2_300),
        |call, _| call.it.went(&call.id(0), 300),
        |call, _| call.way(0, Way::Finding, 300),
        |call, number| call.hears(0, Kind::Reject, number, 0, 0, 300),
        |call, number| {
            call.hears(0, Kind::Ready, number, 0, 0, 300);
            call.run();
            call.it.tick(1_300);
        },
    ];
    for (at, wrong) in wrong.iter().enumerate() {
        let mut call = Call::whole(2, 0);
        let number = call.it.press(&call.id(0), 200).unwrap();
        call.it.hold(number, 300);
        call.run();
        wrong(&mut call, number);
        assert!(call.it.whispers.stand().failed && call.it.mic_off, "{at}");
        call.well(2_300);
        call.it.tick(60_000);
        call.well(60_000);
        // Until the person lets go.
        assert!(call.it.mic_off, "{at}");
        call.it.release(number, 60_000);
        call.well(60_000);
        call.it.tick(60_250);
        call.well(60_250);
        assert!(!call.it.mic_off, "{at}");
    }
    // The gate that is to open to the room again says nothing: then it is the person who asks.
    let mut call = Call::whole(1, 0);
    let number = call.whispers_to(0, 0);
    call.it.release(number, 100);
    call.well(100);
    call.it.tick(350);
    call.run();
    call.it.tick(1_350);
    assert!(call.it.whispers.stand().interrupted && call.it.mic_off);
    assert_eq!(call.it.press(&call.id(0), 1_400), None);
    call.it.back_to_room(1_500);
    call.it.tick(1_750);
    call.well(1_750);
    assert!(!call.it.mic_off);
}

#[test]
fn a_second_finger_or_another_app_ends_a_whisper_and_does_not_open_the_room() {
    let wrong: [fn(&mut Call, u32); 3] =
        [|call, _| _ = call.it.press(&call.id(1), 100), |call, number| call.it.cancel(number, 100), |call, _| call.it.put_away(true, 100)];
    for wrong in wrong {
        let mut call = Call::whole(2, 0);
        let number = call.whispers_to(0, 0);
        wrong(&mut call, number);
        assert_eq!(kinds(&call.well(100).0), [(0, Kind::End)]);
        call.it.release(number, 200);
        call.it.tick(5_000);
        call.well(5_000);
        assert!(call.it.mic_off && call.it.whispers.stand().interrupted);
    }
}

#[test]
fn a_whisper_nobody_says_they_hear_is_over_in_two_seconds() {
    let mut call = Call::whole(1, 0);
    let number = call.whispers_to(0, 0);
    let mut heard = 0;
    for turn in 1..=100 {
        let (aside, _) = call.talks(turn * 40);
        heard = aside.last().map_or(heard, |it| it.1.seq);
        if turn == 50 {
            // More than was said was not heard by anyone.
            call.hears(0, Kind::Ack, number, 0, 0, 2_000);
            call.hears(0, Kind::Ack, number, heard + 1, 0, 2_000);
            assert!(call.it.whispers.stand().failed);
        }
    }
    let mut call = Call::whole(1, 0);
    let number = call.whispers_to(0, 0);
    for turn in 1..=100 {
        let (aside, _) = call.talks(turn * 40);
        if let Some((_, it)) = aside.last().filter(|(_, it)| it.seq % 5 == 1) {
            call.hears(0, Kind::Ack, number, it.seq, 0, turn * 40);
        }
    }
    assert!(call.it.whispers.stand().talking);
}

#[test]
fn a_whisper_is_heard_once_and_the_room_hears_none_of_it() {
    let mut call = Call::whole(2, 0);
    call.hears(0, Kind::Request, 1, 0, 0, 0);
    let (aside, did) = call.well(0);
    assert_eq!((kinds(&aside), did), (vec![(0, Kind::Ready)], vec!["gate 1".into(), "listen".into()]));
    assert!(call.it.mic_off && call.it.whispers.stand().from == Some(&call.id(0)));
    call.hears(0, Kind::Audio, 1, 1, 640, 10);
    let (aside, did) = call.well(10);
    assert_eq!((kinds(&aside), did), (vec![(0, Kind::Ack)], vec!["play 640".into()]));
    // The same piece again, one of another whisper, or of someone else is not.
    call.hears(0, Kind::Audio, 1, 1, 640, 11);
    call.hears(0, Kind::Audio, 2, 2, 640, 11);
    call.hears(1, Kind::Audio, 1, 2, 640, 11);
    call.hears(1, Kind::End, 1, 2, 0, 11);
    assert_eq!(call.well(11), (vec![], vec![]));
    // Someone else has to wait, and until the room is open again nobody but the last may be whispered to.
    call.hears(1, Kind::Request, 1, 0, 0, 12);
    assert_eq!(kinds(&call.well(12).0), [(1, Kind::Reject)]);
    call.hears(0, Kind::End, 1, 1, 0, 20);
    call.well(20);
    call.it.press(&call.id(1), 21);
    assert!(call.it.whispers.stand().failed);
}

#[test]
fn an_old_request_is_none_whatever_became_of_the_card() {
    let mut call = Call::whole(1, 0);
    let card = call.others[0].card();
    call.shows_card(0, &card, 0);
    call.hears(0, Kind::Request, 5, 0, 0, 0);
    assert_eq!(kinds(&call.well(0).0), [(0, Kind::Ready)]);
    call.hears(0, Kind::End, 5, 0, 0, 1);
    call.well(1);
    call.it.tick(300);
    call.well(300);
    for number in [5, 4] {
        call.shows_card(0, "none", 400);
        call.shows_card(0, &card, 400);
        call.hears(0, Kind::Request, number, 0, 0, 400);
        assert_eq!(call.well(400).0, []);
    }
    call.hears(0, Kind::Request, 6, 0, 0, 400);
    assert_eq!(kinds(&call.well(400).0), [(0, Kind::Ready)]);
}

#[test]
fn who_is_silenced_here_does_not_whisper_and_no_whisper_goes_into_a_shared_screen() {
    let id = |call: &Call| call.id(0);
    let shut: [&dyn Fn(&mut Call); 4] =
        [&|call| call.it.unheard([id(call)].into(), 0), &|call| call.it.deafen(true, 0), &|call| call.it.sharing(true, true), &|call| {
            assert!(call.it.share(true))
        }];
    for shut in shut {
        let mut call = Call::whole(1, 0);
        shut(&mut call);
        call.hears(0, Kind::Request, 1, 0, 0, 0);
        assert_eq!(kinds(&call.well(0).0), [(0, Kind::Reject)]);
    }
    // One that is on ends.
    let mut call = Call::whole(1, 0);
    call.hears(0, Kind::Request, 1, 0, 0, 0);
    call.well(0);
    call.it.unheard([id(&call)].into(), 1);
    assert_eq!(call.well(1).1, ["hush"]);
}

#[test]
fn whoever_is_muted_whispers_to_nobody() {
    let shut: [fn(&mut Call); 3] = [|call| call.it.mute(true, true, 0), |call| call.it.lock(true, false, 0), |call| call.it.lose(0)];
    for shut in shut {
        let mut call = Call::whole(1, 0);
        shut(&mut call);
        let number = call.it.press(&call.id(0), 1).unwrap();
        call.it.hold(number, 200);
        assert!(call.it.whispers.stand().failed);
        assert_eq!(call.well(200).0, []);
    }
}

#[test]
fn a_call_that_is_left_ends_its_whispers_and_leaves_the_gate_open_for_the_next() {
    let mut call = Call::whole(1, 0);
    call.whispers_to(0, 0);
    call.it.leave(false, 10);
    let out = call.it.todo();
    let said = out.iter().position(|one| matches!(one, Do::SayTo(..))).unwrap();
    let at = |what: Do| out.iter().position(|one| *one == what).unwrap();
    let open = out.iter().position(|one| matches!(one, Do::Whisper(Act::Gate(_, Gate::Room)))).unwrap();
    assert!(said < at(Do::Exit) && at(Do::Media(false)) < open);
    assert_eq!(call.it.wake(), None);
}

#[test]
fn a_device_that_can_whisper_to_nobody_shows_no_card() {
    let mut call = Call::whole(1, 0);
    assert!(!call.card.is_empty());
    // A signature that is none is not shown to anyone.
    call.it.signed(&[]);
    assert_eq!(call.run().1, []);
    let me = Other::new();
    let mut it = Session::new(&me.id, &public_key(&me.account).unwrap(), ROOM, "Me", None);
    it.enter(false, false, 0);
    it.started(0);
    it.entered(&[], 0);
    assert!(!it.todo().iter().any(|one| matches!(one, Do::Whisper(_))));
}

#[test]
fn no_card_or_packet_breaks_a_whisper() {
    let mut dice = Dice(9);
    let mut call = Call::whole(2, 0);
    let whole = [call.others[0].card(), call.others[1].card()];
    let mut now = 0;
    for turn in 0..3_000 {
        now += dice.below(120) as i64;
        let at = dice.below(2);
        match dice.below(12) {
            0 => {
                // A letter of a card is another.
                let mut card = whole[at].clone().into_bytes();
                card[dice.below(176)] = b'A';
                call.shows_card(at, std::str::from_utf8(&card).unwrap(), now);
                call.shows_card(at, &whole[at], now);
            }
            1 => {
                let body = dice.one(&["", "AAAA", "%%%", &"A".repeat(9_000), &whole[0]]).to_owned();
                call.it.heard(&call.id(at), &json!({"t": "wh", "to": call.it.me.as_str(), "b": body}), now);
            }
            2 => _ = call.it.press(&call.id(at), now),
            3 => call.it.back_to_room(now),
            4 => call.it.hold(call.it.whispers.pressed().unwrap_or_default(), now),
            5 => call.it.did(dice.below(turn + 1) as u32, dice.below(2) == 0, now),
            6 => call.it.mic_read(dice.below(turn + 1) as u32, dice.one(&[None, Some(vec![]), Some(vec![0; 320]), Some(vec![0; 90_000])]), now),
            _ => {
                let (kind, whisper) = (dice.one(Kind::ALL), dice.one(&[0, 1, turn as u32, u32::MAX, call.it.whispers.pressed().unwrap_or(7)]));
                call.hears(at, kind, whisper, dice.one(&[0, 1, turn as u32, u32::MAX]), if kind == Kind::Audio { 320 } else { 0 }, now);
            }
        }
        while let Some(at) = call.it.wake().filter(|at| *at <= now) {
            call.it.tick(at);
        }
        let (aside, did) = call.well(now);
        assert!(aside.len() < 20 && did.len() < 40);
        // Whatever comes, the room hears nothing while anyone whispers.
        let is = call.it.whispers.stand();
        assert!(call.it.mic_off || (is.to.is_none() && is.from.is_none()));
    }
}

#[test]
fn a_whisper_goes_to_one_device_even_with_two_in_one_account() {
    let from = Other::new();
    let to = Other::new();
    let key = pair(&to.id, ROOM, &to.card(), &from.once).unwrap();
    let packet = Packet { kind: Kind::Audio, whisper: 1, seq: 2, pcm: vec![0; 320] };
    let body = packet.seal(&key, &from.id, &to.id).unwrap();
    for other in [Other::new(), Other { once: new_key(), account: to.account.clone(), id: to.id.clone() }] {
        let key = pair(&from.id, ROOM, &from.card(), &other.once).unwrap();
        assert_eq!(Packet::open(&body, &key, &from.id, &other.id), None);
    }
    let key = pair(&from.id, ROOM, &from.card(), &to.once).unwrap();
    assert_eq!(Packet::open(&body, &key, &from.id, &to.id), Some(packet));
    assert_eq!(pair(&to.id, ROOM, &from.card(), &from.once), None);
}
