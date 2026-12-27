//! Bounded previews of the note beside an open editor. Only ask the host for a
//! longer prefix when a complete line or a block boundary has not arrived yet.
use super::NoteSlice;
use crate::text::{format, is_gap, units};

fn marker(line: &str) -> Option<&str> {
    let word = line.trim_start_matches(is_gap);
    if let Some(tail) = word.strip_prefix('>') {
        return Some(tail.trim_start_matches(is_gap));
    }
    let bullet = word.starts_with(['-', '*', '+']);
    let tail = if bullet {
        &word[1..]
    } else if word.starts_with('#') {
        let tail = word.trim_start_matches('#');
        if word.len() - tail.len() > 6 {
            return None;
        }
        tail
    } else {
        let tail = word.trim_start_matches(|c: char| c.is_ascii_digit());
        if tail.len() == word.len() {
            return None;
        }
        tail.strip_prefix(['.', ')'])?
    };
    if !tail.starts_with(is_gap) {
        return None;
    }
    let tail = tail.trim_start_matches(is_gap);
    if bullet
        && tail.starts_with('[')
        && let Some(after) = tail.get(3..)
        && matches!(tail.get(..3), Some("[ ]" | "[x]" | "[X]"))
        && after.starts_with(is_gap)
    {
        return Some(after.trim_start_matches(is_gap));
    }
    Some(tail)
}

fn words(line: &str, text: &mut String, seen: &mut bool) {
    let mut tail = line;
    while let Some(next) = marker(tail) {
        tail = next;
    }
    let tail = units::trim(tail);
    if tail.starts_with("```") || tail.chars().all(|c| matches!(c, '-' | '|' | ':' | ' ')) {
        return;
    }
    if *seen && !text.ends_with(' ') {
        text.push(' ');
    }
    *seen = true;
    for c in format::plain(tail).chars() {
        if !is_gap(c) {
            text.push(c);
        } else if !text.ends_with(' ') {
            text.push(' ');
        }
    }
}

fn shallow(line: &str) -> Option<&str> {
    let start = line.trim_start_matches(' ');
    (line.len() - start.len() <= 3).then_some(start)
}

fn boundary(line: &str) -> bool {
    if line.trim_matches([' ', '\t']).is_empty() {
        return true;
    }
    let Some(start) = shallow(line) else { return false };
    let body = start.trim_start_matches('#');
    if (1..=6).contains(&(start.len() - body.len())) && (body.is_empty() || body.starts_with(' ')) {
        return true;
    }
    start.strip_prefix(['-', '+', '*']).is_some_and(|tail| {
        tail.starts_with([' ', '\t'])
            && tail.trim_start_matches([' ', '\t']).chars().next().is_some_and(|c| !is_gap(c) && !matches!(c, '|' | ':' | '-'))
    })
}

fn keeps_going(line: &str) -> bool {
    let tail = line.trim_start_matches(|c: char| is_gap(c) || c.is_ascii_digit() || ">*+-.)".contains(c));
    tail.starts_with('<') || tail.starts_with("```") || tail.starts_with("~~~") || line.trim_matches(is_gap) == "$$"
}

fn opening(line: &str) -> Option<&str> {
    let fence = line.chars().next().filter(|&c| c == '`' || c == '~')?;
    let rest = line.trim_start_matches(fence);
    let count = line.len() - rest.len();
    (count >= 3 && (fence == '~' || !rest.contains('`'))).then(|| &line[..count])
}

fn closes(line: &str, fence: &str) -> bool {
    shallow(line).is_some_and(|start| {
        start.starts_with(fence) && start.trim_start_matches(fence.as_bytes()[0] as char).trim_end_matches([' ', '\t']).is_empty()
    })
}

fn head(note: &str, whole: bool, slice: &mut NoteSlice) {
    let mut fence = None;
    let mut from = 0;
    let mut lines = note.split('\n').peekable();
    for i in 0..=64 {
        let Some(line) = lines.next() else { return };
        if !whole && lines.peek().is_none() {
            slice.more = true;
            return;
        }
        if line.contains('\r') {
            return;
        }
        if let Some(mark) = fence {
            if closes(line, mark) {
                fence = None;
            }
        } else if i >= 40 && boundary(line) {
            slice.end = Some(from - 1);
            return;
        } else if let Some(open) = opening(line) {
            fence = Some(open);
        } else if keeps_going(line) {
            return;
        }
        from += units::length(line) as i64 + 1;
    }
}

pub(super) fn preview(note: &str, whole: bool, most: Option<i64>) -> NoteSlice {
    let mut answer = NoteSlice { more: false, read: 0, words: String::new(), end: None };
    let Some(limit) = most else {
        head(note, whole, &mut answer);
        return answer;
    };
    if limit < 0 {
        return answer;
    }
    let limit = limit as usize;
    let mut seen = false;
    let mut lines = note.split('\n').peekable();
    while let Some(line) = lines.next() {
        if !whole && lines.peek().is_none() {
            answer.more = true;
            break;
        }
        answer.read += units::length(line) as i64;
        let before = answer.words.len();
        words(line, &mut answer.words, &mut seen);
        if answer.words.len() != before && units::length(&answer.words) > limit {
            let shown = units::cut(&answer.words, limit);
            // Keep the entire final scalar only when Dart needs to cut
            // through a UTF-16 pair. Never ship the rest of a long line.
            let (end, bytes) = if units::length(shown) < limit {
                (limit, units::cut(&answer.words, limit + 1).len())
            } else {
                let clean = shown.trim_end_matches(crate::text::is_gap);
                (units::length(clean), clean.len())
            };
            answer.words.truncate(bytes);
            answer.end = Some(end as i64);
            break;
        }
    }
    answer
}
