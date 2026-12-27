//! The tools a model works with on a computer: a shell, an editor that reaches only the folder of the person's code, a
//! browser, and a way to send files to the thread.
use super::browser;
use super::turns::is_type;
use crate::json;
use crate::json::Json;
use crate::text::units;

pub const BASH: &str = "bash";
pub const EDITOR: &str = "str_replace_based_edit_tool";
pub const SEND_FILES: &str = "send_files";

/// The most of a tool's output a conversation takes, and the most files at a time.
pub const OUTPUT: usize = 30_000;
const FILES: usize = 5;

/// The tools a task is given. It keeps them to its end, as a conversation with other tools would be read anew; one that was
/// begun before there was more than the shell and the editor goes on with those.
pub fn tools(is_old: bool, has_browser: bool) -> Vec<Json> {
    let mut all = vec![json!({"type": "bash_20250124", "name": BASH}), json!({"type": "text_editor_20250728", "name": EDITOR})];
    if !is_old {
        all.extend(has_browser.then(|| json!({"type": browser::TOOLSET})));
        all.push(send_files_tool());
    }
    all
}

fn send_files_tool() -> Json {
    let about = "Sends files from this computer to the person: they appear in this task's thread of the Claude chat, on their phone and their \
                 other devices, as pictures where they are pictures. Use it for a screenshot (the browser keeps each one it takes and says \
                 where), a picture or chart you made, a PDF, a log or any other file the person should see or asked for. Up to 5 files at a \
                 time.";
    let paths = json!({
        "type": "array",
        "items": json!({"type": "string"}),
        "minItems": 1,
        "maxItems": FILES as i64,
        "description": "The files: absolute paths, or paths in the code's folder.",
    });
    let caption = json!({"type": "string", "description": "Words to go with them in the thread; may be left out."});
    let properties = json!({"paths": paths, "caption": caption});
    let takes = json!({"type": "object", "properties": properties, "required": vec!["paths"]});
    json!({"name": SEND_FILES, "description": about, "input_schema": takes})
}

pub fn has_browser(tools: &[Json]) -> bool {
    tools.iter().any(|it| is_type(it, browser::TOOLSET))
}

/// The files a model asks to send, by where they are, or what it is told instead. Whether they are there is for the host to
/// see.
pub fn files_to_send(input: &Json, root: &str) -> Result<Vec<String>, String> {
    let given = match input.get("paths") {
        Some(Json::List(all)) => all.iter().filter_map(Json::text).collect(),
        Some(one) => one.text().into_iter().collect::<Vec<_>>(),
        None => Vec::new(),
    };
    let paths: Vec<_> = given.iter().map(|it| units::trim(it)).filter(|it| !it.is_empty()).map(|it| whole(it, root)).collect();
    match paths.len() {
        0 => Err("paths is empty: give the files to send.".into()),
        1..=FILES => Ok(paths),
        many => Err(format!("Up to {FILES} files go at a time; you gave {many}.")),
    }
}

/// A path from the start of the disk, where it was one in the folder.
fn whole(path: &str, root: &str) -> String {
    let bytes = path.as_bytes();
    let has_drive = bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && b"\\/".contains(&bytes[2]);
    if path.starts_with('/') || has_drive { path.into() } else { format!("{root}/{path}") }
}

/// What a command came to, for the model.
pub fn output(code: i64, out: &str) -> String {
    let out = cut(if out.is_empty() { "(no output)" } else { out }, OUTPUT);
    if code == 0 { out } else { format!("{out}\n(exit code {code})") }
}

/// The beginning and the end of what is too long.
pub fn cut(text: &str, most: usize) -> String {
    let length = units::length(text);
    if length <= most {
        return text.into();
    }
    let mut left = most / 2;
    let is_near = |it: &(usize, char)| {
        let fits = it.1.len_utf16() <= left;
        left = if fits { left - it.1.len_utf16() } else { 0 };
        fits
    };
    let end = text.char_indices().rev().take_while(is_near).last().map_or(text.len(), |it| it.0);
    format!("{}\n\n… {} characters left out …\n\n{}", units::cut(text, most / 2), length - most, &text[end..])
}

/// What a call of a tool is, in a few words, for the devices that show the task.
pub fn doing(tool: &str, input: &Json, is_browsers: bool) -> String {
    let of = |key| input.get_text(key).unwrap_or_default();
    let file = |path: String| {
        let parts: Vec<_> = path.split('/').filter(|it| !it.is_empty()).collect();
        parts[parts.len().saturating_sub(2)..].join("/")
    };
    if is_browsers {
        let url = of("url");
        let url = units::trim(&url);
        return match tool {
            "navigate" => match &*url.to_lowercase() {
                "back" => "Going back a page".into(),
                "forward" => "Going forward a page".into(),
                "reload" => "Reloading the page".into(),
                _ => format!("Opening {}", browser::host(url).unwrap_or_else(|| short(url, 40))),
            },
            "screenshot" => "Taking a screenshot".into(),
            "zoom" => "Looking closer at the page".into(),
            "read_page" | "get_page_text" => "Reading the page".into(),
            "find" => format!("Looking for {}", short(&of("query"), 40)),
            "type" | "key" | "hold_key" | "form_input" => "Typing in the browser".into(),
            "scroll" | "scroll_to" => "Scrolling the page".into(),
            "new_tab" | "list_tabs" | "switch_tab" | "close_tab" => "Switching tabs".into(),
            "wait" => "Waiting for the page".into(),
            "left_click" | "right_click" | "middle_click" | "double_click" | "triple_click" => "Clicking in the browser".into(),
            _ => "Using the browser".into(),
        };
    }
    match (tool, input.get_str("command")) {
        (SEND_FILES, _) => "Sending files".into(),
        (BASH, _) if is_restart(input) => "Restarting the shell".into(),
        (BASH, _) => format!("Running {}", short(&of("command"), 60)),
        (EDITOR, Some("view")) => format!("Reading {}", file(of("path"))),
        (EDITOR, Some("create")) => format!("Writing {}", file(of("path"))),
        (EDITOR, _) => format!("Editing {}", file(of("path"))),
        _ => format!("Using {}", short(tool, 60)),
    }
}

pub fn is_restart(input: &Json) -> bool {
    input.get("restart") == Some(&Json::Bool(true))
}

/// The first line of a text, and no more of it than so much.
fn short(text: &str, most: usize) -> String {
    let line = units::trim(text.split('\n').next().unwrap_or_default());
    if units::length(line) > most { format!("{}…", units::cut(line, most - 1)) } else { line.into() }
}

/// What the last line of an answer begins with that needs the person's answer.
pub const QUESTION: &str = "Question:";

/// Whether an answer ends by asking the person something, as the model is told to mark it. One that only ends with a
/// question mark doesn't.
pub fn asks(answer: &str) -> bool {
    let last = units::trim(answer).split('\n').rev().map(units::trim).find(|it| !it.is_empty()).unwrap_or_default();
    let last = last.trim_start_matches(|c: char| "*_`>#".contains(c) || crate::text::is_gap(c));
    last.to_lowercase().starts_with(&QUESTION.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::super::tests::recorded;
    use super::*;

    #[test]
    fn what_is_too_long_keeps_its_beginning_and_its_end() {
        for row in recorded("cuts").rows() {
            assert_eq!(cut(row.word_at(0), usize::try_from(row.nth(1).int().unwrap()).unwrap()), row.word_at(2), "{row}");
        }
        // Half a letter is never left at either end.
        assert_eq!(cut("a\u{1f600}bcd\u{1f600}e", 4), "a\n\n… 5 characters left out …\n\ne");
        assert_eq!(output(0, ""), "(no output)");
        assert_eq!(output(124, &"x".repeat(40_000)).len(), 30_000 + "\n\n… 10000 characters left out …\n\n\n(exit code 124)".len());
    }

    #[test]
    fn a_tool_is_told_of_in_a_few_words_as_it_was() {
        for row in recorded("doing").rows() {
            assert_eq!(doing(row.word_at(0), row.nth(1), row.is_at(2)), row.word_at(3), "{row}");
        }
    }

    #[test]
    fn only_a_last_line_marked_as_one_is_a_question() {
        for row in recorded("asks").rows() {
            assert_eq!(asks(row.word_at(0)), row.is_at(1), "{row}");
        }
    }

    #[test]
    fn up_to_five_files_go_from_where_they_are_or_from_the_folder() {
        let of = |paths: Json| files_to_send(&json!({"paths": paths}), "/code");
        assert_eq!(of(vec![" a.png", "/b", "", "C:\\c"].into()).unwrap(), ["/code/a.png", "/b", "C:\\c"]);
        assert_eq!(of("one".into()).unwrap(), ["/code/one"]);
        assert_eq!(of(vec!["x"; 6].into()).unwrap_err(), "Up to 5 files go at a time; you gave 6.");
        for nothing in [Json::Null, 7.into(), Json::List(Vec::new()), vec![" "].into()] {
            assert_eq!(of(nothing).unwrap_err(), "paths is empty: give the files to send.");
        }
    }

    #[test]
    fn an_old_task_goes_on_with_the_two_tools_it_began_with() {
        assert_eq!(tools(true, true).len(), 2);
        assert!(!has_browser(&tools(false, false)) && has_browser(&tools(false, true)));
        let known = recorded("requests").rows().iter().flat_map(|it| it.nth(3).rows().to_vec()).collect::<Vec<_>>();
        assert!(tools(false, true).iter().all(|it| known.contains(it)));
    }
}
