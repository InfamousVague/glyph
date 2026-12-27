//! A review copy shows every non-ASCII character of a phrase, even those which cannot be seen.
//! Its icon is summarized, not copied to a line the reviewer would have to scroll through.
use super::format;
use crate::{
    json::Json,
    text::{base64, units},
};
use std::collections::HashSet;
use std::fmt::Write;

pub fn pretty(bytes: &[u8]) -> Option<String> {
    let mut text = String::new();
    write(&format::json(bytes).ok()?.sorted(), 0, false, &mut text);
    Some(text)
}

fn write(v: &Json, depth: usize, phrase: bool, text: &mut String) {
    let (begin, end, count) = match v {
        Json::Map(m) => ('{', '}', m.0.len()),
        Json::List(l) => ('[', ']', l.len()),
        Json::Text(_) if phrase => {
            for c in v.to_string().chars() {
                if (' '..='~').contains(&c) {
                    text.push(c)
                } else {
                    let _ = write!(text, "\\u{{{:04X}}}", c as u32);
                }
            }
            return;
        }
        _ => return v.write(text),
    };
    let indent = "  ".repeat(depth);
    text.push(begin);
    for i in 0..count {
        if i != 0 {
            text.push(',');
        }
        text.push('\n');
        text.push_str(&indent);
        text.push_str("  ");
        match v {
            Json::Map(m) => {
                let (key, value) = &m.0[i];
                Json::from(key.as_str()).write(text);
                text.push_str(": ");
                if depth == 0
                    && key == "icon"
                    && let Some(icon) = value.str()
                {
                    let n = base64::decode(icon).map_or_else(|| units::length(icon), |b| b.len());
                    let _ = write!(text, "<icon: {n} bytes>");
                } else {
                    let phrases = phrase || (matches!(value, Json::List(_)) && matches!(key.as_str(), "any" | "all" | "none"));
                    write(value, depth + 1, phrases, text);
                }
            }
            Json::List(l) => write(&l[i], depth + 1, phrase, text),
            _ => unreachable!(),
        }
    }
    if count > 0 {
        text.push('\n');
        text.push_str(&indent);
    }
    text.push(end);
}

const TRACE_LIMIT: usize = 2000;

/// With no common line there is only one block to replace. Index references
/// from the shorter side, bounded by the number of bytes a pack can hold.
/// The index is released before any Myers trace is allocated.
fn disjoint(left: &[String], right: &[String]) -> bool {
    let (short, long) = if left.len() < right.len() { (left, right) } else { (right, left) };
    if long.len() > format::MOST || short.iter().chain(long).map(String::len).sum::<usize>() > 2 * format::MOST {
        return false;
    }
    let lines: HashSet<_> = short.iter().collect();
    long.iter().all(|line| !lines.contains(line))
}

/// Myers' shortest edit path. Only keep diagonals already reached for backtracking.
/// The limit applies to the edit count, independent of any common leading or trailing lines.
pub fn diff(a: &[String], b: &[String], most: usize) -> Option<Vec<String>> {
    let start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let tail = a[start..].iter().rev().zip(b[start..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (left, right) = (&a[start..a.len() - tail], &b[start..b.len() - tail]);
    // A caller may allow a larger edit without increasing the trace budget.
    // A wholesale replacement has a known shortest script, deletions first.
    let edits = left.len() + right.len();
    if edits > TRACE_LIMIT && edits <= most && disjoint(left, right) {
        let mut out = a[..start].iter().map(|s| format!("  {s}")).collect::<Vec<_>>();
        out.extend(left.iter().map(|s| format!("- {s}")));
        out.extend(right.iter().map(|s| format!("+ {s}")));
        out.extend(a[a.len() - tail..].iter().map(|s| format!("  {s}")));
        return Some(out);
    }
    let most = most.min(TRACE_LIMIT);
    if left.len().abs_diff(right.len()) > most {
        return None;
    }
    let mut out = a[..start].iter().map(|s| format!("  {s}")).collect::<Vec<_>>();
    let mut trace = Vec::new();
    // A row indexes k=-d,-d+2,...,d. In the previous row, k+1 is at i and k-1 at i-1.
    let down = |row: &Vec<usize>, i: usize| i == 0 || (i < row.len() && row[i - 1] < row[i]);
    'search: for d in 0..=most {
        let mut row = Vec::with_capacity(d + 1);
        for i in 0..=d {
            let mut x = if d == 0 {
                0
            } else {
                let last = &trace[d - 1];
                if down(last, i) { last[i] } else { last[i - 1] + 1 }
            };
            let mut y = x + d - 2 * i;
            while x < left.len() && y < right.len() && left[x] == right[y] {
                x += 1;
                y += 1;
            }
            row.push(x);
            if x >= left.len() && y >= right.len() {
                let (mut x, mut y, mut i) = (left.len(), right.len(), i);
                let mut back = vec![];
                for d in (1..=d).rev() {
                    let last = &trace[d - 1];
                    let insert = down(last, i);
                    if !insert {
                        i -= 1;
                    }
                    let prev_x = last[i];
                    let prev_y = prev_x + d - 1 - 2 * i;
                    while x > prev_x && y > prev_y {
                        x -= 1;
                        y -= 1;
                        back.push(format!("  {}", left[x]));
                    }
                    if insert {
                        back.push(format!("+ {}", right[prev_y]));
                    } else {
                        back.push(format!("- {}", left[prev_x]));
                    }
                    x = prev_x;
                    y = prev_y;
                }
                out.extend(back.into_iter().rev());
                break 'search;
            }
        }
        if d == most {
            return None;
        }
        trace.push(row);
    }
    out.extend(a[a.len() - tail..].iter().map(|s| format!("  {s}")));
    Some(out)
}

pub fn shown(lines: Vec<String>, context: usize) -> Vec<String> {
    let mut out = vec![];
    let mut end = 0;
    for (i, line) in lines.iter().enumerate() {
        if line.starts_with("  ") {
            continue;
        }
        let start = i.saturating_sub(context).max(end);
        if start > end && !out.is_empty() {
            out.push("…".to_owned());
        }
        end = i.saturating_add(context).saturating_add(1).min(lines.len());
        out.extend_from_slice(&lines[start..end]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn lines(it: &str) -> Vec<String> {
        it.split_whitespace().map(String::from).collect()
    }
    #[test]
    fn change_with_shared_ends_and_separate_contexts() {
        let a = lines("same a b c d e f g h i j k");
        let b = lines("same z b c d e f g h i y k");
        assert_eq!(diff(&a, &b, 3), None);
        assert_eq!(shown(diff(&a, &b, 4).unwrap(), 1), ["  same", "- a", "+ z", "  b", "…", "  i", "- j", "+ y", "  k"]);
        assert!(shown(diff(&a, &a, 0).unwrap(), 1).is_empty());
    }
    #[test]
    fn complete_replacement_can_exceed_the_trace_but_never_the_requested_limit() {
        let before = (0..3000).map(|i| format!("a{i}")).collect::<Vec<_>>();
        let after = (0..3000).map(|i| format!("b{i}")).collect::<Vec<_>>();
        assert!(diff(&before, &after, 2000).is_none());
        assert!(diff(&before, &after, 5999).is_none());
        let changed = diff(&before, &after, 6000).unwrap();
        assert_eq!(changed.len(), 6000);
        assert_eq!(changed[0], "- a0");
        assert_eq!(changed[2999], "- a2999");
        assert_eq!(changed[3000], "+ b0");
        assert_eq!(changed[5999], "+ b2999");
    }
    #[test]
    fn only_disjoint_interiors_can_skip_the_search() {
        let mut before = vec!["a".to_owned(); 1003];
        let mut after = vec!["b".to_owned(); 1003];
        for lines in [&mut before, &mut after] {
            lines[0] = "head".into();
            lines[1002] = "tail".into();
        }
        let changed = diff(&before, &after, 2002).unwrap();
        assert_eq!(changed.len(), 2004);
        assert_eq!(changed.first().unwrap(), "  head");
        assert_eq!(changed.last().unwrap(), "  tail");
        after[501] = "a".into();
        let shorter = diff(&before, &after, 2002).unwrap();
        assert_eq!(shorter.len(), 2003);
        assert!(shorter.iter().any(|s| s == "  a"));
    }
    #[test]
    fn every_short_edit_reconstructs_both_inputs() {
        let words = (0..32).map(|n| format!("{n:b}").chars().map(|c| c.to_string()).collect::<Vec<_>>()).collect::<Vec<_>>();
        for a in &words {
            for b in &words {
                let d = diff(a, b, 10).unwrap();
                let side = |omit| d.iter().filter(|line| !line.starts_with(omit)).map(|line| line[2..].to_string()).collect::<Vec<_>>();
                assert_eq!(side('+'), *a);
                assert_eq!(side('-'), *b);
            }
        }
    }
    #[test]
    fn phrases_are_visible() {
        let v = pretty(r#"{"icon":"YWJj","name":"世界","any":["café🙂"]}"#.as_bytes()).unwrap();
        assert!(v.contains(r#"caf\u{00E9}\u{1F642}"#) && v.contains("世界") && v.contains("<icon: 3 bytes>"));
    }
}
