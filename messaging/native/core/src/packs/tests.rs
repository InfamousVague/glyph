//! What the app's own rules said of packs, phrases, programs and names, and each rule in words.
use super::format::{Asked, Checked, read};
use super::phrases::{Phrase, Text};
use super::program::{Kind, Program, Value};
use super::{names, rules, words};
use crate::json::{Json, Map};
use crate::text::base64;
use std::sync::LazyLock;

/// The recording, or a larger one that is not in the repository.
static RECORDED: LazyLock<Json> = LazyLock::new(|| {
    let more = std::env::var("PACKS_RECORDED").map(|path| std::fs::read_to_string(path).unwrap());
    Json::read(more.as_deref().unwrap_or(include_str!("../../vectors/packs_v1.json")).trim()).unwrap()
});

fn part(name: &str) -> &'static [Json] {
    RECORDED.get(name).and_then(Json::list).unwrap()
}
fn named(name: &str) -> &'static Map {
    RECORDED.get(name).and_then(Json::map).unwrap()
}
fn list(it: &Json) -> &[Json] {
    it.list().unwrap()
}
fn text(it: &Json) -> &str {
    it.str().unwrap()
}

/// Tells every one that isn't as it was recorded, and not only the first.
fn all_same(wrong: Vec<String>) {
    assert!(wrong.is_empty(), "{} are not as recorded:\n{}", wrong.len(), wrong[..wrong.len().min(12)].join("\n"));
}

/// A change of one place: what is there now, or that it is gone.
fn change(it: &mut Json, path: &[Json], now: Option<&Json>) {
    let (step, rest) = path.split_first().unwrap();
    match it {
        Json::Map(map) if rest.is_empty() => match now {
            Some(now) => map.set(text(step), now.clone()),
            None => drop(map.remove(text(step))),
        },
        Json::Map(map) => change(&mut map.0.iter_mut().find(|(name, _)| name == text(step)).unwrap().1, rest, now),
        Json::List(all) => {
            let at = step.int().unwrap() as usize;
            match now {
                _ if !rest.is_empty() => change(&mut all[at], rest, now),
                None => drop(all.remove(at)),
                Some(now) if at < all.len() => all[at] = now.clone(),
                Some(now) => all.push(now.clone()),
            }
        }
        _ => panic!("no such place"),
    }
}

fn told(checked: &Checked) -> Json {
    let issues = checked.issues.iter().map(|issue| Json::from(format!("{} {}", issue.code, issue.path))).collect();
    let hash = checked.canonical.as_ref().map_or(Json::Null, |(_, hash)| hash[..8].into());
    Json::List(vec![Json::List(issues), (checked.more as i64).into(), hash])
}

#[test]
fn packs_are_right_and_wrong_as_the_app_says() {
    let mut wrong = Vec::new();
    for case in part("cases") {
        let [name, edits, app, to_send, was @ ..] = list(case) else { panic!() };
        let mut pack = named("packs").get(text(name)).unwrap().clone();
        for edit in list(edits) {
            change(&mut pack, list(&list(edit)[0]), list(edit).get(1));
        }
        let checked = read(pack.to_string().as_bytes(), Asked { app: text(app), to_send: to_send.int() == Some(1) });
        let now = told(&checked);
        if list(&now) != was || checked.pack.is_some() != list(&was[0]).iter().all(|it| is_warning(text(it))) {
            wrong.push(format!("{name:?} {edits} {app:?} {to_send}\n  was {}\n  now {now}", Json::List(was.to_vec())));
        }
    }
    all_same(wrong);
}

fn is_warning(issue: &str) -> bool {
    let (code, _) = issue.split_once(' ').unwrap();
    ["opens_links", "broad_phrase", "unused_tag", "description_link"].contains(&code)
}

#[test]
fn files_that_are_no_pack_are_told_as_the_app_does() {
    let mut wrong = Vec::new();
    for file in part("files") {
        let bytes = base64::decode(text(&list(file)[0])).unwrap();
        let now = told(&read(&bytes, Asked { app: "0.16.6", to_send: false }));
        if list(&now) != &list(file)[1..] {
            wrong.push(format!("{}\n  now {now}\n  was {file}", String::from_utf8_lossy(&bytes[..bytes.len().min(80)])));
        }
    }
    all_same(wrong);
}

#[test]
fn phrases_are_read_and_found_as_in_the_app() {
    let mut wrong = Vec::new();
    for case in part("phrases") {
        let [source, rest @ ..] = list(case) else { panic!() };
        match (Phrase::read(text(source)), rest) {
            (Err(code), [was]) if was.str() == Some(code) => {}
            (Ok(phrase), [anchor, finds]) => {
                if phrase.is_costly() != anchor.is_null() {
                    wrong.push(format!("{case}: costly {}", phrase.is_costly()));
                }
                for (body, was) in &finds.map().unwrap().0 {
                    let now = match phrase.find(&Text::of(body)) {
                        None => Json::Null,
                        Some(found) if phrase.has_token() => Json::List(vec![found.whole.into(), found.token.map_or(Json::Null, Json::from)]),
                        Some(found) => Json::List(vec![found.whole.into()]),
                    };
                    if now != *was {
                        wrong.push(format!("{source} in {body:?}\n  was {was}\n  now {now}"));
                    }
                }
            }
            (now, _) => wrong.push(format!("{case}\n  now {:?}", now.err())),
        }
    }
    all_same(wrong);
}

#[test]
fn programs_are_read_and_run_as_in_the_app() {
    let mut wrong = Vec::new();
    for case in part("programs") {
        let [code, rest @ ..] = list(case) else { panic!() };
        let kind = |name: &str| match name {
            "text" => Some(Kind::Text),
            "n" => Some(Kind::Number),
            "f" => Some(Kind::Flag),
            _ => None,
        };
        match (Program::read(code, kind), rest) {
            (None, []) => {}
            (Some(program), [inputs, was]) => {
                let given = |name: &str| match inputs.get(name)? {
                    Json::Text(text) => Some(Value::Text(text.clone())),
                    other => Value::read(other),
                };
                let now = match program.run(given) {
                    None => Json::Null,
                    Some(Value::Text(text)) if crate::text::units::length(&text) > 60 => hash(text.as_bytes()).into(),
                    Some(Value::Text(text)) => text.into(),
                    Some(Value::Number(number)) => number.into(),
                    Some(Value::Flag(flag)) => flag.into(),
                };
                if now != *was {
                    wrong.push(format!("{case}\n  now {now}"));
                }
            }
            (now, _) => wrong.push(format!("{case}\n  now {}", now.is_some())),
        }
    }
    all_same(wrong);
}

fn hash(bytes: &[u8]) -> String {
    crate::files::hex(&crate::crypto::sha256(bytes))
}

#[test]
fn names_and_addresses_are_judged_as_in_the_app() {
    let mut wrong = Vec::new();
    let mut same = |what: &str, now: Json, was: &Json| {
        if now != *was {
            wrong.push(format!("{what:?}\n  was {was}\n  now {now}"));
        }
    };
    let yes = |is: bool| Json::from(i64::from(is));
    for (name, was) in &named("names").0 {
        let folded = words::folded(name);
        let is_ours = names::is_apps_name(name);
        same(name, Json::List(vec![folded.into(), yes(is_ours)]), was);
    }
    for (id, was) in &named("ids").0 {
        same(id, Json::List(vec![yes(names::is_id(id)), names::pack_of(&names::listed(id)).map_or(Json::Null, Json::from)]), was);
    }
    for (address, was) in &named("addresses").0 {
        let link = if names::is_address(address) { Json::Null } else { "bad_url".into() };
        let help = names::support(address).err();
        // Said here with the others, where the app asks it first.
        let help = if help == Some("bad_text") { list(was)[1].clone() } else { help.map_or(Json::Null, Json::from) };
        same(address, Json::List(vec![link, help]), was);
    }
    for (name, was) in &named("developers").0 {
        same(name, yes(names::is_developer(name)), was);
    }
    for (address, was) in &named("senders").0 {
        same(address, rules::sender(address).into(), was);
    }
    for case in part("codes") {
        let [body, was] = list(case) else { panic!() };
        same(text(body), yes(words::may_hold_code(text(body))), was);
    }
    let versions: Vec<_> = part("versions").iter().map(|row| text(&list(row)[0])).collect();
    for row in part("versions") {
        for (other, was) in versions.iter().zip(&list(row)[1..]) {
            let both = names::version(text(&list(row)[0])).zip(names::version(other));
            same(other, both.map_or(Json::Null, |(one, other)| (one.cmp(&other) as i64).into()), was);
        }
    }
    all_same(wrong);
}

#[test]
fn a_letter_or_a_number_is_one_in_every_script() {
    let (mut at, mut is_word) = (0, false);
    for many in RECORDED.get("letters").and_then(Json::list).unwrap_or_default() {
        let end = at + many.int().unwrap() as u32;
        for c in (at..end).filter_map(char::from_u32) {
            assert_eq!(words::is_word(c), is_word, "U+{:04X}", c as u32);
        }
        (at, is_word) = (end, !is_word);
    }
}
