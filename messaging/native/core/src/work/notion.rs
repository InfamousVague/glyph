//! Notion pages and database rows read with a circle's integration.
use super::{cards, units};
pub mod personal;
use crate::json::Json;
use crate::{calls, wire};

wire! {
    pub struct WorkNotionFact { pub name: String, pub value: String, pub colour: Option<String> }
    pub struct WorkNotionRow { pub title: String, pub url: String, pub icon: Option<String> }
    pub struct WorkNotionColumn { pub name: String, pub colour: Option<String>, pub rows: Vec<WorkNotionRow> }
    pub struct WorkNotionCard {
        pub page: WorkNotionRow, pub excerpt: String, pub facts: Vec<WorkNotionFact>,
        pub columns: Option<Vec<WorkNotionColumn>>, pub by: Option<String>, pub more: bool,
    }
}

fn list<'a>(row: &'a Json, name: &str) -> &'a [Json] {
    row.get(name).and_then(Json::list).unwrap_or_default()
}

fn plain(row: &Json, name: &str) -> String {
    let text = list(row, name).iter().filter_map(|part| part.get_str("plain_text")).collect::<String>();
    units::trim(&text).to_owned()
}

fn properties(row: &Json) -> &[(String, Json)] {
    row.get("properties").map(Json::members).unwrap_or_default()
}

fn read(row: &Json, url: &str, board: bool) -> WorkNotionRow {
    let title = if board {
        plain(row, "title")
    } else {
        properties(row)
            .iter()
            .filter(|(_, v)| v.get_str("type") == Some("title"))
            .map(|(_, p)| plain(p, "title"))
            .find(|s| !s.is_empty())
            .unwrap_or_default()
    };
    let icon = row.get("icon").filter(|p| p.get_str("type") == Some("emoji")).and_then(|p| p.get_text("emoji"));
    WorkNotionRow { icon, url: row.get_str("url").unwrap_or(url).to_owned(), title: if title.is_empty() { "Untitled".into() } else { title } }
}

fn fact(name: &str, prop: &Json) -> Option<WorkNotionFact> {
    let kind = prop.get_str("type")?;
    let field = prop.get(kind)?;
    let mut colour = None;
    let value = match kind {
        "status" | "select" => {
            colour = field.get_text("color");
            field.get_text("name")?
        }
        "people" | "multi_select" => {
            let n = if kind == "people" { 3 } else { 4 };
            let names = field.list()?.iter().filter_map(|item| item.get_str("name")).take(n).collect::<Vec<_>>();
            if names.is_empty() {
                return None;
            }
            names.join(", ")
        }
        "date" => {
            let start = units::start(field.get_str("start")?, 10);
            if let Some(end) = field.get_str("end") {
                format!("{start} to {}", units::start(end, 10))
            } else if start.is_empty() {
                return None;
            } else {
                start
            }
        }
        "checkbox" if field == &Json::Bool(true) => "Yes".into(),
        "number" if field.real().is_some() => field.to_string(),
        _ => return None,
    };
    Some(WorkNotionFact { name: name.to_owned(), value, colour })
}

fn page(row: &Json, url: &str, blocks: &Json) -> WorkNotionCard {
    let mut props = properties(row).iter().collect::<Vec<_>>();
    props.sort_by_key(|(_, p)| p.get_str("type") != Some("status"));
    let facts = props.into_iter().filter_map(|(name, p)| fact(name, p)).take(4).collect();
    let mut excerpt = String::new();
    for block in list(blocks, "results") {
        let Some(part) = block.get_str("type").and_then(|kind| block.get(kind)) else { continue };
        let line = plain(part, "rich_text");
        if line.is_empty() {
            continue;
        }
        if !excerpt.is_empty() {
            excerpt.push(' ');
        }
        excerpt.push_str(&line);
        if units::length(&excerpt) > 280 {
            excerpt = format!("{}…", units::start(&excerpt, 277).trim_end_matches(crate::text::is_gap));
            break;
        }
    }
    WorkNotionCard { page: read(row, url, false), facts, excerpt, columns: None, more: false, by: None }
}

fn board(db: &Json, url: &str, result: &Json) -> WorkNotionCard {
    let column = ["status", "select"].into_iter().find_map(|kind| {
        let (name, p) = properties(db).iter().find(|(_, p)| p.get_str("type") == Some(kind))?;
        Some((name, p.get(kind).map(|p| list(p, "options")).unwrap_or_default()))
    });
    let mut groups = Vec::<WorkNotionColumn>::new();
    let mut loose = vec![];
    for row in list(result, "results").iter().filter(|r| r.map().is_some()) {
        let value = column.and_then(|(name, _)| row.get("properties")?.get(name));
        let name = value.and_then(|v| v.get(v.get_str("type")?)?.get_str("name"));
        let page = read(row, url, false);
        if let Some(name) = name {
            if let Some(group) = groups.iter_mut().find(|g| g.name == name) {
                group.rows.push(page);
            } else {
                groups.push(WorkNotionColumn { name: name.into(), colour: None, rows: vec![page] });
            }
        } else {
            loose.push(page);
        }
    }
    let mut columns = vec![];
    if let Some((_, options)) = column {
        for option in options {
            if let Some(i) = groups.iter().position(|g| Some(g.name.as_str()) == option.get_str("name")) {
                let mut group = groups.remove(i);
                group.colour = option.get_text("color");
                columns.push(group);
            }
        }
    }
    columns.extend(groups);
    if !loose.is_empty() {
        let name = column.map_or_else(|| "Pages".into(), |(name, _)| format!("No {}", name.to_lowercase()));
        columns.push(WorkNotionColumn { name, colour: None, rows: loose });
    }
    WorkNotionCard {
        page: read(db, url, true),
        facts: vec![],
        excerpt: String::new(),
        columns: Some(columns),
        by: column.map(|(name, _)| name.clone()),
        more: result.get("has_more") == Some(&Json::Bool(true)),
    }
}

pub(super) fn work_priority(value: &str) -> String {
    cards::importance(value).into()
}

pub(super) fn work_field_is(name: &str, what: &str) -> bool {
    cards::field(name, what)
}

calls! {
    now {
        pub fn work_notion_error(status: i64) -> Option<String> {
            Some(match status {
                200..=299 => return None, 401 | 403 => "token", 404 | 400 => "notShared", 429 => "busy", _ => "other",
            }.into())
        }
        pub fn work_notion_colour(value: &str) -> String {
            match value {
                "red" => "bad", "orange" | "yellow" => "attention", "green" => "good",
                "blue" | "purple" | "pink" => "going", _ => "quiet",
            }.into()
        }
        pub fn work_notion_card(url: &str, database: bool, record: &str, children: &str) -> WorkNotionCard {
            let record = Json::read(record).unwrap_or_default();
            let children = Json::read(children).unwrap_or_default();
            if database { board(&record, url, &children) } else { page(&record, url, &children) }
        }
    }
}
