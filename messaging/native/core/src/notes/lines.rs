//! The line changes carried by a save. Equal edges are kept even for a wholesale rewrite.
pub(super) type Change = (usize, usize, Vec<String>);

fn pairs(a: &[&str], b: &[&str]) -> Vec<(usize, usize)> {
    let start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let end = a[start..].iter().rev().zip(b[start..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (n, m) = (a.len() - end, b.len() - end);
    let mut out: Vec<_> = (0..start).map(|i| (i, i)).collect();
    if n > start && m > start {
        // Myers' furthest x for each diagonal. Store just the reachable diagonals and bound the trace.
        let mut trace: Vec<Vec<usize>> = Vec::new();
        'search: for depth in 0..=(n + m - start * 2).min(2048) {
            let mut next = Vec::with_capacity(depth + 1);
            for j in 0..=depth {
                let mut x = if let Some(last) = trace.last() {
                    if j == 0 || j < depth && last[j - 1] < last[j] { last[j] } else { last[j - 1] + 1 }
                } else {
                    start
                };
                let mut y = x + depth - 2 * j;
                while x < n && y < m && a[x] == b[y] {
                    x += 1;
                    y += 1;
                }
                next.push(x);
                if x >= n && y >= m {
                    let mut j = j;
                    for (d, last) in trace.iter().enumerate().rev() {
                        if j != 0 && (j > d || last[j - 1] >= last[j]) {
                            j -= 1;
                        }
                        let px = last[j];
                        let py = px + d - 2 * j;
                        while x > px && y > py {
                            x -= 1;
                            y -= 1;
                            out.push((x, y));
                        }
                        (x, y) = (px, py);
                    }
                    out[start..].reverse();
                    break 'search;
                }
            }
            trace.push(next);
        }
    }
    out.extend((0..end).map(|k| (n + k, m + k)));
    out
}

pub(super) fn changes(from: &str, to: &str) -> Vec<Change> {
    let a: Vec<_> = from.split('\n').collect();
    let b: Vec<_> = to.split('\n').collect();
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    for (x, y) in pairs(&a, &b).into_iter().chain([(a.len(), b.len())]) {
        if x != i || y != j {
            out.push((i, x - i, b[j..y].iter().map(|s| (*s).to_owned()).collect()));
        }
        (i, j) = (x + 1, y + 1);
    }
    out
}

pub(super) fn apply(from: &str, changes: &[Change]) -> Option<String> {
    let lines: Vec<_> = from.split('\n').collect();
    let mut out = Vec::new();
    let mut i = 0;
    for (at, drop, put) in changes {
        out.extend_from_slice(lines.get(i..*at)?);
        out.extend(put.iter().map(String::as_str));
        i = at.checked_add(*drop)?;
    }
    out.extend_from_slice(lines.get(i..)?);
    Some(out.join("\n"))
}

pub(super) fn shared(a: &str, b: &str) -> String {
    let left: Vec<_> = a.split('\n').collect();
    pairs(&left, &b.split('\n').collect::<Vec<_>>()).into_iter().map(|(i, _)| left[i]).collect::<Vec<_>>().join("\n")
}

/// Disjoint edits survive. At an insertion or without an ancestor, keep both sides' distinct lines.
pub(super) fn merge(base: &str, newer: &str, older: &str, both: bool) -> String {
    let lines: Vec<_> = base.split('\n').collect();
    let mut edits: Vec<_> = [newer, older]
        .into_iter()
        .enumerate()
        .flat_map(|(side, text)| changes(base, text).into_iter().map(move |(i, n, put)| (i, i + n, put, side)))
        .collect();
    edits.sort_by_key(|e| (e.0, e.1));
    let mut out = Vec::new();
    let (mut copied, mut i) = (0, 0);
    while i < edits.len() {
        let start = edits[i].0;
        let mut end = edits[i].1;
        let first = i;
        i += 1;
        while let Some((x, y, _, _)) = edits.get(i) {
            if !(if x < y { *x < end } else { start < *x && *x < end || start == end && *x == start }) {
                break;
            }
            end = end.max(*y);
            i += 1;
        }
        out.extend_from_slice(&lines[copied..start]);
        copied = end;
        let side = |index| {
            let mut result = Vec::new();
            let mut cursor = start;
            for (x, y, put, _) in edits[first..i].iter().filter(|entry| entry.3 == index) {
                result.extend_from_slice(&lines[cursor..*x]);
                result.extend(put.iter().map(String::as_str));
                cursor = *y;
            }
            result.extend_from_slice(&lines[cursor..end]);
            result
        };
        let a = side(edits[first].3);
        if i == first + 1 {
            out.extend(a);
            continue;
        }
        let other = side(1 - edits[first].3);
        let (a, b) = if edits[first].3 == 0 { (a, other) } else { (other, a) };
        if start == end || both {
            let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
            let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
            out.extend_from_slice(&a[..a.len() - tail]);
            out.extend_from_slice(&b[head..b.len() - tail]);
            out.extend_from_slice(&a[a.len() - tail..]);
        } else {
            out.extend(a);
        }
    }
    out.extend_from_slice(&lines[copied..]);
    out.join("\n")
}
