//! A chat as a person can take it away. The device supplies the local time strings and streams the actual files.
use crate::json::{Json, Map};
use crate::text::{is_gap, units};
use crate::{calls, json, wire};
use std::collections::HashSet;
use std::fmt::Write;

wire! {
    pub struct ExportAttachment {
        pub name: String,
        pub path: Option<String>,
    }
    pub struct ExportMessage {
        pub time: i64,
        pub at: String,
        pub who: String,
        pub text: String,
        pub reply_to: Option<String>,
        pub edited: bool,
        pub files: Vec<ExportAttachment>,
    }
    pub struct ExportPlan {
        pub empty: bool,
        pub can_save: bool,
        pub with_files: bool,
        pub most: i64,
        pub bytes: i64,
    }
}
calls! {
    now {
        pub fn export_plan(messages: i64, files: i64, web: bool, saves: bool) -> ExportPlan {
            ExportPlan { empty: messages == 0, can_save: messages > 0 && saves, with_files: files > 0 && !web,
                most: 20_000, bytes: 1 << 30 }
        }
        pub fn export_fits(total: i64, size: i64, most: i64) -> bool {
            size >= 0 && total >= 0 && total.checked_add(size).is_some_and(|n| n <= most)
        }
        pub fn export_name(title: &str, day: &str, ending: &str) -> String {
            let title = clean(title);
            let name = if title.is_empty() { "Conversation" } else { units::trim(units::cut(&title,60)) };
            format!("{name} {day}.{ending}")
        }
        pub fn export_file(name: &str, taken: Vec<String>) -> String {
            let mut clean = clean(name);
            if matches!(clean.as_str(), "" | "." | "..") { clean = "file".into() }
            let taken: HashSet<_> = taken.into_iter().map(|it| it.to_lowercase()).collect();
            let dot = clean.rfind('.').filter(|i| *i > 0).unwrap_or(clean.len());
            let mut out = clean.clone();
            let mut n = 2;
            while taken.contains(&out.to_lowercase()) {
                out = format!("{} ({n}){}", &clean[..dot], &clean[dot..]);
                n += 1;
            }
            out
        }
        pub fn export_attachment(name: Option<&str>, id: i64, mime: &str) -> String {
            let extension = mime.rsplit('/').next().and_then(|it| it.split(';').next()).unwrap_or_default();
            name.map_or_else(|| format!("attachment {id}.{extension}"),String::from)
        }
        /// Messages in chronological order. Messages sent at the same instant keep their original order.
        pub fn export_chat(title: &str, now: &str, place: Option<&str>, mut_lines: Vec<ExportMessage>, as_json: bool) -> String {
            let mut lines = mut_lines;
            lines.sort_by_key(|it| it.time);
            if as_json { as_data(title,now,place,lines) } else { markdown(title,now,place,lines) }
        }
    }
}

fn clean(name: &str) -> String {
    let sep = |c: char| is_gap(c) || c < ' ' || "\\/:*?\"<>|".contains(c);
    units::trim(&name.split(sep).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")).into()
}

fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if "*_\u{60}[]#".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn path(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.!~*'()".contains(&b) {
            out.push(b as char)
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn when(iso: &str) -> (&str, &str) {
    let (day, time) = iso.split_once('T').unwrap_or((iso, ""));
    (day, time.get(..5).unwrap_or(time))
}

fn markdown(title: &str, now: &str, place: Option<&str>, lines: Vec<ExportMessage>) -> String {
    let (date, time) = when(now);
    let place = place.map(|it| format!(" · {it}")).unwrap_or_default();
    let (n, end) = (lines.len(), if lines.len() == 1 { "" } else { "s" });
    let mut out = format!("# {title}\n\nExported from Uplink on {date} at {time}{place} · {n} message{end}\n");
    let mut day = String::new();
    for it in lines {
        let (d, t) = when(&it.at);
        if day != d {
            day = d.to_owned();
            let _ = writeln!(out, "\n## {day}");
        }
        let _ = writeln!(out, "\n**{}** {t}{}", escape(&it.who), if it.edited { " (edited)" } else { "" });
        if let Some(quote) = it.reply_to.filter(|s| !s.is_empty()) {
            let _ = writeln!(out, "> {}", quote.replace('\n', " "));
        }
        let words = units::trim(&it.text);
        if !words.is_empty() {
            let _ = writeln!(out, "{}", words.replace('\n', "  \n"));
        }
        for file in it.files {
            let name = escape(&file.name);
            match file.path {
                Some(p) => {
                    let _ = writeln!(out, "- 📎 [{name}]({})", path(&p));
                }
                None => {
                    let _ = writeln!(out, "- 📎 {name}");
                }
            }
        }
    }
    out
}

fn as_data(title: &str, now: &str, place: Option<&str>, lines: Vec<ExportMessage>) -> String {
    let mut body = json!({"app":"Uplink", "format":1i64, "title":title}).and("where", place).into_map();
    body.set("exported", now);
    let message = |it: ExportMessage| {
        let mut row = json!({"at":it.at, "who":it.who, "text":it.text}).and("replyTo", it.reply_to.filter(|s| !s.is_empty())).into_map();
        if it.edited {
            row.set("edited", true);
        }
        if !it.files.is_empty() {
            let files = it.files.into_iter().map(|it| json!({"name":it.name}).and("path", it.path)).collect::<Vec<_>>();
            row.set("files", files);
        }
        Json::Map(row)
    };
    body.set("messages", lines.into_iter().map(message).collect::<Vec<_>>());
    let mut out = String::new();
    pretty(&Json::Map(body), &mut out, 0);
    out
}

pub(crate) fn pretty(value: &Json, out: &mut String, depth: usize) {
    let (open, close, n) = match value {
        Json::Map(Map(v)) if !v.is_empty() => ('{', '}', v.len()),
        Json::List(v) if !v.is_empty() => ('[', ']', v.len()),
        _ => return value.write(out),
    };
    out.push(open);
    let pad = "  ".repeat(depth);
    for i in 0..n {
        if i > 0 {
            out.push(',');
        }
        out.push('\n');
        out.push_str(&pad);
        out.push_str("  ");
        match value {
            Json::Map(Map(v)) => {
                Json::from(v[i].0.as_str()).write(out);
                out.push_str(": ");
                pretty(&v[i].1, out, depth + 1);
            }
            Json::List(v) => pretty(&v[i], out, depth + 1),
            _ => unreachable!(),
        }
    }
    out.push('\n');
    out.push_str(&pad);
    out.push(close);
}
