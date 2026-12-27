//! What a record holds to, each rule by itself.
use super::plays::Dice;
use super::*;
use crate::json;

fn json(text: &str) -> Json {
    Json::read(text).unwrap()
}
fn part(id: &str, lines: &str) -> Part {
    Part { id: id.into(), ready: true, lines: json(lines).map().unwrap().clone(), ..Part::default() }
}
/// A device new to its account, that looked once.
fn device(parts: &[Part]) -> Record {
    let mut it = Record::open("", "me", "");
    it.look(parts, "a", 100);
    it
}
/// A record with these rows in it.
fn with(items: &str) -> Json {
    json(&format!(r#"{{"v":1,"items":{items}}}"#))
}
fn row<'a>(record: &'a Json, name: &str) -> &'a Json {
    record.get("items").unwrap().get(name).unwrap_or(&Json::Null)
}
fn empty() -> Json {
    Map::default().into()
}
fn text(it: Option<Json>) -> String {
    it.map(|it| it.to_string()).unwrap_or_default()
}

#[test]
fn a_line_is_a_row_by_its_part_and_its_name() {
    let mut it = device(&[part("silenced", r#"{"x:y":true}"#)]);
    assert!(it.look(&[part("silenced", r#"{"x:y":true,"b":true}"#)], "a", 200));
    let want = r#"{"v":1,"items":{"own:silenced:x:y":{"n":0,"d":"a","value":true},"own:silenced:b":{"n":1,"d":"a","value":true,"at":200}}}"#;
    assert_eq!(text(it.write(&empty())), want, "one there before anyone was asked counts nothing");
    let record = it.write(&empty()).unwrap();
    it.written(&record);
    assert_eq!(it.write(&record), None, "and is written once");
    // It is taken away by its name, after all that was said of it before.
    it.look(&[part("silenced", r#"{"x:y":true}"#)], "a", 150);
    assert_eq!(row(&it.write(&record).unwrap(), "own:silenced:b").to_string(), r#"{"n":2,"d":"a","value":null,"at":201}"#);
}

#[test]
fn changes_that_were_not_sent_are_one() {
    let mut it = device(&[part("topics", r#"{"x":1}"#)]);
    for value in 2..6 {
        it.look(&[part("topics", &format!(r#"{{"x":{value}}}"#))], "a", 200);
    }
    let record = it.write(&empty()).unwrap();
    assert_eq!(row(&record, "own:topics:x").to_string(), r#"{"n":1,"d":"a","value":5,"at":203}"#);
    it.written(&record);
    it.look(&[part("topics", r#"{"x":7}"#)], "a", 900);
    assert_eq!(row(&it.write(&record).unwrap(), "own:topics:x").to_string(), r#"{"n":2,"d":"a","value":7,"at":900}"#);
}

#[test]
fn a_line_that_is_missing_was_taken_away_only_where_that_can_be_said() {
    for (id, gone) in [("silenced", true), ("topics", true), ("chats", false), ("rail", false), ("front", false), ("set", false), ("audience", false)]
    {
        let mut it = device(&[part(id, r#"{"x":{"at":5}}"#)]);
        it.look(&[part(id, "{}")], "a", 200);
        assert_eq!(row(&it.write(&empty()).unwrap(), &format!("own:{id}:x")).get("value") == Some(&Json::Null), gone, "{id}");
    }
}

#[test]
fn a_part_that_can_not_be_read_is_left_alone() {
    let mut it = device(&[part("silenced", r#"{"x":true}"#)]);
    let away = Part { ready: false, ..part("silenced", "{}") };
    assert!(!it.look(std::slice::from_ref(&away), "a", 200));
    assert_eq!(it.join(&with(r#"{"own:silenced:y":{"n":1,"d":"b","value":true}}"#), &[away], "a", 200), []);
    it.look(&[part("silenced", r#"{"x":true,"y":true}"#)], "a", 300);
    assert_eq!(row(&it.write(&empty()).unwrap(), "own:silenced:x").get("value"), Some(&true.into()));
}

#[test]
fn what_a_later_version_wrote_goes_back_as_it_was() {
    let odd = concat!(
        r#""own:unheard:a":{"n":9,"d":"z","value":1,"new":[1.0]},"own:silenced:q":{"n":"9","d":"z","value":1},"#,
        r#""own:rail":{"n":1},"own:silenced:":{"n":1,"d":"b","value":1},"plugin":{"n":2,"d":"z","value":null},"#,
        r#""own:silenced:r":7"#
    );
    let read = json(&format!(r#"{{"new":{{"a":1}},"v":1,"items":{{{odd},"own:silenced:x":{{"n":1,"d":"b","value":true,"new":2}}}}}}"#));
    let mut it = device(&[part("silenced", "{}")]);
    let here = it.join(&read, &[part("silenced", "{}")], "a", 200);
    assert_eq!(here, [("silenced".into(), json(r#"{"x":true}"#).map().unwrap().clone())], "and only what is known is put here");
    assert_eq!(it.write(&read), None);
    // A field nobody here knows stays in a row that is changed here.
    it.note(&[part("silenced", r#"{"x":true}"#)]);
    it.look(&[part("silenced", "{}")], "a", 300);
    let next = it.write(&read).unwrap();
    assert_eq!(row(&next, "own:silenced:x").to_string(), r#"{"n":2,"d":"a","value":null,"new":2,"at":300}"#);
    assert!(next.to_string().starts_with(r#"{"new":{"a":1},"v":1,"items":{"#));
    for name in ["own:unheard:a", "own:silenced:q", "own:rail", "own:silenced:", "plugin", "own:silenced:r"] {
        assert_eq!(row(&next, name), row(&read, name));
    }
}

#[test]
fn of_two_changes_apart_the_later_stays_and_a_newer_by_its_own_word_always() {
    let mut it = device(&[part("topics", "{}"), part("chats", "{}")]);
    let here = [part("topics", r#"{"x":"mine"}"#), part("chats", r#"{"c":{"at":50,"on":true}}"#)];
    it.look(&here, "a", 200);
    let theirs = |at| {
        with(&format!(
            r#"{{"own:topics:x":{{"n":7,"d":"b","value":"theirs","at":{at}}},"own:chats:c":{{"n":7,"d":"b","value":{{"at":49,"on":false}}}}}}"#
        ))
    };
    let (mut early, mut late) = (it.clone(), it);
    early.join(&theirs(199), &here, "a", 300);
    let next = early.write(&theirs(199)).unwrap();
    assert_eq!(row(&next, "own:topics:x").to_string(), r#"{"n":8,"d":"a","value":"mine","at":200}"#, "counted past theirs, so that all take it");
    assert_eq!(row(&next, "own:chats:c").get("n"), Some(&Json::Int(8)));
    let put = late.join(&theirs(201), &here, "a", 300);
    assert_eq!(put, [("topics".into(), json(r#"{"x":"theirs"}"#).map().unwrap().clone())]);
    // Once it was sent there is nothing to choose: whoever changed it last had read it.
    early.written(&next);
    let after = with(r#"{"own:topics:x":{"n":9,"d":"b","value":"theirs","at":1}}"#);
    assert_eq!(early.join(&after, &here, "a", 300).len(), 1);
}

#[test]
fn how_the_app_looks_changes_on_no_device_by_itself() {
    let here = [part("set", r#"{"x":"mine"}"#)];
    let mut it = device(&here);
    let read = with(r#"{"own:set:x":{"n":0,"d":"b","value":"theirs"},"own:set:y":{"n":0,"d":"b","value":"new"}}"#);
    assert_eq!(it.join(&read, &here, "a", 200), [("set".into(), json(r#"{"y":"new"}"#).map().unwrap().clone())]);
    let chosen = with(r#"{"own:set:x":{"n":1,"d":"b","value":"theirs","at":9}}"#);
    assert_eq!(it.join(&chosen, &here, "a", 300)[0].1.get("x"), Some(&"theirs".into()), "until someone chooses");
}

#[test]
fn another_accounts_lines_are_not_given_to_this_one() {
    let here = [part("silenced", r#"{"x":true}"#), part("set", r#"{"x":"on"}"#)];
    for (kept, after, given) in [
        ("", "", true),
        ("", "me", false),
        (r#"{"who":"her"}"#, "", false),
        (r#"{"who":"me","another":true}"#, "", false),
        (r#"{"who":"me"}"#, "", true),
    ] {
        let mut it = Record::open(kept, "me", after);
        it.look(&here, "a", 100);
        let next = it.write(&empty()).unwrap();
        assert_eq!(!row(&next, "own:silenced:x").is_null(), given, "{kept}{after}");
        assert!(!row(&next, "own:set:x").is_null(), "how the app looks is the person's at it");
        assert_eq!(Record::open(&it.to_keep(), "me", "").another, !given);
    }
    let kept = device(&here).to_keep();
    assert_eq!(signed_out(&kept), r#"{"who":"me"}"#);
    assert_eq!(moved(&kept, "me", "me2").as_deref(), Some(r#"{"who":"me2"}"#));
    assert_eq!(moved(&kept, "her", "me2"), None);
    assert_eq!(moved(r#"{"who":"me","another":true}"#, "me", "me2").as_deref(), Some(r#"{"who":"me2","another":true}"#));
}

#[test]
fn nothing_of_a_damaged_part_was_taken_away() {
    let mut kept = device(&[part("silenced", r#"{"x":true,"y":true}"#)]).to_keep();
    let broken = [Part { damaged: true, ..part("silenced", "{}") }];
    // Read well again by the next time the app is opened, or this time.
    let mut it = Record::open(&kept, "me", "");
    it.mend(&broken);
    kept = it.to_keep();
    for (it, here) in [(&mut it, &broken[..]), (&mut Record::open(&kept, "me", ""), &[part("silenced", "{}")])] {
        assert_eq!(it.join(&empty(), here, "a", 200)[0].1, json(r#"{"x":true,"y":true}"#).map().unwrap().clone());
        // What the person takes away after that is.
        it.note(&[part("silenced", r#"{"x":true,"y":true}"#)]);
        it.look(&[Part { damaged: true, ..part("silenced", r#"{"x":true}"#) }], "a", 300);
        assert_eq!(row(&it.write(&empty()).unwrap(), "own:silenced:y").get("value"), Some(&Json::Null));
    }
}

#[test]
fn a_line_a_later_version_covers_is_no_change() {
    let old = Part { covers: vec!["x".into()], ..part("set", r#"{"x":"on"}"#) };
    let mut it = device(&[old]);
    let new = Part { covers: vec!["x".into(), "y".into()], ..part("set", r#"{"x":"on","y":"on"}"#) };
    it.look(std::slice::from_ref(&new), "a", 200);
    assert_eq!(row(&it.write(&empty()).unwrap(), "own:set:y").get("n"), Some(&Json::Int(0)));
    it.look(&[Part { lines: json(r#"{"x":"on","y":"off"}"#).map().unwrap().clone(), ..new }], "a", 300);
    assert_eq!(row(&it.write(&empty()).unwrap(), "own:set:y").get("n"), Some(&Json::Int(1)));
}

#[test]
fn a_line_too_long_stays_where_it_was_made() {
    let lines = |n: usize| part("topics", &format!(r#"{{"x":"{}é"}}"#, "🚀".repeat(n / 2 - 1) + "a"));
    let mut it = device(&[lines(MOST_LINE)]);
    let shared = it.write(&empty()).unwrap();
    it.written(&shared);
    // Longer by two units of UTF-16: the others keep the last that fitted, and this device keeps its own.
    let long = [lines(MOST_LINE + 2)];
    assert_eq!(it.join(&shared, &long, "a", 200), []);
    it.note(&long);
    assert_eq!(it.write(&shared), None);
    let other = with(r#"{"own:topics:x":{"n":5,"d":"b","value":"short"},"own:topics:y":{"n":5,"d":"b","value":1}}"#);
    assert_eq!(it.join(&other, &long, "a", 200)[0].1.get("x"), long[0].lines.get("x"));
    it.note(&long);
    // Taken away it is gone from all of them.
    it.look(&[part("topics", "{}")], "a", 300);
    assert_eq!(row(&it.write(&other).unwrap(), "own:topics:x").get("value"), Some(&Json::Null));
}

/// So many lines, each of 1,000 bytes as the record has them.
fn many(id: &str, count: usize) -> Part {
    let rest = format!(r#""own:{id}:000":{{"n":0,"d":"a","value":""}},"#).len();
    let lines = (0..count).map(|i| (format!("{i:03}"), "x".repeat(1000 - rest).into()));
    Part { id: id.into(), ready: true, lines: Map(lines.collect()), ..Part::default() }
}
/// A device with a long list and a few lines more, and its record with some of what is kept free taken up.
fn full() -> (Record, Vec<Part>, Json) {
    let mut parts = vec![many("topics", 90)];
    let mut it = device(&parts);
    let first = it.write(&empty()).unwrap();
    it.written(&first);
    parts.extend([many("bookmarks", 7), part("silenced", r#"{"x":true}"#)]);
    it.look(&parts, "a", 150);
    let record = it.write(&first).unwrap();
    assert!((MOST - 2000..MOST).contains(&record.to_string().len()));
    it.written(&record);
    (it, parts, record)
}

#[test]
fn a_record_is_never_longer_than_the_relay_takes() {
    for (parts, most) in [([part("silenced", r#"{"x":true}"#)], 88_000), ([many("topics", 9)], 80_000)] {
        let filled = |by: usize| device(&parts).write(&with(&format!(r#"{{"z":"{}"}}"#, "x".repeat(by)))).unwrap_or(empty()).to_string().len();
        let by = most - filled(0);
        assert_eq!(filled(by), most);
        assert!(filled(by + 1) < most, "a line that would make it too long waits");
    }
}

#[test]
fn a_long_list_leaves_room_for_the_rest() {
    let parts = [many("topics", 120), part("silenced", r#"{"x":true}"#), many("bookmarks", 4)];
    let mut it = device(&parts);
    let full = it.write(&empty()).unwrap();
    assert!((MOST - SPARE - 1100..=MOST - SPARE).contains(&full.to_string().len()));
    assert!(!row(&full, "own:silenced:x").is_null() && !row(&full, "own:bookmarks:003").is_null());
    // The first of the list are in, and stay in: the rest waits here, and nothing more is written.
    assert!(!row(&full, "own:topics:000").is_null() && row(&full, "own:topics:119").is_null());
    it.written(&full);
    assert_eq!(it.write(&full), None);
    // Another device's few lines go into the room that is left, and never out of it again.
    let few = [many("vouches", 6)];
    let mut other = device(&few);
    other.join(&full, &few, "b", 200);
    let fuller = other.write(&full).unwrap();
    assert!(!row(&fuller, "own:vouches:005").is_null() && fuller.to_string().len() <= MOST);
    it.join(&fuller, &parts, "a", 200);
    assert_eq!(it.write(&fuller), None);
}

#[test]
fn what_is_in_a_full_record_stays_as_it_was_where_it_grew() {
    let (mut it, mut parts, full) = full();
    parts[0].lines.set("000", "x".repeat(9000));
    parts[0].lines.set("001", "y");
    it.look(&parts, "a", 200);
    let next = it.write(&full).unwrap();
    assert_eq!(row(&next, "own:topics:000"), row(&full, "own:topics:000"));
    assert_eq!(row(&next, "own:topics:001").get("value"), Some(&"y".into()));
    it.written(&next);
    // It is written once there is room.
    parts[0].lines.0.truncate(60);
    it.look(&parts, "a", 300);
    assert_eq!(row(&it.write(&next).unwrap(), "own:topics:000").get("value"), parts[0].lines.get("000"));
}

#[test]
fn the_oldest_taken_away_make_room_for_something_new_and_for_nothing_else() {
    let line = |i: usize, value| format!(r#""own:silenced:{i:04}":{{"n":2,"d":"b","value":{value},"at":{}}}"#, 5000 - i);
    let record = |gone| with(&format!("{{{}}}", (0..1450).map(|i| line(i, if i < gone { "null" } else { "true" })).collect::<Vec<_>>().join(",")));
    let read = record(1450);
    assert!((MOST - SPARE + 1000..MOST).contains(&read.to_string().len()));
    let parts = [part("silenced", "{}"), part("topics", "{}")];
    let mut it = device(&parts);
    it.join(&read, &parts, "a", 9000);
    assert_eq!(it.write(&read), None);
    it.look(&[part("silenced", "{}"), many("topics", 10)], "a", 9000);
    let next = it.write(&read).unwrap();
    assert!((MOST - SPARE - 100..=MOST - SPARE).contains(&next.to_string().len()));
    assert!(!row(&next, "own:topics:009").is_null());
    assert!(!row(&next, "own:silenced:0000").is_null() && row(&next, "own:silenced:1449").is_null(), "the oldest went");
    // A device that had them all takes that for what it is.
    let mut other = device(&parts);
    other.join(&read, &parts, "b", 9000);
    other.join(&next, &parts, "b", 9001);
    assert_eq!(other.write(&next), None);
    // What would not fit even then waits, and all that was taken away is still remembered.
    let read = record(350);
    let mut it = device(&parts);
    let lines = it.join(&read, &parts, "a", 9000).remove(0).1;
    let long = |of: usize| Part { lines: Map(vec![("x".into(), "x".repeat(of).into())]), ..parts[1].clone() };
    let mut here = [Part { lines, ..parts[0].clone() }, long(23_000)];
    it.look(&here, "a", 9000);
    assert_eq!(it.write(&read), None);
    // Nor is any let go of for a line that grew by more than all of them leave room for.
    here[1] = long(1);
    it.look(&here, "a", 9000);
    let next = it.write(&read).unwrap();
    it.written(&next);
    here[1] = long(23_900);
    it.look(&here, "a", 9000);
    assert_eq!(it.write(&next), None);
}

#[test]
fn one_taken_away_is_told_of_before_it_is_let_go_of() {
    let gone = |i: usize| format!(r#""own:silenced:{i:04}":{{"n":2,"d":"b","value":null,"at":{}}}"#, 5000 + i);
    let read = with(&format!(r#"{{"own:reactions:x":{{"n":2,"d":"b","value":"y"}},{}}}"#, (0..1440).map(gone).collect::<Vec<_>>().join(",")));
    let mut parts = [part("silenced", "{}"), part("reactions", r#"{"x":"y"}"#), part("topics", "{}")];
    let mut it = device(&parts);
    it.join(&read, &parts, "a", 100);
    // This device's clock is far behind, so that it seems to be the oldest.
    parts[1].lines = Map::default();
    parts[2] = many("topics", 10);
    it.look(&parts, "a", 1);
    let next = it.write(&read).unwrap();
    assert!(!row(&next, "own:topics:009").is_null() && row(&next, "own:silenced:0000").is_null());
    assert_eq!(row(&next, "own:reactions:x").get("value"), Some(&Json::Null));
}

#[test]
fn one_that_another_device_let_go_of_is_not_put_back() {
    let (mut it, mut parts, full) = full();
    parts[2].lines = Map::default();
    it.look(&parts, "a", 200);
    let next = it.write(&full).unwrap();
    it.written(&next);
    let mut without = next.clone();
    let Json::Map(whole) = &mut without else { panic!() };
    let mut items = whole.get("items").and_then(Json::map).cloned().unwrap();
    items.remove("own:silenced:x");
    whole.set("items", items);
    it.join(&without, &parts, "a", 300);
    assert_eq!(it.write(&without), None);
}

#[test]
fn a_line_just_taken_away_reaches_the_others_though_the_record_is_full() {
    let (mut it, mut parts, full) = full();
    parts[2].lines = Map::default();
    it.look(&parts, "a", 200);
    assert_eq!(row(&it.write(&full).unwrap(), "own:silenced:x").get("value"), Some(&Json::Null));
}

#[test]
fn a_change_let_go_of_before_it_was_sent_can_be_made_again() {
    let said = |at: i64, on| part("chats", &json!({"x": json!({"at": at, "on": on, "w": "x".repeat(950)})}).to_string());
    let mut it = device(&[many("topics", 0), said(9, true)]);
    it.look(&[many("topics", 80), said(10, false)], "a", 200);
    assert!(it.write(&empty()).unwrap().to_string().len() < MOST - SPARE && it.rows.get("own:chats:x").is_none());
    assert!(it.look(&[many("topics", 80), said(11, true)], "a", 300));
}

#[test]
fn asked_again_before_its_lines_were_put_it_says_the_same() {
    let here = [part("silenced", r#"{"x":true}"#), part("topics", "{}")];
    let read = with(r#"{"own:silenced:y":{"n":1,"d":"b","value":true}}"#);
    let mut it = device(&here);
    let put = it.join(&read, &here, "a", 200);
    assert_eq!(put.len(), 1, "a part nothing changed for is not told");
    assert_eq!(it.join(&read, &here, "a", 200), put);
    // Put there and not noted, as where the app was closed: they are no change of the person's.
    it.look(&[part("silenced", r#"{"x":true,"y":true}"#), part("topics", "{}")], "a", 300);
    assert_eq!(row(&it.write(&read).unwrap(), "own:silenced:y").to_string(), r#"{"n":1,"d":"b","value":true}"#);
}

/// Something out of nothing: a value, and rarely a whole record.
fn odd(dice: &mut Dice, deep: usize) -> Json {
    let words = [
        "",
        "own:",
        "own:chats:a",
        "own:chats:",
        "own:rail:order",
        "own::",
        "a",
        "é🚀",
        "items",
        "n",
        "d",
        "value",
        "at",
        "gone",
        "on",
        "order",
        "v",
    ];
    match dice.below(if deep > 3 { 7 } else { 11 }) {
        0 => Json::Null,
        1 => (dice.below(2) == 0).into(),
        2 => Json::Int(*dice.one(&[0, 1, 2, -1, i64::MAX, i64::MIN])),
        3 => Json::Real(1.5),
        4 => Json::Halves(vec![0xdc00]),
        5 | 6 => (*dice.one(&words)).into(),
        7 => Json::List((0..dice.below(4)).map(|_| odd(dice, deep + 1)).collect()),
        _ => Map((0..dice.below(6)).map(|_| ((*dice.one(&words)).to_owned(), odd(dice, deep + 1))).collect()).into(),
    }
}
/// The same, and nearer to a record.
fn nearly(dice: &mut Dice) -> Json {
    let rows = (0..dice.below(12)).map(|_| {
        let name =
            format!("own:{}:{}", dice.one(&["chats", "rail", "friends", "silenced", "set", "audience", "x"]), dice.one(&["a", "b", "order", ""]));
        let mut row = Map::default();
        for field in ["n", "d", "value", "at", "expires"] {
            if dice.below(9) > 0 {
                let ok =
                    [Json::Int(dice.below(3) as i64), "z".into(), json!({"at": *dice.one(&[1, i64::MAX, i64::MIN]), "on": false, "order": "[]"})];
                row.set(
                    field,
                    if dice.below(4) == 0 { odd(dice, 1) } else { ok[["n", "d", "value"].iter().position(|one| *one == field).unwrap_or(0)].clone() },
                );
            }
        }
        (name, Json::from(row))
    });
    json!({"v": 1_i64, "items": Map(rows.collect()), "observed": Map::default()})
}

#[test]
fn an_odd_record_does_no_harm() {
    let mut dice = Dice(11);
    for _ in 0..2000 {
        let read = json(&if dice.below(4) == 0 { odd(&mut dice, 0) } else { nearly(&mut dice) }.to_string());
        let doc = if dice.below(2) == 0 { read.to_string() } else { nearly(&mut dice).to_string() };
        let kept = json!({"who": "me", "unsent": odd(&mut dice, 0), "doc": doc.as_str()}).to_string();
        let mut it = Record::open(if dice.below(5) == 0 { &doc } else { &kept }, "me", "");
        let mut parts: Vec<_> = ["chats", "rail", "friends", "silenced", "set", "audience"].map(|id| part(id, r#"{"a":{"at":3},"":1}"#)).into();
        // Taken in, put here and written, it is what all have: read again there is nothing to say.
        let mut last = read;
        for round in 0..3 {
            for (id, lines) in it.join(&last, &parts, "a", 50) {
                let part = parts.iter_mut().find(|part| part.id == id).unwrap();
                lines
                    .0
                    .into_iter()
                    .for_each(|(line, value)| if value.is_null() { drop(part.lines.remove(&line)) } else { part.lines.set(&line, value) });
            }
            it.note(&parts);
            let next = it.write(&last);
            assert!(round < 2 || next.is_none(), "{last} and again {}", next.unwrap());
            if let Some(next) = next {
                it.written(&next);
                last = next;
            }
        }
        let again = Record::open(&it.to_keep(), "me", "");
        assert_eq!((&again.rows, &again.seen, &again.unsent), (&it.rows, &it.seen, &it.unsent));
        signed_out(&doc);
        moved(&doc, "me", "you");
    }
}

#[test]
fn a_record_full_of_lines_is_joined_quickly() {
    let rows = (0..3000).map(|i| format!(r#""own:silenced:{i}":{{"n":1,"d":"b","value":true}}"#));
    let read = with(&format!("{{{}}}", rows.collect::<Vec<_>>().join(",")));
    let mut it = device(&[]);
    let start = std::time::Instant::now();
    for _ in 0..5 {
        it.join(&read, &[part("silenced", "{}")], "a", 100);
        it.write(&read);
    }
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
}
