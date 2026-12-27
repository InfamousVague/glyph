//! What two devices of the version before said to one another as they came level (`vectors/friends_v1.json`). Either of them
//! is played by the core here, and says the same to the other.
use super::*;
use crate::crypto::sha256;
use crate::files::hex;
use std::collections::HashMap;

/// How far a time may be from the recorded one: the old device answered without a pause between two parts, and one of the
/// recordings asked again at once where this waits.
const NEAR: i64 = 20 * SECOND;
const LATER: i64 = 13 * MINUTE;

struct Replay {
    run: Json,
    me: &'static str,
    device: Device,
    said: Vec<(Json, Option<String>, bool, bool)>,
    told: Vec<String>,
    /// Nobody answers from now on.
    lost: bool,
    /// What the core named, by what it was named in the recording.
    names: HashMap<String, String>,
    /// The kinds, and the kept choices, in which the two differ for a reason a test gives.
    aside: Vec<&'static str>,
}

fn recorded() -> Json {
    Json::read(include_str!("../../../vectors/friends_v1.json")).unwrap()
}
fn text(it: Option<&Json>) -> String {
    it.unwrap().str().unwrap().into()
}
fn list(it: Option<&Json>) -> Vec<Json> {
    it.unwrap().list().unwrap().to_vec()
}

impl Replay {
    fn new(name: &str, me: &'static str) -> Self {
        let run = recorded().get(name).unwrap().clone();
        let kept = if name == "history" && me == "mac" { vec![] } else { vec![("history_done", "on")] };
        Self { run, me, device: Device::new(kept), said: Vec::new(), told: Vec::new(), lost: false, names: HashMap::new(), aside: Vec::new() }
    }
    fn is_mine(&self, line: &Json) -> bool {
        text(line.get("from")) == self.me
    }
    /// The words of a row that was held, of which a long one is recorded as what it repeats.
    fn words(it: &Json) -> String {
        it.str().map_or_else(|| text(it.list().unwrap().first()).repeat(it.list().unwrap()[1].int().unwrap() as usize), Into::into)
    }

    /// Opens the core with the conversations this device had, as the version before kept them.
    fn begin(&mut self, now: i64) {
        self.device.now = now;
        let (held, marks) =
            if self.me == "phone" { (list(self.run.get("held")), self.run.get("marks").unwrap().clone()) } else { (vec![], json!({})) };
        let mut threads: BTreeMap<String, Vec<Json>> = BTreeMap::new();
        for (n, it) in held.iter().enumerate() {
            let row = json!({
                "i": n as i64 + 1, "b": Self::words(it.get("t").unwrap()), "t": it.get("at").unwrap().clone(), "o": it.get("o").unwrap().clone(),
                "s": "sent", "k": it.get("kept").unwrap().clone(),
            });
            threads.entry(text(it.get("a"))).or_default().push(row.and("m", it.get("id").and_then(Json::str)));
        }
        let mut friends: Vec<_> = threads.keys().cloned().chain(["@ben".into()]).collect();
        if self.me == "mac" {
            friends.extend(list(self.run.get("held")).iter().map(|it| text(it.get("a"))));
        }
        let thread = |(n, (address, rows)): (usize, (String, Vec<Json>))| {
            let read = marks.get(&address).and_then(Json::int).unwrap_or(0);
            json!({"id": n as i64 + 1, "a": address, "m": 0, "u": read == 0, "ra": read, "rows": rows})
        };
        let threads: Vec<_> = threads.into_iter().enumerate().map(thread).collect();
        let record = json!({"next": held.len() as i64 + 1, "threads": threads}).to_string();
        self.device.turn(|core| {
            assert!(crate::chats::chats_begin(core, None, None, 0, Some(record.as_bytes()), None, false).unwrap().read);
            let friends: Vec<_> = friends.iter().map(|it| &it[1..]).collect();
            chats_friends(core, friends.clone(), friends);
        });
        let me = self.me;
        self.turn(|core| friends_begin(core, true, Routes { up: true, relay: "wss://relay.test/hub".into(), device: Some(me.into()) }));
    }

    fn turn<T>(&mut self, what: impl FnOnce(&mut Core) -> T) -> T {
        let said = self.device.turn(what);
        self.serve();
        said
    }
    fn serve(&mut self) {
        while !self.device.asked.is_empty() {
            let asked = self.device.asked.remove(0);
            let (from, mut out) = (&mut In::new(&asked.given), Out::default());
            match QUESTIONS[asked.question as usize].name {
                "friend_records" => {
                    let ben = FriendRecord { id: Some("name-of-@ben".into()), ..record("@ben", Stands::Yes) };
                    FriendRecords { all: vec![ben], listed: Vec::new(), blocked: Vec::new() }.put(&mut out);
                }
                "net_send" => {
                    NetSent { known: true, sent: true, held: false, acked: !self.lost, waits: false, why: Vec::new() }.put(&mut out);
                }
                "net_send_own" => {
                    let bytes = <&[u8]>::take(from).unwrap();
                    let (hub, room, relay) = (bool::take(from).unwrap(), <Option<OwnHow> as Take>::take(from).unwrap(), bool::take(from).unwrap());
                    let room = room.map(|it| if it == OwnHow::Kept { "kept" } else { "live" }.to_owned());
                    self.said.push((Json::read(str::from_utf8(bytes).unwrap()).unwrap(), room, relay, hub));
                    NetSent { known: true, sent: true, held: false, acked: !self.lost, waits: false, why: Vec::new() }.put(&mut out);
                }
                "device_vouch" => Some(format!("Device {}", String::take(from).unwrap())).put(&mut out),
                "history_sent" => self.told.push(String::take(from).unwrap()),
                "spaces_read_marks" => Vec::<SpaceRead>::new().put(&mut out),
                "friend_notice" | "friend_notice_gone" | "friends_did" => {}
                other => panic!("{other} is not asked here"),
            }
            if asked.ticket != 0 {
                self.device.answer(asked.ticket, Some(&out.0));
            }
        }
    }
    fn wait(&mut self, ms: i64) {
        let until = self.device.now + ms;
        while let Some(at) = self.device.wake.filter(|at| *at <= until) {
            self.device.now = self.device.now.max(at);
            self.turn(crate::running::_wake);
        }
        self.device.now = until;
    }

    /// Goes through the recording: what the other device said is given to the core once it has said all that comes before,
    /// and `before` is done ahead of each line.
    fn go(&mut self, mut before: impl FnMut(&mut Self, usize)) {
        let lines = list(self.run.get("said"));
        // What the other said before this one was there it never heard.
        let first = lines.iter().position(|it| self.is_mine(it)).unwrap();
        self.begin(lines[first].get("envelope").unwrap().get("a").unwrap().int().unwrap());
        for (n, line) in lines.iter().enumerate().skip(first) {
            before(self, n);
            if self.is_mine(line) {
                self.learn(&lines[..=n]);
                continue;
            }
            let envelope = self.named(line.get("envelope").unwrap());
            let at = envelope.get("a").unwrap().int().unwrap();
            self.wait((at - self.device.now).max(0));
            let other = if self.me == "phone" { "hub-mac" } else { "hub-phone" };
            self.turn(|core| friends_heard(core, "mine", true, Some(other), Some("hub"), envelope.to_string().as_bytes()));
        }
        self.wait(5 * SECOND);
        let kinds = [since::ASK, since::MORE, since::END, history::ASK, history::PAST, history::GOT, marks::MARKS, copies::COPY];
        for kind in kinds.into_iter().filter(|it| !self.aside.contains(it)) {
            let is = |it: &Json| it.get("k").unwrap().str() == Some(kind);
            let theirs: Vec<_> = lines.iter().filter(|it| self.is_mine(it) && is(it.get("envelope").unwrap())).collect();
            let mine: Vec<_> = self.said.iter().filter(|it| is(&it.0)).collect();
            assert_eq!(theirs.len(), mine.len(), "{kind}: {mine:?}");
            for (theirs, (mine, room, relay, hub)) in theirs.iter().zip(mine) {
                let how = |key: &str| theirs.get(key).unwrap().clone();
                assert_eq!((how("room").str(), how("relay"), how("hub")), (room.as_deref(), Json::Bool(*relay), Json::Bool(*hub)), "{kind}");
                self.same(theirs.get("envelope").unwrap().get("b").unwrap(), mine.get("b").unwrap(), kind);
            }
        }
    }

    /// Waits until the core has said as many of the kind the last of `lines` is of as there are, and notes what it named.
    fn learn(&mut self, lines: &[Json]) {
        let kind = |it: &Json| text(it.get("envelope").unwrap().get("k"));
        let last = lines.last().unwrap();
        if self.aside.contains(&kind(last).as_str()) {
            return;
        }
        let nth = lines.iter().filter(|it| self.is_mine(it) && kind(it) == kind(last)).count() - 1;
        let mut waited = 0;
        let mine = loop {
            if let Some(mine) = self.said.iter().filter(|it| text(it.0.get("k")) == kind(last)).nth(nth) {
                break mine.0.clone();
            }
            assert!(waited < 60 * SECOND, "it never said the {nth}th {}", kind(last));
            self.wait(50);
            waited += 50;
        };
        let theirs = last.get("envelope").unwrap();
        let mut name = |theirs: Option<&Json>, mine: Option<&Json>| {
            if let (Some(theirs), Some(mine)) = (theirs.and_then(Json::str), mine.and_then(Json::str)) {
                self.names.entry(theirs.into()).or_insert(mine.into());
            }
        };
        name(theirs.get("i"), mine.get("i"));
        for key in ["n", "i"] {
            name(theirs.get("b").unwrap().get(key), mine.get("b").unwrap().get(key));
        }
    }

    /// An envelope of the other device, with the names the core gave in it, and its long texts as they were.
    fn named(&mut self, it: &Json) -> Json {
        match it {
            Json::Text(it) => self.names.get(it).map_or_else(|| it.as_str(), String::as_str).into(),
            Json::List(all) => Json::List(all.iter().map(|it| self.named(it)).collect()),
            Json::Map(all) if it.get("sha256").is_some() => {
                let units = all.get("units").unwrap().int().unwrap() as usize;
                let held = list(self.run.get("held")).iter().map(|it| Self::words(it.get("t").unwrap())).find(|it| units::length(it) > 2000).unwrap();
                let mut cut = String::new();
                for letter in held.chars() {
                    if units::length(&cut) + units::length(crate::chats::CUT) == units {
                        break;
                    }
                    cut.push(letter);
                }
                Json::Text(cut + crate::chats::CUT)
            }
            Json::Map(all) => {
                // Another device's own names stand as they are.
                for key in ["n", "i"] {
                    if let Some(name) = all.get(key).and_then(Json::str) {
                        self.names.entry(name.into()).or_insert(name.into());
                    }
                }
                Json::Map(Map(all.0.iter().map(|(key, it)| (key.clone(), self.named(it))).collect()))
            }
            _ => it.clone(),
        }
    }

    fn same(&self, theirs: &Json, mine: &Json, what: &str) {
        match (theirs, mine) {
            (Json::Map(short), Json::Text(mine)) if short.get("sha256").is_some() => {
                assert_eq!(short.get("sha256").unwrap().str(), Some(&*hex(&sha256(mine.as_bytes()))));
            }
            (Json::Map(theirs), Json::Map(mine)) => {
                let keys = |it: &Map| it.0.iter().map(|it| it.0.clone()).collect::<Vec<_>>();
                assert_eq!(keys(theirs), keys(mine), "{what}: {mine:?}");
                for ((key, theirs), (_, mine)) in theirs.0.iter().zip(&mine.0) {
                    self.same(theirs, mine, &format!("{what}.{key}"));
                }
            }
            (Json::List(theirs), Json::List(mine)) => {
                assert_eq!(theirs.len(), mine.len(), "{what}");
                theirs.iter().zip(mine).for_each(|(theirs, mine)| self.same(theirs, mine, what));
            }
            (Json::Int(theirs), Json::Int(mine)) if *theirs > T0 / 2 && !what.contains(".r") => {
                assert!([0, LATER].iter().any(|by| (theirs + by - mine).abs() < NEAR), "{what}: {theirs} and {mine}");
            }
            (Json::Text(theirs), Json::Text(mine)) => assert_eq!(self.names.get(theirs).unwrap_or(theirs), mine, "{what}"),
            _ => assert_eq!(theirs, mine, "{what}"),
        }
    }

    /// What the app's choices end as is the same too, so the version before this one goes on from it.
    fn kept_the_same(&self) {
        let theirs = self.run.get(self.me).unwrap().map().unwrap();
        for (name, value) in &theirs.0 {
            // A new name of its own; and the row's number and the line under Devices are the app's.
            if ["history_n", "history_note", "friends_out"].contains(&name.as_str()) || self.aside.contains(&name.as_str()) {
                continue;
            }
            let (theirs, mine) = (value.str().unwrap(), self.device.kept(name));
            let read = |it: &str| {
                let one = |it: &str| it.parse().map_or_else(|_| Json::from(it), Json::Int);
                Json::read(it).unwrap_or_else(|| Json::List(it.split(',').map(one).collect()))
            };
            self.same(&read(theirs), &read(mine), name);
        }
        assert_eq!(theirs.0.iter().any(|it| it.0 == "history_note"), !self.told.is_empty());
    }

    /// The device that caught up has what the old one took.
    fn took_the_same(&mut self) {
        let taken = self.run.get("taken").unwrap().map().unwrap().clone();
        for (address, theirs) in taken.0 {
            let rows = self.device.turn(|core| {
                let thread = chat_with(core, &address);
                chat_rows(core, thread, 0)
            });
            let mine = rows.iter().rev().map(|row| Json::List(vec![row.body.as_str().into(), row.at.into(), row.out.into()])).collect();
            let mut theirs = theirs.list().unwrap().to_vec();
            theirs.sort_by_key(|it| it.list().unwrap()[1].int());
            self.same(&Json::List(theirs), &Json::List(mine), &format!("{address}.r"));
        }
    }
}

const SINCE_THEN: usize = 9;

/// Changes the time of every line from `from` on, where the recording did at once what is only done after a while.
fn put_off(run: &mut Replay, from: usize) {
    for line in &mut lines(run)[from..] {
        let mut envelope = line.get("envelope").unwrap().map().unwrap().clone();
        let at = envelope.get("a").unwrap().int().unwrap();
        envelope.set("a", at + LATER);
        let Json::Map(line) = line else { panic!() };
        line.set("envelope", envelope);
    }
}
fn lines(run: &mut Replay) -> &mut Vec<Json> {
    let Json::Map(all) = &mut run.run else { panic!() };
    let Some((_, Json::List(lines))) = all.0.iter_mut().find(|it| it.0 == "said") else { panic!() };
    lines
}

#[test]
fn it_catches_up_from_the_version_before() {
    let mut run = Replay::new("since", "mac");
    // The recording's conversations were no real ones: they took no notice of how far a part says it was read, and did not
    // hand back what they had taken.
    run.aside = vec![marks::MARKS, history::PAST, since::END];
    put_off(&mut run, SINCE_THEN - 1);
    run.go(|run, n| {
        if n == SINCE_THEN - 1 {
            run.wait(LATER);
            run.turn(|core| friends_routes(core, core.friends.routes.clone()));
        }
    });
    run.took_the_same();
    run.kept_the_same();
}

#[test]
fn it_answers_the_version_before() {
    let mut run = Replay::new("since", "phone");
    run.aside = vec!["since_asks"];
    put_off(&mut run, SINCE_THEN - 1);
    run.go(|run, n| {
        if n == SINCE_THEN - 1 {
            run.wait(LATER);
            // Nobody answered the first asking, which the recording had no time to ask again.
            assert_eq!(run.said.iter().filter(|it| text(it.0.get("k")) == since::ASK).count(), 2);
            let again = run.said.iter().rposition(|it| text(it.0.get("k")) == since::ASK).unwrap();
            run.said.remove(again);
            let row = list(run.run.get("said"))[10].get("envelope").unwrap().get("b").unwrap().get("r").unwrap().list().unwrap()[0].clone();
            let at = row.list().unwrap()[1].int().unwrap();
            // Taken from elsewhere, or it would count as read up to there.
            let row = PastRow { body: "since then".into(), at, out: true, mid: "a7".into(), kept: 0 };
            run.turn(|core| chat_keep_history(core, "@ben", vec![row], None));
        }
    });
    run.kept_the_same();
}

#[test]
fn it_goes_through_the_rounds_of_the_version_before_and_it_through_ours() {
    for me in ["mac", "phone"] {
        let mut run = Replay::new("rounds", me);
        run.go(|_, _| {});
        if me == "mac" {
            run.took_the_same();
        }
        run.kept_the_same();
    }
}

#[test]
fn a_new_device_is_answered_by_either_version() {
    for me in ["mac", "phone"] {
        let mut run = Replay::new("history", me);
        if me == "mac" {
            run.aside = vec![marks::MARKS];
        }
        run.go(|_, _| {});
        if me == "mac" {
            run.took_the_same();
        }
        run.kept_the_same();
    }
}

#[test]
fn copies_and_marks_are_as_the_version_before_has_them() {
    let mut run = Replay::new("said", "phone");
    // Marks that were passed on as news, older than what the conversation has in it: the recording's was no real one.
    lines(&mut run).remove(10);
    lines(&mut run).remove(8);
    run.go(|run, n| match n {
        3 => {
            run.wait(2500);
            run.turn(|core| friend_send(core, 1, "@ben", "from the phone", None));
        }
        5 => {
            let theirs = list(run.run.get("said"))[5].get("envelope").unwrap().get("b").unwrap().clone();
            let body = json!({"t": "from Ben", "cs": "01234"});
            let said = again(&text(theirs.get("i")), "text", body, theirs.get("at").unwrap().int().unwrap()).write();
            run.turn(|core| friends_heard(core, "name-of-@ben", false, None, Some("hub"), &said));
        }
        8 => {
            run.wait(100);
            run.lost = true;
            run.turn(|core| friend_send(core, 2, "@ben", "nobody answers", None));
            run.turn(|core| friends_read(core, "@ben", 1_700_000_001_000));
        }
        _ => {}
    });
    run.kept_the_same();
    let waiting = Json::read(run.device.kept("friends_out")).unwrap();
    let keys: Vec<_> = waiting.list().unwrap()[0].map().unwrap().0.iter().map(|it| it.0.as_str()).collect();
    assert_eq!(keys, ["i", "a", "d", "w", "r", "f", "n", "t"], "as the version before writes and reads it");

    let mut run = Replay::new("said", "mac");
    // The rest is lost on its way.
    lines(&mut run).truncate(8);
    run.go(|run, n| {
        if n == 7 {
            run.turn(|core| friends_read(core, "@ben", 1_700_000_000_000));
        }
    });
    run.kept_the_same();
}
