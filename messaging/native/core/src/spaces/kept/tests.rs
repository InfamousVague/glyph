use super::books::*;
use super::history::{Arriving, FEW};
use super::shelf::{Message, Shelves};
use crate::blocks::Block;
use crate::json::Json;
use crate::text::base64;
use crate::time::DAY;
use crate::{database::Database, json};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

const ROOM: &str = "ab01";

/// What the Dart answered that kept these before (`vectors/shelves_v1.json`).
#[derive(Deserialize)]
struct Recorded {
    kept: Vec<(i64, i64, i64, i64, usize, Option<String>)>,
    few: Vec<(i64, usize)>,
    files: Vec<(String, Option<String>, Option<String>)>,
    reactions: Vec<Run>,
    odd_reactions: Vec<[String; 4]>,
    votes: Vec<Run>,
    odd_votes: Vec<[String; 4]>,
    held: Vec<Value>,
    held_after: String,
    held_most: Vec<String>,
    approvals: Vec<(String, i64, i64, String, String, bool)>,
    approvals_after: Value,
    outbox: Vec<Vec<Value>>,
    rooms: Vec<Room>,
    replays: Vec<Replay>,
}
/// Whether all was asked for again, what was heard when, when it was over, and whether it was whole.
#[derive(Deserialize)]
struct Replay(bool, Vec<(String, i64)>, i64, Option<bool>);
#[derive(Deserialize)]
struct Run {
    steps: Vec<Vec<Value>>,
    #[serde(default)]
    here: Vec<String>,
    all: [String; 2],
    some: [String; 2],
}
#[derive(Deserialize)]
struct Room {
    room: String,
    now: i64,
    steps: Vec<Vec<Value>>,
    choices: BTreeMap<String, String>,
    file: Option<String>,
    tail: Option<String>,
    messages: Vec<String>,
}

fn recorded() -> Recorded {
    serde_json::from_slice(&std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/vectors/shelves_v1.json")).unwrap()).unwrap()
}
fn text(value: &Value) -> &str {
    value.as_str().unwrap()
}
fn int(value: &Value) -> i64 {
    value.as_i64().unwrap()
}
fn is(value: &Value) -> bool {
    value.as_bool().unwrap()
}
fn some(value: &Value) -> Option<String> {
    value.as_str().map(Into::into)
}
/// JSON that is the same whatever order its maps are in.
fn loose(json: &str) -> Value {
    serde_json::from_str(json).unwrap()
}
/// The message that an older version kept in a row.
fn kept(row: &str) -> Option<Message> {
    let mut row = Json::read(row)?;
    let (id, at) = (row.get("id")?.str()?.to_owned(), row.get("at")?.int()?);
    let Json::Map(it) = &mut row else { return None };
    let author = it.remove("f")?.str()?.to_owned();
    Some(Message { id, at, author, body: row.to_string() })
}

/// A device that keeps spaces, in a database or as a browser does, and the choices an older version finds on it.
struct Device {
    shelves: Shelves,
    path: Option<std::path::PathBuf>,
    blocks: BTreeMap<String, Vec<u8>>,
    choices: BTreeMap<String, String>,
}

impl Device {
    /// One of each kind.
    fn both(name: &str) -> [Self; 2] {
        let path = std::env::temp_dir().join(format!("uplink-core-{}-spaces-{name}.db", std::process::id()));
        [Some(path), None].map(|path| {
            path.iter().for_each(|path| gone(path));
            let mut it = Self { shelves: Shelves::in_blocks(&[], FEW).unwrap(), path, blocks: BTreeMap::new(), choices: BTreeMap::new() };
            it.open_again();
            it
        })
    }
    fn is_browser(&self) -> bool {
        self.path.is_none()
    }
    /// What was not kept by a turn that ended is lost.
    fn open_again(&mut self) {
        let blocks: Vec<_> = self.blocks.iter().map(|(name, bytes)| Block { name: name.clone(), bytes: Some(bytes.clone()) }).collect();
        self.shelves = Shelves::in_blocks(&blocks, FEW).unwrap();
        if let Some(path) = &self.path {
            self.shelves = Shelves::in_database(Database::open(Some(path), 0, false).unwrap());
        }
    }
    fn commit(&mut self) {
        for block in self.shelves.commit() {
            assert!(super::shelf::is_own(&block.name));
            match block.bytes {
                Some(bytes) => self.blocks.insert(block.name, bytes),
                None => self.blocks.remove(&block.name),
            };
        }
    }
    fn restart(&mut self) {
        self.commit();
        self.open_again();
    }
    fn books<T>(&mut self, what: impl FnOnce(&mut Books) -> T) -> T {
        self.shelves.books(ROOM, what)
    }
    /// A choice as an older version would find it now.
    fn old(&mut self, room: &str, part: &str) -> String {
        self.choices.extend(self.shelves.give_old(room));
        self.choices.get(&format!("hangout_{room}{part}")).cloned().unwrap_or_default()
    }
    fn ids(&mut self) -> Vec<String> {
        self.shelves.page(ROOM, None, usize::MAX).into_iter().map(|it| it.id).collect()
    }
}
impl Drop for Device {
    fn drop(&mut self) {
        self.path.iter().for_each(|path| gone(path));
    }
}
fn gone(path: &std::path::Path) {
    for beside in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{beside}", path.display()));
    }
}

fn message(id: &str, at: i64) -> Message {
    from("ann", id, at)
}
fn from(author: &str, id: &str, at: i64) -> Message {
    Message { id: id.into(), at, author: author.into(), body: json!({"id": id, "x": "hi", "at": at}).to_string() }
}
fn or_none(said: String) -> String {
    if said.is_empty() { "{}".into() } else { said }
}

#[test]
fn as_many_messages_stay_as_did_in_dart() {
    let recorded = recorded();
    let few = recorded.few.iter().map(|(n, kept)| (*n, 1, 0, 1 << 41, *kept, None));
    for (is_browser, (n, step, start, now, kept, first)) in recorded.kept.into_iter().map(|it| (false, it)).chain(few.map(|it| (true, it))) {
        let shelves = if is_browser { Shelves::in_blocks(&[], FEW) } else { Some(Shelves::in_database(Database::open(None, 0, false).unwrap())) };
        let mut shelves = shelves.unwrap();
        let all: Vec<_> = (0..n).map(|i| message(&format!("m{i:05}"), start + i * step)).collect();
        let added = shelves.add(ROOM, all, now);
        let left = shelves.page(ROOM, None, usize::MAX);
        assert_eq!((left.len(), added.new.len(), added.gone.len()), (kept, n as usize, n as usize - kept), "{n} {step} {now}");
        assert!(is_browser || left.last().map(|it| it.id.clone()) == first, "{n} {step} {now}");
    }
}

#[test]
fn a_rooms_first_messages_are_shown_when_they_were_in_dart() {
    for (i, Replay(again, steps, over, whole)) in recorded().replays.into_iter().enumerate() {
        let mut it = Arriving::begin(0);
        if again {
            it.check();
        }
        let mut failed = None;
        for (what, now) in steps {
            assert!(now < it.over_at(), "{i} {now}");
            match what.as_str() {
                "came" => it.came(now),
                "checking" => it.check(),
                "checked" => it.checked(now),
                "joined" => it.joined(now),
                _ => failed = Some(now),
            }
        }
        assert_eq!(failed.unwrap_or(it.over_at()), over, "{i}");
        assert!(whole.is_none_or(|whole| whole == (it.is_whole() && failed.is_none())), "{i}");
    }
}

#[test]
fn a_file_and_its_tail_say_what_they_did_in_dart() {
    for (i, (file, tail, said)) in recorded().files.into_iter().enumerate() {
        let bytes = |text: String| base64::decode(&text).unwrap();
        let [mut device, _] = Device::both("files");
        device.shelves.take_old(ROOM, Some((&bytes(file), &tail.map(bytes).unwrap_or_default())), &[], 0);
        let said = Json::read(&said.unwrap_or("[]".into())).unwrap();
        let mut said: Vec<_> = said.list().unwrap().iter().filter_map(|row| kept(&row.to_string())).collect();
        said.sort_by(|a, b| (b.at, super::shelf::units(&b.id)).cmp(&(a.at, super::shelf::units(&a.id))));
        assert_eq!(device.shelves.page(ROOM, None, 100), said, "file {i}");
    }
}

#[test]
fn the_same_comes_of_reactions_as_did_in_dart() {
    let recorded = recorded();
    for (i, run) in recorded.reactions.iter().enumerate() {
        for mut device in Device::both(&format!("reactions-{i}")) {
            for (n, step) in run.steps.iter().enumerate() {
                let (id, who, e) = (text(&step[1]), text(&step[2]), text(&step[3]));
                match text(&step[0]) {
                    "seal" => drop(device.books(|it| it.sign_reaction(id, who, e, int(&step[4]), text(&step[5])))),
                    "holds" => assert_eq!(device.books(|it| it.has_reaction(id, who, e, int(&step[4]), is(&step[5]))), is(&step[6]), "{i} {n}"),
                    _ => {
                        let reaction = Reaction {
                            message: id.into(),
                            person: who.into(),
                            emoji: e.into(),
                            on: is(&step[4]),
                            at: int(&step[5]),
                            seal: some(&step[6]),
                        };
                        assert_eq!(device.books(|it| it.react(&reaction)), is(&step[7]), "{i} {n}");
                        let tally = device.books(|it| it.reactions(id, |who| who == "ann" || who == "dan"));
                        let tally: Vec<_> = tally.iter().map(|it| serde_json::json!([it.emoji, it.who.len(), it.mine, it.who])).collect();
                        assert!(id == "full" || run.steps.len() > 200 || Value::from(tally) == step[8], "{i} {n}");
                    }
                }
                if n % 40 == 39 {
                    device.restart();
                }
            }
            let (said, seals) = device.books(|it| it.reactions_said(|id| id == "m1" || id == "m3", |who, sealed| who == "ann" || sealed));
            assert!(run.some[0] == "{}" || [said.to_string(), seals.to_string()] == run.some, "{i}");
            assert_eq!([":r_v", ":rs_v"].map(|part| or_none(device.old(ROOM, part))), run.all, "{i}");
        }
    }
    for [said, seals, after, seals_after] in recorded.odd_reactions {
        let [mut device, _] = Device::both("odd-reactions");
        take(&mut device, &[(":r_v", &said), (":rs_v", &seals)]);
        assert_eq!([":r_v", ":rs_v"].map(|part| or_none(device.old(ROOM, part))), [after, seals_after], "{said}");
    }
}

/// Takes in choices, by how their names end.
fn take(device: &mut Device, choices: &[(&str, &str)]) {
    let choices: Vec<_> = choices.iter().map(|(part, text)| (format!("hangout_{ROOM}{part}"), (*text).into())).collect();
    device.choices.extend(choices.iter().cloned());
    device.shelves.take_old(ROOM, None, &choices, 0);
}

impl Books {
    /// Has nothing be known of how the room was kept before.
    fn forget_before(&mut self) {
        let all: Vec<_> = self.all(Book::Before).map(str::to_owned).collect();
        all.iter().for_each(|part| assert!(self.strike(Book::Before, part, "")));
    }
}

#[test]
fn the_same_comes_of_votes_as_did_in_dart() {
    let recorded = recorded();
    for (i, run) in recorded.votes.iter().enumerate() {
        for mut device in Device::both(&format!("votes-{i}")) {
            device.shelves.add(ROOM, run.here.iter().map(|id| message(id, 5)).collect(), 5);
            for (n, step) in run.steps.iter().enumerate() {
                let (poll, who) = (text(&step[1]), text(&step[2]));
                match text(&step[0]) {
                    "seal" => assert_eq!(device.books(|it| it.sign_vote(poll, who, int(&step[3]), text(&step[4]))), is(&step[5]), "{i} {n}"),
                    "holds" => assert_eq!(device.books(|it| it.has_vote(poll, who, int(&step[3]), is(&step[4]))), is(&step[5]), "{i} {n}"),
                    "next" => assert_eq!(device.books(|it| it.next_vote(poll, who, int(&step[3]))), int(&step[4]), "{i} {n}"),
                    _ => {
                        let choices = step[3].as_array().unwrap().iter().map(int).collect();
                        let vote = Vote { poll: poll.into(), voter: who.into(), choices, at: int(&step[4]), seal: some(&step[5]) };
                        assert_eq!(device.books(|it| it.vote(&vote)), is(&step[6]), "{i} {n}");
                    }
                }
                if n % 50 == 49 {
                    device.restart();
                }
            }
            let some = device.books(|it| it.votes_said(["p1", "p3", "p9"].into_iter(), |who, sealed| who == "ann" || sealed));
            assert!(run.some[0] == "{}" || (some.0.to_string(), loose(&some.1.to_string())) == (run.some[0].clone(), loose(&run.some[1])), "{i}");
            let [said, seals] = ["_v", ":vs_v"].map(|part| or_none(device.old(ROOM, part)));
            assert_eq!((said, loose(&seals)), (run.all[0].clone(), loose(&run.all[1])), "{i}");
        }
    }
    for [said, seals, after, seals_after] in recorded.odd_votes {
        let [mut device, _] = Device::both("odd-votes");
        take(&mut device, &[("_v", &said), (":vs_v", &seals)]);
        assert_eq!(["_v", ":vs_v"].map(|part| or_none(device.old(ROOM, part))), [after, seals_after], "{said}");
    }
}

#[test]
fn the_same_waits_for_a_moderator_as_did_in_dart() {
    let recorded = recorded();
    for mut device in Device::both("held") {
        for step in &recorded.held {
            if step[0] == "hold" {
                device.books(|books| books.hold(&kept(text(&step[1])).unwrap()));
            } else {
                assert_eq!(device.books(|it| it.let_go(text(&step[1]))).is_some(), is(&step[2]));
            }
        }
        device.restart();
        assert_eq!(device.old(ROOM, "_amh"), recorded.held_after);
    }
    for mut device in Device::both("held-most") {
        for i in 0..510 {
            device.books(|it| it.hold(&message(&format!("f{}", i % 505), i * 7 % 505)));
        }
        device.restart();
        assert_eq!(device.books(|it| it.held()).into_iter().map(|it| it.id).collect::<Vec<_>>(), recorded.held_most);
    }
}

#[test]
fn a_moderators_word_counts_as_it_did_in_dart() {
    let recorded = recorded();
    for mut device in Device::both("approvals") {
        for (i, (id, edited, by, words, sig, is_kept)) in recorded.approvals.iter().enumerate() {
            let it = json!({
                "m": id.as_str(), "e": *edited, "by": format!("by{by}"), "k": format!("0{by}").repeat(33),
                "h": words.repeat(64), "s": sig.repeat(128),
            });
            assert_eq!(device.books(|books| books.approve(&it)), *is_kept, "{i}");
            if i % 30 == 29 {
                device.restart();
            }
        }
        let sorted = |all: &Value, one: fn(&Value) -> Value| {
            let mut all: Vec<_> = all.as_array().unwrap().iter().map(|it| one(it).to_string()).collect();
            all.sort();
            all
        };
        let old = loose(&device.old(ROOM, "_ama"));
        let old = sorted(&old, |it| serde_json::json!([it["m"], it["e"], it["by"], text(&it["h"])[..1], text(&it["s"])[..1]]));
        assert_eq!(old, sorted(&recorded.approvals_after, Value::clone));
    }
}

#[test]
fn what_waits_to_go_waits_as_it_did_in_dart() {
    let steps = recorded().outbox;
    for mut device in Device::both("outbox") {
        let mut places = HashMap::new();
        for (n, step) in steps.iter().enumerate() {
            let put = |device: &mut Device, places: &mut HashMap<String, i64>, book, id: &str, keep, reaction| {
                let (place, first) = device.books(|it| it.queue(book, &json!({"t": "msg", "id": id}), keep, reaction));
                places.insert(id.into(), place);
                first.map(|it| format!("{} {} {}", it.what.get("id").unwrap().str().unwrap(), it.keep, it.reaction))
            };
            let all = |device: &mut Device, book| {
                let all = device.books(|it| it.waiting(book));
                all.iter().for_each(|it| assert!(device.books(|books| books.sent(book, it.place))));
                all
            };
            let said = |it: &Json| loose(&it.to_string());
            match text(&step[0]) {
                "unsaid" => drop(put(&mut device, &mut places, Book::Unsaid, text(&step[1]["id"]), is(&step[2]), is(&step[3]))),
                "unsent" => drop(put(&mut device, &mut places, Book::Unsent, text(&step[1]["id"]), true, is(&step[2]))),
                "await" => drop(put(&mut device, &mut places, Book::Awaiting, text(&step[1]["id"]), true, false)),
                "sign" => {
                    let first = put(&mut device, &mut places, Book::Signing, text(&step[1]["id"]), is(&step[2]), is(&step[3]));
                    assert_eq!(serde_json::json!(first.into_iter().collect::<Vec<_>>()), step[4], "{n}");
                }
                "confirmed" => assert!(device.books(|it| it.sent(Book::Awaiting, places[text(&step[1]["id"])]))),
                "take_unsaid" => {
                    let all: Vec<_> =
                        all(&mut device, Book::Unsaid).iter().map(|it| serde_json::json!([said(&it.what), it.keep, it.reaction])).collect();
                    assert_eq!(Value::from(all), step[1], "{n}");
                }
                "take_unsent" => {
                    let all: Vec<_> = all(&mut device, Book::Unsent).iter().map(|it| serde_json::json!([said(&it.what), it.reaction])).collect();
                    assert_eq!(Value::from(all), step[1], "{n}");
                }
                "many" => {
                    let book = [Book::Unsaid, Book::Unsent, Book::Awaiting, Book::Signing][int(&step[1]) as usize];
                    let mut passed = Vec::new();
                    for i in int(&step[2])..int(&step[2]) + int(&step[3]) {
                        passed.extend(put(&mut device, &mut places, book, &format!("k{i}"), i % 2 == 0, i % 3 == 0));
                    }
                    assert!(book != Book::Signing || serde_json::json!(passed) == step[4], "{n}");
                }
                _ => {
                    for (part, said) in [":o_v", ":u_v", ":s_v"].iter().zip(step[1..].iter()) {
                        assert_eq!(device.old(ROOM, part), text(said), "{n} {part}");
                    }
                }
            }
            if n % 7 == 6 {
                device.restart();
            }
        }
    }
}

/// Has a device take in a room as it was recorded.
fn take_room(device: &mut Device, room: &Room) {
    let mut choices: Vec<_> = room.choices.clone().into_iter().collect();
    let file = room.file.as_deref().filter(|_| !device.is_browser());
    if let (Some(text), None) = (&room.file, file) {
        choices.push((format!("hangout_{}_m", room.room), text.clone()));
    }
    let file = file.map(|it| (it.as_bytes(), room.tail.as_deref().unwrap_or_default().as_bytes()));
    device.shelves.take_old(&room.room, file, &choices, room.now);
}

#[test]
fn a_room_of_an_older_version_is_taken_in_and_written_for_it_again() {
    for (i, room) in recorded().rooms.iter().enumerate() {
        for mut device in Device::both(&format!("room-{i}")) {
            take_room(&mut device, room);
            device.restart();
            let all: Vec<_> = device.shelves.page(&room.room, None, usize::MAX);
            assert_eq!(all.len(), room.messages.len());
            // Nothing has changed, so there is nothing to be written, nor anything new to be taken in.
            assert_eq!(device.shelves.give_old(&room.room), []);
            take_room(&mut device, room);
            assert_eq!(device.shelves.give_old(&room.room), []);

            device.shelves.books(&room.room, |it| it.forget_before());
            let mut expected = room.choices.clone();
            expected.insert(format!("hangout_{}_m", room.room), format!("[{}]", room.messages.join(",")));
            // How far the relay is stays where it was.
            expected.retain(|name, text| !["[]", "{}"].contains(&text.as_str()) && name.starts_with("hangout_"));
            let old: BTreeMap<_, _> = device.shelves.give_old(&room.room).into_iter().collect();
            assert_eq!(old.keys().collect::<Vec<_>>(), expected.keys().collect::<Vec<_>>());
            old.iter().for_each(|(name, text)| assert_eq!(text, &expected[name], "{name}"));

            // Whoever finds that takes the same from it.
            let mut other = Shelves::in_blocks(&[], FEW).unwrap();
            other.take_old(&room.room, None, &old.into_iter().collect::<Vec<_>>(), room.now);
            assert_eq!(other.give_old(&room.room), []);
            assert_eq!(other.page(&room.room, None, 1000), all);
        }
    }
}

#[test]
fn a_rooms_books_come_to_what_they_did_in_dart() {
    for (i, room) in recorded().rooms.iter().enumerate() {
        for mut device in Device::both(&format!("steps-{i}")) {
            for (n, step) in room.steps.iter().enumerate() {
                let (a, b) = (text(&step[1]), text(&step[2]));
                match text(&step[0]) {
                    "t" => drop(device.books(|it| it.tip(a, &Tip { id: text(&step[3]).into(), by: b.into(), n: int(&step[4]) }))),
                    "n" => drop(device.books(|it| it.name(a, b))),
                    "cx" => drop(device.books(|it| it.wear(a, b))),
                    _ if is(&step[5]) => {
                        device.shelves.add(ROOM, vec![from(text(&step[4]), a, room.now)], room.now);
                        assert!(device.shelves.delete(ROOM, a, b, step[3].as_str()).is_some());
                    }
                    // It is gone already, and this may be signed where the last one was not.
                    _ if step[3].is_string() => {
                        device.books(|it| it.bury(&Deletion { id: a.into(), by: b.into(), seal: some(&step[3]), writer: None }))
                    }
                    _ => {}
                }
                let part = format!(":{}_v", text(&step[0]));
                let said = text(step.last().unwrap());
                assert!([said, ""].contains(&device.old(ROOM, &part).as_str()), "{i} {n} {part}");
                assert!(["", "{}", "[]"].contains(&said) || device.old(ROOM, &part) == said, "{i} {n} {part}");
                if n % 10 == 9 {
                    device.restart();
                }
            }
        }
    }
}

#[test]
fn messages_stand_by_time_and_then_by_id_and_come_a_page_at_a_time() {
    for mut device in Device::both("pages") {
        // By their UTF-16 units, where the rocket's come before those of the wide tilde.
        let ids = ["Z", "a", "b", "\u{1f680}", "\u{ff5e}"];
        let mut all: Vec<_> = ids.iter().map(|id| message(id, 7)).collect();
        all.extend([message("last", 8), message("first", 6), message("c", -5)]);
        assert_eq!(device.shelves.add(ROOM, all, 8).new.len(), 8);
        device.restart();
        let page = |device: &mut Device, before, most| device.shelves.page(ROOM, before, most).into_iter().map(|it| it.id).collect::<Vec<_>>();
        assert_eq!(page(&mut device, None, 3), ["last", "\u{ff5e}", "\u{1f680}"]);
        assert_eq!(page(&mut device, Some((7, "\u{1f680}")), 2), ["b", "a"]);
        assert_eq!(page(&mut device, Some((7, "a")), 9), ["Z", "first", "c"]);
        assert_eq!(page(&mut device, Some((-5, "c")), 9), [""; 0]);
    }
}

#[test]
fn a_message_is_given_back_as_it_was_put() {
    let bodies = [r#"{ "x":"half \ud83d", "new":{"b":1,"a":[1.0,2]},"x":2 }"#, "", "no json \u{0} at all \u{1f680}"];
    for mut device in Device::both("bodies") {
        for (i, body) in bodies.iter().enumerate() {
            let it = Message { body: (*body).into(), ..message(&i.to_string(), 5) };
            device.shelves.add(ROOM, vec![it], 5);
        }
        assert!(device.shelves.change(ROOM, &Message { body: "edited".into(), ..message("1", 5) }));
        assert!(!device.shelves.change(ROOM, &message("not here", 5)));
        device.restart();
        let all: Vec<_> = (0..4).map(|i| device.shelves.message(ROOM, &i.to_string()).map(|it| it.body)).collect();
        assert_eq!(all, [Some(bodies[0].into()), Some("edited".into()), Some(bodies[2].into()), None]);
    }
}

#[test]
fn a_message_that_was_deleted_does_not_come_back() {
    for mut device in Device::both("deleted") {
        let shelves = &mut device.shelves;
        shelves.add(ROOM, vec![message("a", 5), message("b", 6), message("a", 5)], 9);
        assert_eq!(shelves.delete(ROOM, "a", "mod", Some("seal")).map(|it| it.author), Some("ann".into()));
        assert_eq!(shelves.delete(ROOM, "a", "mod", Some("seal")), None);
        // One that waits for a moderator is deleted as well.
        shelves.books(ROOM, |it| it.hold(&message("h", 5)));
        assert!(shelves.delete(ROOM, "h", "ann", None).is_some());
        device.restart();
        let added = device.shelves.add(ROOM, vec![message("a", 5), message("h", 5), message("b", 6), message("c", 7)], 9);
        assert_eq!(added.new, ["c"]);
        assert_eq!(device.ids(), ["c", "b"]);
        // Somebody else's with that id is another message.
        assert_eq!(device.shelves.add(ROOM, vec![from("bob", "a", 5)], 9).new, ["a"]);
        // A deletion that is signed stays, and one that isn't gives way without losing whose the message was.
        let deletion = |by: &str, seal: Option<&str>| Deletion { id: "h".into(), by: by.into(), seal: seal.map(Into::into), writer: None };
        for (by, seal, expected) in [("mod", None, "mod"), ("ann", Some("s"), "ann"), ("mod", None, "ann"), ("mod", Some("t"), "ann")] {
            device.books(|it| it.bury(&deletion(by, seal)));
            let kept = device.books(|it| it.deletion("h")).unwrap();
            assert_eq!((kept.by.as_str(), kept.writer.as_deref()), (expected, Some("ann")));
        }
    }
}

#[test]
fn what_comes_is_held_no_longer() {
    for mut device in Device::both("comes") {
        device.books(|it| it.hold(&message("a", 5)));
        device.shelves.add(ROOM, vec![message("a", 5)], 9);
        device.restart();
        assert!(device.books(|it| it.held()).is_empty());
        assert_eq!(device.shelves.take_out(ROOM, "a").map(|it| it.id), Some("a".into()));
        assert!(device.ids().is_empty());
        // It was not deleted, and may come again.
        assert_eq!(device.shelves.add(ROOM, vec![message("a", 5)], 9).new, ["a"]);
    }
}

#[test]
fn a_message_too_old_to_stay_is_gone_as_it_comes() {
    for mut device in Device::both("too-old") {
        device.shelves.add(ROOM, (0..300).map(|i| message(&format!("n{i}"), 40 * DAY + i)).collect(), 41 * DAY);
        let added = device.shelves.add(ROOM, vec![message("old", 5)], 41 * DAY);
        assert_eq!((added.new, added.gone), (vec!["old".to_owned()], vec!["old".to_owned()]));
        assert_eq!(device.ids().len(), 300);
        // Where one was taken out, there is room for one more.
        device.shelves.take_out(ROOM, "n7");
        assert!(device.shelves.add(ROOM, vec![message("old", 5)], 41 * DAY).gone.is_empty());
        assert_eq!(device.shelves.add(ROOM, vec![message("new", 41 * DAY)], 41 * DAY).gone, ["old"]);
    }
}

#[test]
fn what_a_turn_changed_is_kept_whole_or_not_at_all() {
    for mut device in Device::both("together") {
        device.shelves.add(ROOM, vec![message("a", 5)], 9);
        device.books(|it| it.name("ann", "Ann"));
        device.restart();
        // This turn never ends.
        device.shelves.add(ROOM, vec![message("b", 6)], 9);
        device.books(|it| it.name("ann", "Anna"));
        device.open_again();
        assert_eq!(device.ids(), ["a"]);
        assert_eq!(device.books(|it| it.name_of("ann").map(str::to_owned)).as_deref(), Some("Ann"));
    }
}

#[test]
fn rooms_that_are_forgotten_leave_nothing() {
    for mut device in Device::both("forgotten") {
        for room in ["cd", ROOM] {
            device.shelves.add(room, vec![message("a", 5)], 9);
            device.shelves.books(room, |it| it.name("ann", "Ann"));
        }
        device.restart();
        assert!([ROOM, "cd"].iter().all(|room| device.shelves.message(room, "a").is_some()));
        device.shelves.forget();
        device.commit();
        assert!(device.blocks.is_empty());
        for _ in 0..2 {
            assert!([ROOM, "cd"].iter().all(|room| device.shelves.message(room, "a").is_none()));
            assert_eq!(device.books(|it| it.name_of("ann").map(str::to_owned)), None);
            device.restart();
        }
        // Nor does the next room find any of it.
        device.shelves.books("ef", |it| it.name("bob", "Bob"));
        device.restart();
        assert_eq!(device.shelves.books("ef", |it| it.name_of("ann").map(str::to_owned)), None);
        assert_eq!(device.shelves.page("ef", None, 9), []);
    }
}

#[test]
fn the_newest_word_counts_in_whatever_order_words_come() {
    let said =
        |on, at, seal: Option<&str>| Reaction { message: "m".into(), person: "ann".into(), emoji: "👍".into(), on, at, seal: seal.map(Into::into) };
    let vote = |choice, at| Vote { poll: "m".into(), voter: "ann".into(), choices: vec![choice], at, seal: None };
    for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
        for mut device in Device::both("newest") {
            for i in order {
                device.books(|it| it.react(&[said(false, 1, None), said(true, 2, None), said(true, 2, Some("seal"))][i]));
                device.books(|it| it.vote(&vote(i as i64, i as i64)));
                let papers = [(1, 9, "z"), (2, 1, "a"), (2, 1, "b")];
                let (epoch, version, signature) = papers[i];
                device.books(|it| it.take_paper(Paper::Rules, &Rank { epoch, version, signature }, &i.to_string()));
                device.restart();
            }
            // The seal of a word that is known already is taken from whoever has it.
            let (said, seals) = device.books(|it| it.reactions_said(|_| true, |_, _| true));
            assert_eq!([said.to_string(), seals.to_string()], [r#"{"m":{"ann":{"👍":[1,2]}}}"#, r#"{"m":{"ann":{"👍":"seal"}}}"#]);
            assert_eq!(device.books(|it| it.votes("m")), [vote(2, 2)]);
            assert_eq!(device.books(|it| it.paper(Paper::Rules)), Some("2".into()));
            assert_eq!(device.books(|it| it.paper(Paper::Pin)), None);
            assert!(device.books(|it| it.set_paper(Paper::Rules, &Rank { epoch: 0, version: 1, signature: "" }, "whatever is held")));
            assert_eq!(device.books(|it| it.paper(Paper::Rules)), Some("whatever is held".into()));
        }
    }
}

#[test]
fn a_book_holds_so_much_and_lets_go_of_what_was_touched_longest_ago() {
    for mut device in Device::both("limits") {
        for i in 0..520 {
            let id = format!("i{i}");
            device.books(|it| it.name(&id, "Ann") && it.wear(&id, r#"{"b":"gold"}"#));
            device.books(|it| it.bury(&Deletion { id: id.clone(), by: "ann".into(), ..Deletion::default() }));
            if i == 100 {
                // The same again moves nothing, and another name does.
                assert!(device.books(|it| !it.name("i0", "Ann") && it.name("i1", "Bob") && !it.wear("i0", r#"{"b":"gold"}"#)));
            }
        }
        let is_browser = device.is_browser();
        let most = if is_browser { 600 } else { 10_000 };
        device.books(|it| {
            it.mark(Book::Proved, (0..most + 2).map(|i| i.to_string()).collect::<Vec<_>>().iter().map(String::as_str));
            for i in 0..2003 {
                assert!(it.approve(&json!({"m": format!("m{i}"), "by": "ann", "e": 1, "h": "aa"})));
            }
        });
        device.restart();
        device.books(|it| {
            assert_eq!([Book::Names, Book::Worn, Book::Deleted, Book::Approvals].map(|book| it.all(book).count()), [500, 500, 500, 2000]);
            assert_eq!([0, 1, 20, 21, 519].map(|i| it.name_of(&format!("i{i}")).is_some()), [false, true, false, true, true]);
            assert_eq!([19, 20].map(|i| it.worn_by(&format!("i{i}")).is_some()), [false, true]);
            assert_eq!([0, 1, 2, most].map(|i| it.is_marked(Book::Proved, &i.to_string())), [false, false, true, true]);
            assert_eq!([2, 3].map(|i| it.approvals(&format!("m{i}")).len()), [0, 1]);
            assert!(it.wear("i519", "{}") && !it.wear("i519", "{}") && it.worn_by("i519").is_none());
        });
    }
}

#[test]
fn nobody_can_make_a_book_grow_without_end() {
    let [mut device, _] = Device::both("grow");
    let long = "x".repeat(2000);
    assert!(device.shelves.add(ROOM, vec![message(&long, 5)], 5).new.is_empty());
    device.books(|it| {
        assert!(!it.name(&long, "Ann") && !it.name("ann", &long) && !it.wear("ann", &long) && !it.name("ann", ""));
        for i in 0..5003 {
            let tip = Tip { id: format!("{i:032x}"), by: "ann".into(), n: 1 };
            assert_eq!(it.tip("m", &tip), i < 5000);
        }
        for i in 0..4990 {
            (0..20).for_each(|n| assert!(it.write(Book::Tips, &format!("n{i}"), &n.to_string(), String::new())));
        }
        let lines: usize = it.all(Book::Tips).map(|about| it.lines(Book::Tips, about).len()).sum();
        assert!(it.lines(Book::Tips, "m").is_empty() && (99_000..=100_000).contains(&lines));
    });
}

#[test]
fn a_tip_is_noted_once_and_only_where_it_can_be_one() {
    for mut device in Device::both("tips") {
        let tip = |id: &str, n| Tip { id: id.repeat(16), by: "ann".into(), n };
        for (id, n, is_new) in [
            ("ab", 1, true),
            ("ab", 2, false),
            ("AB", 1, false),
            ("a", 1, false),
            ("cd", 0, false),
            ("cd", 1_000_001, false),
            ("cd", 1_000_000, true),
        ] {
            assert_eq!(device.books(|it| it.tip("m", &tip(id, n))), is_new, "{id} {n}");
        }
        device.restart();
        assert_eq!(device.books(|it| it.tips("m")), [tip("ab", 1), tip("cd", 1_000_000)]);
    }
}

#[test]
fn that_nothing_is_the_circles_alone_is_known_too() {
    for mut device in Device::both("inside") {
        assert!(!device.books(|it| it.knows_inside()));
        assert_eq!(device.old(ROOM, ":i_v"), "");
        device.books(|it| it.know_inside([]));
        device.restart();
        assert_eq!(device.old(ROOM, ":i_v"), "[]");
        assert!(device.books(|it| it.knows_inside() && !it.is_marked(Book::Inside, "a")));
        device.books(|it| it.mark(Book::Inside, ["a"]));
        assert_eq!(device.old(ROOM, ":i_v"), r#"["a"]"#);
        // An older version kept that there are none.
        take(&mut device, &[(":i_v", "[]")]);
        assert!(device.books(|it| it.is_marked(Book::Inside, "a")));
    }
}

/// What an older version did meanwhile, the last word on each thing being the newest.
#[test]
fn what_an_older_version_wrote_meanwhile_is_taken_in() {
    let row = |id: &str, at: i64, more: &str| format!(r#"{{"id":"{id}","x":"hi","at":{at}{more},"f":"ann"}}"#);
    for mut device in Device::both("meanwhile") {
        let edited = |id: &str, at, more: &str| Message { body: row(id, at, more).replace(r#","f":"ann""#, ""), ..message(id, at) };
        let ours = vec![edited("a", 1, ""), edited("b", 2, r#","ed":9"#), edited("c", 3, r#","ed":3"#), message("d", 4), edited("s", 5, "")];
        device.shelves.add(ROOM, ours, 9);
        device.books(|it| {
            it.queue(Book::Unsent, &json!({"id": "p"}), true, false);
            it.queue(Book::Awaiting, &json!({"id": "q"}), true, false);
            it.name("ann", "Ann");
            it.hold(&message("h", 3));
        });
        let said = [
            row("b", 2, r#","ed":8"#),
            row("c", 3, r#","ed":4"#),
            row("e", 5, ""),
            row("s", 5, r#","sl":"s""#),
            row("c", 3, r#","ed":99"#).replace("ann", "bob"),
            r#"{"id":"no time","f":"ann"}"#.into(),
            r#"{"id":"no author","at":3}"#.into(),
        ];
        let rows = format!("[{}]", said.join(","));
        let mut choices = vec![
            (
                format!("hangout_{ROOM}:d_v"),
                r#"[{"id":"d","by":"mod","of":"ann"},{"id":"a","by":"mod","of":"bob"},{"id":"h","by":"ann","of":"ann"}]"#.into(),
            ),
            (format!("hangout_{ROOM}:o_v"), r#"[{"w":{"id":"q"},"receipt":true},{"w":{"id":"r"},"r":true},{"w":7}]"#.into()),
            (format!("hangout_{ROOM}:n_v"), r#"{"ann":"Anna","bob":7}"#.into()),
            (format!("hangout_{ROOM}_amh"), format!("[{},{}]", row("h", 3, ""), row("e", 5, ""))),
            (format!("hangout_{ROOM}_new"), "[1]".into()),
        ];
        let file = (!device.is_browser()).then_some((rows.as_bytes(), b"".as_slice()));
        if file.is_none() {
            choices.push((format!("hangout_{ROOM}_m"), rows.clone()));
        }
        device.shelves.take_old(ROOM, file, &choices, 9);
        device.restart();
        assert_eq!(device.ids(), ["s", "e", "c", "b", "a"]);
        let body = |device: &mut Device, id| device.shelves.message(ROOM, id).unwrap().body;
        assert!(
            body(&mut device, "b").contains(r#""ed":9"#) && body(&mut device, "c").contains(r#""ed":4"#) && body(&mut device, "s").contains("sl")
        );
        device.books(|it| {
            let ids = |book| it.waiting(book).iter().map(|it| it.what.to_string()).collect::<Vec<_>>();
            assert_eq!(
                (ids(Book::Unsent), ids(Book::Awaiting)),
                (vec![r#"{"id":"p"}"#.into(), r#"{"id":"r"}"#.into()], vec![r#"{"id":"q"}"#.into()])
            );
            assert_eq!((it.name_of("ann"), it.name_of("bob")), (Some("Anna"), None));
            assert_eq!(it.held(), [message("h", 3)]);
        });

        // Nothing of it is news a second time, whatever became of it here since.
        device.books(|it| it.name("ann", "Ann") && it.sent(Book::Unsent, 2));
        device.shelves.take_old(ROOM, file, &choices, 9);
        assert_eq!(device.books(|it| (it.waiting(Book::Unsent).len(), it.name_of("ann").map(str::to_owned))), (1, Some("Ann".into())));
    }
}

#[test]
fn a_file_that_cannot_be_read_is_as_good_as_none() {
    let [mut device, _] = Device::both("unread");
    for file in ["[", "{}", ""] {
        device.shelves.take_old(ROOM, Some((file.as_bytes(), b"")), &[], 9);
        assert!(device.ids().is_empty(), "{file}");
    }
}

/// Numbers that are the same at each run.
struct Dice(u64);

impl Dice {
    fn throw(&mut self, sides: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % sides
    }
}

#[test]
fn a_database_and_a_browser_keep_the_same() {
    let mut dice = Dice(1);
    let [mut one, mut other] = Device::both("same");
    let emoji = ["👍", "🔥", "a"];
    for i in 0..3000 {
        let (kind, a, b, at) = (dice.throw(14), dice.throw(12).to_string(), dice.throw(4).to_string(), dice.throw(40) as i64);
        let (seal, e) = ((dice.throw(3) == 0).then(|| format!("s{i}")), emoji[dice.throw(3)].to_owned());
        let mut said = [&mut one, &mut other].map(|device| {
            let it = &mut device.shelves;
            let of = |it: &mut Shelves, what: &dyn Fn(&mut Books) -> bool| it.books(ROOM, |books| what(books)).to_string();
            let said = match kind {
                0..=2 => format!("{:?}", it.add(ROOM, vec![from(&b, &a, at)], 40)),
                3 => format!("{:?}", it.delete(ROOM, &a, &b, seal.as_deref())),
                4 => it.change(ROOM, &from(&b, &a, at)).to_string(),
                5 | 6 => {
                    let it2 = Reaction { message: a.clone(), person: b.clone(), emoji: e.clone(), on: at % 2 == 0, at, seal: seal.clone() };
                    of(it, &|books| books.react(&it2))
                }
                7 => of(it, &|books| books.vote(&Vote { poll: a.clone(), voter: b.clone(), choices: vec![at], at, seal: seal.clone() })),
                8 => format!("{:?}", it.books(ROOM, |books| (books.hold(&from(&b, &a, at)), books.held()))),
                9 => format!("{:?}", it.books(ROOM, |books| books.queue(Book::Unsent, &Json::from(at), true, false))),
                10 => format!("{:?}", it.books(ROOM, |books| books.let_go(&a))),
                11 => of(it, &|books| books.approve(&json!({"m": a.as_str(), "by": b.as_str(), "e": at, "h": e.as_str()}))),
                12 => of(it, &|books| books.name(&a, &b)),
                _ => format!("{:?}", it.page(ROOM, Some((at, &a)), 5)),
            };
            if i % 97 == 0 {
                device.restart();
            }
            said
        });
        let [one, other] = &mut said;
        assert_eq!(one, other, "{i}");
    }
    assert_eq!(one.shelves.give_old(ROOM), other.shelves.give_old(ROOM));
}

#[test]
fn nothing_an_older_version_can_leave_stops_the_core() {
    let rooms = recorded().rooms;
    let mut dice = Dice(2);
    let odd =
        ["{", "[", "]", "}", "\"", ",", ":", "null", "-1", "9223372036854775807", "1e999", "\\ud83d", "\n", "{\"on\":1}\n", "\u{0}", "[[[[", ""];
    for i in 0..400 {
        let room = &rooms[i % rooms.len()];
        let mut spoil = |text: &str| {
            let mut bytes = text.as_bytes().to_vec();
            for _ in 0..dice.throw(4) {
                let at = dice.throw(bytes.len() + 1);
                let to = (at + dice.throw(9)).min(bytes.len());
                bytes.splice(at..to, odd[dice.throw(odd.len())].bytes());
            }
            bytes
        };
        let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).into_owned();
        let choices: Vec<_> = room.choices.iter().map(|(name, said)| (name.clone(), text(spoil(said)))).collect();
        let file = room.file.as_ref().map(|file| (spoil(file), spoil(&format!("\n{{\"on\":{}}}\n{file}\n", file.len()))));
        let mut shelves = Shelves::in_blocks(&[], FEW).unwrap();
        shelves.take_old(&room.room, file.as_ref().map(|it| (it.0.as_slice(), it.1.as_slice())), &choices, room.now);
        // Whatever it took, it writes so that the same is found again.
        let old: BTreeMap<_, _> = choices.into_iter().chain(shelves.give_old(&room.room)).collect();
        let mut other = Shelves::in_blocks(&[], FEW).unwrap();
        other.take_old(&room.room, None, &old.into_iter().collect::<Vec<_>>(), room.now);
        assert_eq!(other.page(&room.room, None, 1000), shelves.page(&room.room, None, 1000), "{i}");

        // Nor do blocks that are damaged.
        let blocks: Vec<_> =
            shelves.commit().into_iter().map(|it| Block { name: text(spoil(&it.name)), bytes: it.bytes.map(|it| spoil(&text(it))) }).collect();
        drop(Shelves::in_blocks(&blocks, FEW));
    }
}

#[test]
fn a_broken_space_file_is_neither_acknowledged_nor_replaced() {
    for mut device in Device::both("broken-room") {
        device.shelves.take_old(ROOM, Some((b"[", b"")), &[], 9);
        assert!(!device.books(|it| it.is_marked(Book::Before, "m")));
        device.shelves.add(ROOM, vec![message("new", 5)], 9);
        assert!(device.old(ROOM, "_m").is_empty());
        device.shelves.take_old(ROOM, Some((b"[]", b"")), &[], 10);
        assert!(device.old(ROOM, "_m").contains("new"));
    }
}
