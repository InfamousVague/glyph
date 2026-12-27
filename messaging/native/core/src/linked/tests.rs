use super::check::*;
use super::cookies::{cookies_in, token_in};
use super::layout::*;
use super::links::*;
use super::message::file_number;
use super::*;
use crate::json;

/// What the Dart answered that did this before.
pub(super) fn recorded() -> Json {
    Json::read(include_str!("../../vectors/linked_v1.json")).unwrap()
}

impl Json {
    pub(crate) fn at(&self, place: usize) -> &Self {
        &self.list().unwrap()[place]
    }
    pub(crate) fn all(&self, key: &str) -> &[Self] {
        self.get(key).unwrap().list().unwrap()
    }
    /// A text at a place of a list; empty for none.
    pub(crate) fn says(&self, place: usize) -> &str {
        self.at(place).str().unwrap_or_default()
    }
    pub(crate) fn number(&self, place: usize) -> i64 {
        self.at(place).int().unwrap()
    }
    pub(crate) fn is(&self, place: usize) -> bool {
        self.at(place) == &Json::Bool(true)
    }
}

pub(super) fn texts(all: &[impl AsRef<str>]) -> Json {
    all.iter().map(|it| it.as_ref().to_owned()).collect::<Vec<_>>().into()
}
pub(super) fn or_null(one: Option<impl Into<Json>>) -> Json {
    one.map_or(Json::Null, Into::into)
}

#[test]
fn cookies_are_found_as_before() {
    for it in recorded().all("cookies") {
        let pasted = it.at(0).text().unwrap();
        let wanted: Vec<_> = it.at(1).list().unwrap().iter().filter_map(Json::str).collect();
        let found: Vec<Json> = cookies_in(&pasted, wanted.clone()).into_iter().map(|it| json!([it.name, it.value])).collect();
        assert_eq!(Json::List(found), *it.at(2), "{pasted:?} {wanted:?}");
        assert_eq!(or_null(token_in(&pasted)), *it.at(3), "{pasted:?}");
    }
}

#[test]
fn the_human_check_asks_and_judges_as_before() {
    let recorded = recorded();
    let questions = recorded.all("questions");
    let asked = |it: &Json| check_question(it.says(0), it.says(1), it.number(2) as u32);
    for it in questions {
        let ours = asked(it);
        assert_eq!(format!("{:?}", ours.kind).to_lowercase(), it.says(3));
        assert_eq!((ours.text.as_str(), texts(&ours.answers)), (it.says(4), it.at(5).clone()));
    }
    let messages = recorded.all("messages");
    assert_eq!([false, true].map(|again| check_words(&asked(&questions[0]).text, again)), [0, 1].map(|at| messages[at].str().unwrap()));
    for it in recorded.all("words") {
        assert_eq!(texts(&plain_words(it.says(0))), *it.at(1), "{it}");
    }
    for it in recorded.all("passes") {
        assert_eq!(check_passes(asked(&questions[it.number(0) as usize]), it.says(1)), it.is(2), "{it}");
    }
}

#[test]
fn chats_are_linked_as_before() {
    let recorded = recorded();
    for run in recorded.all("links") {
        // The names of people come from a dice there, so they are told apart here by the order they came in.
        let mut kept = String::new();
        let mut names: Vec<(String, String)> = Vec::new();
        for (n, step) in run.list().unwrap().iter().enumerate() {
            let (address, other) = (step.says(1), step.says(2));
            let named =
                |names: &[(String, String)], theirs: &str| names.iter().find(|it| it.1 == theirs).map_or("nobody".to_owned(), |it| it.0.clone());
            let person = named(&names, step.says(3));
            let now = n as i64;
            match step.number(0) {
                0 | 1 => {
                    kept = chats_linked(&kept, address, other, &format!("p{n}"), now);
                    let ours = chat_people(&kept).into_iter().find(|it| it.chats.iter().any(|it| it == address)).unwrap().id;
                    names.retain(|it| it.0 != ours);
                    names.push((ours, step.says(4).into()));
                }
                2 => kept = chat_unlinked(&kept, address, now),
                3 => kept = chats_separated(&kept, &person, now),
                4 => kept = chat_chosen(&kept, &person, address, now),
                _ => {}
            }
            let after = step.at(5);
            let people = chat_people(&kept);
            assert_eq!(people.len(), after.at(0).list().unwrap().len(), "{step}");
            for (at, ours) in people.iter().enumerate() {
                assert_eq!(ours.id, named(&names, after.at(0).at(at).says(0)));
                assert_eq!(texts(&ours.chats), *after.at(0).at(at).at(1), "{step}");
                assert_eq!(or_null(ours.chosen.clone()), *after.at(1).at(at), "{step}");
            }
            for (address, person) in
                ["telegram:1", "discord:2", "text:jo", "slack:T1-D1", "signal:x", "text:+1555"].iter().zip(after.at(2).list().unwrap())
            {
                let ours = people.iter().find(|it| it.chats.iter().any(|it| it == address)).map(|it| it.id.clone());
                assert_eq!(ours, person.str().map(|it| named(&names, it)), "{step}");
            }
        }
    }
    for it in recorded.all("joined") {
        assert_eq!(chat_links_joined(it.says(0), it.says(1)), it.says(2));
        assert_eq!(chat_links_joined(it.says(1), it.says(0)), it.says(2));
    }
}

#[test]
fn a_workspace_keeps_its_layout_key_and_group_ids() {
    let key = channel_layout_key("discord:100");
    assert_eq!(key, "workspace_layout:discord:100");
    assert_eq!(channel_layout_workspace(&key).as_deref(), Some("discord:100"));
    assert_eq!(channel_layout_workspace("other"), None);
    assert_eq!([0, 1, 35, 36, 1763200008123456].map(channel_group_id), ["own:0", "own:1", "own:z", "own:10", "own:hd02wgd0lc"]);
}

#[test]
fn a_workspace_is_arranged_as_before() {
    for run in recorded().all("layouts") {
        let placed = |it: &Json| PlacedChannel {
            id: it.says(0).into(),
            group: it.says(1).into(),
            group_name: it.says(2).into(),
            group_position: it.number(3),
            position: it.number(4),
            name: it.says(5).into(),
            voice: it.is(6),
        };
        let drawn = |kept: &str| channel_groups(kept, run.at(0).list().unwrap().iter().map(placed).collect());
        let steps = run.at(1).list().unwrap();
        let mut kept = steps[0].at(2).to_string();
        for step in steps {
            if let Some(did) = step.at(0).list() {
                let (did, channel, group) = (step.at(0), did[1].str().unwrap(), did[2].str().unwrap());
                let (at, to, name) = (did.number(4) as u32, did.number(5) as u32, did.says(6));
                kept = match did.number(0) {
                    0 | 1 => channel_moved(&kept, drawn(&kept), channel, group, did.at(3).str()),
                    2 => channel_group_moved(&kept, drawn(&kept), group, at),
                    3 | 4 => channel_row_moved(&kept, drawn(&kept), to, at),
                    5 => channel_group_made(&kept, drawn(&kept), &format!("own:{}", &name[5..]), name),
                    6 => channel_group_dropped(&kept, group),
                    _ => channel_group_named(&kept, group, &name.replace("Made", "Named")),
                };
            }
            let drawn = drawn(&kept).into_iter().map(|it| json!([it.id, it.name, it.own, it.channels]));
            assert_eq!(Json::List(drawn.collect()), *step.at(1), "{step}");
            assert!(kept.is_empty() || Json::read(&kept).unwrap() == *step.at(2), "{kept} {step}");
        }
    }
}

#[test]
fn a_file_has_the_number_it_had_before() {
    for it in recorded().all("numbers") {
        assert_eq!(i64::from(file_number(it.at(0))), it.number(1), "{it}");
    }
}

use super::lists::{Blocked, list_with};
#[test]
fn lists_are_kept_as_before() {
    for run in recorded().all("lists") {
        let mut kept = [String::new(), String::new(), run.says(0).to_owned(), String::new()];
        for step in run.at(1).list().unwrap() {
            let what = step.at(0);
            if what.says(0) == "put" {
                kept[0] = list_with(&kept[0], what.says(1), what.is(2));
            } else {
                let mut blocked = Blocked::read(&kept[1], &kept[2], &kept[3]);
                match (what.says(0), what.list().unwrap().last() == Some(&Json::Bool(true))) {
                    ("block", true) => blocked.block(what.says(1), what.says(2)),
                    ("block", false) => blocked.unblock(what.says(1)),
                    (_, is_whole) => {
                        let there: Vec<_> = what.at(1).list().unwrap().iter().map(|it| (it.says(0).to_owned(), it.says(1).to_owned())).collect();
                        blocked.take(&there, is_whole);
                    }
                }
                let [who, names, seen] = blocked.texts();
                kept = [kept[0].clone(), who, names, seen];
            }
            let theirs = [1, 2, 3, 4].map(|at| step.says(at));
            assert_eq!([&kept[0], &kept[1], &kept[3]], [theirs[0], theirs[1], theirs[3]], "{step}");
            // Names that were never set, or make no sense, are none.
            assert_eq!(Blocked::read("", &kept[2], "").texts(), Blocked::read("", theirs[2], "").texts(), "{step}");
        }
        let people = Blocked::read(&kept[1], &kept[2], "").people();
        assert_eq!(texts(&people.into_iter().map(|it| it.1).collect::<Vec<_>>()), *run.at(2));
    }
}
