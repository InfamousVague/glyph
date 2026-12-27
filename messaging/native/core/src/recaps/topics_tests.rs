//! Followed topics as they were recorded: how their messages are named, what is done to them, and what is suggested.
use super::suggest::{Changed, Said, Suggestions};
use super::tests::{hashed, n, recorded, s, yes};
use super::topics::{self, Place, Ref, Topic, Topics, may_be_in};
use crate::json;
use crate::json::Json;
use crate::strangers::codes;
use std::collections::HashMap;

const DAY: i64 = 1_797_595_200_000;

fn short(text: &str) -> String {
    hashed(text)[..16].into()
}

#[test]
fn what_may_hold_a_code_is_found_as_it_was() {
    let runs = recorded("topics", "runs");
    for one in recorded("topics", "guards") {
        let [word, found, text @ ..] = one.list().unwrap() else { panic!() };
        let texts: Vec<String> = match text {
            [text] => vec![s(text).into()],
            _ => runs.iter().map(|run| format!("{} {}", s(word), s(run))).collect(),
        };
        let now: String = texts.iter().map(|text| if codes::may_hold(text) { '1' } else { '0' }).collect();
        assert_eq!(now, s(found), "{one}");
    }
    // One that is found for certain, and nothing said, are in no topic either.
    for text in ["Your code is 482913", "Bestätigungscode: AB12", " \n", ""] {
        assert!(!may_be_in(text), "{text}");
    }
    assert!(may_be_in("Meet at gate 1234"));
}

#[test]
fn messages_are_named_as_they_were() {
    for one in recorded("topics", "named") {
        let of = |key: &str| one.get_str(key);
        let [chat, id, at] = one.get("at").unwrap().list().unwrap() else { panic!() };
        let place = match of("kind").unwrap() {
            "text" => {
                let people = one.get("people").unwrap().list().unwrap().iter().map(s).collect();
                Place::Text { group: of("group"), people, friend: of("friend") }
            }
            "linked" => Place::Linked { network: "signal", account: of("account").unwrap(), versions: 0 },
            "space" => Place::Space { room: of("room").unwrap() },
            _ => Place::Call { room: of("room").unwrap() },
        };
        let edited = one.get("edited").cloned().unwrap_or(Json::Null);
        let mine = one.get("mine").is_some_and(yes);
        let (from, words) = (of("from").unwrap(), of("words").unwrap());
        let it = Ref::of(place, &topics::Said { chat: s(chat), id: s(id), at: at.int().unwrap(), from, mine, words, edited });
        assert_eq!((&it.id[..16], &it.version[..16]), (of("id").unwrap(), of("version").unwrap()), "{one}");
    }
    let key = recorded_text("key");
    assert_eq!(Topics::key("this-device", None), key);
}

fn recorded_text(name: &str) -> &'static str {
    let all = Json::read(include_str!("../../vectors/recaps_v1.json")).unwrap();
    Box::leak(all.get("topics").unwrap().get_str(name).unwrap().to_owned().into_boxed_str())
}

fn read_ref(it: &Json) -> Ref {
    let text = json!([json!({"name": "", "refs": vec![it.clone()]})]).to_string();
    Topics::read(&text).unwrap().0.remove(0).refs.remove(0)
}

#[test]
fn topics_are_changed_as_they_were() {
    let all = Json::read(include_str!("../../vectors/recaps_v1.json")).unwrap();
    let refs: HashMap<&str, Ref> =
        all.get("topics").unwrap().get("refs").unwrap().members().iter().map(|(label, it)| (label.as_str(), read_ref(it))).collect();
    let mut topics = Topics::default();
    // How often each message was edited.
    let mut edits: HashMap<String, usize> = HashMap::new();
    let mut confirmed = 0;
    for one in recorded("topics", "done") {
        let [what, answer, kept] = one.list().unwrap() else { panic!() };
        let what = what.list().unwrap();
        let it = |at: usize| refs[s(&what[at])].clone();
        let name = what.get(1).map_or("", s);
        let now = |it: &Ref| {
            let last = refs.get(format!("{}/{}", it.message, edits.get(&it.message).unwrap_or(&0)).as_str());
            // One that nobody had seen since is no longer what they saw.
            last.cloned()
        };
        let did = match s(&what[0]) {
            "attach" => topics.attach(name, it(2), yes(&what[3]), &now),
            "review" => topics.review(name, it(2), &now),
            "confirm" => topics.confirm(name, it(2), it(3), yes(&what[4]), &now),
            "tell" => {
                let change = topics.named(name).unwrap().change.clone().unwrap();
                topics.may_tell(name, &change, &it(2), &now)
            }
            "read" => short(&Json::from(topics.lines()).to_string()) == s(answer),
            "take_out" => {
                topics.take_out(name, &it(2));
                false
            }
            "suggest" => {
                topics.suggest(name, yes(&what[2]));
                false
            }
            "dismiss" => {
                topics.dismiss(name, &it(2).version);
                false
            }
            "undo" => {
                topics.undo(name);
                false
            }
            "take" => {
                topics.take(&Json::read(name).unwrap().into_map());
                false
            }
            "edit" => {
                *edits.entry(name.into()).or_default() += 1;
                false
            }
            other => panic!("{other}"),
        };
        assert_eq!(did, s(&what[0]) == "read" || answer.bool().unwrap_or(false), "{one}");
        confirmed += usize::from(did && s(&what[0]) == "confirm");
        assert_eq!(short(&topics.written()), s(kept), "{one}: {}", topics.written());
        assert_eq!(Topics::read(&topics.written()).as_ref(), Some(&topics));
    }
    assert!(confirmed > 1);
}

#[test]
fn what_goes_with_a_topic_is_found_as_it_was() {
    for (round, one) in recorded("topics", "rounds").iter().enumerate() {
        let mut said: HashMap<String, (Ref, String)> = HashMap::new();
        let mut before: HashMap<String, Ref> = HashMap::new();
        let was: HashMap<&str, &str> =
            one.get("was").unwrap().list().unwrap().iter().map(|was| (s(&was.list().unwrap()[0]), s(&was.list().unwrap()[1]))).collect();
        let mut chats = Vec::new();
        for chat in one.get("chats").unwrap().list().unwrap() {
            let [network, chat, rows] = chat.list().unwrap() else { panic!() };
            let (network, chat) = (s(network), s(chat));
            let mut ids = Vec::new();
            // The first has a hundred messages more, before these.
            let first = if round == 0 { 100 } else { 0 };
            let filler: Vec<_> = (0..first)
                .map(|i| {
                    (
                        i,
                        format!("Show {}", i % 7),
                        format!("p{}", i % 3),
                        i as i64 * 60_000 + chat[1..].parse::<i64>().unwrap() * 1000,
                        i % 4 == 0,
                        false,
                    )
                })
                .collect();
            let rows = rows.list().unwrap().iter().enumerate().map(|(i, row)| {
                let [text, from, at, mine, edited] = row.list().unwrap() else { panic!() };
                (first + i, s(text).to_owned(), s(from).to_owned(), at.int().unwrap(), yes(mine), yes(edited))
            });
            for (i, words, from, at, mine, edited) in filler.into_iter().chain(rows) {
                let id = format!("{network}{}-{i}", &chat[1..]);
                let of = |words: &str, edited: bool| {
                    let account = format!("account of {network}");
                    let it = topics::Said { chat, id: &id, at: DAY + at, from: &from, mine, words, edited: edited.into() };
                    Ref::of(Place::Linked { network, account: &account, versions: 0 }, &it)
                };
                before.insert(id.clone(), of(was.get(id.as_str()).copied().unwrap_or(&words), edited && !was.contains_key(id.as_str())));
                let it = of(&words, edited);
                said.insert(id.clone(), (it, words));
                ids.push(id);
            }
            chats.push((network, chat, ids));
        }
        let ids = |topic: &Json, key: &str| -> Vec<Ref> {
            let named = |id: &Json| before[s(id).rsplit('/').next().unwrap()].clone();
            topic.get(key).and_then(Json::list).unwrap_or(&[]).iter().map(named).collect()
        };
        let topic = |topic: &Json| Topic {
            name: topic.get_text("name").unwrap(),
            refs: ids(topic, "refs"),
            change: if let [a, b] = &ids(topic, "change")[..] { Some((a.version.clone(), b.version.clone())) } else { None },
            suggests: yes(topic.get("suggest").unwrap()),
            dismissed: ids(topic, "dismissed").into_iter().map(|it| it.version).collect(),
        };
        let followed = Topics(one.get("topics").unwrap().list().unwrap().iter().map(topic).collect());
        assert_eq!(short(&followed.written()), one.get_str("kept").unwrap());
        // Those that may not be shown are none of its messages now.
        let mut found = Suggestions::new(&followed, &|it| said.get(&it.message).filter(|(_, words)| may_be_in(words)).cloned());
        for (network, chat, ids) in &chats {
            let named: Vec<_> = ids.iter().map(|id| || Some(said[id].0.clone())).collect();
            let rows = ids.iter().zip(&named).rev().map(|(id, named)| Said { at: said[id].0.at, words: &said[id].1, named });
            found.read(network, chat, rows);
        }
        for (name, was) in one.get("found").unwrap().members() {
            let hit = |hit: &super::suggest::Hit| {
                let flag = hit.changes.as_ref().map(|(_, how)| match how {
                    Changed::TimeAndPlace => "Time and place",
                    Changed::Time => "Time",
                    Changed::Place => "Place",
                    Changed::Date => "Date",
                    Changed::Plan => "Plan",
                });
                let before = hit.changes.as_ref().map(|(it, _)| it.message.as_str());
                json!([hit.it.message.as_str(), flag, before, hit.score as i64]).to_string()
            };
            let mut now: Vec<_> = found.of(name).iter().map(hit).collect();
            let mut then: Vec<_> = was.get("hits").unwrap().list().unwrap().iter().map(Json::to_string).collect();
            now.sort();
            then.sort();
            assert_eq!(now, then, "round {round} {name}");
            assert_eq!(found.changes(name), n(was.get("changes").unwrap()));
        }
        // A chat that is gone takes what was found in it along.
        for (network, chat, _) in &chats {
            found.forget(network, chat);
        }
        assert!(followed.0.iter().all(|topic| found.of(&topic.name).is_empty()));
    }
}

#[test]
fn only_what_a_topic_can_be_is_read_as_one() {
    for text in ["", "{}", "[7]", "[{\"name\":\"a\"}]", "[{\"name\":7,\"refs\":[]}]", "[{\"name\":\"a\",\"refs\":[[\"signal\"]]}]"] {
        assert_eq!(Topics::read(text), None, "{text}");
    }
    let it = json!(["signal", "s", "c", "m", 5, "r"]);
    let odd = json!([json!({"name": "a", "refs": vec![it.clone()], "change": 7, "suggest": 7, "dismissed": json!([7, "v"]), "new": 1})]);
    let topic = &Topics::read(&odd.to_string()).unwrap().0[0];
    assert_eq!((topic.change.clone(), topic.suggests, topic.dismissed.clone()), (None, true, vec!["v".to_owned()]));
    // Two hundred that were not wanted are remembered.
    let mut topics = Topics(vec![topic.clone()]);
    for i in 0..300 {
        topics.dismiss("a", &i.to_string());
    }
    assert_eq!((topics.0[0].dismissed.len(), topics.0[0].dismissed[0].as_str()), (200, "299"));
    // What was only on another device of theirs is theirs alone: its texts have other names here.
    let lines = json!({"r:a\u{1f}": json!(["text", "s", "c", "m", 5, "r"])}).into_map();
    topics.take(&lines);
    assert_eq!(topics.0[0].refs.len(), 1);
}

#[test]
fn a_change_is_confirmed_as_the_person_saw_it_and_a_recording_stays_here() {
    let of = |place: Place, id: &str, at: i64, words: &str| {
        Ref::of(place, &topics::Said { chat: "c", id, at, from: "jo", mine: false, words, edited: Json::Bool(false) })
    };
    let space = |id: &str, at: i64, words: &str| of(Place::Space { room: "100" }, id, at, words);
    let (first, then) = (space("1", 5, "At six"), space("2", 9, "At seven"));
    let mut all = Topics::default();
    for it in [first.clone(), then.clone(), of(Place::Call { room: "100" }, "0-9", 9, "At eight")] {
        assert!(all.attach("Dinner", it, false, &|it| Some(it.clone())));
    }
    // The second was edited since.
    let now = |it: &Ref| Some(if it.id == then.id { space("2", 9, "At noon") } else { it.clone() });
    assert!(!all.confirm("Dinner", first.clone(), then.clone(), false, &now) && all.0[0].change.is_none());
    assert!(all.confirm("Dinner", first, then.clone(), false, &|it| Some(it.clone())));
    // The other devices do not have the recording, and are not told of it.
    let lines = all.lines();
    assert_eq!((all.0[0].refs.len(), lines.0.len(), lines.0.iter().filter(|(key, _)| key.starts_with("r:")).count()), (3, 3, 2));

    // Of a chat the newest hundred are looked at.
    let mut found = Suggestions::new(&all, &|it| Some((it.clone(), "Dinner is by the harbour".into())));
    let named: Vec<_> = (0..150).map(|i: i64| move || Some(of(Place::Space { room: "200" }, &i.to_string(), 900 - i, "x"))).collect();
    let words = |i: usize| if i < 95 { "Nothing" } else { "Dinner by the harbour" };
    found.read("space", "200", named.iter().enumerate().map(|(i, named)| Said { at: 900 - i as i64, words: words(i), named }));
    assert_eq!(found.of("Dinner").iter().map(|hit| hit.it.message.as_str()).collect::<Vec<_>>(), ["95", "96", "97", "98", "99"]);
}
