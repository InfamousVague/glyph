//! What stands in a conversation with a model. It only grows, so that its service finds it as it left it: a turn of the
//! model's is sent back as it came, and nothing before the newest turn is changed, but that old pictures are left out of a
//! long one, many at a time.
use super::browser;
use crate::json;
use crate::json::Json;
use crate::text::{base64, units};

/// What the person says where they said nothing.
pub const CARRY_ON: &str = "Carry on where you left off.";

/// The most pictures and PDFs a conversation holds, and their weight. Past either the oldest are left out, until there are
/// no more than the second of each: seldom, as the service reads all of it anew after that.
const PICTURES: [usize; 2] = [24, 12];
const WEIGHT: [usize; 2] = [16 << 20, 8 << 20];
const LEFT_OUT: &str = "(A picture shown here earlier was left out to keep the conversation small.)";
/// A tiny grey picture, for a screenshot of the browser's that was left out: there has to be one.
const BLANK: &str = "iVBORw0KGgoAAAANSUhEUgAAAAgAAAAFCAIAAAD38zoCAAAAD0lEQVR42mM4gQMw0EECAOUnXcHFfSMJAAAAAElFTkSuQmCC";

pub fn text(words: &str) -> Json {
    json!({"type": "text", "text": words})
}

/// A picture, or a PDF as a `document`, for the model to see.
pub fn shown(kind: &str, mime: &str, bytes: &[u8]) -> Json {
    json!({"type": kind, "source": json!({"type": "base64", "media_type": mime, "data": base64::encode(bytes)})})
}

pub fn user(content: Vec<Json>) -> Json {
    json!({"role": "user", "content": content})
}

pub fn is_type(block: &Json, kind: &str) -> bool {
    block.get_str("type") == Some(kind)
}

/// What a turn holds, block by block: none for one that is only words.
pub fn blocks(turn: &Json) -> &[Json] {
    turn.get("content").and_then(Json::list).unwrap_or_default()
}

/// An answer to a call of the model's.
pub fn result(call: &Json, content: impl Into<Json>, is_error: bool) -> Json {
    let mut out = json!({"type": "tool_result", "tool_use_id": call.get("id").cloned()}).into_map();
    if let Some(set) = call.get("toolset_name").filter(|it| !it.is_null()) {
        out.set("toolset_name", set.clone());
    }
    out.set("content", content);
    if is_error {
        out.set("is_error", true);
    }
    out.into()
}

/// More words of the person's, in the turn of theirs that is the last, or in a new one.
pub fn add_to_last(turns: &mut Vec<Json>, words: &str, pictures: Vec<Json>) {
    let added = [text(words)].into_iter().chain(pictures);
    match turns.last_mut().filter(|it| it.get_str("role") == Some("user")) {
        Some(last) => {
            let content = had(last).into_iter().chain(added).collect::<Vec<_>>();
            set_content(last, content.into());
        }
        None => turns.push(user(added.collect())),
    }
}

/// The content of a turn as blocks.
fn had(turn: &Json) -> Vec<Json> {
    match turn.get("content") {
        Some(Json::List(all)) => all.clone(),
        Some(words) if words.text().is_some() => vec![json!({"type": "text", "text": words.clone()})],
        _ => Vec::new(),
    }
}

/// What the person says now, with the pictures they sent. A call of the model's that was never answered is answered first,
/// and where the last turn is the person's own it goes into that one, as turns alternate.
pub fn add_words(turns: &mut Vec<Json>, words: &str, pictures: Vec<Json>) {
    let is_silent = units::trim(words).is_empty();
    let words = if is_silent && pictures.is_empty() { CARRY_ON } else { words };
    // A service takes no empty words.
    let mut new = if is_silent && !pictures.is_empty() { Vec::new() } else { vec![text(words)] };
    new.extend(pictures);
    let Some(last) = turns.last_mut() else { return turns.push(user(new)) };
    if last.get_str("role") == Some("assistant") {
        let open = blocks(last).iter().filter(|it| is_type(it, "tool_use"));
        let answered = open.map(|call| result(call, "Stopped before it ran.", true)).chain(new).collect();
        turns.push(user(answered));
    } else {
        let content = had(last).into_iter().chain(new).collect::<Vec<_>>();
        set_content(last, content.into());
    }
}

fn set_content(turn: &mut Json, content: Json) {
    if let Json::Map(turn) = turn {
        turn.set("content", content);
    }
}

fn is_silent(block: &Json) -> bool {
    let words = block.get("text").and_then(Json::text).unwrap_or_default();
    is_type(block, "text") && units::trim(&words).is_empty()
}

/// Takes empty words out of the person's turns: a service refuses a conversation with any, for ever after. Whether there
/// were any.
pub fn drop_empty(turns: &mut [Json]) -> bool {
    let mut changed = false;
    for turn in turns.iter_mut().filter(|it| it.get_str("role") == Some("user")) {
        let content = match turn.get("content") {
            Some(Json::List(all)) if all.iter().any(is_silent) => {
                let left: Vec<_> = all.iter().filter(|it| !is_silent(it)).cloned().collect();
                Json::List(if left.is_empty() { vec![text(CARRY_ON)] } else { left })
            }
            Some(it) if it.text().is_some_and(|it| units::trim(&it).is_empty()) => CARRY_ON.into(),
            _ => continue,
        };
        set_content(turn, content);
        changed = true;
    }
    changed
}

/// Leaves the oldest pictures out where there are too many. Whether it did.
pub fn leave_out_pictures(turns: &mut [Json]) -> bool {
    let mut weights = Vec::new();
    each_picture(turns, &mut |list, at, _| weights.push(weight(&list[at])));
    let (mut count, mut bytes) = (weights.len(), weights.iter().sum::<usize>());
    if count <= PICTURES[0] && bytes <= WEIGHT[0] {
        return false;
    }
    let mut left_out = 0;
    while count > PICTURES[1] || bytes > WEIGHT[1] {
        count -= 1;
        bytes -= weights[left_out];
        left_out += 1;
    }
    each_picture(turns, &mut |list, at, is_browsers| {
        if left_out == 0 {
            return;
        }
        left_out -= 1;
        if is_browsers && is_type(&list[at], "image") {
            list[at] = json!({"type": "image", "source": json!({"type": "base64", "media_type": "image/png", "data": BLANK})});
            if list.last() != Some(&text(LEFT_OUT)) {
                list.push(text(LEFT_OUT));
            }
        } else {
            list[at] = text(LEFT_OUT);
        }
    });
    true
}

fn weight(picture: &Json) -> usize {
    picture.get("source").and_then(|it| it.get_str("data")).map_or(0, str::len)
}

/// Every picture and PDF in the person's turns, oldest first: the list it is in, its place there, and whether the browser
/// took it.
fn each_picture(turns: &mut [Json], see: &mut impl FnMut(&mut Vec<Json>, usize, bool)) {
    fn look(list: &mut Vec<Json>, is_browsers: bool, see: &mut impl FnMut(&mut Vec<Json>, usize, bool)) {
        for at in 0..list.len() {
            let it = &mut list[at];
            let source = it.get("source");
            let is_here = source.is_some_and(|it| is_type(it, "base64") && it.get_str("data") != Some(BLANK));
            if is_here && (is_type(it, "image") || is_type(it, "document")) {
                see(list, at, is_browsers);
            } else if is_type(it, "tool_result") {
                let is_browsers = it.get_str("toolset_name") == Some(browser::NAME);
                if let Some(Json::List(inside)) = content_of(it) {
                    look(inside, is_browsers, see);
                }
            }
        }
    }
    for turn in turns.iter_mut().filter(|it| it.get_str("role") == Some("user")) {
        if let Some(Json::List(all)) = content_of(turn) {
            look(all, false, see);
        }
    }
}

fn content_of(it: &mut Json) -> Option<&mut Json> {
    if let Json::Map(it) = it { it.0.iter_mut().find(|(key, _)| key == "content").map(|(_, content)| content) } else { None }
}

#[cfg(test)]
mod tests {
    use super::super::tests::recorded;
    use super::*;

    #[test]
    fn resuming_without_words_never_sends_empty_text() {
        let mut turns = vec![json!({"role":"user","content":vec![text("Release it")]}), json!({"role":"assistant","content":vec![text("On it.")]})];
        add_words(&mut turns, "", vec![]);
        assert_eq!(turns[2], json!({"role":"user","content":vec![text(CARRY_ON)]}));
        let image = json!({"type":"image","source":crate::json::Map::default()});
        add_words(&mut turns, " ", vec![image.clone()]);
        assert_eq!(turns[2], json!({"role":"user","content":vec![text(CARRY_ON),image]}));
    }

    #[test]
    fn the_persons_words_go_in_as_they_did() {
        for row in recorded("words").rows() {
            let mut turns = row.nth(0).rows().to_vec();
            add_words(&mut turns, row.word_at(1), row.nth(2).rows().to_vec());
            assert_eq!(turns, row.nth(3).rows(), "{row}");
        }
    }

    #[test]
    fn empty_words_and_old_pictures_are_taken_out_as_they_were() {
        for (part, takes_out) in [("empty", drop_empty as fn(&mut [Json]) -> bool), ("pictures", leave_out_pictures)] {
            for row in recorded(part).rows() {
                let mut turns = row.nth(0).rows().to_vec();
                assert_eq!(takes_out(&mut turns), row.is_at(1), "{row}");
                assert_eq!(turns, row.nth(if row.nth(2).is_null() { 0 } else { 2 }).rows());
                assert!(!takes_out(&mut turns), "it is done once");
            }
        }
    }

    #[test]
    fn a_call_is_answered_before_anything_else_is_said() {
        let call = json!({"type": "tool_use", "id": "1", "name": "bash", "input": json!({})});
        let mut turns = vec![user(vec![text("Do it")]), json!({"role": "assistant", "content": vec![call.clone()]})];
        let before = turns.clone();
        add_words(&mut turns, "And this", Vec::new());
        assert_eq!(turns[..2], before);
        assert_eq!(turns[2], user(vec![result(&call, "Stopped before it ran.", true), text("And this")]));
    }

    #[test]
    fn heavy_pictures_are_left_out_too() {
        let heavy = shown("image", "image/png", &vec![0; WEIGHT[0] / 4]);
        let mut turns = vec![user(vec![heavy.clone(), heavy.clone(), heavy])];
        assert!(!leave_out_pictures(&mut turns[..0]));
        assert!(leave_out_pictures(&mut turns.clone()) == (3 * weight(&blocks(&turns[0])[0]) > WEIGHT[0]));
        let more = blocks(&turns[0])[0].clone();
        add_to_last(&mut turns, "x", vec![more.clone(), more]);
        assert!(leave_out_pictures(&mut turns));
        let left = blocks(&turns[0]).iter().filter(|it| is_type(it, "image")).count();
        assert_eq!(left, 1);
    }
}
