//! Whole calls the app was in, replayed step by step (`vectors/calls_session_v1.json`), and each rule by itself.
use super::session::{Do, Person, Recording, Session, Sound, Stage, Wait, Way, Why};
use super::tests::Dice;
use crate::json;
use crate::json::Json;
use std::collections::BTreeMap;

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
fn ids<T: FromIterator<String>>(j: &Json) -> T {
    row(j).iter().map(|id| word(id).to_owned()).collect()
}

/// One device of a call, and what of the recording it needs besides.
struct Device {
    it: Session,
    /// It waits for the circle's newest key.
    lacks_key: bool,
    listening: Option<Json>,
    off: bool,
    deaf: bool,
    /// Its microphone runs, or is about to.
    runs: bool,
    /// The connections that work on an answer, and what waits for that.
    busy: BTreeMap<u32, Vec<String>>,
    /// The numbers of connections in the recording, and here: two made at one moment were made in either order.
    ours: BTreeMap<u32, u32>,
}

/// What was done in one step, as the recording has it: said, on each connection, and besides.
#[derive(Debug, Default, PartialEq)]
struct Done {
    said: Vec<Json>,
    lines: BTreeMap<u32, Vec<String>>,
    rest: Vec<String>,
}

impl Device {
    fn run(&mut self, done: &mut Done, now: i64) {
        let mut out = self.it.todo();
        while !out.is_empty() {
            let changed = out.contains(&Do::Changed);
            for one in out {
                let (at, what) = match one {
                    Do::Say(_) if self.lacks_key => {
                        self.it.key_missing();
                        continue;
                    }
                    Do::Say(what) => {
                        done.said.push(what);
                        continue;
                    }
                    Do::Connect { number, to, relay_only } => (number, format!("connect {to} {relay_only}")),
                    Do::Offer(at) => (at, "offer".into()),
                    Do::Answer(at, to) => {
                        self.busy.insert(at, Vec::new());
                        (at, format!("answer {to}"))
                    }
                    Do::Try(at, way) if self.busy.contains_key(&at) => {
                        self.busy.entry(at).or_default().push(format!("try {way}"));
                        continue;
                    }
                    Do::Take(at, words) => (at, format!("take {words}")),
                    Do::Try(at, way) => (at, format!("try {way}")),
                    Do::Close(at) => (at, "close".into()),
                    Do::Media(true) => {
                        self.runs = true;
                        (0, "start".into())
                    }
                    Do::Media(false) if !std::mem::take(&mut self.runs) => continue,
                    Do::Media(false) => (0, "stop".into()),
                    Do::Enter => (0, "enter".into()),
                    Do::Exit => (0, "exit".into()),
                    Do::Camera(on) => (0, format!("camera {on}")),
                    Do::Play(sound) => (0, format!("sound {}", sound_name(sound))),
                    Do::Heard(from, what) => (0, format!("hears {from} {}", word(what.get("t").unwrap()))),
                    Do::Over(why) => (0, format!("over {why:?}")),
                    Do::StopSharing => {
                        self.it.sharing(false, false);
                        continue;
                    }
                    Do::Muted(_) | Do::Deafened(_) | Do::Changed => continue,
                    Do::SayTo(..) | Do::Whisper(_) => panic!("nobody whispers here"),
                };
                if at == 0 {
                    done.rest.push(what);
                } else {
                    done.lines.entry(at).or_default().push(what);
                }
            }
            // As the app does with every change of the call.
            if let Some(those) = self.listening.as_ref().filter(|_| changed) {
                self.it.listen_only(Some(ids(those)), now);
            }
            out = self.it.todo();
        }
    }
}

fn sound_name(sound: Sound) -> String {
    let name = format!("{sound:?}");
    if name == "Moved" { "userMoved".into() } else { name[..1].to_lowercase() + &name[1..] }
}

fn person(it: &Person, silent: bool) -> Json {
    let says = &it.says;
    let way = match it.way() {
        Some(Way::Through) => true.into(),
        Some(Way::Finding) => false.into(),
        _ => Json::Null,
    };
    let all = |all: &[String]| Json::List(all.iter().map(|one| one.as_str().into()).collect());
    let text = |text: Option<&String>| text.map_or(Json::Null, |text| text.as_str().into());
    let made = says.recording.as_ref();
    Json::List(vec![
        it.id.as_str().into(),
        says.name.as_str().into(),
        says.muted.into(),
        way,
        silent.into(),
        text(made.map(|it| &it.id)),
        made.is_some_and(|it| it.video).into(),
        text(made.and_then(|it| it.destination.as_ref())),
        all(&says.agreed),
        all(&says.declined),
        all(&says.pictured),
        all(&says.shared),
    ])
}

fn replay(call: &Json) {
    let steps = row(call);
    let mut packets: Vec<Json> = Vec::new();
    let mut devices: Vec<Device> = Vec::new();
    for (at, step) in steps.iter().enumerate() {
        let step_ = row(step);
        let (ms, device, what) = (step_[0].int().unwrap(), number(&step_[1]) as usize, row(&step_[2]));
        let now = 1_000_000 + ms;
        if word(&what[0]) == "new" {
            let [_, id, user, relay, direct, listening, ..] = what else { panic!() };
            // Its join has the mark it had.
            let said = steps[at..].iter().filter(|step| number(&row(step)[1]) as usize == device).filter_map(|step| row(step).get(3));
            let moved = said.flat_map(row).find(|one| one.get("t").and_then(Json::str).is_some_and(|it| it == "moved" || it == "offer"));
            let mark = moved.map_or("00".repeat(8), |one| word(one.get("j").unwrap()).to_owned());
            crate::crypto::tests::fix(&crate::files::unhex(&mark).unwrap());
            let mut it = Session::new(word(id), &[], "room", &word(id).to_uppercase(), user.str());
            it.relay = yes(relay);
            it.direct = (!direct.is_null()).then(|| ids(direct));
            let listening = (!listening.is_null()).then(|| listening.clone());
            if let Some(those) = &listening {
                it.listen_only(Some(ids(those)), now);
            }
            devices.push(Device {
                it,
                lacks_key: false,
                listening,
                off: false,
                deaf: false,
                runs: false,
                busy: BTreeMap::new(),
                ours: BTreeMap::new(),
            });
        }
        let it = &mut devices[device];
        let mut done = Done::default();
        while let Some(at) = it.it.wake().filter(|at| *at <= now) {
            it.it.tick(at);
            it.run(&mut done, at);
        }
        let ours = |line: &Json| it.ours.get(&number(line)).copied().unwrap_or_default();
        let session = &mut it.it;
        match word(&what[0]) {
            "new" => session.enter(yes(&what[6]), yes(&what[7]), now),
            "started" => session.started(now),
            "entered" => session.entered(&ids::<Vec<_>>(&what[1]), now),
            "came" => session.came(word(&what[1]), now),
            "went" => session.went(word(&what[1]), now),
            "lose" => session.lose(now),
            "back" => session.back(&ids::<Vec<_>>(&what[1]), now),
            "replaced" => session.replaced(now),
            "put out" => session.put_out(now),
            "leave" => session.leave(yes(&what[1]), now),
            "heard" => session.heard(word(&what[1]), &packets[number(&what[2]) as usize], now),
            "odd" => {
                packets.push(what[2].clone());
                session.heard(word(&what[1]), &what[2], now);
            }
            "sealed" => session.key_missing(),
            "key wanted" => it.lacks_key = true,
            "key" => {
                it.lacks_key = false;
                session.key_came(now);
            }
            "described" => {
                session.described(ours(&what[1]), word(&what[2]));
                if let Some(waited) = it.busy.remove(&ours(&what[1])).filter(|all| !all.is_empty()) {
                    done.lines.insert(ours(&what[1]), waited);
                }
            }
            "found" => session.found(ours(&what[1]), json!({"candidate": format!("c{}", number(&what[1]))})),
            "way" => session.way(ours(&what[1]), Way::named(word(&what[2])).unwrap(), now),
            "mute" => session.mute(yes(&what[1]), yes(&what[2]), now),
            "deafen" => session.deafen(yes(&what[1]), now),
            "camera" => session.camera(yes(&what[1])),
            "screen" => {
                let on = yes(&what[1]);
                if !on || session.share(yes(&what[2])) {
                    session.sharing(on, yes(&what[2]));
                }
            }
            "hand" => session.raise_hand(yes(&what[1])),
            "record" => {
                let made = |id: &str| Recording { id: id.into(), video: yes(&what[2]), destination: Some(word(&what[3]).into()) };
                session.record(what[1].str().map(made));
            }
            "answer" => session.answer_recording(word(&what[1]), yes(&what[2])),
            "captions" => session.want_captions(yes(&what[1])),
            "caption" => session.caption(word(&what[1]), yes(&what[2])),
            "lock" => session.lock(yes(&what[1]), yes(&what[2]), now),
            "listening" => {
                it.listening = Some(what[1].clone());
                session.listen_only(Some(ids(&what[1])), now);
            }
            "refuse" => session.refuse(ids(&what[1]), now),
            "relay" => session.relay = yes(&what[1]),
            "wait" | "look" => {}
            other => panic!("{other}"),
        }
        it.run(&mut done, now);
        if word(&what[0]) == "look" {
            assert_eq!(done, Done::default(), "{step}");
            let people: Vec<Json> = it.it.people.iter().map(|one| person(one, it.it.is_silent(&one.id))).collect();
            assert_eq!(Json::List(people), step_[3], "{step}");
            continue;
        }
        let (off, deaf) = (it.it.is_mic_off() && it.it.stage != Stage::Before, it.it.deafened);
        if off != it.off {
            it.off = off;
            done.rest.push(format!("muted {off}"));
        }
        if deaf != it.deaf {
            it.deaf = deaf;
            done.rest.push(format!("deafened {deaf}"));
        }
        packets.extend(row(&step_[3]).iter().cloned());
        let mut lines = BTreeMap::new();
        for line in row(&step_[4]) {
            let all: Vec<String> = ids(&Json::List(row(line)[1..].to_vec()));
            let made = done.lines.iter().find(|(at, ours)| !lines.contains_key(*at) && all[0].starts_with("connect") && ours[0] == all[0]);
            if let Some((at, _)) = made {
                it.ours.insert(number(&row(line)[0]), *at);
            }
            lines.insert(it.ours.get(&number(&row(line)[0])).copied().unwrap_or_default(), all);
        }
        let mut expected = Done { said: row(&step_[3]).to_vec(), lines, rest: ids(&step_[5]) };
        // The original recording only left an acknowledged room. A pending
        // join also registers the room for reconnect, so a timeout now has
        // exactly one more mandatory action. Keep the Dart trace unchanged.
        if expected.rest.iter().any(|action| action == "over Unanswered") {
            expected.rest.push("exit".into());
        }
        // Sounds and the rest have no order that anyone could tell.
        expected.rest.sort();
        done.rest.sort();
        assert_eq!(done, expected, "step {at}: {}", step_[2]);
    }
}

#[test]
fn whole_calls_go_as_ever() {
    // `CALLS` names a longer recording, which is not kept here.
    let file = std::env::var("CALLS").unwrap_or(concat!(env!("CARGO_MANIFEST_DIR"), "/vectors/calls_session_v1.json").into());
    let calls = Json::read(&std::fs::read_to_string(file).unwrap()).unwrap();
    for (at, call) in row(&calls).iter().enumerate() {
        println!("call {at}");
        replay(call);
    }
}

// Each rule by itself.

/// Everyone's devices, with a relay that hands on what is said and connections that are through once each side has the
/// other's words.
struct Meeting {
    all: Vec<Session>,
    /// Who is in the room, and what is on its way to whom, from whom.
    there: Vec<bool>,
    way: std::collections::VecDeque<(usize, String, Json)>,
    /// Which connections each has, with what it was answered or offered with.
    lines: Vec<BTreeMap<u32, Option<String>>>,
    now: i64,
    lose: fn(&Json) -> bool,
}

impl Meeting {
    fn of(ids: &[&str]) -> Self {
        let mut it = Self { all: vec![], there: vec![], way: Default::default(), lines: vec![], now: 0, lose: |_| false };
        for id in ids {
            it.comes(id);
        }
        it
    }
    fn comes(&mut self, id: &str) -> usize {
        self.all.push(Session::new(id, &[], "room", id, None));
        self.there.push(false);
        self.lines.push(BTreeMap::new());
        let at = self.all.len() - 1;
        self.all[at].enter(false, false, self.now);
        self.run();
        at
    }
    fn others(&self, at: usize) -> Vec<usize> {
        (0..self.all.len()).filter(|other| *other != at && self.there[*other]).collect()
    }
    fn who(&self, at: usize) -> Vec<String> {
        self.others(at).into_iter().map(|other| self.all[other].me.clone()).filter(|id| *id != self.all[at].me).collect()
    }
    fn enters(&mut self, at: usize) -> Vec<String> {
        let (who, me) = (self.who(at), self.all[at].me.clone());
        for other in self.others(at) {
            self.all[other].came(&me, self.now);
        }
        self.there[at] = true;
        who
    }
    fn goes(&mut self, at: usize) {
        self.there[at] = false;
        let me = self.all[at].me.clone();
        for other in self.others(at) {
            self.all[other].went(&me, self.now);
        }
    }
    fn run(&mut self) {
        loop {
            for at in 0..self.all.len() {
                let mut out = self.all[at].todo();
                while !out.is_empty() {
                    out.into_iter().for_each(|one| self.does(at, one));
                    out = self.all[at].todo();
                }
            }
            let Some((to, from, what)) = self.way.pop_front() else { break };
            if self.there[to] {
                self.all[to].heard(&from, &what, self.now);
            }
        }
    }
    fn does(&mut self, at: usize, one: Do) {
        let name = |at: usize, number: u32| format!("{at} {number}");
        match one {
            Do::Media(true) => self.all[at].started(self.now),
            Do::Enter => {
                let there = self.enters(at);
                self.all[at].entered(&there, self.now);
            }
            Do::Exit => self.goes(at),
            Do::Say(what) if self.there[at] && !(self.lose)(&what) => {
                let me = self.all[at].me.clone();
                self.way.extend(self.others(at).into_iter().map(|to| (to, me.clone(), what.clone())));
            }
            Do::Connect { number, .. } => _ = self.lines[at].insert(number, None),
            Do::Close(number) => _ = self.lines[at].remove(&number),
            Do::Offer(number) => self.all[at].described(number, &name(at, number)),
            Do::Answer(number, words) => {
                self.lines[at].insert(number, Some(words));
                self.all[at].described(number, &name(at, number));
            }
            Do::Take(number, words) => {
                let mut parts = words.split(' ').map(|part| part.parse::<u32>().unwrap());
                let (other, theirs) = (parts.next().unwrap() as usize, parts.next().unwrap());
                if self.lines[other].get(&theirs) == Some(&Some(name(at, number))) {
                    self.all[at].way(number, Way::Through, self.now);
                    self.all[other].way(theirs, Way::Through, self.now);
                }
            }
            _ => {}
        }
    }
    fn wait(&mut self, ms: i64) {
        let until = self.now + ms;
        while let Some(at) = self.all.iter().filter_map(Session::wake).min().filter(|at| *at <= until) {
            self.now = at;
            self.all.iter_mut().for_each(|it| it.tick(at));
            self.run();
        }
        self.now = until;
    }
    fn is_through(&self, a: usize, b: usize) -> bool {
        let to = |a: usize, b: usize| self.all[a].people.iter().any(|it| it.id == self.all[b].me && it.way() == Some(Way::Through));
        to(a, b) && to(b, a)
    }
    fn is_whole(&self) -> bool {
        let there: Vec<usize> = (0..self.all.len()).filter(|at| self.there[*at]).collect();
        there.iter().all(|a| there.iter().all(|b| a >= b || self.is_through(*a, *b)))
    }
    /// The connection between two breaks, as each hears by itself.
    fn breaks(&mut self, a: usize, b: usize) {
        for (a, b) in [(a, b), (b, a)] {
            let other = self.all[b].me.clone();
            let line = self.lines[a].keys().copied().find(|number| self.all[a].line_to(*number) == Some(&other)).unwrap();
            self.all[a].way(line, Way::Failed, self.now);
        }
    }
}

/// The time each offer to someone was made in the next while, and whether it was through the relay alone.
fn offers(it: &mut Session, until: i64) -> Vec<(i64, bool)> {
    let mut all = Vec::new();
    while let Some(at) = it.wake().filter(|at| *at <= until) {
        it.tick(at);
        all.extend(it.todo().iter().filter_map(|one| if let Do::Connect { relay_only, .. } = one { Some((at, *relay_only)) } else { None }));
    }
    all
}
/// In a call with these, whose offers are made and wait for an answer.
fn with(me: &str, others: &[&str]) -> Session {
    let mut it = Session::new(me, &[], "room", me, None);
    it.enter(false, false, 0);
    it.started(0);
    it.entered(&others.iter().map(ToString::to_string).collect::<Vec<_>>(), 0);
    it.todo();
    it
}
fn offer(words: &str, join: &str, again: bool) -> Json {
    let mut out = json!({"t": "offer", "to": "me", "sdp": words, "j": join});
    if let (Json::Map(to), true) = (&mut out, again) {
        to.set("a", 1);
    }
    out
}
fn sounds(it: &mut Session) -> Vec<Sound> {
    it.todo().into_iter().filter_map(|one| if let Do::Play(sound) = one { Some(sound) } else { None }).collect()
}
fn says(name: &str) -> Json {
    json!({"t": "me", "n": name})
}

#[test]
fn everyone_is_connected_to_everyone_and_what_breaks_is_mended() {
    let mut it = Meeting::of(&["bob", "ann", "eve", "cy", "dee"]);
    assert!(it.is_whole());
    it.breaks(0, 1);
    assert!(!it.is_through(0, 1));
    it.wait(6_000);
    assert!(it.is_whole());
    // The relay goes from under one, and everyone else is told that it went.
    it.goes(2);
    it.all[2].lose(it.now);
    it.run();
    assert_eq!(it.all[0].people.len(), 3);
    it.wait(9_000);
    let there = it.enters(2);
    it.all[2].back(&there, it.now);
    it.run();
    assert!(it.is_whole());
}

#[test]
fn an_answer_that_is_lost_is_made_up_for() {
    let mut it = Meeting::of(&["ann", "bob"]);
    it.lose = |what| what.get("t") == Some(&"answer".into());
    it.comes("cy");
    assert!(!it.is_whole());
    it.lose = |_| false;
    it.wait(40_000);
    assert!(it.is_whole());
}

#[test]
fn the_lower_id_mends_first_and_each_time_later_than_the_last() {
    // Nothing was ever heard of what was offered first, so it is given its time before the turns begin.
    let mut it = with("ann", &["bob"]);
    it.relay = true;
    assert_eq!(offers(&mut it, 150_000)[..4], [(20_000, true), (42_000, false), (70_000, true), (110_000, false)]);
    let mut it = with("cy", &["bob"]);
    assert_eq!(offers(&mut it, 100_000)[..2], [(28_000, false), (64_000, false)]);
    // With no connection at all it goes faster. A device that hears of someone from what they say does not offer.
    let mut it = with("ann", &[]);
    it.heard("bob", &says("Bob"), 500);
    assert_eq!(offers(&mut it, 9_000), [(6_000, false)]);
    let mut it = with("cy", &[]);
    it.heard("bob", &says("Bob"), 500);
    assert_eq!(offers(&mut it, 13_000), [(12_000, false)]);
}

#[test]
fn of_two_offers_that_cross_the_higher_ids_stands() {
    let mut low = with("ann", &["me"]);
    low.heard("me", &json!({"t": "offer", "to": "ann", "sdp": "theirs", "j": "x"}), 10);
    let done = low.todo();
    assert!(matches!(&done[..], [Do::Close(1), Do::Connect { number: 2, .. }, Do::Answer(2, words)] if words == "theirs"), "{done:?}");
    // The other keeps to its own, and what comes with theirs waits with it.
    let mut high = with("me", &["ann"]);
    high.heard("ann", &offer("theirs", "x", false), 10);
    high.heard("ann", &json!({"t": "ice", "to": "me", "c": json!({"way": 1})}), 11);
    assert_eq!((high.todo(), high.wake()), (vec![], Some(1_510)));
    high.heard("ann", &json!({"t": "answer", "to": "me", "sdp": "yes"}), 12);
    assert_eq!(high.todo(), [Do::Take(1, "yes".into()), Do::Try(1, json!({"way": 1}))]);
    assert_eq!(high.wake(), Some(2_000));
}

#[test]
fn the_higher_id_gives_way_to_an_app_that_lets_the_lower_ones_stand() {
    let mut it = with("me", &["ann"]);
    it.heard("ann", &offer("theirs", "x", false), 100);
    it.heard("ann", &json!({"t": "ice", "to": "me", "c": json!({"way": 1})}), 101);
    // Said again, it is the later that counts, and no more time is given.
    it.heard("ann", &offer("again", "x", false), 900);
    it.heard("ann", &json!({"t": "ice", "to": "me", "c": json!({"way": 2})}), 901);
    it.tick(1_600);
    let done = it.todo();
    let connect = Do::Connect { number: 2, to: "ann".into(), relay_only: false };
    assert_eq!(done, [Do::Close(1), connect, Do::Answer(2, "again".into()), Do::Try(2, json!({"way": 2}))]);
    // One of ours is no longer answered.
    it.heard("ann", &json!({"t": "answer", "to": "me", "sdp": "late"}), 1_601);
    assert_eq!(it.todo(), []);
}

#[test]
fn no_more_ways_are_held_than_a_connection_has() {
    let mut it = with("me", &["ann"]);
    it.heard("ann", &offer("theirs", "x", false), 0);
    for way in 0..1_000 {
        it.heard("ann", &json!({"t": "ice", "to": "me", "c": json!({"way": way})}), 1);
    }
    it.tick(1_500);
    assert_eq!(it.todo().iter().filter(|one| matches!(one, Do::Try(..))).count(), 64);
    // One from somebody there is no connection to is nothing.
    it.heard("eve", &json!({"t": "ice", "to": "me", "c": json!({"way": 1})}), 1_501);
    assert!(it.todo().is_empty() && it.people.len() == 1);
}

#[test]
fn an_offer_from_another_of_their_devices_takes_the_place_of_the_last() {
    let mut it = with("me", &[]);
    it.heard("ann", &offer("phone", "p", false), 0);
    it.todo();
    // The same device goes on with the connection there is.
    it.heard("ann", &offer("more", "p", false), 1);
    assert_eq!(it.todo(), [Do::Answer(1, "more".into())]);
    it.heard("ann", &offer("desk", "d", false), 2);
    assert!(matches!(&it.todo()[..], [Do::Close(1), Do::Connect { number: 2, .. }, Do::Answer(2, _)]));
    // What the first was still to be answered with is said to nobody.
    it.described(1, "late");
    assert_eq!(it.todo(), []);
}

#[test]
fn of_two_devices_of_one_account_the_later_stays() {
    let mut it = Meeting::of(&["ann", "bob"]);
    it.now = 5;
    let desk = it.comes("ann");
    assert_eq!((it.all[0].stage, it.all[desk].stage), (Stage::Left, Stage::In));
    assert!(it.is_through(1, desk));
    // Come at the same moment, the mark of the join settles it, the same way on both.
    crate::crypto::tests::fix(&[[1; 8], [2; 8]].concat());
    let (mut first, mut second) = (with("ann", &[]), with("ann", &[]));
    let moved = |mark: &str| json!({"t": "moved", "at": 0, "j": mark.repeat(8)});
    first.heard("ann", &moved("02"), 1);
    second.heard("ann", &moved("01"), 1);
    assert_eq!(first.todo().last(), Some(&Do::Over(Why::Moved)));
    assert_eq!((second.todo(), second.stage), (vec![], Stage::In));
    // An answer to the other's offer is not for this one.
    second.heard("bob", &says("Bob"), 2);
    assert_eq!(offers(&mut second, 6_000), [(6_000, false)]);
    second.heard("bob", &json!({"t": "answer", "to": "ann", "sdp": "x", "j": "01".repeat(8)}), 6_001);
    assert_eq!(second.todo(), []);
    second.heard("bob", &json!({"t": "answer", "to": "ann", "sdp": "x", "j": "02".repeat(8)}), 6_002);
    assert_eq!(second.todo(), [Do::Take(1, "x".into())]);
    // Another run of the app took its place at the relay: the two are not to throw each other out in turn.
    second.replaced(6_003);
    assert_eq!(second.todo().last(), Some(&Do::Over(Why::Moved)));
}

#[test]
fn a_call_that_is_left_while_it_is_come_into_is_not_come_into() {
    let start = || {
        let mut it = Session::new("me", &[], "room", "me", None);
        it.enter(false, false, 0);
        assert_eq!(it.todo(), [Do::Media(true), Do::Changed]);
        it
    };
    let mut it = start();
    it.leave(false, 1);
    assert_eq!(it.todo(), [Do::Media(false), Do::Changed]);
    it.started(2);
    assert_eq!((it.todo(), it.stage), (vec![Do::Media(false)], Stage::Left));

    let mut it = start();
    it.started(1);
    it.leave(false, 2);
    assert!(it.todo().contains(&Do::Exit));
    // The relay let it in all the same.
    it.entered(&["ann".into()], 3);
    assert_eq!(it.todo(), [Do::Exit]);

    let mut it = start();
    it.started(1_000);
    assert_eq!(it.wake(), Some(16_000));
    it.todo();
    it.tick(16_000);
    let out = it.todo();
    assert_eq!(out, [Do::Exit, Do::Media(false), Do::Changed, Do::Over(Why::Unanswered)]);
}

#[test]
fn whatever_a_missing_key_kept_unsaid_is_said_when_it_comes() {
    let mut it = with("me", &["ann"]);
    it.heard("ann", &json!({"t": "me", "n": "Ann", "m": true}), 0);
    assert!(it.is_silent("ann"));
    it.key_came(1);
    it.todo();
    it.key_missing();
    // She may have unmuted since, unheard.
    assert!(!it.is_silent("ann"));
    it.key_came(2);
    let done = it.todo();
    assert!(
        matches!(&done[..], [Do::Say(me), Do::Close(1), Do::Connect { .. }, Do::Offer(2), Do::Changed] if me.get("t") == Some(&"me".into())),
        "{done:?}"
    );
    it.described(2, "x");
    assert!(matches!(&it.todo()[..], [Do::Say(offer)] if offer.get("a").is_some()));
}

#[test]
fn a_voice_is_recorded_only_once_its_own_device_said_yes() {
    let mut it = with("me", &["ann"]);
    let recorded = |video: i64, to: &str| json!({"t": "me", "n": "Ann", "rs": 1, "r": "one", "rv": video, "rd": to});
    it.heard("ann", &recorded(0, ""), 0);
    assert_eq!(it.unanswered().map(|(it, by)| (it.id.as_str(), by)).collect::<Vec<_>>(), [("one", "ann")]);
    assert!(!it.mine.is_heard_in("one"));
    it.answer_recording("one", true);
    // Asked for the voice alone, nobody said yes to their picture.
    assert!(it.mine.is_heard_in("one") && !it.mine.is_seen_in("one") && it.unanswered().next().is_none());
    it.heard("ann", &recorded(1, ""), 1);
    assert!(!it.mine.is_seen_in("one"));
    it.answer_recording("one", true);
    assert!(it.mine.is_seen_in("one") && it.mine.shared.is_empty());
    // It is to go somewhere now, which is another question.
    it.todo();
    it.heard("ann", &recorded(1, "The circle"), 2);
    assert!(!it.mine.is_heard_in("one") && !it.mine.is_seen_in("one"));
    let Some(Do::Say(me)) = it.todo().into_iter().find(|one| matches!(one, Do::Say(_))) else { panic!() };
    assert_eq!((me.get("rn"), me.get("ry")), (Some(&json!(["one"])), None));
    it.answer_recording("one", true);
    assert_eq!(it.mine.shared, ["one"]);
    it.answer_recording("one", false);
    assert!(!it.mine.is_heard_in("one") && it.mine.shared.is_empty());
}

#[test]
fn who_may_not_speak_is_muted_until_they_may() {
    let mut it = with("me", &[]);
    it.camera(true);
    it.raise_hand(true);
    it.todo();
    it.lock(true, true, 0);
    let done = it.todo();
    assert!(done.contains(&Do::Muted(true)) && done.contains(&Do::Camera(false)) && done.contains(&Do::Play(Sound::Mute)), "{done:?}");
    it.mute(false, false, 1);
    it.camera(true);
    assert_eq!((it.todo(), it.share(false)), (vec![], false));
    it.lock(false, false, 2);
    // It is for the person to speak again. Nobody asks for what they have.
    assert!(it.is_mic_off() && !it.mine.hand);
    it.mute(false, false, 3);
    assert!(it.todo().contains(&Do::Muted(false)) && it.share(true));
    // It did not start, and nobody has to hear of that.
    it.sharing(false, false);
    assert_eq!(it.todo(), []);
}

#[test]
fn deafened_nobody_is_heard_and_the_choice_to_be_muted_is_kept() {
    let mut it = with("me", &["ann"]);
    it.deafen(true, 0);
    let done = it.todo();
    assert!(done.contains(&Do::Deafened(true)) && done.contains(&Do::Muted(true)), "{done:?}");
    it.came("bob", 1);
    assert_eq!(sounds(&mut it), []);
    it.caption("hello", true);
    assert_eq!(it.todo(), []);
    it.deafen(false, 2);
    assert!(it.todo().contains(&Do::Muted(false)) && !it.mine.muted);
}

#[test]
fn people_are_heard_coming_but_not_a_crowd_nor_one_who_was_just_here() {
    let mut it = with("me", &["ann", "bob"]);
    it.came("cy", 0);
    it.came("dee", 1_999);
    assert_eq!(sounds(&mut it), [Sound::UserJoined]);
    it.went("cy", 2_500);
    it.came("cy", 32_499);
    assert_eq!(sounds(&mut it), []);
    it.went("cy", 33_000);
    it.came("cy", 63_000);
    assert_eq!(sounds(&mut it), [Sound::UserJoined]);
    // The last to go ends the call, which is not said again as this device leaves.
    for id in ["ann", "bob", "cy", "dee"] {
        it.went(id, 70_000);
    }
    assert_eq!(sounds(&mut it), [Sound::Disconnected]);
    it.came("ann", 71_000);
    assert_eq!(sounds(&mut it), [Sound::UserJoined]);
    it.leave(false, 74_999);
    assert_eq!(sounds(&mut it), []);

    let crowd: Vec<String> = (0..25).map(|n| format!("person {n}")).collect();
    let mut it = with("me", &crowd.iter().map(String::as_str).collect::<Vec<_>>());
    it.came("ann", 10_000);
    assert_eq!(sounds(&mut it), []);
}

#[test]
fn who_is_put_out_of_the_space_is_let_go_of_at_once() {
    let mut it = with("me", &["ann", "bob"]);
    it.refuse(["ann".to_owned()].into(), 0);
    assert_eq!(it.todo(), [Do::Close(1), Do::Changed]);
    it.heard("ann", &offer("let me in", "x", false), 1);
    it.came("ann", 2);
    it.back(&["ann".into(), "bob".into()], 3);
    assert_eq!(it.todo(), []);
    it.lose(4);
    it.back(&["ann".into(), "bob".into()], 5);
    assert_eq!(it.people.iter().map(|it| it.id.as_str()).collect::<Vec<_>>(), ["bob"]);
}

#[test]
fn only_those_who_may_know_where_this_device_is_are_connected_to_directly() {
    let mut it = Session::new("me", &[], "room", "me", None);
    it.direct = Some(["friend".to_owned()].into());
    it.enter(false, false, 0);
    it.started(0);
    it.entered(&["friend".into(), "other".into()], 0);
    let made = |it: &mut Session| -> Vec<(String, bool)> {
        it.todo().into_iter().filter_map(|one| if let Do::Connect { to, relay_only, .. } = one { Some((to, relay_only)) } else { None }).collect()
    };
    assert_eq!(made(&mut it), [("friend".into(), false), ("other".into(), true)]);
    // Whatever they ask for, and however often it fails.
    it.heard("other", &offer("direct", "x", true), 1);
    assert_eq!(made(&mut it), [("other".into(), true)]);
    it.way(3, Way::Failed, 2);
    it.tick(20_000);
    it.tick(60_000);
    assert!(made(&mut it).iter().all(|(to, relay)| to == "friend" || *relay));
}

#[test]
fn one_that_finds_no_way_is_tried_the_other_way_once() {
    let mut it = Session::new("me", &[], "room", "me", None);
    it.relay = true;
    it.enter(false, false, 0);
    it.started(0);
    it.entered(&["ann".into()], 0);
    it.todo();
    it.way(1, Way::Failed, 1);
    let again = Do::Connect { number: 2, to: "ann".into(), relay_only: false };
    assert_eq!(it.todo(), [Do::Close(1), again, Do::Offer(2)]);
    it.way(2, Way::Failed, 2);
    // Of one that was let go of nothing is heard any more.
    it.way(1, Way::Through, 3);
    it.found(1, json!({"way": 1}));
    assert_eq!((it.todo(), it.people[0].way()), (vec![], Some(Way::Failed)));
    // Whoever answered waits for the other side to try.
    let mut it = with("me", &[]);
    it.relay = true;
    it.heard("ann", &offer("x", "x", false), 0);
    it.todo();
    it.way(1, Way::Failed, 1);
    assert_eq!(it.todo(), []);
}

#[test]
fn two_who_only_listen_make_no_connection() {
    let stage = |all: &[&str]| Some(all.iter().map(ToString::to_string).collect());
    let mut it = Session::new("bob", &[], "room", "bob", None);
    it.listen_only(stage(&["ann", "bob", "cy"]), 0);
    it.enter(false, false, 0);
    it.started(0);
    it.entered(&["ann".into(), "cy".into(), "dee".into()], 0);
    let to = |it: &mut Session| -> Vec<String> {
        it.todo().into_iter().filter_map(|one| if let Do::Connect { to, .. } = one { Some(to) } else { None }).collect()
    };
    assert_eq!(to(&mut it), ["dee"]);
    it.tick(60_000);
    // Brought up to speak: the lower id offers, and the other side does it where that is lower.
    it.listen_only(stage(&["ann", "cy"]), 60_001);
    assert_eq!(to(&mut it), ["cy"]);
    it.listen_only(stage(&["ann", "bob", "cy", "dee"]), 60_002);
    assert_eq!(it.todo().iter().filter(|one| matches!(one, Do::Close(_))).count(), 2);
}

#[test]
fn a_long_line_of_captions_is_said_by_its_end() {
    let mut it = with("me", &[]);
    it.caption(&format!("{}{}", "a".repeat(700), "😀".repeat(299)), false);
    let Do::Say(said) = &it.todo()[0] else { panic!() };
    assert_eq!(said.get("x").unwrap().str().unwrap(), format!("aa{}", "😀".repeat(299)));
}

#[test]
fn nothing_anyone_says_breaks_a_call() {
    let mut dice = Dice(7);
    let kinds = ["me", "offer", "answer", "ice", "moved", "wh", "wt", "sb", "mu", "ss", "os", "osg", "cap", "x"];
    let keys = ["to", "sdp", "j", "r", "a", "c", "at", "b", "s", "x", "f", "n", "m", "v", "u", "rd", "rv", "ry", "rn", "rp", "ra", "wh1"];
    let who = ["ann", "bob", "me", "zoe", ""];
    let mut it = with("me", &["ann", "bob"]);
    let mut now = 0;
    for _ in 0..40_000 {
        let from = dice.one(&who);
        match dice.below(12) {
            0 => it.came(from, now),
            1 => it.went(from, now),
            2 => it.way(dice.below(40) as u32, dice.one(Way::ALL), now),
            3 => it.described(dice.below(40) as u32, "words"),
            _ => {
                let mut what = dice.json(&keys, 1);
                let Json::Map(to) = &mut what else { return };
                to.set("t", dice.one(&kinds));
                if dice.below(2) == 0 {
                    to.set("to", "me");
                }
                it.heard(from, &what, now);
            }
        }
        now += dice.below(400) as i64;
        for _ in 0..200 {
            let Some(at) = it.wake().filter(|at| *at <= now) else { break };
            it.tick(at);
            assert!(it.wake() != Some(at) || it.stage != Stage::In, "it asks to be woken for ever");
        }
        assert!(it.todo().len() < 100 && it.people.len() < 5);
        if it.stage == Stage::Left {
            it = with("me", &["ann", "bob"]);
            it.tick(now);
        }
    }
}

#[test]
fn a_call_says_what_it_waits_for() {
    let mut it = Session::new("me", &[], "room", "me", None);
    assert_eq!(it.waits(false, 0), Some(Wait::Space));
    it.enter(false, false, 0);
    assert_eq!(it.waits(false, 0), Some(Wait::Microphone));
    it.started(0);
    assert_eq!(it.waits(false, 0), Some(Wait::Relay));
    it.entered(&["ann".into(), "bob".into()], 0);
    let people = |who: &[&'static str], lost| Some(Wait::People { who: who.to_vec(), lost });
    assert_eq!(it.waits(true, 1), people(&["ann", "bob"], false));
    // With anyone through the call is on, and one with no way at all is not waited for.
    it.way(1, Way::Through, 2);
    assert_eq!((it.waits(true, 2), it.waits(false, 7_999), it.waits(false, 8_000)), (None, Some(Wait::Microphone), None));
    it.way(1, Way::Finding, 3);
    assert_eq!(it.waits(true, 3), people(&["ann", "bob"], false));
    it.way(2, Way::Failed, 4);
    assert_eq!(it.waits(true, 4), people(&["ann"], true));
    it.lose(5);
    assert_eq!(it.waits(true, 5), Some(Wait::Back));
    it.leave(false, 6);
    assert_eq!(it.waits(false, 6), None);
}

// VoiceSession._early held the local candidates until callDescribed returned.
#[test]
fn description_precedes_candidates_in_their_original_order() {
    let mut it = with("me", &["sam"]);
    it.local_candidate(1, json!({"candidate":"one"}));
    it.local_candidate(1, json!({"candidate":"two"}));
    assert!(it.todo().is_empty());
    it.described(1, "offer");
    it.local_candidate(1, json!({"candidate":"three"}));
    let sent: Vec<_> = it
        .todo()
        .into_iter()
        .filter_map(|one| match one {
            Do::Say(m) => m.get("c").and_then(|c| c.get_text("candidate")).or_else(|| m.get_text("t")),
            _ => None,
        })
        .collect();
    assert_eq!(sent, ["offer", "one", "two", "three"]);
}

#[test]
fn replacing_a_line_discards_its_early_candidates() {
    let mut it = with("me", &[]);
    it.heard("ann", &offer("phone", "p", false), 0);
    it.todo();
    it.local_candidate(1, json!({"candidate":"on old line"}));
    assert!(it.todo().is_empty());
    it.heard("ann", &offer("desk", "d", false), 1);
    assert!(matches!(&it.todo()[..], [Do::Close(1), Do::Connect { number: 2, .. }, Do::Answer(2, _)]));
    it.described(1, "late");
    it.local_candidate(1, json!({"candidate":"after close"}));
    assert!(it.todo().is_empty());
    it.local_candidate(2, json!({"candidate":"new line"}));
    assert!(it.todo().is_empty());
    it.described(2, "here");
    let emitted: Vec<_> = it
        .todo()
        .into_iter()
        .filter_map(|one| match one {
            Do::Say(m) => m.get("c").and_then(|c| c.get_text("candidate")),
            _ => None,
        })
        .collect();
    assert_eq!(emitted, ["new line"]);
}
