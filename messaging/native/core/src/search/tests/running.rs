//! The search of a device, from outside: what the app is asked for, and what it is shown.
use crate::chats::{chat_delete_row, chat_in, chat_out, chats_delete};
use crate::net::tests::{bytes, feed};
use crate::open_chat::key;
use crate::running::QUESTIONS;
use crate::running::tests::Device;
use crate::search::*;
use crate::spaces::room::{room_take_old, rooms_forget};
use crate::wire::{In, Take};

const HOUR: i64 = 3_600_000;

/// Someone who searches, with what their app has to hand over.
struct Searching {
    device: Device,
    /// What the app hands over when it is asked, and what of a chat that is read whole.
    places: Vec<SearchPlace>,
    content: Vec<SearchContent>,
    threads: Vec<(&'static str, Vec<SearchMessage>)>,
    /// Who is blocked on Slack.
    blocked: Vec<&'static str>,
    /// Whether it lets the core wait.
    is_slow: bool,
    asks: u32,
    /// The names of what was asked of the app.
    asked: Vec<&'static str>,
}

fn place(name: &str, title: &str) -> SearchPlace {
    let (network, network_name) = if name.starts_with("inbox:") { ("slack", "Slack") } else { ("uplink", "Uplink") };
    SearchPlace {
        name: name.into(),
        title: title.into(),
        chat: None,
        room: None,
        me: String::new(),
        seed: String::new(),
        network: network.into(),
        network_name: network_name.into(),
        account: "mine".into(),
        is_conversation: false,
        is_group: false,
        group: None,
        people: Vec::new(),
        tag: None,
        read_to: 0,
        unread: false,
        is_apart: false,
        is_aside: false,
    }
}
fn friend(thread: i64, username: &str, name: &str) -> SearchPlace {
    let people = vec![SearchPerson { address: username.into(), name: name.into() }];
    let account = String::new();
    SearchPlace { chat: Some(thread), is_conversation: true, people, account, ..place(&format!("c:{thread}"), name) }
}
/// A text conversation of the phone, which the app alone can read.
fn texts(id: i64, number: &str, name: &str) -> SearchPlace {
    SearchPlace { chat: None, network: "sms".into(), network_name: "SMS".into(), ..friend(id, number, name) }
}
fn space(room: &str, name: &str) -> SearchPlace {
    SearchPlace { room: Some(room.into()), me: "me".into(), seed: format!("seed of {room}"), ..place(&format!("space:{room}"), name) }
}
fn message(key: &str, at: i64, who: &str, text: &str) -> SearchMessage {
    SearchMessage {
        key: key.into(),
        at,
        who: who.into(),
        name: who.into(),
        text: text.into(),
        files: Vec::new(),
        has_image: false,
        unread: false,
        is_apart: false,
        is_file: false,
    }
}
fn typed(text: &str) -> SearchSpec {
    SearchSpec { text: text.into(), filters: Vec::new(), kind: SearchKind::All, deep: false, scope: None }
}
fn asks(spec: SearchSpec) -> SearchAsk<'static> {
    SearchAsk { spec, only: None, picking: None, needle: "", trying: None, again: false, rows: Vec::new() }
}

impl Searching {
    fn new(file: Option<&str>) -> Self {
        let mut device = Device::new([]);
        device.now = 1000 * HOUR;
        if let Some(file) = file {
            let path = std::env::temp_dir().join(format!("uplink-core-{}-searching-{file}.db", std::process::id()));
            let _ = std::fs::remove_file(&path);
            device.file = path.to_str().map(Into::into);
            device.open_again();
        }
        let (places, content, threads, blocked, asked) = Default::default();
        let mut it = Self { device, places, content, threads, blocked, is_slow: false, asks: 0, asked };
        it.begin("me");
        it
    }
    fn begin(&mut self, profile: &str) {
        self.device.feed(1, feed!(search_answer));
        self.device.feed(2, feed!(search_library));
        self.device.turn(|core| search_begin(core, profile, vec![]));
    }
    fn restart(&mut self) {
        self.device.open_again();
        self.begin("me");
    }

    /// Answers what the app was asked since.
    fn serve(&mut self) {
        while let Some(it) = self.device.asked.pop() {
            let name = QUESTIONS[it.question as usize].name;
            self.asked.push(name);
            let said = match name {
                "search_fill" if self.is_slow => return self.device.asked.push(it),
                "search_fill" => {
                    let content = self.content.clone();
                    self.tell();
                    self.device.turn(|core| search_hand(core, content));
                    Some(bytes(true))
                }
                "search_thread" => {
                    let place = <&str>::take(&mut In::new(&it.given)).unwrap();
                    self.threads.iter().find(|it| it.0 == place).map(|it| bytes(it.1.clone()))
                }
                _ => continue,
            };
            self.device.answer(it.ticket, said.as_deref());
        }
    }
    /// Tells it what there is, before any of that is handed over.
    fn tell(&mut self) {
        let who = self.blocked.iter().map(|it| it.to_string()).collect();
        let (blocked, places) = (vec![SearchBlocked { network: "slack".into(), who }], self.places.clone());
        self.device.turn(|core| search_places(core, "You", blocked, places));
    }
    /// Lets it search on until it has nothing more to do for a while.
    fn settle(&mut self) {
        self.serve();
        for _ in 0..200 {
            self.device.wait(5, |_| {});
            self.serve();
        }
    }
    fn ask(&mut self, ask: SearchAsk) -> SearchAnswer {
        self.asks += 1;
        let number = self.asks;
        self.device.turn(|core| search_ask(core, number, ask));
        self.settle();
        let answer = self.answer();
        assert_eq!((answer.ask, answer.whole), (number, true));
        answer
    }
    fn answer(&self) -> SearchAnswer {
        search_answer(&self.device.core, true).unwrap()
    }
    /// What is found by some words, by place and key.
    fn find(&mut self, text: &str) -> Vec<String> {
        keys(&self.ask(asks(typed(text))))
    }
    fn library(&self) -> SearchLibrary {
        search_library(&self.device.core, true).unwrap()
    }
    fn chat_in(&mut self, address: &str, body: &str, at: i64) -> i64 {
        let thread = self.device.turn(|core| chat_in(core, address, body, at, true, None)).thread;
        self.device.turn(|core| crate::chats::chat_rows(core, thread, 1))[0].id
    }
}

fn keys(answer: &SearchAnswer) -> Vec<String> {
    answer.hits.iter().map(|it| format!("{} {}", it.place, it.key)).collect()
}

#[test]
fn a_friends_messages_are_found_as_they_come_and_go() {
    for file in [None, Some("friends")] {
        let mut it = Searching::new(file);
        let old = it.chat_in("@maya", "The harbor plan", 5 * HOUR);
        let thread = it.device.turn(|core| chat_out(core, "@maya", "See you at the harbor", Some(6 * HOUR), None, None));
        let maya = it.device.core.chats.moved_threads();
        assert!(maya.is_empty(), "the turn is over");
        let chat = it.device.turn(|core| crate::chats::chat_with(core, "@maya"));
        it.places = vec![friend(chat, "@maya", "Maya")];
        let place = format!("c:{chat}");
        assert_eq!(it.find("harbor"), [format!("{place} {}", key(thread)), format!("{place} {}", key(old))]);
        assert_eq!(it.find("maya harbor").len(), 2);
        // One that comes while it is searched is shown by itself.
        let new = it.chat_in("@maya", "Harbor!", 7 * HOUR);
        it.settle();
        assert_eq!(keys(&it.answer())[0], format!("{place} {}", key(new)));
        it.device.turn(|core| chat_delete_row(core, new));
        it.settle();
        assert_eq!(keys(&it.answer()).len(), 2);
        let mine = [SearchFilter::new(SearchField::From, "self", "You")].to_vec();
        let found = it.ask(asks(SearchSpec { filters: mine, ..typed("") }));
        assert_eq!((keys(&found).len(), &*found.hits[0].name, &*found.hits[0].who), (1, "You", "self"));
        it.restart();
        assert_eq!(it.find("plan"), [format!("{place} {}", key(old))]);
        it.places.clear();
        it.device.turn(|core| chats_delete(core, vec![chat]));
        it.settle();
        assert_eq!((keys(&it.answer()), it.device.core.search.index.has(Source::Friends, &chat.to_string())), (vec![], false));
    }
}

fn said_in(space: &str, words: &[(&str, &str, i64)]) -> impl Fn(&mut Core) {
    let rows: Vec<_> =
        words.iter().map(|(id, text, at)| crate::json!({"id": *id, "at": *at, "f": "ada", "n": "Ada", "x": *text}).to_string()).collect();
    let (file, space) = (format!("[{}]", rows.join(",")), space.to_owned());
    move |core| room_take_old(core, &space, Some(file.as_bytes()), None, vec![])
}

#[test]
fn a_spaces_messages_are_found_until_they_are_let_go_of() {
    for file in [None, Some("rooms")] {
        let mut it = Searching::new(file);
        it.places = vec![space("one", "Harbor"), space("two", "Beach")];
        it.device.turn(said_in("one", &[("1", "the plan", HOUR), ("2", "lunch", 2 * HOUR)]));
        it.device.turn(said_in("two", &[("3", "a plan", 3 * HOUR)]));
        assert_eq!(it.find("plan"), ["space:two 3", "space:one 1"]);
        assert_eq!((&*it.answer().hits[0].name, &*it.answer().hits[0].who), ("Ada", "ada"));
        assert_eq!(it.find("in:harbor "), ["space:one 2", "space:one 1"]);
        it.device.turn(rooms_forget);
        it.settle();
        assert_eq!(keys(&it.answer()), [""; 0]);
    }
}

#[test]
fn a_place_that_is_told_no_more_is_not_found_at_once() {
    let mut it = Searching::new(None);
    it.places = vec![space("one", "Harbor"), place("inbox:slack:a", "Beach")];
    it.device.turn(said_in("one", &[("1", "the plan", HOUR)]));
    it.content = vec![SearchContent { place: "inbox:slack:a".into(), messages: vec![message("m", 2 * HOUR, "u1", "their plan")] }];
    assert_eq!(it.find("plan"), ["inbox:slack:a m", "space:one 1"]);
    it.places.pop();
    it.tell();
    assert_eq!(keys(&it.answer()), ["space:one 1"]);
    // What the app handed over of it is let go of, and what is kept is not.
    assert!(!it.device.core.search.index.has(Source::Handed, "inbox:slack:a"));
    it.places.clear();
    it.tell();
    assert_eq!(it.answer().total, 0);
    assert!(it.device.core.search.index.has(Source::Rooms, "one"));
}

#[test]
fn what_someone_blocked_wrote_is_kept_no_longer_and_found_still() {
    let mut it = Searching::new(None);
    let bo = SearchPerson { address: "bo".into(), name: "Bo".into() };
    it.places =
        vec![SearchPlace { is_group: true, ..place("inbox:slack:a", "Beach") }, SearchPlace { people: vec![bo], ..place("inbox:slack:b", "Bo") }];
    // Bo writes under another address than the chat goes by.
    let said = |place: &str, at, who| SearchContent { place: place.into(), messages: vec![message("1", at, who, "a plan")] };
    it.content = vec![said("inbox:slack:a", 2, "ann"), said("inbox:slack:b", 1, "bo-2")];
    let from_bo = SearchFilter::new(SearchField::From, &id(crate::json!(["slack", "mine", "bo"])), "Bo");
    assert_eq!(keys(&it.ask(asks(SearchSpec { filters: vec![from_bo], ..typed("") }))), ["inbox:slack:b 1"]);
    let (both, digest) = (it.find("plan"), || SearchAsk { only: Some(SearchEffect::Digest), ..asks(typed("")) });
    ["inbox:slack:a", "inbox:slack:b"].iter().for_each(|at| it.device.turn(|core| search_mark(core, at, "1", SearchEffect::Digest, true)));
    assert_eq!(keys(&it.ask(digest())), both);
    it.blocked = vec!["bo-2"];
    it.tell();
    assert_eq!(keys(&it.answer()), both[..1]);
    assert_eq!(it.find("plan"), both);
    // Someone else signed in there has none of it.
    it.places.iter_mut().for_each(|it| it.account = "another".into());
    it.tell();
    assert_eq!(keys(&it.answer()), [""; 0]);
}

#[test]
fn rows_and_messages_make_one_list() {
    let mut it = Searching::new(None);
    it.places = vec![space("one", "Harbor")];
    it.device.turn(said_in("one", &[("1", "plan", HOUR), ("2", "the plan", 2 * HOUR)]));
    let row = |group: SearchKind, text| SearchRow { group: group as i32, at: 0, title: text, text, about: "" };
    let rows = || vec![row(SearchKind::Actions, "plan"), row(SearchKind::People, "nobody"), row(SearchKind::People, "plan b")];
    let answer = it.ask(SearchAsk { rows: rows(), ..asks(typed("plan")) });
    // The same words, first the message and then the action; one that begins with them; and one that has them.
    assert_eq!((answer.places, answer.total, keys(&it.answer())), (vec![3, 0, 2, 4], 4, vec!["space:one 1".into(), "space:one 2".into()]));
    // A filter is for messages alone.
    let answer = it.ask(SearchAsk { rows: rows(), ..asks(typed("in:harbor plan")) });
    assert_eq!((answer.places, answer.text, answer.filters[0].label.clone()), (vec![3, 4], "plan".into(), "Harbor".into()));
}

#[test]
fn what_is_typed_last_is_answered_and_the_rows_at_once() {
    let mut it = Searching::new(None);
    it.places = vec![place("inbox:slack:a", "Beach")];
    let many = (0..20_000).map(|n| message(&format!("m{n}"), n, "u1", if n % 2 == 0 { "even" } else { "odd" })).collect();
    it.content = vec![SearchContent { place: "inbox:slack:a".into(), messages: many }];
    assert_eq!(it.find("even").len(), 60);
    let ask = |it: &mut Searching, number, text| it.device.turn(|core| search_ask(core, number, asks(typed(text))));
    ask(&mut it, 7, "odd");
    // It takes more than one turn.
    assert_eq!(it.answer().total, 10_000);
    assert_eq!(it.answer().ask, 1);
    ask(&mut it, 8, "nothing");
    let mut asked = Vec::new();
    it.device.wait(100, |device| asked.push(search_answer(&device.core, true).unwrap().ask));
    asked.dedup();
    assert_eq!((asked, it.answer().total), (vec![1, 8], 0));
    // Asked again for news, the answer waits for that; the person does not.
    it.is_slow = true;
    it.device.turn(search_news);
    it.settle();
    it.device.turn(|core| search_ask(core, 9, SearchAsk { again: true, ..asks(typed("even")) }));
    it.settle();
    assert_eq!(it.answer().ask, 8);
    it.device.turn(|core| search_ask(core, 10, asks(typed("even"))));
    it.settle();
    assert_eq!((it.answer().ask, it.answer().total, it.answer().whole), (10, 10_000, false));
    it.is_slow = false;
    it.settle();
    assert_eq!((it.answer().ask, it.answer().whole), (10, true));
    // Nothing the app has is held on to after it.
    it.device.turn(search_end);
    assert!(search_answer(&it.device.core, true).is_none() && !it.device.core.search.index.has(Source::Handed, "inbox:slack:a"));
}

#[test]
fn a_chat_that_only_the_app_can_read_is_read_whole_for_one_search() {
    let mut it = Searching::new(None);
    it.places = vec![texts(1, "+15550100", "Tess"), texts(2, "+15550101", "Ned")];
    let latest = |place: &str, text: &str| SearchContent { place: place.into(), messages: vec![message("latest", 9, "", text)] };
    it.content = vec![latest("c:1", "see you"), latest("c:2", "bye")];
    it.threads = vec![("c:1", vec![message("sms:1", 5, "+15550100", "an older plan"), message("sms:2", 9, "self", "see you")])];
    assert_eq!(it.find("plan"), [""; 0]);
    // It may be hers, which reading it would tell.
    let picking = |field| SearchAsk { picking: Some(field), ..asks(typed("")) };
    let answer = it.ask(picking(SearchField::From));
    assert_eq!(answer.unsure.iter().map(|it| (&*it.place, &*it.filter.label)).collect::<Vec<_>>(), [("c:2", "Ned"), ("c:1", "Tess")]);
    let within = |place: &str| SearchSpec { scope: Some(place.into()), ..typed("") };
    let answer = it.ask(asks(within("c:1")));
    assert_eq!(keys(&answer), ["c:1 sms:2", "c:1 sms:1"]);
    assert_eq!((&*answer.hits[1].name, answer.failed, it.asked.contains(&"search_thread")), ("Tess", false, true));
    assert_eq!(it.find("plan"), [""; 0]);
    // What was tagged in it is found by that, also where nobody looks into it.
    it.ask(asks(within("c:1")));
    it.device.turn(|core| search_tag(core, "c:1", "sms:1", "Later"));
    it.restart();
    it.asked.clear();
    let own = SearchFilter::new(SearchField::Tag, "own:later", "Later");
    let answer = it.ask(asks(SearchSpec { filters: vec![own], ..typed("") }));
    assert_eq!((keys(&answer), &answer.hits[0].tags[..]), (vec!["c:1 sms:1".to_owned()], &["Later".to_owned()][..]));
    assert_eq!(it.asked.iter().filter(|it| **it == "search_thread").count(), 1);
    // One that can't be read says so.
    assert!(it.ask(asks(within("c:2"))).failed);
}

#[test]
fn values_come_with_how_much_each_finds() {
    let mut it = Searching::new(None);
    let section = SearchFilter::new(SearchField::Tag, "auto:work", "Work");
    it.places =
        vec![space("one", "Harbor"), SearchPlace { tag: Some(section), read_to: 5, ..place("inbox:slack:a", "Beach") }, space("three", "Empty")];
    it.device.turn(said_in("one", &[("1", "plan", HOUR)]));
    it.content = vec![SearchContent { place: "inbox:slack:a".into(), messages: vec![message("m", 2 * HOUR, "u1", "their plan")] }];
    let mut values = |field, needle: &'static str| {
        let answer = it.ask(SearchAsk { picking: Some(field), needle, ..asks(typed("plan")) });
        answer.values.iter().map(|it| (it.filter.label.clone(), it.count, it.place.clone(), it.newest.len())).collect::<Vec<_>>()
    };
    let of = |label: &str, count, place: &str| (label.to_owned(), count, place.to_owned(), count as usize);
    assert_eq!(values(SearchField::Place, ""), [of("Beach", 1, "inbox:slack:a"), of("Harbor", 1, "space:one"), of("Empty", 0, "space:three")]);
    assert_eq!(values(SearchField::Network, "sl"), [of("Slack", 1, "inbox:slack:a")]);
    assert_eq!(values(SearchField::Tag, ""), [of("Work", 1, "inbox:slack:a")]);
    assert_eq!(values(SearchField::From, "y"), [of("You", 0, "")]);
}

#[test]
fn a_saved_search_runs_by_itself_on_what_comes() {
    let mut it = Searching::new(None);
    it.places = vec![space("one", "Harbor")];
    it.device.turn(said_in("one", &[("1", "old plan", HOUR)]));
    let named = it.device.turn(|core| search_save(core, "Plans", typed("plan")));
    assert_eq!(named, SearchNamed::Saved);
    it.device.turn(|core| search_set(core, "Plans", SearchTrigger::Arrival, Some(SearchEffect::Digest)));
    it.settle();
    assert_eq!((it.library().runs, it.asked.len()), (false, 0));
    it.device.turn(|core| search_start(core, "Plans", true));
    it.settle();
    assert_eq!((it.library().runs, it.library().digest), (true, 0));
    let new = it.device.now;
    it.device.turn(said_in("one", &[("2", "new plan", new), ("3", "your code is 482913, plan", new), ("4", "lunch", new)]));
    it.settle();
    assert_eq!((it.library().digest, it.library().can_undo), (1, true));
    let digest = SearchAsk { only: Some(SearchEffect::Digest), ..asks(typed("")) };
    assert_eq!(keys(&it.ask(digest)), ["space:one 2"]);
    // Locked, it is nobody's: nothing runs and nothing is known.
    it.device.turn(|core| search_begin(core, "", vec![]));
    it.device.turn(said_in("one", &[("5", "another plan", new)]));
    it.settle();
    assert_eq!((it.library().searches.len(), it.library().digest), (0, 0));
    it.device.turn(|core| search_begin(core, "me", vec![]));
    it.settle();
    assert_eq!((it.library().searches.len(), it.library().digest), (1, 2));
    it.device.turn(search_undo);
    assert_eq!(it.library().digest, 1);
    // Another's are others'.
    it.device.turn(|core| search_begin(core, "someone else", vec![]));
    assert_eq!(it.library().searches.len(), 0);
}

#[test]
fn a_saved_search_is_tried_before_it_does_anything() {
    let mut it = Searching::new(None);
    it.places = vec![space("one", "Harbor")];
    let rows: Vec<_> = (0..70).map(|n| (n.to_string(), HOUR * (900 + n))).collect();
    it.device.turn(said_in("one", &rows.iter().map(|(id, at)| (&**id, "plan", *at)).collect::<Vec<_>>()));
    it.device.turn(|core| search_save(core, "Plans", typed("plan")));
    it.device.turn(|core| search_set(core, "Plans", SearchTrigger::Manual, Some(SearchEffect::Remind)));
    let tried = || SearchAsk { trying: Some("Plans"), ..asks(typed("")) };
    let answer = it.ask(tried());
    assert_eq!((answer.total, answer.others, answer.hits.len()), (70, 0, 60));
    assert_eq!(it.device.turn(search_apply), 70);
    it.settle();
    assert_eq!((it.answer().total, it.answer().others, it.library().reminders), (0, 70, 70));
    // They ring once, in one go, though nobody searches.
    it.device.turn(search_end);
    let ring = it.device.wake.unwrap();
    it.asked.clear();
    it.device.wait(ring - it.device.now, |_| {});
    it.settle();
    assert_eq!(it.asked, ["search_due"]);
}

#[test]
fn whatever_the_app_says_nothing_breaks() {
    let mut chance = super::Chance(9);
    let mut it = Searching::new(None);
    let odd = ["", "latest", "draft", "\n", "file:", "file::", "c:1", "self", "🚀", "\0", "a", "in:", "\u{feff}"];
    for _ in 0..200 {
        let mut some = || chance.text(&odd, 3);
        let mut one = friend(i64::from(some().len() as u32), &some(), &some());
        (one.name, one.room, one.group, one.read_to) = (some(), Some(some()), Some(some()), i64::MAX);
        one.chat = one.chat.filter(|it| it % 2 == 0);
        let said = message(&some(), if some().is_empty() { i64::MIN } else { i64::MAX }, &some(), &some());
        let content = SearchContent { place: one.name.clone(), messages: vec![said.clone(), SearchMessage { is_file: true, ..said }] };
        let spec = SearchSpec { scope: Some(some()), deep: true, ..typed(&some()) };
        let (name, tag) = (some(), some());
        (it.places, it.content) = (vec![one], vec![content]);
        it.device.turn(|core| search_ask(core, 1, SearchAsk { needle: &name, picking: (name.len() > 4).then_some(SearchField::From), ..asks(spec) }));
        it.settle();
        for hit in it.answer().hits {
            it.device.turn(|core| search_tag(core, &hit.place, &hit.key, &tag));
        }
        it.device.turn(search_apply);
    }
}
