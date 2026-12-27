//! An account as the app has it: what its helper is told, what a person is told, and a mirror fed by what changed.
use super::accounts::*;
use super::rules::{Dice, EVENTS};
use super::*;
use crate::calls::Outcome;
use crate::chats::chats_end;
use crate::database::Database;
use crate::helpers::{linked_ask, linked_is_here};
use crate::json;
use crate::running::tests::Device;
use crate::running::{Core, QUESTIONS};
use crate::time::{DAY, HOUR, MINUTE};
use crate::wire::{In, Put, Take};
use std::collections::{BTreeMap, BTreeSet};

const NOW: i64 = 20_000 * DAY;

/// A device with an account, and all that its app knows of it.
struct Seat {
    device: Device,
    network: LinkedService,
    /// What the helper was asked and has not answered.
    asked: Vec<Json>,
    /// What came of what the person did, by its number.
    ends: BTreeMap<i64, LinkedEnd>,
    answers: BTreeMap<i64, (Option<String>, String)>,
    told: Vec<String>,
    up: Option<bool>,
    news: Option<LinkedNews>,
    rows: BTreeMap<String, LinkedRow>,
    lines: BTreeMap<String, Vec<LinkedMessage>>,
    /// The chats it was asked for the messages of.
    opened: BTreeSet<String>,
}

impl Seat {
    fn new(network: LinkedService) -> Self {
        let mut device = Device::new([]);
        device.now = NOW;
        let (asked, ends, answers, told, up, rows, lines, opened) = Default::default();
        let mut it = Self { device, network, asked, ends, answers, told, up, news: None, rows, lines, opened };
        it.begin(None);
        it.device.feed(7, |core, first, _, out| {
            LinkedService::ALL.iter().filter_map(|network| linked(core, first, *network)).for_each(|it| it.put(out));
            Outcome::Done
        });
        it.take();
        it
    }
    fn begin(&mut self, old: Option<&str>) {
        let network = self.network;
        self.turn(|core| linked_begin(core, network, old, Vec::new(), Vec::new(), false, None)).unwrap();
        self.turn(|core| linked_started(core, network));
    }

    fn turn<T>(&mut self, what: impl FnOnce(&mut Core) -> T) -> T {
        let said = self.device.turn(what);
        self.take();
        said
    }
    fn says(&mut self, line: Json) {
        let network = self.network;
        self.turn(|core| linked_came(core, network, &line.to_string()));
    }
    fn signs_in(&mut self) {
        self.answers("status", json!({"linked": true, "me": "me", "handle": "jo", "conversation_v2": true, "thread_actions": true}));
    }
    /// Answers the last thing the helper was asked as `op`.
    fn answers(&mut self, op: &str, said: Json) {
        let at = self.asked.iter().rposition(|it| word(it.get("op")) == op).unwrap();
        let id = self.asked.remove(at).get("id").unwrap().clone();
        self.says(json!({"id": id, "ok": true, "result": said}));
    }
    fn wait(&mut self, ms: i64) {
        self.device.wait(ms, |_| {});
        self.take();
    }
    fn ops(&self) -> Vec<String> {
        self.asked.iter().map(|it| word(it.get("op"))).collect()
    }

    /// Takes in what the core gave, as the app does.
    fn take(&mut self) {
        for seen in std::mem::take(&mut self.device.seen) {
            let news = LinkedNews::take(&mut In::new(&seen.what)).unwrap();
            if news.whole {
                self.rows.clear();
                self.lines.clear();
                self.opened.clear();
            }
            self.rows.extend(news.rows.iter().map(|it| (it.chat.id.clone(), it.clone())));
            for id in &news.gone {
                self.rows.remove(id);
                self.lines.remove(id);
                self.opened.remove(id);
            }
            for LinkedLines { chat, before, after, messages } in &news.lines {
                self.opened.insert(chat.clone());
                let had = self.lines.entry(chat.clone()).or_default();
                let end = had.len() - *after as usize;
                had.splice(*before as usize..end, messages.iter().cloned());
            }
            self.news = Some(news);
        }
        for asked in std::mem::take(&mut self.device.asked) {
            let given = &mut In::new(&asked.given);
            let _: LinkedService = Take::take(given).unwrap();
            match QUESTIONS[asked.question as usize].name {
                "linked_say" => self.asked.push(Json::read(Take::take(given).unwrap()).unwrap()),
                "linked_said" => self.told.push(Take::take(given).unwrap()),
                "linked_up" => self.up = Some(Take::take(given).unwrap()),
                "linked_did" => {
                    let end = LinkedEnd::take(given).unwrap();
                    assert!(self.ends.insert(end.ticket, end).is_none(), "told once");
                }
                "linked_answered" => {
                    let number = Take::take(given).unwrap();
                    self.answers.insert(number, (Take::take(given).unwrap(), Take::take(given).unwrap()));
                }
                other => panic!("{other}"),
            }
        }
    }
    fn texts(&self, chat: &str) -> Vec<&str> {
        self.lines[chat].iter().map(|it| it.text.as_str()).collect()
    }
}

fn message(chat: &str, id: &str, text: &str) -> Json {
    json!({"ev": "message", "chat": chat, "id": id, "ts": NOW, "from": "ann", "name": "Ann", "text": text})
}
fn words(text: &str) -> LinkedWords {
    LinkedWords { text: text.into(), target: None, thread: None, mentions: Vec::new(), notify: false, broadcast: false }
}

#[test]
fn what_a_person_sends_goes_to_the_helper_and_comes_back_under_its_number() {
    let mut it = Seat::new(LinkedService::Messenger);
    it.turn(|core| linked_send(core, LinkedService::Messenger, 1, "t", words("so")));
    assert_eq!(it.ends[&1].refusal, Some(LinkedRefusal::Away));
    it.signs_in();
    assert_eq!(it.ops(), ["chats"]);
    it.answers("chats", json!([json!({"id": "t", "title": "Ann"})]));
    it.wait(1);
    it.turn(|core| linked_send(core, LinkedService::Messenger, 2, "t", words("hi")));
    assert_eq!((it.texts("t"), it.lines["t"][1].sending, it.ends.get(&2)), (vec!["so", "hi"], true, None));
    it.answers("send", json!({"id": "9", "ts": NOW + 1}));
    assert_eq!((it.lines["t"][1].id.as_str(), it.lines["t"][1].sending), ("9", false));
    assert_eq!(it.ends[&2].refusal, None);
}

#[test]
fn a_file_that_does_not_come_is_told_by_its_answer_alone() {
    let network = LinkedService::Messenger;
    let mut it = Seat::new(network);
    it.signs_in();
    let picture = json!([json!({"mime": "image/png", "name": "a.png", "pointer": json!({"url": "a"})})]);
    it.says(json!({"ev": "message", "chat": "t", "id": "1", "ts": NOW, "from": "ann", "media": picture}));
    let file = it.lines["t"][0].media[0].file;
    it.news = None;
    it.turn(|core| linked_bring(core, network, 3, file, "/a.png"));
    let id = it.asked.pop().unwrap().get("id").unwrap().clone();
    it.says(json!({"id": id, "ok": false, "error": "gone"}));
    assert_eq!((it.ends[&3].refusal, it.ends[&3].words.as_str(), &it.news), (Some(LinkedRefusal::Told), "gone", &None));
    it.says(message("t", "2", "hi"));
    assert_eq!(it.news.as_ref().unwrap().trouble.as_deref(), Some("gone"));
    it.turn(|core| linked_send(core, network, 4, "t", words("so")));
    it.answers("send", json!({"id": "3"}));
    assert_eq!(it.news.as_ref().unwrap().trouble, None);
}

#[test]
fn an_answer_is_waited_for_so_long() {
    let network = LinkedService::Slack;
    let mut it = Seat::new(network);
    it.signs_in();
    it.turn(|core| linked_ask(core, network, 5, "emoji", "{\"team\":\"T1\",\"id\":1,\"op\":\"x\"}"));
    it.turn(|core| linked_is_here(core, network, true));
    let asked = it.asked.iter().find(|it| word(it.get("op")) == "emoji").unwrap();
    assert_eq!((asked.get("team").unwrap(), asked.get("id").unwrap().int() > Some(1)), (&"T1".into(), true));
    assert!(it.turn(|core| linked_is_busy(core, network)));
    it.wait(90_000 - 1);
    assert!(it.answers.is_empty());
    it.wait(1);
    assert_eq!((it.answers[&5].clone(), it.turn(|core| linked_is_busy(core, network))), ((None, String::new()), false));
    it.turn(|core| linked_ask(core, network, 6, "emoji", "{}"));
    it.turn(|core| linked_lost(core, network));
    assert_eq!(it.answers[&6], (None, String::new()));
}

#[test]
fn a_sign_out_waits_for_a_helper_that_hears_it() {
    let network = LinkedService::Messenger;
    let mut it = Seat::new(network);
    it.signs_in();
    it.says(json!({"ev": "connected"}));
    it.says(message("t", "1", "hi"));
    assert_eq!((it.up, it.rows.len()), (Some(true), 1));
    it.turn(|core| linked_lost(core, network));
    it.turn(|core| linked_sign_out(core, network, 90));
    assert!(it.rows.is_empty() && it.news.as_ref().unwrap().leaving);
    it.asked.clear();
    it.turn(|core| linked_started(core, network));
    it.says(message("t", "1", "hi"));
    it.says(json!({"ev": "linked", "me": "me"}));
    assert_eq!((it.ops(), it.rows.len()), (vec!["unlink".to_owned()], 0));
    it.answers("unlink", Json::Null);
    let news = it.news.as_ref().unwrap();
    assert_eq!((it.ops(), news.leaving, news.standing), (vec!["status".to_owned()], false, LinkedStanding::Away));
}

#[test]
fn a_mute_and_someone_typing_end_by_themselves() {
    let mut it = Seat::new(LinkedService::Discord);
    it.signs_in();
    it.answers("chats", json!([json!({"id": "t", "title": "Ann", "muted": true, "muted_until": NOW + HOUR})]));
    it.says(json!({"ev": "name", "id": "ann", "name": "Ann"}));
    it.says(json!({"ev": "typing", "chat": "t", "from": "ann"}));
    assert_eq!((it.rows["t"].typing.as_slice(), it.rows["t"].chat.muted), (&["Ann".to_owned()][..], true));
    it.wait(MINUTE);
    assert_eq!((it.rows["t"].typing.len(), it.rows["t"].chat.muted), (0, true));
    it.wait(HOUR);
    assert!(!it.rows["t"].chat.muted);
}

#[test]
fn an_account_is_kept_and_carried_over_and_what_is_deleted_leaves_both_forms() {
    let folder = std::env::temp_dir().join(format!("uplink-core-{}-linked", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let place = |name: &str| folder.join(name).to_str().unwrap().to_owned();
    let (file, old) = (place("chats.db"), place("chats.json"));
    let opens = |it: &mut Seat| it.turn(|core| core.database = Some(Database::open(Some(file.as_ref()), core.now, false).unwrap()));
    let before = json!({
        "me": "me",
        "chats": json!({"t": json!({"id": "t", "title": "Ann"})}),
        "messages": json!({"t": json!([json!({"id": "1", "ts": NOW, "from": "ann", "text": "hi"}), json!({"id": "2", "ts": NOW, "text": "yes"})])}),
    });
    std::fs::write(&old, before.to_string()).unwrap();
    let network = LinkedService::Messenger;
    let mut it = Seat::new(network);
    opens(&mut it);
    it.begin(Some(&old));
    assert_eq!((it.rows.len(), it.lines.len()), (1, 0), "its messages are asked for");
    it.turn(|core| linked_open(core, network, vec!["t"]));
    assert_eq!(it.texts("t"), ["hi", "yes"]);
    assert!(std::fs::read_to_string(&old).unwrap().starts_with("{\"core\":1"), "it is not carried over again");

    it.turn(|core| linked_delete(core, network, 1, "t", "1", false));
    assert_eq!((it.texts("t"), it.ends[&1].refusal), (vec!["yes"], None));
    it.wait(2000);
    assert!(!std::fs::read_to_string(&old).unwrap().contains("\"hi\""));
    it.turn(chats_end);
    opens(&mut it);
    it.begin(Some(&old));
    assert_eq!(it.turn(|core| linked_messages(core, network, "t", 9)).len(), 1);

    it.turn(|core| linked_sign_out(core, network, 90));
    assert!(it.rows.is_empty() && it.lines.is_empty());
    let cleared = std::fs::read_to_string(&old).unwrap();
    assert!(cleared.starts_with(r#"{"core":1,"db":""#));
    let cleared = Json::read(&cleared).unwrap();
    for key in ["chats", "messages"] {
        assert_eq!(cleared.get(key), Some(&json!({})), "a version before finds none of it either");
    }
    // Windows deletes no folder with an open database in it.
    drop(it);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn without_a_database_the_form_before_is_all_there_is_and_is_taken_in_later() {
    let folder = std::env::temp_dir().join(format!("uplink-core-{}-linked-alone", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let old = folder.join("chats.json").to_str().unwrap().to_owned();
    let network = LinkedService::Messenger;
    let mut it = Seat::new(network);
    it.begin(Some(&old));
    it.wait(MINUTE);
    assert!(!folder.join("chats.json").exists(), "nothing is written of an account nobody signed in to");
    it.signs_in();
    it.says(message("t", "1", "hi"));
    it.wait(10_000);
    it.turn(|core| linked_end(core, network));
    let mut it = Seat::new(network);
    it.turn(|core| core.database = Some(Database::open(None, core.now, false).unwrap()));
    it.begin(Some(&old));
    assert_eq!(it.turn(|core| linked_messages(core, network, "t", 9)).len(), 1);
    std::fs::remove_dir_all(folder).unwrap();
}

/// What the app holds is what there is, whatever happened, and it is told of it only where it changed.
#[test]
fn a_mirror_is_level_after_every_turn() {
    const CHATS: [&str; 6] = ["t", "T1-C1", "T2-D1", "guild:5:50", "guild:5:51", "1"];
    for network in LinkedService::ALL.iter().copied().filter(|it| !it.cookies().0.is_empty()) {
        for seed in 0..40 {
            let mut dice = Dice(seed * 91 + network as u64);
            let mut it = Seat::new(network);
            it.signs_in();
            for step in 0..150 {
                let chat = dice.of(&CHATS);
                match dice.below(17) {
                    0..=6 => {
                        let mut line = dice.map(3);
                        line.set("ev", dice.of(&EVENTS));
                        if dice.below(4) > 0 {
                            line.set("chat", chat);
                            line.set("id", dice.of(&["1", "2", "1.0", "T1-C1", "guild:5:51"]));
                        }
                        it.says(line.into());
                    }
                    7 => {
                        it.opened.insert(chat.into());
                        it.turn(|core| linked_open(core, network, vec![chat]));
                    }
                    8 => it.turn(|core| linked_send(core, network, step, chat, words("hi"))),
                    9 => it.turn(|core| linked_channels(core, network, step, dice.of(&["5", "T1"]), true)),
                    10 => it.turn(|core| linked_read(core, network, vec![chat], dice.of(&[LinkedReading::Chat, LinkedReading::Line]))),
                    11 => it.wait(dice.below(200_000) as i64),
                    12 => it.turn(|core| linked_load(core, network, step, chat, dice.below(2) == 0)),
                    13 => {
                        let off = if dice.below(2) == 0 { vec!["5", "T1"] } else { Vec::new() };
                        it.turn(|core| linked_chosen(core, network, off, Vec::new()));
                    }
                    _ => {
                        for asked in std::mem::take(&mut it.asked) {
                            let id = asked.get("id").unwrap().clone();
                            let went = dice.below(5) > 0;
                            it.says(json!({"id": id, "ok": went, "result": dice.json(4), "error": "no"}));
                        }
                    }
                }
                level(&mut it, seed, step);
            }
        }
    }
}

fn level(it: &mut Seat, seed: u64, step: i64) {
    let network = it.network;
    let is = it.device.turn(|core| rows_as_they_are(core, network));
    for (is, ours) in is.iter().zip(it.rows.values()) {
        assert_eq!(is, ours, "{network:?} {seed} {step}");
    }
    assert_eq!(is.len(), it.rows.len(), "{network:?} {seed} {step}");
    for chat in &it.opened {
        let held = it.lines.get(chat).cloned().unwrap_or_default();
        assert_eq!(held, it.device.turn(|core| linked_messages(core, network, chat, u32::MAX)), "{network:?} {seed} {step} {chat}");
    }
    assert!(it.device.seen.is_empty());
}

#[test]
fn searching_unopened_chats_reads_their_messages_without_subscribing_to_them() {
    use crate::search::linked::{SearchLinked, messages};
    let network = LinkedService::Messenger;
    // A new chat is streamed immediately. Only a chat from a previous run starts unopened.
    let database = Database::open(None, NOW, false).unwrap();
    let mut first = Seat::new(network);
    first.turn(|core| core.database = Some(database.clone()));
    first.begin(None);
    first.signs_in();
    first.says(message("t", "1", "first"));
    first.says(message("t", "2", "second"));
    first.turn(|core| linked_end(core, network));

    let mut it = Seat::new(network);
    it.turn(|core| core.database = Some(database));
    it.begin(None);
    assert!(it.rows.contains_key("t"));
    assert!(it.lines.is_empty() && it.opened.is_empty());
    let search = SearchLinked {
        place: "inbox:messenger:t".into(),
        network,
        chat: "t".into(),
        unread: 1,
        deep: false,
        deleted: vec!["2".into()],
        latest: None,
    };
    let got = it.turn(|core| messages(core, search, "Ann", false, "", "File"));
    assert_eq!(got.len(), 1);
    assert_eq!((got[0].text.as_str(), got[0].unread), ("first", true));
    assert!(it.lines.is_empty() && it.opened.is_empty());
    it.turn(|core| linked_open(core, network, vec!["t"]));
    assert_eq!(it.texts("t"), ["first", "second"]);
}

#[test]
fn a_put_away_keeps_changes_to_a_linked_chat_in_the_same_hour() {
    let folder = std::env::temp_dir().join(format!("uplink-core-{}-linked-put-away", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let old = folder.join("chats.json").to_str().unwrap().to_owned();
    let mut seat = Seat::new(LinkedService::Messenger);
    seat.turn(|core| core.database = Some(Database::open(None, core.now, false).unwrap()));
    seat.begin(Some(&old));
    seat.signs_in();
    seat.says(message("t", "1", "first"));
    seat.turn(|core| linked_keep_old_form(core, 0));
    assert!(std::fs::read_to_string(&old).unwrap().contains("first"));
    seat.says(message("t", "2", "second"));
    seat.turn(|core| linked_keep_old_form(core, HOUR));
    let body = std::fs::read_to_string(&old).unwrap();
    std::fs::remove_dir_all(folder).unwrap();
    assert!(body.contains("second"));
}
