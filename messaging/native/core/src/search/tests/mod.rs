//! What the app found before it asked the core, given again (vectors/find_v1.json), and the rules that does not show.
mod index;
mod people;
mod running;
mod saved;

use super::query::{self, FIXED, Field, Filter, Today, Typed, has_operator};
use super::settings::SearchSetting;
use super::writing::{Writing, code_at, name_at};
use super::{emoji, settings};
use crate::json::Json;
use std::sync::LazyLock;

/// The part of the recording with this name.
fn recorded(name: &str) -> &'static Json {
    static ALL: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/find_v1.json")).unwrap());
    ALL.get(name).unwrap()
}

fn list(it: &Json) -> &[Json] {
    it.list().unwrap()
}
fn of<'a>(it: &'a Json, name: &str) -> &'a [Json] {
    list(it.get(name).unwrap())
}
fn text(it: &Json) -> &str {
    it.str().unwrap()
}
fn maybe(it: &Json) -> Option<String> {
    it.str().map(Into::into)
}
fn int(it: &Json) -> i64 {
    it.int().unwrap()
}
fn is(it: &Json) -> bool {
    it.bool().unwrap()
}
fn places(it: &Json) -> Vec<usize> {
    list(it).iter().map(|it| int(it) as usize).collect()
}
fn filters(it: &Json) -> Vec<Filter> {
    list(it).iter().map(|it| Filter::new(Field::named(text(&list(it)[0])).unwrap(), text(&list(it)[1]), text(&list(it)[2]))).collect()
}
fn today(it: &Json) -> Today {
    let [tomorrow, today, yesterday, monday, seven, thirty] = list(&list(it)[1]).iter().map(int).collect::<Vec<_>>().try_into().unwrap();
    let nines = list(&list(it)[2]).iter().map(int).collect::<Vec<_>>().try_into().unwrap();
    Today { weekday: int(&list(it)[0]) as u32, tomorrow, today, yesterday, monday, seven, thirty, nines }
}

/// Numbers that look like chance, the same each time.
struct Chance(u64);

impl Chance {
    fn below(&mut self, most: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % most
    }
    fn one<'a, T: ?Sized>(&mut self, of: &[&'a T]) -> &'a T {
        of[self.below(of.len())]
    }
    /// A text of these, up to so many.
    fn text(&mut self, of: &[&str], most: usize) -> String {
        (0..self.below(most + 1)).map(|_| self.one(of)).collect()
    }
}

const ODD: [&str; 24] = [
    "in:", "from:\"", "has:file", "@", ":", "\"", " ", "\n", "\u{85}", "\u{feff}", "a", "joy", "é", "İ", "ß", "🚀", "\u{301}", "會", "नी", "+", "1",
    "٣", "’", "\0",
];

#[test]
fn what_was_typed_is_read_as_before() {
    let recorded = recorded("parse");
    let fixed: Vec<_> = FIXED.iter().map(|it| Filter::new(it.0, it.1, it.2)).collect();
    assert_eq!(fixed, filters(recorded.get("fixed").unwrap()));
    let values = [fixed, filters(recorded.get("custom").unwrap())].concat();
    for it in of(recorded, "said") {
        let [typed, has, said, found, unfinished, start] = list(it) else { unreachable!() };
        let read = Typed::read(text(typed), &values);
        let found = places(found).into_iter().map(|at| values[at].clone()).collect();
        let unfinished = unfinished.str().map(|name| (Field::named(name).unwrap(), text(start).into()));
        assert_eq!(read, Typed { text: text(said).into(), filters: found, unfinished }, "{typed}");
        assert_eq!(has_operator(text(typed)), is(has), "{typed}");
    }
}

#[test]
fn a_filter_is_read_only_where_it_names_one_value() {
    let values = [Filter::new(Field::From, "1", "Maya"), Filter::new(Field::From, "2", "Maya"), Filter::own_tag(" To Do ")];
    let read = |typed| Typed::read(typed, &values);
    assert_eq!((&*read("from:maya hi").text, read("from:maya hi").filters.len()), ("from:maya hi", 0));
    assert_eq!(read("from:maya").unfinished, Some((Field::From, "maya".into())));
    assert_eq!(read("from:2 tag:\"to do\" hi").filters, [values[1].clone(), values[2].clone()]);
    assert_eq!((&*values[2].id, &*values[2].label), ("own:to do", "To Do"));
}

#[test]
fn an_id_is_as_before() {
    for it in list(recorded("ids")) {
        assert_eq!(query::id(list(it)[0].clone()), text(&list(it)[1]));
    }
}

#[test]
fn a_day_is_the_persons_own_also_where_the_clocks_change() {
    for it in list(recorded("days")) {
        let (now, today) = (int(it.get("now").unwrap()), today(it.get("today").unwrap()));
        assert_eq!(today.next_weekday(now), int(it.get("next").unwrap()), "{now}");
        for one in of(it, "found") {
            assert_eq!(today.found_by(int(&list(one)[0])).collect::<Vec<_>>().join(" "), text(&list(one)[1]), "{now} {one}");
        }
    }
}

#[test]
fn what_is_being_written_is_followed_as_before() {
    for it in of(recorded("mentions"), "at") {
        let [words, cursor, made, found] = list(it) else { unreachable!() };
        let made: Vec<_> = list(made).iter().map(places).map(|it| it[0]..it[0] + it[1]).collect();
        let writing = usize::try_from(int(cursor)).ok().and_then(|cursor| name_at(text(words), cursor, &made));
        let found = found.list().map(|it| Writing { start: int(&it[0]) as usize, text: text(&it[1]) });
        assert_eq!(writing, found, "{it}");
    }
    for it in of(recorded("mentions"), "code") {
        let [words, cursor, found] = list(it) else { unreachable!() };
        let writing = usize::try_from(int(cursor)).ok().and_then(|cursor| code_at(text(words), cursor));
        let found = found.list().map(|it| Writing { start: int(&it[0]) as usize, text: text(&it[1]) });
        assert_eq!(writing, found, "{it}");
    }
    // Forty units of a name are followed, which are twenty rockets.
    let start = |rockets| name_at(&format!("@{}", "🚀".repeat(rockets)), 2 * rockets + 1, &[]).map(|it| it.start);
    assert_eq!((start(20), start(21)), (Some(0), None));
    // A letter of two units is a letter too.
    assert_eq!((code_at("𝒜:joy", 6), code_at("🚀:joy", 6)), (None, Some(Writing { start: 2, text: "joy" })));
}

#[test]
fn emoji_are_found_as_before() {
    let recorded = recorded("emoji");
    let all = emoji::read(text(recorded.get("tsv").unwrap()));
    let read: Vec<_> = all.iter().map(|it| (&*it.emoji, i64::from(it.group), &*it.label)).collect();
    assert_eq!(read, of(recorded, "all").iter().map(|it| (text(&list(it)[0]), int(&list(it)[1]), text(&list(it)[2]))).collect::<Vec<_>>());
    for it in of(recorded, "search") {
        let [typed, most, found] = list(it) else { unreachable!() };
        assert_eq!(emoji::find(&all, text(typed), int(most) as usize), places(found), "{typed}");
    }
    for it in of(recorded, "codes") {
        let [written, lately, found] = list(it) else { unreachable!() };
        let lately: Vec<_> = list(lately).iter().map(text).collect();
        let found: Vec<_> = list(found).iter().map(|it| (int(&list(it)[0]) as usize, text(&list(it)[1]))).collect();
        assert_eq!(emoji::offered(&all, text(written), &lately, 6), found, "{it}");
    }
    for it in of(recorded, "named") {
        assert_eq!(emoji::named(&all, text(&list(it)[0])), list(it)[1].str(), "{it}");
    }
}

#[test]
fn settings_are_found_as_before() {
    let recorded = recorded("settings");
    let rows: Vec<_> = of(recorded, "rows").iter().map(|it| (text(&list(it)[0]), text(&list(it)[1]), is(&list(it)[2]))).collect();
    let all: Vec<_> = rows.iter().map(|it| SearchSetting { name: it.0, text: it.1, is_named_as_page: it.2 }).collect();
    for it in of(recorded, "found") {
        let [typed, most, found] = list(it) else { unreachable!() };
        let names: Vec<_> = settings::find(&all, text(typed), int(most) as usize).into_iter().map(|at| rows[at].0).collect();
        assert_eq!(names, list(found).iter().map(text).collect::<Vec<_>>(), "{typed}");
    }
    for it in of(recorded, "match") {
        let found = settings::search_words(rows.iter().map(|it| it.1).collect(), text(&list(it)[0]));
        assert_eq!(found.into_iter().map(|at| at as usize).collect::<Vec<_>>(), places(&list(it)[1]), "{it}");
    }
}

#[test]
fn nothing_typed_or_written_is_too_odd() {
    let mut chance = Chance(1);
    let fixed: Vec<_> = FIXED.iter().map(|it| Filter::new(it.0, it.1, it.2)).collect();
    let all = emoji::read(&chance.text(&["🚀\t", "1\t", "joy \t", "\t", "\n", "x"], 400));
    for _ in 0..4000 {
        let typed = chance.text(&ODD, 12);
        let read = Typed::read(&typed, &fixed);
        assert!(read.unfinished.is_none() || has_operator(&typed));
        for cursor in 0..typed.len() + 2 {
            let _ = (name_at(&typed, cursor, &[]), code_at(&typed, cursor));
        }
        let _ = (emoji::find(&all, &typed, 5), emoji::offered(&all, &typed, &[&typed], 5), emoji::named(&all, &typed));
        let _ = settings::find(&[SearchSetting { name: &typed, text: &typed, is_named_as_page: false }], &typed, 1);
    }
}
