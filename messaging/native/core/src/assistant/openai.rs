//! OpenAI's form of a conversation. It is held in Anthropic's here, whoever the model is; what OpenAI's service said is kept
//! beside that as it came, and goes back as it came.
use super::browser;
use super::talk::{Stop, Talk, Turn, around, count};
use super::turns::{blocks, is_type};
use crate::json;
use crate::json::Json;

/// A question about a conversation, for an answer of at most so many tokens.
pub fn request(talk: &Talk, turns: &[Json], most: i64, streams: bool) -> String {
    let head = json!({
        "model": talk.model.as_str(),
        "instructions": talk.system.as_str(),
        "store": false,
        "truncation": "auto",
        "reasoning": json!({"effort": talk.effort.as_str()}),
        "include": vec!["reasoning.encrypted_content"],
        "max_output_tokens": most,
    });
    let mut tail = json!({}).into_map();
    if !talk.tools.is_empty() {
        tail.set("tools", talk.tools.iter().map(tool).collect::<Vec<_>>());
    }
    if streams {
        tail.set("stream", true);
    }
    around(&head, "input", &input(turns), &tail.into())
}

/// US dollars for an answer.
pub fn cost(model: &str, usage: &Json) -> f64 {
    // For a million tokens: of the question, of what the cache gave of it, and of the answer.
    let [rate, cached_rate, answer_rate] = match model {
        "gpt-6.3-astra" => [8.0, 0.40, 40.0],
        "gpt-6.2-sol" => [2.0, 0.10, 10.0],
        "gpt-6.1-terra" => [1.0, 0.05, 5.0],
        "gpt-6-luna" => [0.10, 0.01, 0.50],
        _ if model.starts_with("gpt-5.4-mini") => [0.75, 0.075, 4.50],
        _ if model.starts_with("gpt-5.4") => [2.50, 0.25, 15.0],
        _ => [5.0, 0.50, 30.0],
    };
    let (question, answer) = (count(usage, "input_tokens"), count(usage, "output_tokens"));
    let of = |key| usage.get("input_tokens_details").map_or(0.0, |it| count(it, key));
    // Both are parts of the question, and no token is in both.
    let cached = of("cached_tokens").min(question);
    let written = if model.starts_with("gpt-6") { of("cache_write_tokens").min(question - cached) } else { 0.0 };
    let asked = (question - cached + written * 0.25) * rate + cached * cached_rate;
    let is_long = !model.starts_with("gpt-5.4-mini") && question > 272_000.0;
    let (more, more_answer) = if is_long { (2.0, 1.5) } else { (1.0, 1.0) };
    (asked * more + answer * answer_rate * more_answer) / 1e6
}

fn tool(it: &Json) -> Json {
    let of = |kind: &str| json!({"type": kind});
    let list = |kind: &str| json!({"type": "array", "items": of(kind)});
    let one_of = |all: &[&str]| json!({"type": "string", "enum": all.to_vec()});
    let function = |name: &str, about: &str, properties: Json, required: &[&str]| {
        let parameters = json!({"type": "object", "properties": properties, "required": required.to_vec(), "additionalProperties": false});
        json!({"type": "function", "name": name, "description": about, "strict": false, "parameters": parameters})
    };
    if it.get_str("name") == Some("bash") {
        let about = "Run a command in the task shell. Its working directory persists between commands.";
        return function("bash", about, json!({"command": of("string"), "restart": of("boolean")}), &["command"]);
    }
    if it.get_str("name") == Some("str_replace_based_edit_tool") {
        let about = "Edit within the code folder. Use view (optional line range), create with file_text, str_replace with unique old_str and \
                     new_str, or insert with insert_line and insert_text.";
        let properties = json!({
            "command": one_of(&["view", "create", "str_replace", "insert"]),
            "path": of("string"),
            "file_text": of("string"),
            "old_str": of("string"),
            "new_str": of("string"),
            "insert_text": of("string"),
            "insert_line": of("integer"),
            "view_range": list("integer"),
        });
        return function("str_replace_based_edit_tool", about, properties, &["command", "path"]);
    }
    if is_type(it, browser::TOOLSET) {
        let about = "Control a fresh headless Chrome. Navigate with url. Use read_page or find with query for ref targets, or screenshot for \
                     coordinate targets. Use text for key or type.";
        let kinds = json!({"enum": vec!["ref", "coordinate"], "type": "string"});
        let properties = json!({"type": kinds, "ref": of("string"), "x": of("integer"), "y": of("integer")});
        let target = json!({"type": "object", "properties": properties, "required": vec!["type"]});
        let properties = json!({
            "action": one_of(browser::MEMBERS),
            "url": of("string"),
            "query": of("string"),
            "text": of("string"),
            "target": target.clone(),
            "from": target,
            "tab_id": of("string"),
            "ref": of("string"),
            "depth": of("integer"),
            "filter": of("string"),
            "duration": of("number"),
            "repeat": of("integer"),
            "value": json!({"type": vec!["string", "number", "boolean"]}),
            "scroll_amount": of("integer"),
            "scroll_direction": of("string"),
            "modifiers": list("string"),
            "region": list("integer"),
        });
        return function("browser", about, properties, &["action"]);
    }
    let about = it.get_text("description").unwrap_or_default().replace("Claude chat", "Codex chat");
    json!({
        "type": "function",
        "name": it.get("name").cloned(),
        "parameters": it.get("input_schema").cloned(),
        "strict": false,
        "description": about,
    })
}

fn part(it: &Json) -> Json {
    if let Some(source) = it.get("source").filter(|it| is_type(it, "base64")) {
        let of = |key| source.get_str(key).unwrap_or_default();
        let data = format!("data:{};base64,{}", of("media_type"), of("data"));
        match it.get_str("type") {
            Some("image") => return json!({"type": "input_image", "image_url": data}),
            Some("document") => return json!({"type": "input_file", "filename": "attachment.pdf", "file_data": data}),
            _ => {}
        }
    }
    let text = it.get("text").filter(|it| !it.is_null()).cloned();
    json!({"type": "input_text", "text": text.unwrap_or_else(|| it.to_string().into())})
}

/// What was called and has no answer is answered before the person says anything more. It may have been run and only its
/// answer lost, so it isn't said to be undone.
fn answer_open(open: &mut Vec<String>, out: &mut Vec<Json>) {
    let answer =
        |id: String| json!({"type": "function_call_output", "call_id": id, "output": "Interrupted. Check the current state before continuing."});
    out.extend(open.drain(..).map(answer));
}

fn input(turns: &[Json]) -> Vec<Json> {
    let (mut open, mut out) = (Vec::new(), Vec::new());
    for turn in turns {
        let is_persons = turn.get_str("role") == Some("user");
        if turn.get("content").is_some_and(|it| it.text().is_some()) {
            if is_persons {
                answer_open(&mut open, &mut out);
            }
            out.push(turn.clone());
            continue;
        }
        let mut parts = Vec::new();
        for it in blocks(turn).iter().filter(|it| it.map().is_some()) {
            let is_browsers = it.get_str("toolset_name") == Some(browser::NAME);
            let field = |key| it.get(key).cloned();
            match it.get_str("type") {
                Some("openai_item") => out.extend(field("item")),
                Some("tool_use") => {
                    let id = it.get_text("id").unwrap_or_default();
                    if !open.contains(&id) {
                        open.push(id);
                    }
                    let name = if is_browsers { Some("browser".into()) } else { field("name") };
                    out.push(json!({"type": "function_call", "call_id": field("id"), "name": name, "arguments": field("arguments")}));
                }
                Some("tool_result") => {
                    let id = it.get_text("tool_use_id").unwrap_or_default();
                    open.retain(|it| *it != id);
                    let output = match it.get("content") {
                        Some(Json::List(all)) => Some(all.iter().filter(|it| it.map().is_some()).map(part).collect::<Vec<_>>().into()),
                        other => other.cloned(),
                    };
                    out.push(json!({"type": "function_call_output", "call_id": field("tool_use_id"), "output": output}));
                }
                _ if is_persons => parts.push(part(it)),
                _ => {}
            }
        }
        if !parts.is_empty() {
            answer_open(&mut open, &mut out);
            out.push(json!({"role": "user", "content": parts}));
        }
    }
    out
}

/// An answer of OpenAI's in the form a conversation is held in: what it said and thought as it came, and its words and its
/// calls once more as blocks. None where it makes no sense, or failed.
pub fn turn(from: &Json) -> Option<Turn> {
    let status = from.get_str("status");
    if status == Some("failed") || from.get("error").is_some_and(|it| !it.is_null()) {
        return None;
    }
    let (mut content, mut stop) = (Vec::new(), Stop::Said);
    let as_it_came = |it: &Json| json!({"type": "openai_item", "item": it.clone()});
    for it in from.get("output")?.list()? {
        match it.get_str("type") {
            // A call that was cut off isn't one.
            Some("function_call") if status == Some("incomplete") => {}
            Some("function_call") if it.get("status").is_some_and(|it| !it.is_null() && it.str() != Some("completed")) => {}
            Some("function_call") => content.push(call(it)?),
            Some("reasoning") if it.get("encrypted_content").is_some_and(|it| !it.is_null()) => content.push(as_it_came(it)),
            Some("message") => {
                content.push(as_it_came(it));
                for part in it.get("content")?.list()? {
                    match part.get_str("type") {
                        Some("output_text") => content.push(json!({"type": "text", "text": part.get("text").cloned()})),
                        Some("refusal") => stop = Stop::Declined,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    if status == Some("incomplete") {
        let reason = from.get("incomplete_details").and_then(|it| it.get_str("reason"));
        stop = if reason == Some("max_output_tokens") { Stop::TooLong } else { Stop::Declined };
    }
    let says_something = content.iter().any(|it| is_type(it, "text") || is_type(it, "tool_use"));
    let usage = from.get("usage").cloned().unwrap_or(Json::Null);
    (says_something || stop != Stop::Said).then(|| Turn { content, stop, usage, model: from.get_text("model") })
}

fn call(it: &Json) -> Option<Json> {
    let mut input = Json::read(it.get_str("arguments")?).filter(|it| it.map().is_some())?.into_map();
    let is_browsers = it.get_str("name") == Some("browser");
    let name = if is_browsers { input.remove("action") } else { it.get("name").cloned() };
    let mut out = json!({
        "type": "tool_use",
        "id": it.get_str("call_id")?,
        "input": input,
        "arguments": it.get("arguments").cloned(),
        "name": name,
    })
    .into_map();
    if is_browsers {
        out.set("toolset_name", browser::NAME);
    }
    Some(out.into())
}
