use super::database::Shelved;
use super::dm::*;
use super::shelf::{MESSAGE, Memory, STATE, is_own};
use super::views::*;
use super::*;
use crate::crypto::tests::fix;
use crate::database::Database;
use crate::json;
use crate::json::Json;

/// What the Dart answered that did this before (its vectors are written by the app's recorder).
pub(super) fn recorded(part: &str) -> Json {
    let all = Json::read(include_str!("../../vectors/assistant_v1.json")).unwrap();
    all.get(part).unwrap().clone()
}

impl Json {
    pub(super) fn nth(&self, place: usize) -> &Self {
        &self.list().unwrap()[place]
    }
    pub(super) fn part(&self, key: &str) -> &Self {
        self.get(key).unwrap_or(&Self::Null)
    }
    pub(super) fn rows(&self) -> &[Self] {
        self.list().unwrap()
    }
    pub(super) fn word_at(&self, place: usize) -> &str {
        self.nth(place).str().unwrap_or_default()
    }
    pub(super) fn is_at(&self, place: usize) -> bool {
        self.nth(place) == &Self::Bool(true)
    }
}

pub(super) fn chat() -> Chat {
    Chat::new(Assistant::Claude, Box::new(Memory::from("claude", &[]).unwrap()))
}

fn ids<'a>(all: impl Iterator<Item = &'a Message>) -> Vec<&'a str> {
    all.map(|it| it.id.as_str()).collect()
}

/// Everything there is to see of a chat, as the recorder wrote it.
fn view(it: &Chat, now: i64) -> Json {
    let task = |task: &Message| {
        let (model, effort) = it.picks(&task.id);
        json!({
            "id": task.id.as_str(),
            "state": it.state(&task.id).json(),
            "away": it.is_away(&task.id),
            "thread": ids(it.thread(&task.id)),
            "picks": vec![model, effort],
            "quiet": it.quiet(&task.id, now),
            "ahead": it.ahead(&task.id) as i64,
        })
    };
    let mut ready = it.ready(now);
    ready.sort_unstable();
    json!({
        "messages": ids(it.messages().iter()),
        "tasks": it.tasks().map(task).collect::<Vec<_>>(),
        "running": it.count(TaskStatus::Running) as i64,
        "ready": ready,
        "last": it.last_ready(),
        "owed": it.owed() as i64,
    })
}

fn status(word: &str) -> TaskStatus {
    TaskStatus::named(word).unwrap()
}

/// The old form with its rows in the order of their names, which the Dart kept in the order they came.
fn sorted(text: &str) -> Json {
    let mut all = Json::read(text).unwrap().into_map();
    all.remove("core");
    for key in ["s", "a"] {
        let mut rows = all.get(key).unwrap().rows().to_vec();
        rows.sort_by_key(|it| it.get_text("k"));
        all.set(key, rows);
    }
    all.into()
}

#[test]
fn a_chat_goes_as_it_did_between_two_devices() {
    for run in recorded("chats").rows() {
        let mut it = chat();
        for step in run.part("log").rows() {
            let now = step.nth(0).int().unwrap();
            let args = step.nth(2);
            if step.word_at(1) == "view" {
                assert_eq!(view(&it, now), *args);
                continue;
            }
            let mut changed = true;
            match step.word_at(1) {
                "write" => {
                    let id = step.word_at(4);
                    fix(&id
                        .bytes()
                        .rev()
                        .take(6)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .map(|c| if c > b'9' { c - b'a' + 10 } else { c - b'0' })
                        .collect::<Vec<_>>());
                    let files = args.nth(4).map().cloned();
                    let draft = Draft {
                        text: args.word_at(0),
                        root: args.nth(1).str(),
                        is_its: args.word_at(2) == "claude",
                        progress: args.is_at(3),
                        files,
                        model: args.word_at(5),
                        effort: args.word_at(6),
                    };
                    assert_eq!(it.write(draft, now), id);
                }
                "say" => {
                    let mut state = it.state(args.word_at(0));
                    state.status = status(args.word_at(1));
                    state.runner = args.word_at(2).into();
                    state.doing = args.word_at(3).into();
                    state.cost = args.nth(4).real().unwrap();
                    state.heard = args.nth(5).int().unwrap();
                    if args.is_at(6) { it.say_live(state, now) } else { it.say(state, now) }
                }
                "archive" => {
                    changed = it.message(args.word_at(0)).is_some() && it.is_away(args.word_at(0)) != args.is_at(1);
                    it.put_away(args.word_at(0), args.is_at(1), now);
                }
                "here" => {
                    it.set_here(args.nth(0).str());
                    changed = step.is_at(7);
                }
                "heard" => changed = it.heard(args.nth(0), now),
                "retry" => {
                    it.retry();
                    changed = false;
                }
                "running" => {
                    it.say_running();
                    changed = false;
                }
                other => panic!("{other}"),
            }
            assert_eq!(changed, step.is_at(7), "{step}");
            // Each goes, or none does. Where something is said that did not go before, it is said as it is now, and the Dart
            // said it as it was then: after something newer of it too.
            let mut said = Vec::new();
            while !it.sends.is_empty() {
                for send in std::mem::take(&mut it.sends) {
                    it.sent(send.ticket, !step.is_at(3));
                    said.push((send.body, send.way));
                }
            }
            let row = |it: &Json| {
                let (kind, it) = it.members().first()?;
                Some((format!("{kind}{}", it.get_text("k")?), it.get("at")?.int()?))
            };
            let mut expected: Vec<(Json, TaskWay)> = Vec::new();
            for sent in step.nth(5).rows() {
                let body = sent.nth(0).clone();
                let way = match (sent.is_at(1), sent.is_at(2)) {
                    (true, _) => TaskWay::Kept,
                    (_, true) => TaskWay::Line,
                    _ if body.get("here").is_some() => TaskWay::Room,
                    _ => TaskWay::Now,
                };
                let is_older = |had: &(Json, TaskWay)| row(&had.0).zip(row(&body)).is_some_and(|(had, it)| had.0 == it.0 && had.1 > it.1);
                if !expected.iter().any(is_older) {
                    expected.push((body, way));
                }
            }
            if ["heard", "running"].contains(&step.word_at(1)) {
                for all in [&mut said, &mut expected] {
                    all.sort_by_key(|it| row(&it.0).map_or(it.0.to_string(), |it| it.0));
                }
            }
            assert_eq!(said.len(), expected.len(), "{step}");
            for (said, expected) in said.iter().zip(&expected) {
                let is_now = |it: (String, i64), was: (String, i64)| it.0 == was.0 && it.1 > was.1;
                assert!(said == expected || row(&said.0).zip(row(&expected.0)).is_some_and(|(it, was)| is_now(it, was)), "{said:?} {expected:?}");
            }
        }
        assert_eq!(sorted(&it.old_form()), sorted(run.part("kept").str().unwrap()));
        // Read again by another start of the app: from its rows, and from the old form.
        let blocks = it.commit();
        assert!(blocks.iter().all(|it| is_own(&it.name)));
        let now = run.part("log").rows().last().unwrap().nth(0).int().unwrap();
        let again = Chat::new(Assistant::Claude, Box::new(Memory::from("claude", &blocks).unwrap()));
        let mut old = chat();
        assert!(old.read_old(run.part("kept").str().unwrap()));
        assert_eq!(view(&old, now), *run.part("again"));
        assert_eq!(again.messages(), it.messages());
        assert_eq!(again.away, it.away);
    }
}

fn message(id: &str, at: i64, more: &[(&str, Json)]) -> Json {
    let mut it = json!({"i": id, "b": "me", "t": "x", "at": at}).into_map();
    more.iter().for_each(|(key, more)| it.set(key, more.clone()));
    json!({"m": it})
}
fn standing(task: &str, status: &str, at: i64, doing: &str) -> Json {
    json!({"s": json!({"k": task, "s": status, "at": at, "w": "desk", "d": doing})})
}
fn write(it: &mut Chat, words: &str, root: Option<&str>, now: i64) -> String {
    it.write(Draft { text: words, root, ..Draft::default() }, now)
}

#[test]
fn whatever_was_kept_is_read_as_it_was() {
    const NOW: i64 = 1_700_000_000_000;
    for row in recorded("kept").rows() {
        let mut it = chat();
        let text = row.part("text").str().unwrap();
        it.read_old(text);
        if text.contains(r#""s":"no""#) {
            // The Dart read nothing past the first list that was none.
            assert!(it.is_away("a"));
            continue;
        }
        assert_eq!(view(&it, NOW), *row.part("view"), "{row}");
        it.say(Standing { status: TaskStatus::Stopped, cost: 0.0, ..it.state("a") }, NOW);
        // The Dart let go of what a newer version said, and kept half a letter.
        let kept = it.old_form().replace(r#","later":{"z":[1]}"#, "");
        let written = row.part("written").str().unwrap().replace("\\ud83d", "\u{fffd}");
        assert_eq!(sorted(&kept), sorted(&written), "{row}");
    }
}

#[test]
fn past_so_many_messages_the_oldest_tasks_go_with_their_threads() {
    let mut it = chat();
    for n in 0..640 {
        let (id, at, root) = (format!("m{n}"), 1000 + n, format!("m{}", n - n % 5));
        let more = [("r", root.into())];
        it.heard(&message(&id, at, if n % 5 == 0 { &[] } else { &more }), n);
        if n % 5 == 0 {
            it.heard(&json!({"s": json!({"k": id.as_str(), "s": "done", "at": at}), "a": json!({"k": id, "on": 1, "at": 5})}), n);
        }
    }
    let was = recorded("overflow");
    let left: Vec<_> = it.messages().iter().map(|it| Json::Int(it.id[1..].parse().unwrap())).collect();
    assert_eq!(Json::from(left), *was.part("messages"));
    for (part, now) in [("states", it.states.keys().collect::<Vec<_>>()), ("away", it.away.keys().collect())] {
        let mut then: Vec<_> = was.part(part).rows().iter().map(|it| it.str().unwrap()).collect();
        then.sort_unstable();
        assert_eq!(now, then);
    }
    // What is said of tasks that never come is not held for ever either.
    for n in 0..3000 {
        it.heard(&standing(&format!("none{n}"), "done", n, ""), n);
        it.heard(&json!({"a": json!({"k": format!("none{n}"), "on": 1, "at": n})}), n);
        it.heard(&message(&format!("late{n}"), 5000 + n, &[("r", "none".into())]), n);
    }
    assert!(it.messages().len() <= 600 && it.states.len() <= 1200 && it.away.len() <= 1200);
}

#[test]
fn a_message_is_cut_where_it_is_too_long() {
    for row in recorded("cut").rows() {
        let files = row.is_at(1).then(|| json!({"s": "a"}).into_map());
        let mut it = chat();
        let id = it.write(Draft { text: &"x".repeat(row.nth(0).int().unwrap() as usize), files, ..Draft::default() }, 5);
        let text = &it.message(&id).unwrap().text;
        assert_eq!((crate::text::units::length(text) as i64, text.ends_with('…')), (row.nth(2).int().unwrap(), row.is_at(3)));
    }
}

#[test]
fn the_list_and_the_thread_say_what_they_did() {
    for row in recorded("lists").rows() {
        let now = row.nth(0).int().unwrap();
        let mut it = chat();
        for (kind, rows) in row.nth(1).members() {
            for one in rows.rows() {
                it.heard(&Json::Map(json::Map(vec![(kind.clone(), one.clone())])), one.part("at").int().unwrap());
            }
        }
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        let listed = it.listed(0);
        let line = match &listed.line {
            Line::Asking(1) => "Waiting for your answer".into(),
            Line::Asking(n) => format!("Waiting for your answers: {n}"),
            Line::Working(n) => format!("Working on {n} task{}", plural(*n)),
            Line::Nothing => "Give Claude a task".into(),
            Line::Said(words) => words.clone(),
        };
        assert_eq!((line.as_str(), listed.unread as i64, listed.last_is_mine), (row.word_at(2), row.nth(3).int().unwrap(), row.is_at(4)), "{row}");
        let shown = it.messages().iter().map(|it| it.id.as_str()).filter(|id| it.is_in(it.task_of(id), TaskView::All));
        assert!(shown.eq(row.nth(8).rows().iter().map(|it| it.str().unwrap())), "{row}");
        for task in row.nth(5).rows() {
            assert_eq!(it.status(task.word_at(0)).is_open(), task.is_at(3), "{task}");
            let busy = it.busy(Some(task.word_at(0)), now);
            let words = busy.as_ref().map(|it| match it {
                Busy::Waiting(0) => "Waiting for a computer".into(),
                Busy::Waiting(n) => format!("In line behind {n} other task{}", plural(*n)),
                Busy::Thinking => "Claude is thinking…".into(),
                Busy::Working => "Claude is working…".into(),
                Busy::On(doing) => format!("Claude is working · {doing}"),
                Busy::Quiet(who, minutes) => format!("No word from {who} for {minutes} min · reply to carry it on"),
                Busy::Tasks(_) => panic!("that is no thread"),
            });
            assert_eq!((words.as_deref(), busy.is_some_and(|it| it.is_live())), (task.nth(1).str(), task.is_at(2)), "{task}");
        }
        let all = it.busy(None, now).map(|it| if let Busy::Tasks(n) = it { format!("Working on {n} task{}", plural(n)) } else { panic!() });
        assert_eq!((all.as_deref(), it.count(TaskStatus::Asking) as i64), (row.nth(6).str(), row.nth(7).int().unwrap()));
    }
}

#[test]
fn a_new_message_writes_one_row_and_no_more() {
    let database = Database::open(None, 0, false).unwrap();
    let open = || Chat::new(Assistant::Codex, Box::new(Shelved(database.clone(), "codex".into())));
    let mut it = open();
    let (task, state) = (message("a", 5, &[]).part("m").clone(), standing("a", "done", 6, "").part("s").clone());
    let old = json!({"m": vec![task], "s": vec![state], "a": Vec::<Json>::new()});
    assert!(it.read_old(&old.to_string()));
    it.commit();
    let rows = || database.one::<i64>("SELECT total_changes()", [], |row| row.get(0)).unwrap();
    let before = rows();
    let id = write(&mut it, "Hello", None, 9);
    it.commit();
    assert_eq!(rows() - before, 1);
    // What a task does now is told and not kept.
    it.say_live(Standing { doing: "Thinking".into(), ..it.state("a") }, 10);
    it.commit();
    assert_eq!(rows() - before, 1);
    // Nor is it where another device tells it.
    let row = |at, doing| standing("a", "running", at, doing);
    it.heard(&row(20, "Thinking"), 20);
    it.commit();
    let before = rows();
    it.heard(&row(21, "Running ls"), 21);
    it.commit();
    assert_eq!((rows() - before, it.state("a").doing.as_str()), (0, "Running ls"));
    let again = open();
    assert_eq!((ids(again.messages().iter()), again.status("a")), (vec!["a", &id], TaskStatus::Running));
    // Another chat has rows of its own.
    assert!(Chat::new(Assistant::Claude, Box::new(Shelved(database.clone(), "claude".into()))).messages().is_empty());
}

#[test]
fn the_old_form_is_read_once_and_again_where_an_older_version_wrote_it() {
    let mut it = chat();
    let old = |ids: &[&str]| json!({"m": ids.iter().map(|id| message(id, 5, &[]).part("m").clone()).collect::<Vec<_>>()}).to_string();
    assert!(it.read_old(&old(&["a", "b"])));
    let ours = it.old_form();
    let id = write(&mut it, "Hello", None, 9);
    assert!(it.read_old(&ours), "it is what this version wrote, and older than the rows");
    assert_eq!(ids(it.messages().iter()), ["a", "b", &id]);
    assert!(it.read_old(&old(&["c"])));
    assert_eq!(ids(it.messages().iter()), ["c"]);
    assert!(!it.read_old("nonsense"));
    assert_eq!(ids(it.messages().iter()), ["c"]);
    let mut blocks = it.commit();
    blocks.retain(|it| it.bytes.is_some());
    let mut again = Chat::new(Assistant::Claude, Box::new(Memory::from("claude", &blocks).unwrap()));
    assert!(again.read_old(&ours));
    assert_eq!(ids(again.messages().iter()), ["c"]);
}

#[test]
fn of_two_sayings_the_newer_stays() {
    let mut it = chat();
    assert!(it.heard(&standing("a", "running", 20, ""), 1));
    assert!(!it.heard(&standing("a", "done", 20, ""), 2) && !it.heard(&standing("a", "done", 19, ""), 2));
    assert_eq!(it.status("a"), TaskStatus::Running);
    // Its own clock may be behind: what it says goes after all it knows of.
    it.say(Standing { status: TaskStatus::Done, ..it.state("a") }, 3);
    assert_eq!(it.state("a").at, 21);
    let away = |on: i64, at: i64| json!({"a": json!({"k": "a", "on": on, "at": at})});
    assert!(it.heard(&away(1, 5), 4) && !it.heard(&away(0, 5), 4) && it.is_away("a"));
    // A message never changes.
    assert!(it.heard(&message("a", 7, &[]), 5) && !it.heard(&message("a", 9, &[("t", "other".into())]), 6));
    assert_eq!(it.message("a").unwrap().text, "x");
}

#[test]
fn a_reply_opens_a_finished_task_again() {
    let mut it = chat();
    let task = write(&mut it, "Do it", None, 100);
    for status in [TaskStatus::Done, TaskStatus::Asking, TaskStatus::Failed, TaskStatus::Stopped] {
        it.say(Standing { status, doing: "x".into(), ..it.state(&task) }, 200);
        it.put_away(&task, true, 200);
        assert!(!it.reply(&task, Draft { text: "Go on", ..Draft::default() }, 300));
        assert_eq!((it.status(&task), it.state(&task).doing.as_str(), it.is_away(&task)), (TaskStatus::Waiting, "", false));
    }
    // One that runs goes on, unless nothing was heard of its computer for a while.
    it.say(Standing { status: TaskStatus::Running, ..it.state(&task) }, 1000);
    write(&mut it, "More", Some(&task), 1001);
    assert_eq!(it.status(&task), TaskStatus::Running);
    write(&mut it, "Still there?", Some(&task), 100_000);
    assert_eq!(it.status(&task), TaskStatus::Waiting);
    let reply = it.thread(&task).last().unwrap().id.clone();
    assert!(it.reply(&reply, Draft { text: " Stop\n", ..Draft::default() }, 100_001), "it is to be stopped");
    assert!(it.messages().iter().all(|it| it.root.is_none() || it.root.as_ref() == Some(&task)));
}

#[test]
fn what_could_not_go_goes_first_when_something_can() {
    let mut it = chat();
    let bodies = |it: &mut Chat, went: bool| {
        let mut all = Vec::new();
        while !it.sends.is_empty() {
            for send in std::mem::take(&mut it.sends) {
                it.sent(send.ticket, went);
                all.push(send.body.members()[0].1.get_text("i").or(send.body.members()[0].1.get_text("k")).unwrap());
            }
        }
        all
    };
    let first = write(&mut it, "a", None, 100);
    let second = write(&mut it, "b", None, 101);
    it.say(it.state(&first), 102);
    assert_eq!(bodies(&mut it, false), [first.as_str(), &second, &first]);
    assert_eq!(it.owed(), 3);
    it.say(Standing { status: TaskStatus::Done, ..it.state(&first) }, 103);
    assert_eq!(bodies(&mut it, false).len(), 1);
    assert_eq!(it.owed(), 3, "only the newest saying of it is owed");
    let third = write(&mut it, "c", None, 104);
    assert_eq!(bodies(&mut it, true), [third.as_str(), &first, &second, &first]);
    assert_eq!(it.owed(), 0);
    // Never more than so many.
    (0..500).for_each(|n| drop(write(&mut it, "x", None, 200 + n)));
    bodies(&mut it, false);
    assert_eq!(it.owed(), 400);
}

#[test]
fn an_answer_never_stands_before_what_it_answers() {
    let mut it = chat();
    let task = write(&mut it, "Do it", None, 500);
    let answer = it.write(Draft { text: "Done.", root: Some(&task), is_its: true, ..Draft::default() }, 400);
    let next = write(&mut it, "More", Some(&task), 400);
    assert_eq!(ids(it.messages().iter()), [&task, &answer, &next]);
    assert_eq!(it.messages().iter().map(|it| it.at).collect::<Vec<_>>(), [500, 501, 502]);
}

#[test]
fn what_a_newer_version_says_stays_with_it() {
    let mut it = chat();
    it.heard(&message("a", 5, &[("later", 7.into()), ("mo", "opus".into())]), 6);
    let mut state = standing("a", "running", 5, "").part("s").clone().into_map();
    state.set("later", "x");
    it.heard(&json!({"s": state}), 6);
    it.say(Standing { status: TaskStatus::Done, ..it.state("a") }, 7);
    let all = Json::read(&it.old_form()).unwrap();
    assert_eq!(all.part("m").nth(0).get("later"), Some(&Json::Int(7)));
    assert_eq!((all.part("s").nth(0).get_str("later"), all.part("s").nth(0).get_str("s")), (Some("x"), Some("done")));
}

#[test]
fn a_device_that_asks_is_told_the_newest_and_all_of_the_rest() {
    let mut it = chat();
    for n in 0..300 {
        it.heard(&message(&format!("m{n}"), n, &[]), n);
    }
    it.heard(&standing("m0", "done", 5, ""), 5);
    it.set_here(Some("desk"));
    it.sends.clear();
    it.heard(&json!({"ask": 1}), 400);
    it.heard(&json!({"ask": 1}), 401);
    let said: Vec<_> = it.sends.iter().map(|it| (it.way, it.body.members()[0].0.clone())).collect();
    assert_eq!(said.len(), 202, "two that ask at once are told once");
    assert_eq!(said[0], (TaskWay::Room, "here".into()));
    assert_eq!(said.iter().filter(|it| it.1 == MESSAGE).count(), 200);
    assert_eq!(said.last(), Some(&(TaskWay::Now, STATE.into())));
    assert_eq!(it.sends[1].body.part("m").get_str("i"), Some("m100"));
    assert!(it.sends[1..].iter().all(|it| it.kind == if it.body.get("s").is_some() { "claude-dm-live" } else { "claude-dm" }));
}

/// Numbers that look like chance and are the same each time.
pub(super) struct Dice(pub u64);
impl Dice {
    pub(super) fn roll(&mut self, sides: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % sides
    }
    /// Something made of the words given, and of whatever else JSON can hold.
    pub(super) fn json(&mut self, words: &[&str], depth: u32) -> Json {
        match self.roll(if depth == 0 { 8 } else { 11 }) {
            0 => Json::Null,
            1 => Json::Bool(self.roll(2) == 0),
            2 => Json::Int([0, 1, -1, i64::MAX, i64::MIN, 5][self.roll(6)]),
            3 => Json::Real([0.5, -1e300, 1e300, 1.0][self.roll(4)]),
            4..8 => words[self.roll(words.len())].into(),
            8 => (0..self.roll(4)).map(|_| self.json(words, depth - 1)).collect::<Vec<_>>().into(),
            _ => Json::Map(json::Map((0..self.roll(7)).map(|_| (words[self.roll(words.len())].into(), self.json(words, depth - 1))).collect())),
        }
    }
}

#[test]
fn whatever_another_device_says_breaks_nothing() {
    let words = [
        "m",
        "s",
        "a",
        "here",
        "ask",
        "i",
        "b",
        "t",
        "at",
        "r",
        "p",
        "f",
        "k",
        "w",
        "off",
        "on",
        "d",
        "h",
        "c",
        "running",
        "",
        "\u{1f600}",
        "claude",
        "../x",
    ];
    let mut dice = Dice(7);
    let mut it = chat();
    for n in 0..20_000 {
        let body = match dice.roll(3) {
            0 => dice.json(&words, 3),
            1 => Json::from(json::Map(vec![(words[dice.roll(5)].into(), dice.json(&words, 2))])),
            _ => {
                let mut row = json!({"i": words[dice.roll(24)], "k": words[dice.roll(24)], "t": "x", "at": n}).into_map();
                (0..3).for_each(|_| row.set(words[dice.roll(24)], dice.json(&words, 1)));
                Json::from(json::Map(vec![(["m", "s", "a", "here"][dice.roll(4)].into(), row.into())]))
            }
        };
        it.heard(&Json::read(&body.to_string()).unwrap(), n);
        let task = words[dice.roll(24)];
        match dice.roll(6) {
            0 => drop(write(&mut it, task, Some(task), n)),
            1 => it.put_away(task, dice.roll(2) == 0, n),
            2 => it.stop(task, n),
            _ => {}
        }
        if n % 100 == 0 {
            view(&it, n);
            it.busy(Some(task), n);
            it.listed(n);
        }
        for send in std::mem::take(&mut it.sends) {
            it.sent(send.ticket, dice.roll(2) == 0);
        }
    }
    let mut again = chat();
    assert!(again.read_old(&it.old_form()));
    assert_eq!(again.messages(), it.messages());
}

#[test]
fn a_new_device_sees_each_task_with_its_current_status() {
    let mut source = chat();
    for (id, at) in [("a", 1), ("b", 2), ("c", 3)] {
        source.heard(&message(id, at, &[]), at);
    }
    source.heard(&standing("a", "done", 4, ""), 4);
    source.heard(&standing("c", "stopped", 5, ""), 5);
    source.heard(&json!({"ask": 1}), 6);

    let mut receiver = chat();
    let mut delivered = Vec::new();
    for packet in &source.sends {
        assert_eq!(packet.way, TaskWay::Now);
        receiver.heard(&packet.body, 7);
        if let Some(id) = packet.body.part("m").get_str("i") {
            delivered.push(id);
            assert_eq!(receiver.status(id), source.status(id), "{id}");
        }
    }
    assert_eq!(delivered, ["a", "b", "c"]);
    assert_eq!(receiver.status("a"), TaskStatus::Done);
    assert_eq!(receiver.status("b"), TaskStatus::Waiting);
    assert_eq!(receiver.status("c"), TaskStatus::Stopped);
    assert_eq!(source.sends.len(), 5);
}

#[test]
fn a_new_device_sees_each_task_after_the_status_send_finishes() {
    use super::engine::{assistant_begin, assistant_heard};
    use crate::running::tests::Device;

    for (sent, reopen, count) in [(true, false, 1), (false, false, 0), (true, true, 0)] {
        let mut device = Device::new([]);
        let who = Assistant::Claude;
        device.turn(|core| assistant_begin(core, who, "owner"));
        for row in [message("a", 1, &[]), standing("a", "done", 2, "")] {
            device.turn(|core| assistant_heard(core, who, &row.to_string()));
        }
        device.asked.clear();
        device.turn(|core| assistant_heard(core, who, r#"{"ask":1}"#));
        assert_eq!(device.asked.len(), 1);
        let status = device.asked.pop().unwrap();
        if reopen {
            device.turn(|core| assistant_begin(core, who, "other"));
            device.asked.clear();
        }
        device.answer(status.ticket, Some(&[u8::from(sent)]));
        assert_eq!(device.asked.len(), count);
    }
}
