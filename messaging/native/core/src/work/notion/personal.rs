//! Personal Notion sources know each field's choices and who may take the item.
use super::{cards, list, plain, properties, units, work_notion_colour};
use crate::json::{Json, Map};
use crate::work::api::{work_url, work_words};
use crate::work::services::{WorkChoice, WorkImage, options, work_image};
use crate::{calls, json, wire};

wire! {
    pub struct WorkProperty {
        pub name: String, pub value: String, pub key: String, pub state: Option<WorkChoice>, pub choices: Vec<WorkChoice>,
    }
    pub struct WorkPage {
        pub title: String, pub url: String, pub note: String, pub source: String, pub words: String,
        pub fields: Vec<WorkProperty>, pub pictures: Vec<WorkImage>, pub state: Option<WorkChoice>,
        pub owner: Option<String>, pub owner_id: String, pub ownable: bool, pub assign: Option<String>, pub needs: bool,
    }
    pub struct WorkLane { pub choice: Option<WorkChoice>, pub name: String, pub rows: Vec<String>, pub count: u32 }
    pub struct WorkBoard { pub title: String, pub lanes: Vec<WorkLane>, pub count: u32, pub more: bool, pub edited: Option<String> }
}

fn title(row: &Json) -> String {
    properties(row).iter().find(|(_, v)| v.get_str("type") == Some("title")).map(|(_, p)| work_words(&plain(p, "title"), 300)).unwrap_or_default()
}

fn dates(value: &Json) -> String {
    let Some(start) = value.get_str("start").filter(|s| units::length(s) >= 10) else { return String::new() };
    let start = units::start(start, 10);
    if let Some(end) = value.get_str("end").filter(|s| units::length(s) >= 10) { format!("{start} – {}", units::start(end, 10)) } else { start }
}

pub(crate) fn show(row: &Json, columns: &Json, blocks: &Json, who: &str) -> WorkPage {
    let mut out = WorkPage {
        title: title(row),
        url: work_url(row.get_str("url").unwrap_or_default()),
        note: String::new(),
        source: work_words(&plain(columns, "title"), 60),
        words: String::new(),
        fields: vec![],
        pictures: vec![],
        state: None,
        owner: None,
        owner_id: String::new(),
        ownable: false,
        assign: None,
        needs: false,
    };
    let props = properties(row);
    let stage = props
        .iter()
        .find(|(_, p)| p.get_str("type") == Some("status"))
        .or_else(|| props.iter().find(|(key, p)| p.get_str("type") == Some("select") && cards::field(key, "stage")))
        .map(|(k, _)| k);
    let mut people = props.iter().filter(|(_, p)| p.get_str("type") == Some("people"));
    let holder = people.clone().find(|(k, _)| cards::field(k, "owner")).or_else(|| people.next()).map(|(k, _)| k);
    let mut order = props.iter().collect::<Vec<_>>();
    order.sort_by_key(|(k, _)| {
        if stage == Some(k) {
            0
        } else if cards::field(k, "priority") {
            1
        } else if holder == Some(k) {
            2
        } else {
            3
        }
    });
    let mut code = String::new();
    let mut urgent = false;
    for (name, p) in order {
        let kind = p.get_str("type").unwrap_or_default();
        let value = p.get(kind).unwrap_or(&Json::Null);
        let mut field = WorkProperty { name: name.clone(), value: String::new(), key: String::new(), state: None, choices: vec![] };
        match kind {
            "status" | "select" => {
                let column = columns.get("properties").and_then(|c| c.get(name)).unwrap_or(&Json::Null);
                field.choices = options(column, name);
                field.key = format!("{kind}/{name}");
                field.value = work_words(value.get_str("name").unwrap_or_default(), 80);
                if !field.value.is_empty() {
                    let priority = cards::field(name, "priority");
                    field.state = field.choices.iter().find(|c| c.name == field.value).cloned().or_else(|| {
                        let tone = if priority {
                            cards::importance(&field.value).into()
                        } else {
                            work_notion_colour(value.get_str("color").unwrap_or_default())
                        };
                        Some(WorkChoice { name: field.value.clone(), id: value.get_text("id").unwrap_or_default(), tone, colour: String::new() })
                    });
                    if priority {
                        urgent = field.state.as_ref().is_some_and(|s| matches!(s.tone.as_str(), "bad" | "attention"));
                    }
                }
                if stage == Some(name) {
                    out.state = field.state.clone();
                }
            }
            "multi_select" | "people" => {
                let rows = list(p, kind);
                let names = rows
                    .iter()
                    .map(|v| work_words(v.get_str("name").unwrap_or_default(), 60))
                    .filter(|s| !s.is_empty())
                    .take(if kind == "people" { 3 } else { 4 })
                    .collect::<Vec<_>>();
                if holder == Some(name) {
                    out.ownable = true;
                    if !who.is_empty() && !rows.iter().any(|v| v.get_str("id") == Some(who)) {
                        out.assign = Some(format!("assign/{name}"));
                    }
                    if let Some(person) = rows.first() {
                        out.owner = Some(names.first().cloned().unwrap_or_default());
                        out.owner_id = person.get_text("id").unwrap_or_default();
                    }
                }
                field.value = names.join(", ");
            }
            "date" => field.value = dates(value),
            "number" if value.real().is_some() => field.value = value.to_string(),
            "unique_id" => {
                if let Some(num) = value.get("number").filter(|n| n.real().is_some()) {
                    code = value.get_str("prefix").filter(|s| !s.is_empty()).map_or_else(|| num.to_string(), |prefix| format!("{prefix}-{num}"));
                }
            }
            "rich_text" => field.value = work_words(&plain(p, kind), 80),
            "url" | "email" | "phone_number" => field.value = work_words(value.str().unwrap_or_default(), 80),
            "files" => out.pictures.extend(list(p, kind).iter().filter_map(|f| work_image(&f.to_string(), None))),
            _ => {}
        }
        if !field.value.is_empty() || !field.choices.is_empty() {
            out.fields.push(field);
        }
    }
    let mut lines = vec![];
    for block in list(blocks, "results") {
        let Some(kind) = block.get_str("type") else { continue };
        let Some(inner) = block.get(kind) else { continue };
        if kind == "image" {
            let mut image = inner.clone().into_map();
            image.set("name", "image.png");
            if let Some(p) = work_image(&Json::from(image).to_string(), None)
                && !out.pictures.iter().any(|f| f.url == p.url)
            {
                out.pictures.push(p);
            }
        } else {
            lines.push(plain(inner, "rich_text"));
        }
    }
    out.words = work_words(&lines.join(" "), 280);
    let loud = out.fields.iter().find(|f| cards::field(&f.name, "priority"));
    let detail = loud.map(|v| v.value.as_str()).unwrap_or(if code.is_empty() { &out.source } else { "" });
    out.note = [code.as_str(), detail].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
    out.needs = urgent && out.ownable && out.owner.is_none() && out.state.as_ref().is_none_or(|s| s.tone != "good");
    out.fields.truncate(8);
    out.pictures.truncate(4);
    out
}

pub(crate) fn board(db: &Json, source: &Json, result: &Json) -> WorkBoard {
    let by = ["status", "select"].into_iter().find_map(|kind| properties(source).iter().find(|(_, p)| p.get_str("type") == Some(kind)));
    let mut lanes = by
        .map(|(k, p)| options(p, k))
        .unwrap_or_default()
        .into_iter()
        .map(|o| WorkLane { name: o.name.clone(), choice: Some(o), rows: vec![], count: 0 })
        .collect::<Vec<_>>();
    let rows = list(result, "results");
    for row in rows {
        let name = by
            .and_then(|(k, _)| {
                let p = row.get("properties")?.get(k)?;
                p.get(p.get_str("type")?)?.get_str("name")
            })
            .unwrap_or_default();
        let name = work_words(name, 80);
        let i = lanes.iter().position(|l| l.name == name).unwrap_or_else(|| {
            lanes.push(WorkLane { name, choice: None, rows: vec![], count: 0 });
            lanes.len() - 1
        });
        let lane = &mut lanes[i];
        lane.count += 1;
        if lane.rows.len() < 4 {
            lane.rows.push(title(row));
        }
    }
    lanes.retain(|l| l.count > 0);
    WorkBoard {
        title: work_words(&plain(db, "title"), 300),
        lanes,
        count: rows.len() as u32,
        more: result.get("has_more") == Some(&Json::Bool(true)),
        edited: rows.iter().find_map(|r| r.get_text("last_edited_time")),
    }
}

calls! {
    now {
        pub fn work_notion_change(key: &str, id: &str, name: &str) -> Option<String> {
            let (kind, field) = key.split_once('/')?;
            if !matches!(kind, "status" | "select") { return None; }
            let choice = if id.is_empty() { json!({"name": name}) } else { json!({"id": id}) };
            let mut value = Map::default();
            value.set(kind, choice);
            let mut props = Map::default();
            props.set(field, value);
            Some(json!({"properties": props}).to_string())
        }
        pub fn work_notion_assign(body: &str, action: &str, who: &str) -> Option<String> {
            let field = action.strip_prefix("assign/")?;
            let row = Json::read(body)?;
            let current = row.get("properties").and_then(|p| p.get(field)).unwrap_or(&Json::Null);
            let mut seen = std::collections::HashSet::new();
            let people = list(current, "people").iter().filter_map(|a| a.get_str("id")).chain([who])
                .filter(|id| seen.insert(*id)).map(|id| json!({"id": id})).collect::<Vec<_>>();
            let mut props = Map::default();
            props.set(field, json!({"people": people}));
            Some(json!({"properties": props}).to_string())
        }
        pub fn work_notion_comment(page: &str, words: &str) -> String {
            let line = json!({"text": json!({"content": units::start(words, 2000)})});
            json!({"parent": json!({"page_id": page}), "rich_text": vec![line]}).to_string()
        }
    }
}
