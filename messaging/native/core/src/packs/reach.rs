//! What a pack can do, line by line, as the person is told before they agree to it: a code, and what it is about where that
//! depends on the pack. The app has the words for each. What was agreed to is kept as these lines, and a copy that has one
//! more is asked about again.
use super::format::{Does, Pack};
use super::names::host;
use super::parts::{Asks, Press, Seen};
use super::rules::Verb;

/// The lines of a pack. `on_phone`: a computer and an iPhone never do what a pack asks for as texts come.
pub fn lines(pack: &Pack, on_phone: bool) -> Vec<String> {
    let mut all = Vec::new();
    let mut say = |code: &str, of: &str| {
        let line = if of.is_empty() { code.into() } else { format!("{code} {of}") };
        if !all.contains(&line) {
            all.push(line);
        }
    };
    match &pack.does {
        Does::Core => say("core", &pack.id),
        Does::Spaces(shown) => {
            say("spaces", &shown.join(", "));
            if shown.iter().any(|one| one == "quiet") {
                say("spaces.quiet", "");
            }
        }
        Does::Pictures(service) => say("pictures", &format!("{} {}", host(&service.endpoint["https://".len()..]), pack.name)),
        Does::Effects(effects) => {
            say("effects", "");
            for one in &effects.all {
                say(if matches!(one.seen, Seen::Shake { .. }) { "effects.shake" } else { "effects.particles" }, "");
            }
            if effects.knows_colour {
                say("effects.colour", "");
            }
        }
        Does::Form(form) => {
            say("form", "");
            for field in &form.fields {
                let asks = match field.asks {
                    Asks::Text => "text",
                    Asks::Number => "number",
                    Asks::OneOf(_) => "choice",
                };
                say("form.field", &format!("{asks} {} {}", if field.required { "required" } else { "optional" }, field.label));
            }
        }
        Does::Tool(tool) => {
            say(if tool.is_calls() { "tool.call" } else { "tool" }, "");
            if !tool.pads.is_empty() {
                say("tool.sounds", &tool.pads.len().to_string());
            }
            if let Some(hosts) = tool.music {
                say("tool.music", "");
                if hosts {
                    say("tool.dj", "");
                }
            }
            if tool.buttons.iter().any(|button| button.does == Press::Copy) {
                say("tool.copy", "");
            }
            tool.slots.iter().for_each(|slot| say("tool.in", slot));
        }
        Does::Texts(rules) => {
            let does = |is: fn(&Verb) -> bool| rules.actions.iter().any(|action| is(&action.does));
            let as_they_come = |is: fn(&super::rules::Incoming) -> bool| on_phone && rules.incoming.iter().any(is);
            say("texts", "");
            if !rules.compute.is_empty() {
                say("texts.compute", "");
            }
            if rules.card.is_some() {
                say("texts.card", "");
            }
            if !rules.sections.is_empty() {
                let is_beside = rules.sections.iter().any(|section| section.is_tab && !section.leaves_main);
                say(if is_beside { "texts.sorts beside" } else { "texts.sorts" }, "");
            }
            if does(|it| matches!(it, Verb::Move(_))) {
                say("texts.move", "");
            }
            if as_they_come(|it| it.marks_read) || does(|it| *it == Verb::MarkRead) {
                say("texts.markread", if on_phone { "" } else { "pressed" });
            }
            if as_they_come(|it| it.mutes) {
                say("texts.mute", "");
            }
            if does(|it| matches!(it, Verb::Copy(..))) {
                say("texts.copy", "");
            }
            if does(|it| matches!(it, Verb::Write(_))) {
                say("texts.write", "");
            }
            if does(|it| matches!(it, Verb::Link(_))) {
                say("texts.link", pack.links.first().map_or("", |link| host(&link["https://".len()..])));
            }
            let label = |key: &str| rules.sections.iter().find(|section| section.key == key).map_or("", |section| &section.label);
            for section in &rules.sections {
                say(if section.is_tab { "texts.tab" } else { "texts.filter" }, &section.label);
            }
            for slot in rules.actions.iter().flat_map(|action| &action.slots).filter(|slot| *slot != super::rules::ROW) {
                say("texts.in", slot);
            }
            for one in &rules.incoming {
                match (on_phone, one.marks_read, one.mutes) {
                    (false, ..) => say("texts.come elsewhere", ""),
                    (_, marks_read, mutes) => {
                        if marks_read {
                            say("texts.come markread", label(&one.section));
                        }
                        if mutes {
                            say("texts.come mute", label(&one.section));
                        }
                    }
                }
            }
            if !pack.settings.is_empty() {
                say("settings", "");
            }
        }
    }
    all
}

/// Whether whoever agreed to `old` has agreed to all of these.
pub fn are_all_in(lines: &[String], old: &[String]) -> bool {
    lines.iter().all(|line| old.contains(line))
}
