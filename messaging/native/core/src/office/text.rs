//! Text carried by the Graph and Google Chat APIs.
use super::*;
use crate::text::patterns::Pattern;
use crate::{patterns, text::units, time};
use std::fmt::Write;

patterns! {
    POST_BREAK = r"<br\s*/?>";
    POST_PARAGRAPH = r"</p>\s*<p>";
    POST_MENTIONS = r"^(\s*@[\w.\-]+(@[\w.\-]+)?\s*)+";
    TAG = "(?i)<[^>]+>";
    IMAGE = r#"<img[^>]*src="[^"]*hostedContents/[^"]*""#;
    ENTITY = r"&#[0-9]+;";
    LINK = r"<https?://[^|>]+\|[^>]+>";
    MENTION = r"<users/[^>]+>";
    ATTACH = r"(?i)<attachment[^>]*>\s*</attachment>";
    BLANK = r"[ \t]+";
}

fn replace(text: &str, pattern: &Pattern, render: impl Fn(&str) -> String) -> String {
    let mut out = String::new();
    let mut start = 0;
    for part in pattern.all(text) {
        out.push_str(&text[start..part.start]);
        start = part.end;
        out.push_str(&render(&text[part]));
    }
    out.push_str(&text[start..]);
    out
}

pub(super) fn plain(html: &str) -> String {
    let s = html.replace("\r\n", " ").replace('\n', " ");
    let s = replace(&s, &ATTACH, |_| String::new());
    let s = replace(&s, &TAG, |tag| {
        let lower = tag.to_ascii_lowercase();
        match lower.as_str() {
            "</p>" | "</div>" | "</ul>" | "</ol>" | "</h1>" | "</h2>" | "</h3>" | "</h4>" | "</h5>" | "</h6>" | "</blockquote>" | "</tr>" => {
                "\n".into()
            }
            _ if lower.starts_with("<li") => "\n• ".into(),
            _ if lower.starts_with("<br") && lower[3..lower.len() - 1].trim_end_matches('/').trim().is_empty() => "\n".into(),
            _ => String::new(),
        }
    });
    let s = s.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&apos;", "'");
    let s = replace(&s, &ENTITY, |n| n[2..n.len() - 1].parse().ok().and_then(char::from_u32).unwrap_or('�').to_string()).replace("&amp;", "&");
    let mut out = String::new();
    let mut gap = false;
    for line in s.split('\n') {
        let line = units::trim(line);
        if line.is_empty() {
            gap = true;
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
            if gap && !line.starts_with("• ") {
                out.push('\n');
            }
        }
        gap = false;
        out.push_str(&replace(line, &BLANK, |_| " ".into()));
    }
    out
}

/// Mastodon puts the recipients in the body. They remain part of the post on the wire.
pub(super) fn post(p: &Value) -> String {
    let html = replace(field(p, "content"), &POST_BREAK, |_| "\n".into());
    let html = replace(&html, &POST_PARAGRAPH, |_| "\n\n".into());
    let words = replace(&html, &TAG, |_| String::new())
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");
    let words = units::trim(POST_MENTIONS.first(&words).map_or(words.as_str(), |r| &words[r.end..]));
    match (words.is_empty(), items(p, "media_attachments").len()) {
        (true, 1) => "Picture".into(),
        (true, count) if count > 1 => format!("{count} pictures"),
        _ => words.into(),
    }
}

pub(super) fn formatted(words: &str) -> String {
    let words = replace(words, &LINK, |s| s.split_once('|').unwrap().1.trim_end_matches('>').into());
    let words = replace(&words, &MENTION, |_| "@someone".into());
    let mut out = String::new();
    let mut rest = words.as_str();
    while let Some(ch) = rest.chars().next() {
        rest = &rest[ch.len_utf8()..];
        if matches!(ch, '*' | '_' | '~')
            && !rest.starts_with(char::is_whitespace)
            && let Some((end, _)) = rest
                .char_indices()
                .take_while(|(_, c)| !matches!(c, '\r' | '\n'))
                .find(|(i, c)| *c == ch && *i != 0 && !rest[..*i].ends_with(char::is_whitespace))
        {
            out.push_str(&rest[..end]);
            rest = &rest[end + 1..];
        } else {
            out.push(ch);
        }
    }
    out
}

pub(super) fn html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub(super) fn images(s: &str) -> Vec<String> {
    IMAGE.all(s).into_iter().filter_map(|r| Some(s[r].rsplit_once("src=\"")?.1.strip_suffix('"')?.replace("&amp;", "&"))).collect()
}

pub(super) fn seg(s: &str) -> String {
    let mut out = String::new();
    for byte in s.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~:@!'()*".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// The v1 office protocol counts microseconds, including those after the millisecond.
pub(super) fn stamp(date: &Value) -> Option<i64> {
    let s = date.as_str()?;
    let (day, clock) = s.split_once(['T', 't', ' '])?;
    let n = |s: &str| s.parse::<i64>().ok();
    let mut date = day.split('-');
    let year = n(date.next()?)?;
    let month = n(date.next()?)?;
    let day = n(date.next()?)?;
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let days = time::day_number(year, month, day);
    let mut clock = clock.trim_end_matches(['Z', 'z']);
    let mut offset = 0;
    if let Some(i) = clock.find(['+', '-']) {
        let zone = &clock[i + 1..];
        let hh = n(zone.get(..2)?)?;
        let mm = n(zone.get(2..)?.trim_start_matches(':')).unwrap_or(0);
        if !(0..=59).contains(&mm) {
            return None;
        }
        offset = (hh * 60 + mm) * if clock.as_bytes()[i] == b'+' { 1 } else { -1 };
        clock = &clock[..i];
    }
    let (clock, fraction) = clock.split_once(['.', ',']).unwrap_or((clock, ""));
    let mut parts = clock.split(':');
    let h = n(parts.next()?)?;
    let m = n(parts.next()?)?;
    let sec = n(parts.next()?)?;
    if !(0..=23).contains(&h) || !(0..=59).contains(&m) || !(0..=60).contains(&sec) {
        return None;
    }
    let mut micros = 0;
    for d in fraction.bytes().chain(std::iter::repeat(b'0')).take(6) {
        if !d.is_ascii_digit() {
            return None;
        }
        micros = micros * 10 + i64::from(d - b'0');
    }
    Some((((days * 24 + h) * 60 + m - offset) * 60 + sec) * 1_000_000 + micros)
}

pub(super) fn iso(ms: i64) -> String {
    let h = ms.rem_euclid(time::DAY) / time::HOUR;
    let m = ms.rem_euclid(time::HOUR) / time::MINUTE;
    let s = ms.rem_euclid(time::MINUTE) / 1000;
    format!("{}T{h:02}:{m:02}:{s:02}.{:03}Z", time::day(ms), ms.rem_euclid(1000))
}
