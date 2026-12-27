//! What the app's Dart did before the core had the list (vectors/list_v1.json), done again.
use super::people::{Links, key_of, merge};
use super::sections::chat_number;
use super::{List, Row, Section, Tab};
use crate::crypto::tests::fix;
use crate::files::unhex;
use crate::json::Json;
use std::collections::BTreeSet;
use std::sync::LazyLock;

static FILE: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../vectors/list_v1.json")).unwrap());

/// Every time in the file is about this one.
const NOW: i64 = 1_000_000_000_000;

fn all(key: &str) -> &'static [Json] {
    FILE.get(key).unwrap().list().unwrap()
}
fn list(from: &Json) -> &[Json] {
    from.list().unwrap_or_else(|| panic!("a list, not {from}"))
}
fn text(from: &Json) -> &str {
    from.str().unwrap_or_else(|| panic!("a text, not {from}"))
}
fn number(from: &Json) -> i64 {
    from.int().unwrap_or_else(|| panic!("a number, not {from}"))
}
fn at<'a>(from: &'a Json, key: &str) -> &'a Json {
    from.get(key).unwrap_or(&Json::Null)
}
fn texts(from: &Json) -> Vec<String> {
    from.list().unwrap_or_default().iter().map(|it| text(it).into()).collect()
}
fn keys(from: &Json) -> Vec<&str> {
    text(from).split_whitespace().collect()
}

/// What is not said of it is as in any other row.
fn row(from: &Json) -> Row {
    let said = |key| from.get_str(key).unwrap_or_default().to_owned();
    let int = |key| from.get(key).and_then(Json::int);
    let yes = |key| from.get(key).and_then(Json::bool).unwrap_or(false);
    Row {
        key: said("key"),
        address: said("address"),
        title: said("title"),
        names: texts(at(from, "names")),
        numbers: texts(at(from, "numbers")),
        said: said("said"),
        mine: yes("mine"),
        draft: said("draft"),
        at: int("at").unwrap(),
        unread: int("unread").unwrap_or_default() as u32,
        picture: from.get_str("picture").map(Into::into),
        pinned: yes("pinned"),
        muted: yes("muted"),
        archived: yes("archived"),
        snoozed: int("snoozed"),
        held: yes("held"),
        tags: texts(at(from, "tags")),
        scam: yes("scam"),
        trusted: yes("trusted"),
        packs: yes("packs"),
        phone: yes("phone"),
        ..Row::default()
    }
}

fn section(from: &Json) -> Section {
    let yes = |key| from.get(key).and_then(Json::bool).unwrap();
    Section {
        id: text(at(from, "id")).into(),
        filter: yes("filter"),
        shown: yes("shown"),
        quiet: yes("quiet"),
        foreign: yes("foreign"),
        paused: false,
    }
}

/// The list of a recorded scene, its rows given one by one.
fn scene(from: &Json) -> List {
    let mut it = List::default();
    let sections = list(at(from, "sections")).iter().map(section).collect();
    it.set_sections(sections, at(from, "others").bool().unwrap(), "", NOW);
    list(at(from, "rows")).iter().for_each(|one| assert!(it.put(row(one), NOW)));
    it
}

#[test]
fn chats_are_filed_under_the_same_numbers() {
    for case in all("numbers") {
        assert_eq!(chat_number(text(&list(case)[0])), number(&list(case)[1]), "{case}");
    }
}

#[test]
fn chats_are_linked_as_they_were() {
    for case in all("links") {
        let mut links = Links::default();
        links.read(text(at(case, "start")));
        for step in list(at(case, "ops")) {
            let [op, now] = ["op", "now"].map(|it| at(step, it));
            let [op, said @ ..] = list(op) else { panic!() };
            let said: Vec<_> = said.iter().map(text).collect();
            match (text(op), &said[..]) {
                ("link", [one, other, person]) => {
                    if links.chats_of(person).is_empty() {
                        fix(&unhex(person).unwrap());
                    }
                    assert_eq!(links.link(one, other, number(now)), *person);
                }
                ("unlink", [address]) => links.unlink(address, number(now)),
                ("separate", [person]) => links.separate(person, number(now)),
                ("choose", [person, address]) => links.choose(person, address, number(now)),
                _ => panic!("{step}"),
            }
            assert_eq!(links.text(), text(at(step, "text")), "{op} {said:?}");
            let people = at(step, "people").members();
            assert_eq!(links.people().count(), people.len());
            for (person, chats) in people {
                assert_eq!(links.chats_of(person), texts(chats));
                let chosen = at(step, "chosen").get(person).map(|it| (text(&list(it)[0]), number(&list(it)[1])));
                assert_eq!(links.chosen(person), chosen);
            }
        }
    }
}

#[test]
fn the_links_of_two_devices_are_made_one_as_they_were() {
    for case in all("merges") {
        let [own, other, made] = list(case) else { panic!() };
        assert_eq!(merge(text(own), text(other)), text(made), "{own} {other}");
    }
}

#[test]
fn rows_stay_and_go_as_they_did() {
    for steps in all("holds") {
        let mut it = List::default();
        it.watch(true, NOW);
        for step in list(steps) {
            let [now, op, order, ends] = list(step) else { panic!() };
            let now = NOW + number(now);
            let [op, said @ ..] = list(op) else { panic!() };
            match (text(op), said) {
                (op @ ("put" | "read"), [key, at, unread, pinned, muted]) => {
                    if op == "read" {
                        it.press(text(key), now);
                    }
                    let [unread, pinned, muted] = [unread, pinned, muted].map(|it| number(it) == 1);
                    it.put(Row { key: text(key).into(), at: number(at), unread: unread.into(), pinned, muted, ..Row::default() }, now);
                }
                ("drop", [key]) => it.remove(text(key), now),
                ("touch", _) => it.touch(now),
                ("down", _) => it.finger(true, now),
                ("up", _) => it.finger(false, now),
                ("settle", _) => it.settle(now),
                ("watch", [on]) => it.watch(number(on) == 1, now),
                _ => it.tick(now),
            }
            assert_eq!(it.keys(&Tab::Messages, ""), keys(order), "{step}");
            assert_eq!(it.wake(), ends.int().map(|it| NOW + it), "{step}");
        }
    }
}

#[test]
fn chats_are_filed_and_counted_as_they_were() {
    for from in all("filings") {
        let mut it = scene(from);
        for step in list(at(from, "steps")) {
            let [key, to, filed, then] = list(step) else { panic!() };
            if let Some(key) = key.str() {
                assert_eq!(it.file(key, to.str(), NOW).as_deref(), Some(text(filed)));
            }
            for (key, of) in at(then, "at").members() {
                assert_eq!(it.line(key).unwrap().section.as_deref().unwrap_or("-"), text(of), "{key}");
            }
            for (id, counts) in at(then, "counts").members() {
                let count = it.count(&Tab::Section(id.clone()));
                assert_eq!([count.chats, count.unread].map(i64::from), [0, 1].map(|i| number(&list(counts)[i])), "{id} {step}");
            }
            assert_eq!(i64::from(it.count(&Tab::Others).chats), number(at(then, "others")));
            assert_eq!(i64::from(it.count(&Tab::Hidden).chats), number(at(then, "hidden")));
            for (tab, chats) in at(then, "tabs").members() {
                let tab = match tab.as_str() {
                    "" => Tab::Messages,
                    "*hidden" => Tab::Hidden,
                    id => Tab::Section(id.into()),
                };
                let had: BTreeSet<_> = it.keys(&tab, "").into_iter().map(str::to_owned).collect();
                assert_eq!(had, texts(chats).into_iter().collect(), "{tab:?}");
            }
        }
    }
}

#[test]
fn the_screen_shows_what_it_showed() {
    for from in all("screens") {
        let mut it = scene(from);
        it.read_links(text(at(from, "links")), NOW);
        it.watch(true, NOW);
        // Where all but one of a person's chats were archived, no row at all was drawn for them.
        let mut lost = vec![];
        for person in list(at(from, "persons")) {
            let id = text(at(person, "id"));
            let was = |row: &Json| Row {
                key: key_of(id),
                at: number(at(row, "at")) - number(at(person, "base")) + NOW,
                title: text(at(row, "title")).into(),
                said: text(at(row, "said")).into(),
                mine: at(row, "mine").bool().unwrap(),
                unread: number(at(row, "unread")) as u32,
                picture: row.get_str("picture").map(Into::into),
                pinned: at(row, "pinned").bool().unwrap(),
                muted: at(row, "muted").bool().unwrap(),
                ..Row::default()
            };
            let chats: Vec<_> = it.here(id).map(|key| it.line(key).unwrap().row.address.clone()).collect();
            assert_eq!(chats, texts(at(person, "here")));
            assert_eq!(it.target(id), at(person, "target").str());
            let made = it.line(&key_of(id)).map(|it| it.row.clone());
            assert_eq!(made.is_some(), chats.len() > 1, "{person}");
            match (made, at(person, "row")) {
                (Some(_), Json::Null) => lost.push(key_of(id)),
                (Some(made), row) => {
                    assert_eq!(Row { names: vec![], numbers: vec![], archived: false, ..made }, was(row));
                }
                _ => {}
            }
        }
        for look in list(at(from, "looks")) {
            let [tab, find, shown, unread] = list(look) else { panic!() };
            let tab = match tab.str() {
                None => Tab::Messages,
                Some("archive") => Tab::Archive,
                Some("*hidden") => Tab::Hidden,
                Some(id) => id.strip_prefix("*inbox-").map_or(Tab::Section(id.into()), |id| Tab::Network(id.into())),
            };
            // A chat that was archived here stood in its network's tab too.
            let is_new = |key: &&str| matches!(tab, Tab::Network(_)) && it.line(key).unwrap().row.archived;
            let was: Vec<_> = keys(shown).into_iter().filter(|key| !is_new(key)).collect();
            let mut has: Vec<_> = it.keys(&tab, text(find)).into_iter().filter(|key| !lost.iter().any(|it| it == key)).collect();
            // Now a search is the same for all: spaces around it are nothing, and a person is found by their numbers.
            let is_more = |key: &&str| !was.contains(key) && (text(find).trim() != text(find) || key.starts_with("n:linked:"));
            has.retain(|key| text(find).is_empty() || !is_more(key));
            assert_eq!(has, was, "{tab:?} {find}");
            if let Some(unread) = unread.int() {
                let lost = lost.iter().filter(|it2| tab == Tab::Messages && it.line(it2).unwrap().row.unread > 0).count();
                assert_eq!(i64::from(it.count(&tab).unread) - lost as i64, unread, "{tab:?}");
            }
        }
    }
}
