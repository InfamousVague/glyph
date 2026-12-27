//! What the app's Dart did, recorded from it (vectors/recaps_v1.json), and each rule that a recording does not show.
use super::asked::{self, Kind, Line, Text};
use super::sections::{self, Mark};
use crate::crypto::sha256;
use crate::files::hex;
use crate::json::Json;
use crate::text::letters;
use crate::time::{DAY, MINUTE};
use std::collections::HashSet;
use std::sync::LazyLock;
use unicode_segmentation::UnicodeSegmentation;

static RECORDED: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../vectors/recaps_v1.json")).unwrap());

pub fn recorded(part: &str, name: &str) -> &'static [Json] {
    RECORDED.get(part).unwrap().get(name).unwrap().list().unwrap()
}

/// A long text was written as the pieces it is made of, each with how often.
pub fn spelled(text: &Json) -> String {
    let piece = |piece: &Json| s(&piece.list().unwrap()[0]).repeat(n(&piece.list().unwrap()[1]));
    text.list().map_or_else(|| s(text).into(), |pieces| pieces.iter().map(piece).collect())
}
pub fn s(it: &Json) -> &str {
    it.str().unwrap()
}
pub fn n(it: &Json) -> usize {
    it.int().unwrap() as usize
}
pub fn yes(it: &Json) -> bool {
    it.bool().unwrap_or_else(|| it.int() == Some(1))
}
pub fn hashed(text: &str) -> String {
    hex(&sha256(text.as_bytes()))
}
/// A long one was written as its hash.
fn is_as(text: &str, recorded: &Json) -> bool {
    text == s(recorded) || hashed(text) == s(recorded)
}

#[test]
fn letters_are_cut_as_they_were() {
    for one in recorded("asked", "cuts") {
        let [text, cuts] = one.list().unwrap() else { panic!() };
        let found: Vec<_> = s(text).graphemes(true).map(|one| one.encode_utf16().count()).collect();
        assert_eq!(found, cuts.list().unwrap().iter().map(n).collect::<Vec<_>>(), "{text}");
    }
    assert_eq!((letters::first("e\u{301}🇨🇦👍🏽x", 3), letters::ends("ab👍🏽cd", 4)), ("e\u{301}🇨🇦👍🏽", Some(("ab", "cd"))));
    assert_eq!(letters::ends("ab👍🏽cd", 5), None);
    // A mark is no letter, and a letter in a circle is none either.
    assert_eq!(
        ['a', 'é', '字', 'क', 'ि', 'ا', '\u{64b}', 'Ⓐ', '7', 'Ⅳ'].map(letters::is_letter),
        [true, true, true, true, false, true, false, false, false, false]
    );
    assert!(letters::is_word('Ⅳ') && letters::is_word('½') && !letters::is_word('_'));
}

#[test]
fn what_a_model_is_given_and_told_reads_as_it_did() {
    for one in recorded("asked", "lines") {
        let [mine, who, text, line] = one.list().unwrap() else { panic!() };
        assert_eq!(asked::line(yes(mine), s(who), s(text)), s(line));
    }
    for one in recorded("asked", "cleaned") {
        let [answer, clean] = one.list().unwrap() else { panic!() };
        assert_eq!(asked::clean(answer.str().unwrap_or("")).as_deref(), clean.str(), "{answer}");
    }
    for one in recorded("asked", "asks") {
        let [text, asks, content, words] = one.list().unwrap() else { panic!() };
        assert_eq!(asked::ends_asking(s(text)), yes(asks), "{text}");
        assert_eq!(asked::has_content(&format!("Ana: {}", s(text))), yes(content), "{text}");
        assert_eq!(sections::words(s(text)), words.list().unwrap().iter().map(s).collect::<Vec<_>>(), "{text}");
    }
    for one in recorded("asked", "asked") {
        let [code, language, kind, text, told, name] = one.list().unwrap() else { panic!() };
        let language = language.str().map(|name| (s(code), name));
        let Some(kind) = Kind::of(s(kind)) else {
            assert_eq!(asked::in_brief(language), s(told));
            continue;
        };
        assert_eq!(asked::instructions(kind, s(text), language).as_deref(), told.str());
        assert_eq!(asked::name(kind, s(text), s(code)), s(name));
    }
    for one in recorded("asked", "unread") {
        let [people, texts, made] = one.list().unwrap() else { panic!() };
        let people: Vec<_> =
            people.list().unwrap().iter().map(|one| (s(&one.list().unwrap()[0]), one.list().unwrap()[1].str().unwrap_or(""))).collect();
        let text = |one: &'static Json| {
            let [from, mine, body] = one.list().unwrap() else { panic!() };
            Text { from: s(from), mine: yes(mine), body: s(body) }
        };
        let texts: Vec<_> = texts.list().unwrap().iter().map(text).collect();
        assert_eq!(asked::unread(&texts, &people).as_deref(), made.str());
    }
}

#[test]
fn a_week_is_cut_into_the_requests_it_was() {
    const FILES: [&str; 5] = ["Picture", "Voice message", "🎤 Voice message", "Attachment", "File"];
    for one in recorded("asked", "weeks") {
        let texts: Vec<_> = one.get("lines").unwrap().list().unwrap().iter().map(|one| spelled(&one.list().unwrap()[2])).collect();
        let line = |(one, text): (&'static Json, &'static mut String)| {
            let [mine, who, _] = one.list().unwrap() else { panic!() };
            Line { mine: yes(mine), who: s(who), file: FILES.contains(&text.as_str()), text }
        };
        let texts = Vec::leak(texts);
        let lines: Vec<_> = one.get("lines").unwrap().list().unwrap().iter().zip(texts).map(line).collect();
        let batches = asked::week(&lines);
        let was = one.get("batches").unwrap().list().unwrap();
        assert_eq!(batches.len(), was.len());
        for (batch, was) in batches.iter().zip(was) {
            let [first, last, _, worth, text] = was.list().unwrap() else { panic!() };
            assert_eq!((batch.first, batch.last, batch.worth), (n(first), n(last), yes(worth)));
            assert!(is_as(&batch.text, text) && batch.text.len() <= 1400, "{}", batch.text);
        }
    }
}

fn index(at: Option<usize>) -> i64 {
    at.map_or(-1, |at| at as i64)
}

#[test]
fn a_chat_has_the_sections_it_had_and_a_model_reads_them_as_it_did() {
    for one in recorded("asked", "maps") {
        let rows = one.get("rows").unwrap().list().unwrap();
        let kept: Vec<_> =
            rows.iter().enumerate().map(|(i, row)| (format!("m{i}"), row.list().unwrap()[1].to_string(), spelled(&row.list().unwrap()[6]))).collect();
        let mark = |(row, (id, who, text)): (&'static Json, &'_ (String, String, String))| {
            let row = row.list().unwrap();
            let at = row[0].int().unwrap();
            let (id, who, text) =
                (Box::leak(id.clone().into_boxed_str()), Box::leak(who.clone().into_boxed_str()), Box::leak(text.clone().into_boxed_str()));
            Mark {
                id,
                at,
                day: at.div_euclid(DAY) as i32,
                who,
                name: s(&row[2]),
                mine: yes(&row[3]),
                text,
                event: yes(&row[4]),
                hidden: !yes(&row[5]),
            }
        };
        let marks: Vec<_> = rows.iter().zip(&kept).map(mark).collect();
        let bookmarks: HashSet<_> = one.get("bookmarks").unwrap().list().unwrap().iter().map(s).collect();
        let folds: Vec<Vec<String>> =
            one.get("folds").unwrap().members().iter().map(|(_, ids)| ids.list().unwrap().iter().map(|id| s(id).into()).collect()).collect();
        let found = sections::sections(&marks, yes(one.get("turns").unwrap()), &bookmarks, &folds);
        let as_recorded = |section: &sections::Section| {
            let (first, last) = sections::quotes(&marks, section);
            let reply = sections::reply(&marks, section);
            vec![section.from as i64, section.to as i64, section.count as i64, section.group.into(), index(first), index(last), index(reply)]
        };
        let was: Vec<Vec<i64>> =
            one.get("sections").unwrap().list().unwrap().iter().map(|one| one.list().unwrap().iter().map(|n| n.int().unwrap()).collect()).collect();
        assert_eq!(found.iter().map(as_recorded).collect::<Vec<_>>(), was);
        let chunks = sections::chunks(&marks, &found);
        let was = one.get("chunks").unwrap().list().unwrap();
        assert_eq!(chunks.len(), was.len());
        for (chunk, was) in chunks.iter().zip(was) {
            let [from, _, worth, text] = was.list().unwrap() else { panic!() };
            assert_eq!((found[chunk.section].from, chunk.worth), (n(from), yes(worth)));
            assert!(is_as(&chunk.text, text), "{}", chunk.text);
        }
    }
}

#[test]
fn an_answer_about_a_section_is_shown_or_refused_as_it_was() {
    let texts = recorded("asked", "transcripts");
    for one in recorded("asked", "checked") {
        let [text, answer, shown] = one.list().unwrap() else { panic!() };
        assert_eq!(sections::check(s(answer), s(&texts[n(text)])).as_deref(), shown.str(), "{answer} of {text}");
    }
}

#[test]
fn a_chat_longer_than_what_is_read_of_it_is_cut_as_it_was() {
    let says = recorded("asked", "asks");
    for one in recorded("asked", "far") {
        let [count, seed, cuts, read] = one.list().unwrap() else { panic!() };
        let (count, seed) = (n(count), n(seed));
        let mut at = 20468 * DAY - 3 * MINUTE;
        let ids: Vec<_> = (0..count).map(|i| (format!("m{i}"), ((i * i + seed) % 3).to_string(), format!("p{}", (i * i + seed) % 3))).collect();
        let mark = |(i, (id, who, name)): (usize, &'_ (String, String, String))| {
            let pause = (i * 7 + seed) % 6;
            at += [0, 30_000, 60_000, 299_999, 300_000, 1_200_000][if pause == 5 && i % 9 > 0 { 2 } else { pause }];
            let text = s(&says[(i / 5 * 3 + i * i % 7 + seed) % says.len()].list().unwrap()[0]);
            Mark {
                id: id.clone().leak(),
                at,
                day: at.div_euclid(DAY) as i32,
                who: who.clone().leak(),
                name: name.clone().leak(),
                mine: who == "0",
                text,
                event: i % 13 == 5,
                hidden: i % 17 == 3,
            }
        };
        let marks: Vec<Mark> = ids.iter().enumerate().map(mark).collect();
        let sections = sections::sections(&marks, false, &HashSet::new(), &[]);
        let lines: String = sections.iter().map(|one| format!("{} {} {} {}\n", one.from, one.to, one.count, one.group)).collect();
        assert_eq!(hashed(&lines), s(cuts));
        let chunks: Vec<_> = sections::chunks(&marks, &sections).into_iter().map(|chunk| chunk.text).collect();
        assert_eq!(hashed(&chunks.join("\n\n")), s(read));
    }
}
