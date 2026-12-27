//! Turns for the circle's Notion tools. The host has the reader and performs one request at a time.
use crate::json::{Json, Map};
use crate::text::units;
use crate::{calls, json, wire};

wire! {
    pub struct CircleBoardQuestion {
        pub tool:String,pub input:String,pub board:Option<String>,pub page:Option<String>,
        pub asker:String,pub asker_id:String,pub author:String,pub circle:String,
    }
    pub struct CircleBoardTurn {pub method:String,pub path:String,pub body:Option<String>,pub answer:Option<String>}
}
fn plain(rich: Option<&Json>) -> String {
    let words = rich.and_then(Json::list).unwrap_or_default().iter().filter_map(|r| r.get_str("plain_text")).collect::<String>();
    units::trim(&words).into()
}
fn properties(page: &Json) -> &[(String, Json)] {
    page.get("properties").map(Json::members).unwrap_or_default()
}
fn title(page: &Json) -> String {
    properties(page)
        .iter()
        .filter(|(_, p)| p.get_str("type") == Some("title"))
        .map(|(_, p)| plain(p.get("title")))
        .find(|t| !t.is_empty())
        .unwrap_or_else(|| "Untitled".into())
}
fn value(prop: &Json) -> String {
    let kind = prop.get_str("type").unwrap_or_default();
    let Some(v) = prop.get(kind) else { return String::new() };
    match kind {
        "rich_text" => plain(Some(v)),
        "status" | "select" => v.get_str("name").unwrap_or_default().into(),
        "multi_select" | "people" => v
            .list()
            .unwrap_or_default()
            .iter()
            .filter_map(|x| x.get_str("name").or_else(|| x.get_str("plain_text")))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        "date" => format!("{}{}", v.get_str("start").unwrap_or_default(), v.get_str("end").map(|s| format!(" to {s}")).unwrap_or_default()),
        "checkbox" if *v == Json::Bool(true) => "Yes".into(),
        "number" if v.real().is_some() => v.to_string(),
        "unique_id" => v
            .get("number")
            .filter(|n| n.real().is_some())
            .map(|n| format!("{}{n}", v.get_str("prefix").map(|p| format!("{p}-")).unwrap_or_default()))
            .unwrap_or_default(),
        "url" | "email" | "phone_number" | "created_time" | "last_edited_time" => v.str().unwrap_or_default().into(),
        "formula" => v
            .get_str("type")
            .and_then(|kind| v.get(kind))
            .filter(|x| **x != Json::Null)
            .map(|x| x.str().map(String::from).unwrap_or_else(|| x.to_string()))
            .unwrap_or_default(),
        _ => String::new(),
    }
}
fn fields(page: &Json, skip: Option<&str>) -> Vec<String> {
    properties(page)
        .iter()
        .filter(|(k, _)| Some(k.as_str()) != skip)
        .filter_map(|(k, p)| {
            let text = value(p);
            (!text.is_empty()).then(|| format!("{k}: {text}"))
        })
        .collect()
}
fn block(item: &Json) -> Option<String> {
    let kind = item.get_str("type")?;
    let inner = item.get(kind)?;
    let words = plain(inner.get("rich_text"));
    if words.is_empty() {
        return None;
    }
    let prefix = match kind {
        "heading_1" => "# ",
        "heading_2" => "## ",
        "heading_3" => "### ",
        "bulleted_list_item" => "- ",
        "numbered_list_item" => "1. ",
        "to_do" if inner.get("checked") == Some(&Json::Bool(true)) => "[x] ",
        "to_do" => "[ ] ",
        "quote" => "> ",
        "code" => return Some(format!("\x60\x60\x60\n{words}\n\x60\x60\x60")),
        _ => "",
    };
    Some(format!("{prefix}{words}"))
}
fn rich(text: &str) -> Json {
    let mut rest = text;
    let mut parts = vec![];
    while !rest.is_empty() && parts.len() < 4 {
        let part = units::cut(rest, 1900);
        parts.push(json!({"type":"text","text":json!({"content":part})}));
        rest = &rest[part.len()..];
    }
    Json::List(parts)
}
fn file(q: &CircleBoardQuestion, prop: &str, subject: &str, details: &str) -> Json {
    let reporter = format!("Reporter: {} · Uplink id {} · filed by {} from {}", q.asker, q.asker_id, q.author, q.circle);
    let mut children =
        vec![json!({"object":"block","type":"callout","callout":json!({"rich_text":rich(&reporter),"icon":json!({"type":"emoji","emoji":"🙋"})})})];
    if !details.is_empty() {
        children.push(json!({"object":"block","type":"paragraph","paragraph":json!({"rich_text":rich(details)})}));
    }
    let properties = Json::Map(Map(vec![(prop.into(), json!({"title":rich(units::cut(subject,200))}))]));
    json!({"parent":json!({"database_id":q.board.as_deref().unwrap_or_default()}),"properties":properties,"children":Json::List(children)})
}
fn request(method: &str, path: String, body: Option<Json>) -> CircleBoardTurn {
    CircleBoardTurn { method: method.into(), path, body: body.map(|b| b.to_string()), answer: None }
}
fn answer(text: &str) -> CircleBoardTurn {
    let words = if units::length(text) > 12000 { units::start(text, 12000) + "…" } else { text.into() };
    CircleBoardTurn { method: String::new(), path: String::new(), body: None, answer: Some(words) }
}
fn url(page: &Json) -> &str {
    page.get_str("url").unwrap_or_default()
}
fn results(reply: &Json) -> &[Json] {
    reply.get("results").and_then(Json::list).unwrap_or_default()
}
fn turn(q: CircleBoardQuestion, first: Option<Json>, second: Option<Json>) -> CircleBoardTurn {
    let input = Json::read(&q.input).unwrap_or_default();
    match q.tool.as_str() {
        "notion_search" => {
            let Some(found) = first else {
                return request("POST", "search".into(), Some(json!({"query":input.get_str("query").unwrap_or_default(),"page_size":10})));
            };
            let rows = results(&found);
            if rows.is_empty() {
                return answer("Nothing found.");
            }
            answer(
                &rows
                    .iter()
                    .filter(|r| r.map().is_some())
                    .map(|r| {
                        let kind = r.get_str("object").unwrap_or("null");
                        let t = if kind == "database" { plain(r.get("title")) } else { title(r) };
                        format!("- {kind} {}: {t} ({})", r.get_str("id").unwrap_or("null"), url(r))
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        }
        "notion_read" => {
            let Some(id) = circle_board_id(input.get_str("page").unwrap_or_default(), q.page.as_deref()) else {
                return answer("That is not a Notion page id or link.");
            };
            let Some(page) = first else { return request("GET", format!("pages/{id}"), None) };
            let Some(blocks) = second else { return request("GET", format!("blocks/{id}/children?page_size=100"), None) };
            let mut lines = vec![format!("Title: {}", title(&page)), format!("Link: {}", url(&page))];
            lines.extend(fields(&page, None));
            lines.push(String::new());
            lines.extend(results(&blocks).iter().filter_map(block));
            answer(&lines.join("\n"))
        }
        "feedback_add" | "feedback_list" if q.board.is_some() => {
            let board = q.board.as_deref().unwrap_or_default();
            let add = q.tool == "feedback_add";
            let subject = units::trim(input.get_str("title").unwrap_or_default());
            if add && subject.is_empty() {
                return answer("A request needs a title.");
            }
            let Some(db) = first else { return request("GET", format!("databases/{board}"), None) };
            let prop = properties(&db).iter().find(|(_, v)| v.get_str("type") == Some("title")).map(|(k, _)| k.as_str());
            if add {
                let Some(prop) = prop else { return answer("The board has no title property.") };
                let Some(page) = second else {
                    return request("POST", "pages".into(), Some(file(&q, prop, subject, units::trim(input.get_str("details").unwrap_or_default()))));
                };
                return answer(&format!("Filed: {} ({})", title(&page), url(&page)));
            }
            let Some(pages) = second else {
                let contains = units::trim(input.get_str("contains").unwrap_or_default());
                let filter = prop.filter(|_| !contains.is_empty()).map(|p| json!({"property":p,"title":json!({"contains":contains})}));
                let body =
                    json!({"page_size":25,"sorts":json!([json!({"timestamp":"created_time","direction":"descending"})])}).and("filter", filter);
                return request("POST", format!("databases/{board}/query"), Some(body));
            };
            let rows = results(&pages);
            if rows.is_empty() {
                return answer("No requests found.");
            }
            answer(
                &rows
                    .iter()
                    .filter(|r| r.map().is_some())
                    .map(|r| format!("- {} | {} | {}", title(r), fields(r, prop).join(" | "), url(r)))
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        }
        _ => answer("No such tool."),
    }
}
calls! {
    now{
        /// The tools available with this circle's board settings.
        pub fn circle_board_tools(board:bool)->String{
            let tools=Json::read(include_str!("notion.json")).unwrap();
            tools.list().unwrap()[board as usize].to_string()
        }
        /// A parsed Notion link takes precedence over a bare database id.
        pub fn circle_board_id(raw:&str,link:Option<&str>)->Option<String>{
            if let Some(id)=link{return Some(id.into())}
            let hex=units::trim(raw).to_ascii_lowercase().replace('-', "");
            (hex.len()==32&&hex.bytes().all(|b|b.is_ascii_hexdigit())).then_some(hex)
        }
        /// Next API request or the answer for the assistant. No credential travels with a question.
        pub fn circle_board_turn(question:CircleBoardQuestion,replies:Vec<String>)->CircleBoardTurn{
            turn(question,replies.first().and_then(|s|Json::read(s)),replies.get(1).and_then(|s|Json::read(s)))
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn board_required_and_reporter_preserved() {
        let mut q = CircleBoardQuestion {
            tool: "feedback_add".into(),
            input: r#"{"title":"Offer","details":"Extra"}"#.into(),
            board: None,
            page: None,
            asker: "A".into(),
            asker_id: "u".into(),
            author: "C".into(),
            circle: "Test".into(),
        };
        assert_eq!(turn(q.clone(), None, None).answer.as_deref(), Some("No such tool."));
        q.board = Some("b".into());
        assert_eq!(turn(q.clone(), None, None).path, "databases/b");
        let db = Json::read(r#"{"properties":{"Name":{"type":"title"}}}"#);
        let write = turn(q, db, None);
        assert_eq!(write.path, "pages");
        assert!(write.body.unwrap().contains("Reporter: A · Uplink id u · filed by C from Test"));
        assert!(!circle_board_tools(false).contains("feedback_add"));
    }
}
