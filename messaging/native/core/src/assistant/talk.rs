//! A question to a model's service, and its answer as it comes in, for the two forms that services have. There is no socket
//! here: [`Talk::ask`] says what to send, and an [`Answer`] is given the bytes that come back, in whatever pieces they come.
//!
//! The question names the header its key goes in ([`Assistant::key_header`]), and the host puts it there: the key is in
//! nothing that is held, kept or said here.
use super::setup::Setup;
use super::turns::{blocks, is_type};
use super::{Assistant, openai};
use crate::json;
use crate::json::{Json, Map};
use crate::text::units;
use std::fmt::Write;

/// The longest answer that is taken.
const MOST: usize = 32 << 20;
/// The most words there may be in one.
pub(super) const WORDS: i64 = 16_000;
/// The most that is told of why a service refused.
const REASON: usize = 300;

/// A request to be sent as it is, but for the key, which the host adds.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub url: &'static str,
    pub headers: Vec<(&'static str, &'static str)>,
    pub body: String,
}

/// What stays the same in a conversation from its first question to its last: were any of it to change, the service would
/// have to read all of it anew.
#[derive(Clone)]
pub struct Talk {
    pub assistant: Assistant,
    /// The name its service knows the model by.
    pub model: String,
    pub effort: String,
    pub system: String,
    pub tools: Vec<Json>,
}

impl Assistant {
    /// The name its service knows a model by. One it doesn't have is the default.
    pub fn model_id(self, word: &str) -> &str {
        match (self, word) {
            (Self::Local, _) => word,
            (Self::Codex, _) if self.models().contains(&word) => word,
            (Self::Codex, _) => self.default_model(),
            (_, "fable") => "claude-fable-5-2",
            (_, "sonnet") => "claude-sonnet-5-5",
            (_, "haiku") => "claude-haiku-5-5",
            _ => "claude-opus-5-5",
        }
    }
}

impl Talk {
    /// One for a computer set up like this. `model` and `effort` are what the person chose for the task; where that is
    /// nothing, the computer's own go.
    pub fn new(setup: &Setup, model: &str, effort: &str, system: String, tools: Vec<Json>) -> Self {
        let assistant = setup.assistant;
        let model = assistant.model_id(if assistant.models().contains(&model) { model } else { &setup.model });
        let effort = if assistant.efforts().contains(&effort) { effort } else { &setup.effort };
        Self { assistant, model: model.into(), effort: effort.into(), system, tools }
    }

    /// The next question, about all there is in the conversation.
    pub fn ask(&self, turns: &[Json]) -> Ask {
        if self.assistant == Assistant::Codex {
            let body = openai::request(self, turns, WORDS, true);
            return Ask { url: "https://api.openai.com/v1/responses", headers: vec![("content-type", "application/json")], body };
        }
        // A refusal of the newest models is answered by an older one. The smallest has none to turn to.
        let falls_back = self.model != "claude-haiku-5-5";
        let in_cache = json!({"type": "ephemeral"});
        let head = json!({
            "model": self.model.as_str(),
            "max_tokens": WORDS,
            "system": vec![json!({"type": "text", "text": self.system.as_str(), "cache_control": in_cache.clone()})],
            "tools": self.tools.clone(),
        });
        let mut tail = json!({
            "thinking": json!({"type": "adaptive"}),
            "output_config": json!({"effort": self.effort.as_str()}),
            "context_management": json!({"edits": vec![json!({"type": "compact_20260112"})]}),
            "cache_control": in_cache,
        })
        .into_map();
        if falls_back {
            tail.set("fallbacks", "default");
        }
        tail.set("stream", true);
        let features = if falls_back { "compact-2026-01-12,server-side-fallback-2026-07-01" } else { "compact-2026-01-12" };
        Ask {
            url: "https://api.anthropic.com/v1/messages",
            headers: vec![("anthropic-version", "2026-10-21"), ("content-type", "application/json"), ("anthropic-beta", features)],
            body: around(&head, "messages", turns, &tail.into()),
        }
    }

    /// US dollars for an answer, by the tokens its service counted. The model that gave it may be another than was asked.
    pub fn cost(&self, turn: &Turn) -> f64 {
        if self.assistant == Assistant::Codex {
            return openai::cost(&self.model, &turn.usage);
        }
        // For a million tokens: of the question, of the answer, and of what the cache gave and took.
        let [question, answer, read, written] = match turn.model.as_deref().unwrap_or(&self.model) {
            "claude-fable-5-2" => [8.0, 40.0, 0.20, 10.0],
            "claude-sonnet-5-5" => [2.0, 10.0, 0.10, 2.5],
            "claude-haiku-5-5" => [0.10, 0.50, 0.01, 0.125],
            _ => [4.0, 20.0, 0.20, 5.0],
        };
        let of = |key| count(&turn.usage, key);
        let all = of("input_tokens") * question + of("output_tokens") * answer;
        (all + of("cache_read_input_tokens") * read + of("cache_creation_input_tokens") * written) / 1e6
    }
}

/// A number of tokens, which is never less than none.
pub(super) fn count(usage: &Json, key: &str) -> f64 {
    usage.get(key).and_then(Json::real).filter(|it| it.is_finite()).unwrap_or(0.0).max(0.0)
}

/// The text of two maps as one, with a long list between them, which is not copied for it.
pub(super) fn around<'a>(head: &Json, key: &str, all: impl IntoIterator<Item = &'a Json>, tail: &Json) -> String {
    let mut out = head.to_string();
    out.pop();
    write!(out, ",\"{key}\":[").expect("a text takes anything");
    for (at, it) in all.into_iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        it.write(&mut out);
    }
    let tail = tail.to_string();
    out.push(']');
    if tail.len() > 2 {
        out.push(',');
    }
    out.push_str(&tail[1..]);
    out
}

/// What the model said.
#[derive(Clone, Debug, PartialEq)]
pub struct Turn {
    /// Its blocks, as they are to be sent back.
    pub content: Vec<Json>,
    pub stop: Stop,
    pub usage: Json,
    pub model: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// It said all it had to say, or waits for what its calls bring.
    Said,
    /// It came to the longest an answer may be.
    TooLong,
    /// Its service would not have it go on.
    Declined,
}

impl Stop {
    pub(super) fn named(word: Option<&str>) -> Self {
        match word {
            Some("max_tokens") => Self::TooLong,
            Some("refusal") => Self::Declined,
            _ => Self::Said,
        }
    }
}

impl Turn {
    pub fn of(json: &Json) -> Self {
        let content = blocks(json).iter().filter(|it| it.map().is_some()).cloned().collect();
        let stop = Stop::named(json.get_str("stop_reason"));
        Self { content, stop, usage: json.get("usage").cloned().unwrap_or(Json::Null), model: json.get_text("model") }
    }

    pub fn words(&self) -> String {
        let said = self.content.iter().filter(|it| is_type(it, "text")).filter_map(|it| it.get_text("text"));
        units::trim(&said.collect::<Vec<_>>().join("\n")).into()
    }

    pub fn calls(&self) -> impl Iterator<Item = &Json> {
        self.content.iter().filter(|it| is_type(it, "tool_use"))
    }
}

/// Why there is no answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    /// The connection could not be made, or was lost on the way.
    Lost,
    /// The service has too much to do.
    Busy,
    /// The model takes no browser.
    NoBrowser,
    KeyRefused,
    NoCredit,
    /// What came makes no sense.
    Unreadable,
    /// Refused with this status, and why, in the service's own words where it gave some.
    Refused(u16, String),
}

/// An answer as it comes in: word for word, or all at once.
pub struct Answer {
    assistant: Assistant,
    status: u16,
    lines: Lines,
    /// All of it, where it doesn't come word for word.
    whole: Option<Vec<u8>>,
    /// What there is so far of what came word for word.
    message: Map,
    parts: Vec<Part>,
    said: String,
    has_begun: bool,
    is_over: bool,
    problem: Option<Problem>,
}

/// A block that is still being written, and the text of what a call in it is called with.
struct Part {
    block: Map,
    input: String,
}

impl Answer {
    pub fn new(assistant: Assistant, status: u16) -> Self {
        let whole = (status != 200).then(Vec::new);
        let (lines, message) = (Lines::default(), Map::default());
        Self { assistant, status, lines, whole, message, parts: Vec::new(), said: String::new(), has_begun: false, is_over: false, problem: None }
    }

    /// More of it came.
    pub fn read(&mut self, bytes: &[u8]) {
        if self.lines.is_new() && self.whole.is_none() && bytes.trim_ascii_start().starts_with(b"{") {
            self.whole = Some(Vec::new());
        }
        if let Some(whole) = &mut self.whole {
            if whole.len() + bytes.len() <= MOST {
                whole.extend_from_slice(bytes);
            } else {
                self.problem = Some(Problem::Unreadable);
            }
            return;
        }
        let Some(lines) = self.lines.read(bytes) else { return self.fail(Problem::Unreadable) };
        for line in lines {
            if let Some(event) = line.strip_prefix("data:").map(units::trim).filter(|it| *it != "[DONE]") {
                self.has_begun = true;
                match Json::read(event) {
                    Some(event) if self.assistant == Assistant::Codex => self.openais(&event),
                    Some(event) => self.anthropics(&event),
                    None => self.fail(Problem::Unreadable),
                }
            }
        }
    }

    /// What it says so far, to be shown while it comes.
    pub fn said(&self) -> &str {
        &self.said
    }

    /// What it has come to, for what it cost where it is let go of.
    pub fn so_far(&self) -> Turn {
        Turn::of(&self.message.clone().into())
    }

    /// Nothing more comes.
    pub fn end(mut self) -> Result<Turn, Problem> {
        if let Some(whole) = &self.whole {
            let text = std::str::from_utf8(whole).map_err(|_| Problem::Unreadable);
            if self.status != 200 {
                return Err(refused(self.assistant, self.status, text.unwrap_or_default()));
            }
            let all = Json::read(text?).filter(|it| it.map().is_some()).ok_or(Problem::Unreadable)?;
            let turn = if self.assistant == Assistant::Codex { openai::turn(&all) } else { Some(Turn::of(&all)) };
            let mut turn = self.problem.map_or(turn.ok_or(Problem::Unreadable), Err)?;
            settle(&mut turn.content);
            return Ok(turn);
        }
        if let Some(problem) = self.problem {
            return Err(problem);
        }
        if !self.is_over {
            return Err(if self.has_begun || self.lines.is_new() { Problem::Lost } else { Problem::Unreadable });
        }
        if self.assistant == Assistant::Codex {
            return openai::turn(&self.message.into()).ok_or(Problem::Unreadable);
        }
        let mut turn = Turn::of(&std::mem::take(&mut self.message).into());
        for Part { mut block, input } in self.parts {
            if !input.is_empty() {
                match Json::read(&input).filter(|it| it.map().is_some()) {
                    Some(input) => block.set("input", input),
                    // It was cut off in the middle of it.
                    None if turn.stop == Stop::TooLong => {}
                    None => return Err(Problem::Unreadable),
                }
            }
            turn.content.push(block.into());
        }
        settle(&mut turn.content);
        Ok(turn)
    }

    fn fail(&mut self, problem: Problem) {
        self.problem.get_or_insert(problem);
    }

    fn anthropics(&mut self, event: &Json) {
        let at = event.get("index").and_then(Json::int).and_then(|it| usize::try_from(it).ok());
        match event.get_str("type") {
            Some("message_start") => {
                self.message = event.get("message").and_then(Json::map).cloned().unwrap_or_default();
                self.message.remove("content");
            }
            Some("content_block_start") => match event.get("content_block").and_then(Json::map) {
                Some(block) if at == Some(self.parts.len()) => {
                    if !self.said.is_empty() && block.get("type").and_then(Json::str) == Some("text") {
                        self.said.push('\n');
                    }
                    self.parts.push(Part { block: block.clone(), input: String::new() });
                }
                _ => self.fail(Problem::Unreadable),
            },
            Some("content_block_delta") => {
                let part = at.and_then(|at| self.parts.get_mut(at));
                if let Some((part, delta)) = part.zip(event.get("delta")) {
                    part.add(delta);
                    if is_type(delta, "text_delta") {
                        self.said.push_str(&delta.get_text("text").unwrap_or_default());
                    }
                }
            }
            Some("message_delta") => {
                for (key, it) in event.get("delta").map(Json::members).unwrap_or_default() {
                    self.message.set(key, it.clone());
                }
                let mut usage = self.message.remove("usage").map(Json::into_map).unwrap_or_default();
                for (key, it) in event.get("usage").map(Json::members).unwrap_or_default() {
                    usage.set(key, it.clone());
                }
                self.message.set("usage", usage);
            }
            Some("message_stop") => self.is_over = true,
            Some("error") => {
                let kind = event.get("error").and_then(|it| it.get_str("type")).unwrap_or_default();
                let is_busy = ["overloaded_error", "api_error", "rate_limit_error"].contains(&kind);
                self.fail(if is_busy { Problem::Busy } else { Problem::Unreadable });
            }
            _ => {}
        }
    }

    fn openais(&mut self, event: &Json) {
        match event.get_str("type") {
            Some("response.output_text.delta") => self.said.push_str(&event.get_text("delta").unwrap_or_default()),
            // The last says all of it once more.
            Some("response.completed" | "response.incomplete") => {
                self.message = event.get("response").and_then(Json::map).cloned().unwrap_or_default();
                self.is_over = true;
            }
            Some("response.failed" | "error") => {
                let error = event.get("response").and_then(|it| it.get("error")).or(event.get("error")).unwrap_or(event);
                self.fail(match error.get_str("code") {
                    Some("server_error" | "rate_limit_exceeded") => Problem::Busy,
                    Some("insufficient_quota") => Problem::NoCredit,
                    _ => Problem::Unreadable,
                });
            }
            _ => {}
        }
    }
}

impl Part {
    /// Each text goes after the one of its name, and all else is put in its place.
    fn add(&mut self, delta: &Json) {
        for (key, it) in delta.members() {
            match (key.as_str(), it.text()) {
                ("type", _) => {}
                ("partial_json", Some(more)) => self.input.push_str(&more),
                ("citation", _) => {
                    let had = self.block.remove("citations");
                    let mut all = if let Some(Json::List(had)) = had { had } else { Vec::new() };
                    all.push(it.clone());
                    self.block.set("citations", all);
                }
                (_, Some(more)) => match self.block.0.iter_mut().find(|(name, _)| name == key) {
                    Some((_, Json::Text(had))) => had.push_str(&more),
                    _ => self.block.set(key, more.into_owned()),
                },
                _ => self.block.set(key, it.clone()),
            }
        }
    }
}

/// Where another model took over in the middle of an answer, what the first one thought and called stays with it: only its
/// words are sent back. The block that says so keeps its place.
fn settle(content: &mut Vec<Json>) {
    let Some(last) = content.iter().rposition(|it| is_type(it, "fallback")) else { return };
    let mut at = 0;
    content.retain(|it| {
        at += 1;
        at > last || !["thinking", "redacted_thinking", "tool_use"].iter().any(|kind| is_type(it, kind))
    });
}

fn refused(assistant: Assistant, status: u16, body: &str) -> Problem {
    let is_codex = assistant == Assistant::Codex;
    match status {
        401 | 403 => Problem::KeyRefused,
        429 if is_codex && body.contains("insufficient_quota") => Problem::NoCredit,
        400 if !is_codex && body.contains("credit") => Problem::NoCredit,
        400 if !is_codex && body.contains("browser_toolset") => Problem::NoBrowser,
        429 | 529 | 500.. => Problem::Busy,
        _ => {
            let reason = Json::read(body).and_then(|it| it.get("error")?.get_text("message")).filter(|_| !is_codex);
            // No reason names a key. Were one to, it would go to the thread with it.
            let reason = reason.filter(|it| !it.contains("sk-")).unwrap_or_default();
            Problem::Refused(status, units::cut(&reason, REASON).into())
        }
    }
}

/// Bytes that make up lines, wherever they were cut.
#[derive(Default)]
pub struct Lines {
    /// What has no end yet.
    rest: Vec<u8>,
    taken: usize,
}

impl Lines {
    fn is_new(&self) -> bool {
        self.taken == 0
    }

    /// The lines that these bytes bring to their end. None where they are no text, or too many.
    pub fn read(&mut self, bytes: &[u8]) -> Option<Vec<String>> {
        self.taken += bytes.len();
        if self.taken > MOST {
            return None;
        }
        let Some(end) = bytes.iter().rposition(|it| *it == b'\n') else {
            self.rest.extend_from_slice(bytes);
            return Some(Vec::new());
        };
        let mut whole = std::mem::take(&mut self.rest);
        whole.extend_from_slice(&bytes[..end]);
        self.rest.extend_from_slice(&bytes[end + 1..]);
        let text = String::from_utf8(whole).ok()?;
        Some(text.split('\n').map(|it| it.strip_suffix('\r').unwrap_or(it).to_owned()).collect())
    }

    /// The last line, where it has no end.
    pub fn end(self) -> Option<String> {
        String::from_utf8(self.rest).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::super::turns::text;
    use super::*;

    fn event(it: &Json) -> String {
        format!("event: x\r\ndata: {it}\r\n\r\n")
    }
    fn stream(events: &[Json]) -> String {
        events.iter().map(event).collect()
    }
    fn read(assistant: Assistant, status: u16, body: &str, size: usize) -> Result<Turn, Problem> {
        let mut answer = Answer::new(assistant, status);
        body.as_bytes().chunks(size).for_each(|it| answer.read(it));
        answer.end()
    }
    fn block(at: i64, it: Json) -> Json {
        json!({"type": "content_block_start", "index": at, "content_block": it})
    }
    fn delta(at: i64, it: Json) -> Json {
        json!({"type": "content_block_delta", "index": at, "delta": it})
    }

    /// An answer with a thought, words and a call, as it comes word for word.
    fn events() -> Vec<Json> {
        let usage = json!({"input_tokens": 100, "output_tokens": 1});
        vec![
            json!({"type": "message_start", "message": json!({"model": "m", "content": Vec::<Json>::new(), "usage": usage})}),
            json!({"type": "ping"}),
            block(0, json!({"type": "thinking", "thinking": "", "signature": ""})),
            delta(0, json!({"type": "thinking_delta", "thinking": "Hm"})),
            delta(0, json!({"type": "signature_delta", "signature": "made-up"})),
            json!({"type": "content_block_stop", "index": 0}),
            block(1, json!({"type": "text", "text": ""})),
            delta(1, json!({"type": "text_delta", "text": "It \u{1f600}"})),
            delta(1, json!({"type": "text_delta", "text": " is"})),
            block(2, json!({"type": "tool_use", "id": "1", "name": "bash", "input": json!({})})),
            delta(2, json!({"type": "input_json_delta", "partial_json": "{\"command\": \"l"})),
            delta(2, json!({"type": "input_json_delta", "partial_json": "s\"}"})),
            json!({"type": "message_delta", "delta": json!({"stop_reason": "tool_use"}), "usage": json!({"output_tokens": 50})}),
            json!({"type": "message_stop"}),
        ]
    }

    #[test]
    fn an_answer_that_comes_in_pieces_is_the_one_that_comes_whole() {
        let call = json!({"type": "tool_use", "id": "1", "name": "bash", "input": json!({"command": "ls"})});
        let whole = json!({
            "content": vec![json!({"type": "thinking", "thinking": "Hm", "signature": "made-up"}), text("It \u{1f600} is"), call],
            "stop_reason": "tool_use",
            "usage": json!({"input_tokens": 100, "output_tokens": 50}),
            "model": "m",
        });
        let expected = Turn::of(&whole);
        for size in [1, 2, 3, 7, 64, 10_000] {
            assert_eq!(read(Assistant::Claude, 200, &stream(&events()), size), Ok(expected.clone()), "{size}");
            assert_eq!(read(Assistant::Claude, 200, &whole.to_string(), size), Ok(expected.clone()));
        }
        assert_eq!((expected.words().as_str(), expected.calls().count()), ("It \u{1f600} is", 1));
    }

    #[test]
    fn what_it_says_is_there_while_it_says_it() {
        let mut answer = Answer::new(Assistant::Claude, 200);
        answer.read(stream(&events()[..8]).as_bytes());
        assert_eq!(answer.said(), "It \u{1f600}");
        assert_eq!(answer.so_far().usage.get("input_tokens"), Some(&Json::Int(100)));
        assert_eq!(answer.end(), Err(Problem::Lost), "the connection broke in the middle of it");
        let mut answer = Answer::new(Assistant::Codex, 200);
        answer.read(event(&json!({"type": "response.output_text.delta", "delta": "Hel"})).as_bytes());
        assert_eq!(answer.said(), "Hel");
        let output = vec![json!({"type": "message", "content": vec![json!({"type": "output_text", "text": "Hello"})]})];
        let last = json!({"type": "response.completed", "response": json!({"status": "completed", "model": "m", "output": output})});
        answer.read(event(&last).as_bytes());
        assert_eq!(answer.end().unwrap().words(), "Hello");
    }

    #[test]
    fn a_call_that_was_cut_off_is_no_call_with_half_of_its_words() {
        let mut all = events();
        all.remove(11);
        assert_eq!(read(Assistant::Claude, 200, &stream(&all), 9), Err(Problem::Unreadable));
        all[11] = json!({"type": "message_delta", "delta": json!({"stop_reason": "max_tokens"})});
        let turn = read(Assistant::Claude, 200, &stream(&all), 9).unwrap();
        assert_eq!((turn.stop, turn.calls().next().unwrap().part("input")), (Stop::TooLong, &json!({})));
    }

    #[test]
    fn where_another_model_took_over_the_firsts_thoughts_and_calls_are_not_sent_back() {
        let kinds = ["thinking", "text", "tool_use", "fallback", "thinking", "text"];
        let kept = ["text", "fallback", "thinking", "text"].map(|kind| json!({"type": kind}));
        let mut whole = Answer::new(Assistant::Claude, 200);
        whole.read(json!({"content": kinds.map(|kind| json!({"type": kind})).to_vec()}).to_string().as_bytes());
        assert_eq!(whole.end().unwrap().content, kept);
        let mut streamed = Answer::new(Assistant::Claude, 200);
        let mut event = |it: Json| streamed.read(format!("data: {it}\n\n").as_bytes());
        event(json!({"type": "message_start", "message": json!({})}));
        for (index, kind) in (0i64..).zip(kinds) {
            event(json!({"type": "content_block_start", "index": index, "content_block": json!({"type": kind})}));
        }
        event(json!({"type": "message_stop"}));
        assert_eq!(streamed.end().unwrap().content, kept);
    }

    #[test]
    fn a_refusal_says_why_without_what_nobody_should_read() {
        let of = |assistant, status, body: &str| read(assistant, status, body, 50).unwrap_err();
        let error = |words: &str| json!({"error": json!({"type": "x", "message": words})}).to_string();
        for (status, body, problem) in [
            (401, "", Problem::KeyRefused),
            (403, "", Problem::KeyRefused),
            (400, "Your credit balance is too low", Problem::NoCredit),
            (400, "tools.2: browser_toolset is not known", Problem::NoBrowser),
            (429, "", Problem::Busy),
            (500, "", Problem::Busy),
            (529, "", Problem::Busy),
            (404, "<html>all sorts</html>", Problem::Refused(404, String::new())),
            (404, &error("no such model"), Problem::Refused(404, "no such model".into())),
            (400, &error("bad key sk-made-up"), Problem::Refused(400, String::new())),
            (400, &error(&"x".repeat(900)), Problem::Refused(400, "x".repeat(REASON))),
        ] {
            assert_eq!(of(Assistant::Claude, status, body), problem, "{status} {body}");
        }
        assert_eq!(of(Assistant::Codex, 429, "insufficient_quota"), Problem::NoCredit);
        assert_eq!(of(Assistant::Codex, 400, &error("why")), Problem::Refused(400, String::new()));
        let busy = event(&json!({"type": "error", "error": json!({"type": "overloaded_error"})}));
        assert_eq!(of(Assistant::Claude, 200, &busy), Problem::Busy);
        let empty = event(&json!({"type": "response.failed", "response": json!({"error": json!({"code": "insufficient_quota"})})}));
        assert_eq!(of(Assistant::Codex, 200, &empty), Problem::NoCredit);
        for nonsense in ["{", "[]", "x", "data: x\n", "{\"a\":1}x"] {
            assert_eq!(of(Assistant::Claude, 200, nonsense), Problem::Unreadable, "{nonsense}");
        }
    }

    #[test]
    fn no_answer_is_taken_past_so_much() {
        for (status, start) in [(200, "data: "), (200, "{"), (500, "x")] {
            let mut answer = Answer::new(Assistant::Claude, status);
            answer.read(start.as_bytes());
            (0..40).for_each(|_| answer.read(&vec![b'x'; 1 << 20]));
            assert!(answer.whole.as_ref().map_or(answer.lines.rest.len(), Vec::len) <= MOST);
            assert!(answer.end().is_err());
        }
    }

    #[test]
    fn a_key_is_for_one_service_alone() {
        for row in super::super::tests::recorded("keys").rows() {
            let key = format!("{}{}", row.word_at(0), "x".repeat(usize::try_from(row.nth(1).int().unwrap()).unwrap()));
            assert_eq!((Assistant::Claude.accepts(&key), Assistant::Codex.accepts(&key)), (row.is_at(2), row.is_at(3)), "{row}");
        }
        for (name, row) in super::super::tests::recorded("names").members() {
            let it = Assistant::ALL.iter().find(|it| it.name() == name).unwrap();
            let own: [Json; 4] = [it.label().into(), it.models().to_vec().into(), it.efforts().to_vec().into(), it.default_model().into()];
            assert_eq!(own.each_ref(), [0, 3, 4, 5].map(|at| row.nth(at)));
        }
    }
}
