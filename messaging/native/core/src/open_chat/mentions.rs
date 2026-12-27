//! Names in the composer. Offsets are counted in UTF-16 units, as in a message.
use crate::spaces::Mention;
use crate::text::format::Named;
use crate::text::{is_gap, letters, units};
use crate::{calls, wire};

wire! {
    pub struct MentionPick<'a> {
        pub text: &'a str,
        pub names: Vec<Named>,
        pub start: u32,
        pub end: u32,
        pub prefix: &'a str,
        pub id: String,
        pub display: &'a str,
        pub insert: bool,
    }
    pub struct NameQuery {
        pub start: u32,
        pub text: String,
    }
    pub struct NameEdit {
        pub names: Vec<Named>,
        /// A partial deletion takes the rest of a name with it.
        pub text: Option<String>,
        pub cursor: Option<u32>,
    }
    pub struct MarkedSelection {
        pub text: String,
        pub start: u32,
        pub end: u32,
    }
    pub struct ChangeRegion {
        pub start: u32,
        pub old_end: u32,
        pub new_end: u32,
    }
}

calls! {
    now {
        /// The names that stand in these words. Where the words are trimmed before sending the names move with them.
        pub fn names_in_words(text: &str, names: Vec<Named>, channels: bool, trim: bool) -> Vec<Named> {
            let lead = if trim { units::length(text) - units::length(units::trim_start(text)) } else { 0 };
            let text = if trim { units::trim(text) } else { text };
            let all = names.into_iter().map(|n| Mention { start: i64::from(n.start) - lead as i64, length: n.length.into(), id: n.id }).collect();
            Mention::believed(all, text, channels).into_iter().map(|m| Named { start: m.start as u32, length: m.length as u32, id: m.id }).collect()
        }

        /// What follows the nearest free @ before this cursor, on this line.
        pub fn name_query(words: &str, cursor: u32, names: Vec<Named>) -> Option<NameQuery> {
            let mut at = cursor;
            let before = units::cut(words, cursor as usize);
            if units::length(before) != cursor as usize {
                return None;
            }
            for (index, c) in before.char_indices().rev() {
                at -= c.len_utf16() as u32;
                if cursor - at > 41 || matches!(c, '\n' | '\r') {
                    return None;
                }
                if c != '@' {
                    continue;
                }
                if words[..index].chars().next_back().is_some_and(|c| letters::is_word(c) || "_.@/:+-".contains(c)) {
                    return None;
                }
                if names.iter().any(|n| at >= n.start && at - n.start < n.length) {
                    return None;
                }
                let text = &before[index + 1..];
                return (units::trim_start(text) == text).then(|| NameQuery { start: at, text: text.into() });
            }
            None
        }

        /// A person's name as it stands after the @.
        pub fn name_in_words(name: &str) -> String {
            let one = name.split(is_gap).filter(|it| !it.is_empty()).collect::<Vec<_>>().join(" ");
            units::trim(units::cut(units::trim(&one), 80)).into()
        }

        /// The name picked for the query at the cursor or inserted in place of a selection.
        pub fn name_pick(pick: MentionPick<'_>) -> Option<NameEdit> {
            let MentionPick { text, names, start, end, prefix, id, display, insert } = pick;
            let name = name_in_words(display);
            let (before, after) = edges(text, start, end)?;
            if name.is_empty() { return None; }
            let lead = insert && !before.is_empty() && !before.ends_with([' ', '\n']);
            let start_of_name = start + u32::from(lead);
            let words = format!("{prefix}{name}");
            let length = units::length(&words) as u32;
            let space = !after.starts_with(' ');
            let cursor = start_of_name + length + u32::from(space);
            let mut names: Vec<_> = names.into_iter().filter_map(|mut n| {
                if n.start.saturating_add(n.length) <= start {
                    return Some(n);
                }
                n.start = n.start.checked_sub(end)?.checked_add(cursor)?;
                Some(n)
            }).collect();
            names.push(Named { start: start_of_name, length, id });
            names.sort_by_key(|it| it.start);
            let text = format!("{before}{}{words}{}{after}", if lead {" "} else {""}, if space {" "} else {""});
            Some(NameEdit {names, text: Some(text), cursor: Some(cursor)})
        }

        /// Put signs around selected words, or toggle a quote at every line they touch.
        pub fn mark_selection(text: &str, start: u32, end: u32, open: &str, close: &str, quote: bool) -> Option<MarkedSelection> {
            let (before, after) = edges(text, start, end)?;
            if !quote {
                let selected = &text[before.len()..text.len()-after.len()];
                let by = units::length(open) as u32;
                let text = format!("{before}{open}{selected}{close}{after}");
                return Some(MarkedSelection {text, start: start + by, end: end + by});
            }
            let at = before.rfind('\n').map_or(0, |i| i+1);
            let lines: Vec<_> = text[at..text.len()-after.len()].split('\n').collect();
            let remove = lines.iter().all(|line| line.starts_with("> "));
            let mut out = String::from(&text[..at]);
            let mut where_ = units::length(&out) as u32;
            let mut cursor = [start, end];
            for (i, line) in lines.into_iter().enumerate() {
                if i > 0 { out.push('\n'); }
                for (pos, old) in cursor.iter_mut().zip([start,end]) {
                    if old >= where_ {
                        if remove { *pos -= (old-where_).min(2); } else { *pos += 2; }
                    }
                }
                if remove {
                    out.push_str(&line[2..]);
                } else {
                    out.push_str("> ");
                    out.push_str(line);
                }
                where_ += units::length(line) as u32 + 1;
            }
            out.push_str(after);
            Some(MarkedSelection {text:out,start:cursor[0],end:cursor[1]})
        }

        /// The stretch of the words that changed. The selection disambiguates edits among repeated letters.
        pub fn change_region(was: &str, now: &str, start: Option<u32>, end: Option<u32>, cursor: Option<u32>) -> ChangeRegion {
            region(&was.encode_utf16().collect::<Vec<_>>(), &now.encode_utf16().collect::<Vec<_>>(), start, end, cursor)
        }

        /// Names move with their words. Typing into a name turns it into ordinary words.
        pub fn names_edited(was: &str, now: &str, names: Vec<Named>, start: Option<u32>, end: Option<u32>, cursor: Option<u32>) -> NameEdit {
            if was == now || names.is_empty() {
                return NameEdit { names, text: None, cursor: None };
            }
            let old = was.encode_utf16().collect::<Vec<_>>();
            let new = now.encode_utf16().collect::<Vec<_>>();
            let r = region(&old, &new, start, end, cursor);
            let (mut from, mut to) = (r.start, r.old_end);
            if r.new_end == from && to > from {
                for n in &names {
                    let limit = n.start.saturating_add(n.length);
                    if n.start < r.old_end && limit > r.start && limit <= old.len() as u32 {
                        from = from.min(n.start);
                        to = to.max(limit);
                    }
                }
            }
            let whole = from != r.start || to != r.old_end;
            let by = if whole { from } else { r.new_end };
            let names = names
                .into_iter()
                .filter_map(|mut n| {
                    if n.start.saturating_add(n.length) <= from {
                        return Some(n);
                    }
                    n.start = n.start.checked_sub(to)?.checked_add(by)?;
                    Some(n)
                })
                .collect();
            let text = whole.then(|| String::from_utf16_lossy(&old[..from as usize]) + &String::from_utf16_lossy(&old[to as usize..]));
            NameEdit { names, text, cursor: whole.then_some(from) }
        }
    }
}

fn edges(text: &str, start: u32, end: u32) -> Option<(&str, &str)> {
    let before = units::cut(text, start as usize);
    let through = units::cut(text, end as usize);
    if start > end || units::length(before) != start as usize || units::length(through) != end as usize {
        return None;
    }
    Some((before, &text[through.len()..]))
}

fn region(old: &[u16], new: &[u16], start: Option<u32>, end: Option<u32>, cursor: Option<u32>) -> ChangeRegion {
    if let (Some(a), Some(b), Some(c)) = (start, end, cursor)
        && a <= b
        && b as usize <= old.len()
        && c as usize <= new.len()
    {
        let from = a.min(c);
        if old[..from as usize] == new[..from as usize] {
            if old[b as usize..] == new[c as usize..] {
                return ChangeRegion { start: from, old_end: b, new_end: c };
            }
            if a == b && a == c && old.len() > new.len() {
                let last = a as usize + old.len() - new.len();
                if old[last..] == new[a as usize..] {
                    return ChangeRegion { start: a, old_end: last as u32, new_end: a };
                }
            }
        }
    }
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(|(a, b)| a == b).count();
    ChangeRegion { start: head as u32, old_end: (old.len() - tail) as u32, new_end: (new.len() - tail) as u32 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{json, json::Json};
    #[test]
    fn a_selection_keeps_its_place_among_the_marks() {
        let marked = mark_selection("🍊\nb", 0, 4, "", "", true).unwrap();
        assert_eq!((marked.text.as_str(), marked.start, marked.end), ("> 🍊\n> b", 2, 8));
        let plain = mark_selection(&marked.text, marked.start, marked.end, "", "", true).unwrap();
        assert_eq!((plain.text.as_str(), plain.start, plain.end), ("🍊\nb", 0, 4));
        let picked = name_pick(MentionPick {
            text: "🍊 @s hi",
            names: vec![],
            start: 3,
            end: 5,
            prefix: "@",
            id: "sam".into(),
            display: "Sam",
            insert: false,
        })
        .unwrap();
        assert_eq!(picked.text.as_deref(), Some("🍊 @Sam hi"));
        assert_eq!(picked.cursor, Some(7));
        assert_eq!(picked.names[0].start, 3);
        assert!(mark_selection("🍊", 1, 2, "*", "*", false).is_none());
    }

    #[test]
    fn queries_and_partial_deletions() {
        let data = Json::read(include_str!("../../vectors/format_v1.json")).unwrap();
        for row in data.get("mentions").unwrap().list().unwrap() {
            let [words, at] = row.list().unwrap() else { unreachable!() };
            let words = words.str().unwrap();
            assert_eq!(name_query(words, units::length(words) as u32, vec![]).map(|it| i64::from(it.start)), at.int());
        }
        for row in data.get("edits").unwrap().list().unwrap() {
            let [now, text, cursor, names] = row.list().unwrap() else { unreachable!() };
            let old = vec![Named { start: 4, length: 5, id: "m".into() }, Named { start: 14, length: 5, id: "f".into() }];
            let got = names_edited("Hey @Maya and @Fred", now.str().unwrap(), old, None, None, None);
            assert_eq!(got.text.as_deref(), text.str());
            assert_eq!(got.cursor.map(i64::from), cursor.int());
            assert_eq!(&Json::from(got.names.into_iter().map(|it| json!([it.start as i64, it.length as i64, it.id])).collect::<Vec<_>>()), names);
        }
    }
}
