//! A bot's card before any service has answered. A specific title wins. Otherwise the post must name just one item.
use super::Link;
use crate::linked::LinkedCard;
use crate::patterns;
use crate::text::{is_gap, letters, units};
use std::collections::HashSet;

pub(super) mod item;

patterns! {
    URL = r#"(?i)https?://[^\s<>()\[\]"]+"#;
    SHORTCODE = r"(?i):[a-z0-9_+-]{2,40}:";
    EDITS = r"(?i)\d{1,4}\s+(?:more\s+)?edits?";
    FILES = r"(?i)^(?:attachments?|files?|images?|screenshots?|media)$";
    PROJECT = r"\b[A-Z][A-Z0-9_-]{1,60}-[A-Z0-9]{1,8}\b";
    PRIORITY = r"(?i)priority|severity|urgency";
    STAGE = r"(?i)^(?:status|state|stage|progress)$";
    OWNER = r"(?i)assign|owner|person|who|lead|dri";
    URGENT = r"(?i)^\W*(?:p0|p1|sev ?[01]|urgent|critical|blocker|highest)\b";
    HIGH = r"(?i)^\W*(?:p2|sev ?2|high)\b";
    LOW = r"(?i)^\W*(?:p[3-9]|low|lowest|medium|normal|none)\b";
    FAILED = r"(?i)\b(?:failed|failure|errored|crashed)\b";
    CANCELED = r"(?i)\bcancell?ed\b";
    RESOLVED = r"(?i)\bresolved\b";
    MERGED = r"(?i)\bmerged\b";
    BUILDING = r"(?i)\b(?:in progress|building|deploying)\b";
    QUEUED = r"(?i)\bqueued\b";
    READY = r"(?i)\b(?:deployed|succeeded|successfully|finished|completed|ready)\b";
    IN = r"(?i)\bin\s+";
}

impl Link<'_> {
    fn whole(&self) -> bool {
        matches!(self.kind, "board" | "project" | "repository")
    }
}

pub(super) fn subject(card: &LinkedCard) -> Option<Link<'_>> {
    let mut seen = HashSet::new();
    let mut links = Vec::new();
    for url in [card.link.as_deref(), card.source.as_deref()].into_iter().flatten() {
        if let Some(l) = Link::parse(url)
            && seen.insert(l.key())
        {
            if !l.whole() {
                return Some(l);
            }
            links.push(l);
        }
    }
    let words = [&card.title, &card.pretext, &card.author, &card.text].into_iter().chain(card.fields.iter().map(|f| &f.value));
    let buttons = card.buttons.iter().filter_map(|b| Link::parse(&b.url));
    for l in words.flat_map(|s| Link::all_in(s, 12)).chain(buttons) {
        if seen.insert(l.key()) {
            links.push(l);
        }
    }
    if links.len() == 1 {
        return links.pop();
    }
    let mut item = None;
    let mut preview = None;
    let mut sites = 0;
    for link in links {
        if link.unsure {
            preview = Some(link);
            sites += 1;
        } else if !link.whole() && item.replace(link).is_some() {
            return None;
        }
    }
    item.or(if sites == 1 { preview } else { None })
}

fn clean(words: &str) -> String {
    let text = words.replace(|c: char| !c.is_ascii() && is_gap(c), " ");
    let mut plain = String::new();
    let mut at = 0;
    for found in URL.all(&text) {
        let before = &text[at..found.start];
        at = found.end;
        if let Some(name) = before.strip_suffix('(')
            && text[at..].starts_with(')')
        {
            plain.push_str(name.trim_end_matches(is_gap));
            at += 1;
        } else {
            plain.push_str(before);
        }
    }
    plain.push_str(&text[at..]);
    let mut codes = SHORTCODE.all(&plain).into_iter().peekable();
    let mut result = String::new();
    let mut space = false;
    for (index, ch) in plain.char_indices() {
        let _ = codes.next_if(|range| range.end <= index);
        if codes.peek().is_some_and(|range| range.contains(&index)) {
            continue;
        }
        match ch {
            '*' | '\u{60}' => {}
            ' ' | '\t' => space = true,
            _ => {
                if space {
                    result.push(' ');
                }
                space = false;
                result.push(ch);
            }
        }
    }
    result.trim_matches(|c| is_gap(c) || matches!(c, '·' | '|')).into()
}

fn short(text: &str, max: usize, trim: bool) -> String {
    if units::length(text) <= max {
        return text.into();
    }
    let head = units::start(text, max - 1);
    let head = if trim { head.trim_end_matches(is_gap) } else { head.as_str() };
    format!("{head}…")
}

fn title(card: &LinkedCard, link: &Link<'_>, lines: &mut Vec<&str>) -> Option<String> {
    let mut name = clean(&card.title);
    if name.is_empty() || name.eq_ignore_ascii_case(link.service) || URL.is_in(&card.title) {
        name.clear();
        'find: for (i, line) in lines.iter().enumerate() {
            for url in URL.all(line) {
                let Some(prefix) = line[..url.start].strip_suffix('(') else { continue };
                if line[url.end..].starts_with(')') && Link::parse(&line[url]).is_some_and(|other| other.key() == link.key()) {
                    name = clean(prefix.rsplit(['(', ')', '\n']).next().unwrap_or(""));
                    if !name.is_empty() {
                        if clean(line) == name {
                            lines.remove(i);
                        }
                        break 'find;
                    }
                }
            }
        }
        if name.is_empty()
            && let Some(i) = lines.iter().position(|l| !clean(l).is_empty())
        {
            name = clean(lines.remove(i));
        }
    }
    if name.is_empty() {
        name = clean(&card.pretext);
    }
    if link.service == "linear" && link.kind == "issue" && name.get(..link.id.len()).is_some_and(|s| s.eq_ignore_ascii_case(&link.id)) {
        let tail = &name[link.id.len()..];
        let rest = tail.trim_start_matches(|c| is_gap(c) || matches!(c, ':' | '·' | '–' | '-'));
        if rest.len() != tail.len() {
            name = rest.into();
        }
    }
    (!name.is_empty()).then(|| short(&name, 200, true))
}

fn place(card: &LinkedCard, said: &str, link: &Link<'_>) -> String {
    match link.service {
        "notion" => {
            for line in [said, &card.pretext, &card.footer] {
                let words = clean(line.split('\n').next().unwrap_or(""));
                for found in IN.all(&words) {
                    let rest = &words[found.end..];
                    if (2..=60).contains(&units::length(rest)) {
                        let text = rest.trim_start_matches(|c| !letters::is_word(c));
                        if !text.is_empty() {
                            return text.into();
                        }
                    }
                }
            }
            String::new()
        }
        "github" => link.id.split('/').skip(2).take(2).collect::<Vec<_>>().join("/"),
        "sentry" => {
            PROJECT.first(&card.footer).and_then(|m| card.footer[m].rsplit_once('-')).map(|(p, _)| p.to_ascii_lowercase()).unwrap_or_default()
        }
        "vercel" | "expo" => link.part.clone(),
        "linear" if link.kind == "issue" => link.id.clone(),
        _ => String::new(),
    }
}

pub(super) fn field(name: &str, what: &str) -> bool {
    match what {
        "priority" => PRIORITY.is_in(name),
        "stage" => STAGE.is_in(units::trim(name)),
        "owner" => OWNER.is_in(name),
        "rank" => URGENT.is_in(name) || HIGH.is_in(name) || LOW.is_in(name),
        _ => false,
    }
}

pub(super) fn importance(value: &str) -> &'static str {
    if URGENT.is_in(value) {
        "bad"
    } else if HIGH.is_in(value) {
        "attention"
    } else {
        "quiet"
    }
}

pub(super) fn stage(words: &str) -> &'static str {
    let words = words.to_lowercase();
    for (tone, terms) in [
        ("bad", &["fail", "error", "blocked", "broken", "down"][..]),
        ("quiet", &["not started", "to do", "todo", "backlog", "cancel", "archiv", "draft", "won't"]),
        ("good", &["done", "complete", "resolved", "shipped", "closed", "merged", "ready", "live", "fixed"]),
        ("going", &["progress", "review", "doing", "started", "building", "testing"]),
        ("attention", &["new", "triage", "open", "unresolved", "wait"]),
    ] {
        if terms.iter().any(|&term| words.contains(term)) {
            return tone;
        }
    }
    "quiet"
}

fn went(words: &str) -> Option<(&'static str, &'static str)> {
    for (pattern, name, tone) in [
        (&FAILED, "Failed", "bad"),
        (&CANCELED, "Canceled", "quiet"),
        (&RESOLVED, "Resolved", "good"),
        (&MERGED, "Merged", "good"),
        (&BUILDING, "Building", "going"),
        (&QUEUED, "Queued", "quiet"),
        (&READY, "Ready", "good"),
    ] {
        if pattern.is_in(words) {
            return Some((name, tone));
        }
    }
    None
}
