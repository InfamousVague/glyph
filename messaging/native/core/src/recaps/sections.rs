//! A chat in the sections of its map: where they are cut, what a model reads of each, what stands for one that no model has
//! read, and whether an answer may be shown for it.
use super::asked::{self, ends_asking, line, open_question};
use crate::json;
use crate::json::Json;
use crate::patterns;
use crate::text::recap::tidy;
use crate::text::topics::{TopicMark, TopicRules, topic_sections};
use crate::text::{letters, small, units};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

/// The fewest messages a section has, unless the chat paused or a day ended, and the most.
pub(super) const FEWEST: u32 = 4;
pub(super) const SECTION: u32 = 18;
/// How many of the newest messages are read for what they are about, or by a model.
pub const REACH: usize = 400;
/// How many letters a model reads of a section, and of one message in it.
const ROOM: usize = 3200;
const MESSAGE: usize = 900;
/// How long an answer may be.
pub(super) const BRIEF: usize = 220;

/// A message of a chat, or a line about something that happened there.
#[derive(Clone, Copy, Debug)]
pub struct Mark<'a> {
    /// Empty where it has none.
    pub id: &'a str,
    pub at: i64,
    /// The day it was written on by the calendar here, which is the caller's to say.
    pub day: i32,
    /// Who wrote it, by what tells them from others, and their name.
    pub who: &'a str,
    pub name: &'a str,
    pub mine: bool,
    pub text: &'a str,
    /// It is no message: someone joined, a key changed.
    pub event: bool,
    /// Its words are not to be read: they are of someone blocked, or no words of a person at all.
    pub hidden: bool,
}

/// What a chat's map is kept by, for a thread of it: `chat` is `sms:<number>`, `inbox:<network>:<id>` or `space:<room>`.
pub fn thread_key(chat: &str, root: &str) -> String {
    format!("thread:{}", json!([chat, root]))
}

/// The messages that were closed together, as they are kept (`map_folds_…`). A list that says less than it should closes
/// nothing: rather a chat too long than a message nobody sees.
pub fn folds(kept: &str) -> Vec<Vec<String>> {
    let ids = |ids: &Json| {
        let ids: Option<Vec<String>> = ids.list()?.iter().map(|id| id.str().filter(|id| !id.is_empty()).map(str::to_owned)).collect();
        ids.filter(|ids| ids.len() > 1)
    };
    Json::read(kept).as_ref().and_then(Json::list).unwrap_or(&[]).iter().filter_map(ids).collect()
}

pub fn folds_written(folds: &[Vec<String>]) -> String {
    if folds.is_empty() { String::new() } else { Json::from(folds.to_vec()).to_string() }
}

/// Messages from one to before another. What happened between two sections is in the first of them.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub from: usize,
    pub to: usize,
    /// How many messages it has, without what only happened.
    pub count: usize,
    /// The same for all about the same thing.
    pub group: u32,
}

/// A message as its chat is cut into sections: what it says is told by [`asks`] and [`subjects`], which a host keeps for each
/// text, so that a message that comes into a long chat has none of the others read again.
#[derive(Clone, Debug)]
pub struct Cut<'a> {
    pub id: &'a str,
    pub at: i64,
    pub day: i32,
    pub who: &'a str,
    pub mine: bool,
    pub event: bool,
    pub asks: bool,
    /// Read for the newest [`READ`] messages alone.
    pub words: Vec<Cow<'a, str>>,
}

/// How many of the newest messages have their words read: the first of the newest is held against the five before it.
pub const READ: usize = REACH + 5;

/// The words of a message that tell what it is about.
pub fn subjects(text: &str) -> Vec<String> {
    words(units::cut(text, 256))
}

/// The sections of a chat, given oldest first. `turns`: only the person's own messages begin one, as with an assistant.
/// `folds` are the messages the person closed together, by id: they stay one section while they stand as they did, so that
/// no other message is ever hidden with them.
pub fn sections(marks: &[Mark], turns: bool, bookmarks: &HashSet<&str>, folds: &[Vec<String>]) -> Vec<Section> {
    let mut later = marks.iter().filter(|it| !it.event).count();
    let cut = marks.iter().map(|it| {
        let read = !it.event && later <= READ && !it.hidden;
        later -= usize::from(!it.event);
        Cut {
            id: it.id,
            at: it.at,
            day: it.day,
            who: it.who,
            mine: it.mine,
            event: it.event,
            asks: !turns && !it.event && !it.hidden && ends_asking(it.text),
            words: if read { subjects(it.text).into_iter().map(Cow::Owned).collect() } else { Vec::new() },
        }
    });
    cut_sections(&cut.collect::<Vec<_>>(), turns, bookmarks, folds)
}

/// [`sections`] of messages whose words were read before.
pub fn cut_sections(marks: &[Cut], turns: bool, bookmarks: &HashSet<&str>, folds: &[Vec<String>]) -> Vec<Section> {
    let said: Vec<usize> = (0..marks.len()).filter(|&i| !marks[i].event).collect();
    let folds: HashMap<&str, &[String]> = folds.iter().filter_map(|ids| Some((ids.first()?.as_str(), ids.as_slice()))).collect();
    let fold = |j: usize| {
        let ids = folds.get(marks[said[j]].id)?;
        let there = said.get(j..j + ids.len())?.iter().zip(*ids).all(|(&i, id)| !id.is_empty() && marks[i].id == id);
        there.then_some(j + ids.len())
    };
    let mut today = said.first().map_or(0, |&i| marks[i].day);
    let cut = said.iter().enumerate().map(|(j, &i)| {
        let mark = &marks[i];
        let day = mark.day > today;
        today = today.max(mark.day);
        TopicMark {
            at: mark.at,
            turn: j > 0 && mark.who != marks[said[j - 1]].who,
            mine: mark.mine,
            asks: !turns && mark.asks,
            day,
            bookmark: bookmarks.contains(mark.id),
            fold: fold(j).unwrap_or(0) as u32,
        }
    });
    let cut = cut.collect();
    let mut ids: HashMap<&str, u32> = HashMap::new();
    let recent = &said[said.len().saturating_sub(READ)..];
    let words = recent.iter().map(|&i| {
        let words = marks[i].words.iter().map(|word| {
            let next = ids.len() as u32;
            *ids.entry(word).or_insert(next)
        });
        words.collect()
    });
    let words = words.collect();
    let rules = TopicRules { fewest: FEWEST, most: SECTION, reach: REACH as u32, turns };
    let mut start = 0;
    let section = |cut: crate::text::topics::TopicSection| {
        let end = cut.end as usize;
        let section = Section { from: said[start], to: said.get(end).copied().unwrap_or(marks.len()), count: end - start, group: cut.group };
        start = end;
        section
    };
    topic_sections(rules, cut, words).into_iter().map(section).collect()
}

/// What a model reads of one section.
#[derive(Clone, Debug, PartialEq)]
pub struct Chunk {
    /// Which section it is.
    pub section: usize,
    pub text: String,
    /// It is long enough to be told instead of read.
    pub worth: bool,
}

/// The whole sections among the newest messages, oldest first, without those that say nothing.
pub(super) fn spoken(mark: &Mark) -> bool {
    !mark.event && !mark.hidden && !units::trim(mark.text).is_empty()
}

pub fn chunks(marks: &[Mark], sections: &[Section]) -> Vec<Chunk> {
    let mut count = 0;
    let recent = sections.iter().rposition(|section| {
        count += section.count;
        count > REACH
    });
    let recent = recent.map_or(0, |last| last + 1);
    let chunk = |(i, section): (usize, &Section)| {
        let read = |mark: &&Mark| spoken(mark);
        let said: Vec<_> = marks[section.from..section.to].iter().filter(read).map(|m| (m.mine, m.name, m.text)).collect();
        prompt(recent + i, &said)
    };
    sections[recent..].iter().enumerate().filter_map(chunk).collect()
}

pub(super) fn prompt(section: usize, said: &[(bool, &str, &str)]) -> Option<Chunk> {
    if said.is_empty() {
        return None;
    }
    let room = MESSAGE.min(ROOM / said.len());
    let lines = said.iter().map(|&(mine, name, text)| line(mine, short_name(name), &shortened(units::trim(text), room)));
    let text = lines.collect::<Vec<_>>().join("\n");
    let worth = said.len() >= FEWEST as usize || said.len() >= 2 && units::length(&text) >= 300;
    Some(Chunk { section, text, worth })
}

fn short_name(name: &str) -> &str {
    if units::length(name) > 48 { letters::first(name, 48) } else { name }
}

/// A text with its middle left out where it is longer than `most`: a correction is often at its end.
fn shortened(text: &str, most: usize) -> String {
    let ends = if units::length(text) > most { letters::ends(text, most) } else { None };
    ends.map_or_else(|| text.into(), |(first, last)| format!("{first} … {last}"))
}

patterns! {
    SMALL_TALK = r"(?i)^(?:hi|hey|hello|thanks|thank you|lol+|lmao|(?:ha){2,})[\s!.]*$";
    AGREED = r"(?i)^(?:ok(?:ay)?|got it|great|nice|cool|perfect|sounds good)[\s!.]*$";
    UPDATE = r"(?i)\b(?:actually|instead|correction|change of plan|cancelled|canceled|rescheduled)\b";
    CONDITION = r"(?i)\b(?:until|unless|only if)\s+";
    NO_ANSWER = r"(?i)^(?:as an ai\b|i (?:cannot|can't) (?:summarize|provide)|the conversation is in \w+[.]|(?:the )?(?:chat|conversation) (?:covers|discusses) various topics\b)";
    ASKER = r"(?i) ask(?:s|ed)?\b";
    DAY = r"^(?:today|tonight|tomorrow|yesterday|monday|tuesday|wednesday|thursday|friday|saturday|sunday)\b";
    INTRODUCED = r"(?i)^(?:(?:summary|tl;?dr)\s*:\s*|the latest (?:news|update) is that\s+)";
}

fn substantive(text: &str) -> bool {
    text.contains(letters::is_word) && !SMALL_TALK.is_in(text)
}

/// The first and last messages worth quoting for a section that no model has told of: what it began with, and the answer, the
/// correction or the condition it ended on. Never one that is hidden.
pub fn quotes(marks: &[Mark], section: &Section) -> (Option<usize>, Option<usize>) {
    let (mut any, mut first, mut last, mut agreed, mut answer) = (None, None::<usize>, None, None, None);
    let mut asked = false;
    for i in (section.from..section.to).filter(|&i| !marks[i].event && !marks[i].hidden) {
        any = any.or(Some(i));
        let text = units::trim(marks[i].text);
        if !substantive(text) {
            continue;
        }
        let Some(began) = first else {
            if !AGREED.is_in(text) {
                first = Some(i);
                asked = ends_asking(text);
            }
            continue;
        };
        if AGREED.is_in(text) {
            agreed = Some(i);
        } else if marks[i].text != marks[began].text || marks[i].who != marks[began].who {
            last = Some(i);
            // An answer stays over the pleasantries after it, and gives way to a correction or the next question.
            let asks = ends_asking(text);
            if asks || asked || text.contains(char::is_numeric) || UPDATE.is_in(text) || CONDITION.is_in(text) {
                answer = Some(i);
                asked = asks;
            }
        }
    }
    (first.or(any), answer.or(last).or(agreed))
}

/// What was said to a section's first message: something of some length by someone else, or else whatever there is.
pub fn reply(marks: &[Mark], section: &Section) -> Option<usize> {
    let opening = &marks[section.from];
    let mut other = None;
    for i in section.from + 1..section.to {
        let mark = &marks[i];
        let text = units::trim(mark.text);
        if mark.event || mark.hidden || text.is_empty() || mark.text == opening.text {
            continue;
        }
        if mark.who != opening.who && units::length(text) >= 12 {
            return Some(i);
        }
        if other.is_none_or(|had: usize| marks[had].who == opening.who && mark.who != opening.who) {
            other = Some(i);
        }
    }
    other
}

/// Words too common to say what a text is about.
const COMMON: &str = " the and for are but not you your all any can had her was one our out has his how its let who did yes yeah yep nope too use \
    that with have this will from they them been were what when where which just like about into than then there their some would could \
    should also very really much more most okay lol lmao haha omg got get gets going gonna want know think thing things still even well here \
    only over back time today now new say said says tell told make made see look way good great nice cool sure right thanks thank please hey \
    hello sorry maybe probably actually chat talk talking discussion discuss discussing topic conversation someone everyone asks asked \
    mentions mentioned shares shared replies replied agrees wants doesn don didn isn wasn can't don't it's i'm that's mine hers ";

fn is_common(word: &str) -> bool {
    COMMON.split(' ').any(|common| common == word)
}

/// The words of a text that say what it is about: small letters, three or more, and no plural's last one.
pub fn words(text: &str) -> Vec<String> {
    let text: String = text.chars().map(small).collect();
    let mut found = Vec::new();
    for word in text.split(|c| !(letters::is_word(c) || c == '\'')) {
        let word = word.strip_suffix("'s").unwrap_or(word);
        if units::length(word) < 3 || is_common(word) {
            continue;
        }
        let mut word = word.replace('\'', "");
        if units::length(&word) < 3 {
            continue;
        }
        if units::length(&word) > 3 && word.ends_with('s') && !word.ends_with("ss") {
            word.pop();
        }
        if !found.contains(&word) {
            found.push(word);
        }
    }
    found
}

/// The numbers, times and days in a text, each as it is compared: whole, so that 5:30 is not made of a 5 and a 30.
fn details(text: &str) -> Vec<String> {
    let text: Vec<char> = text.chars().map(small).collect();
    let is = |at: usize, of: &str| text.get(at).is_some_and(|&c| of.contains(c));
    let digit = |at: usize| text.get(at).is_some_and(|c| c.is_numeric());
    let word = |at: usize| text.get(at).is_some_and(|&c| c.is_ascii_alphanumeric() || c == '_');
    let (mut found, mut at) = (Vec::new(), 0);
    while at < text.len() {
        let from = at;
        if digit(at) {
            while digit(at) || is(at, ".:,/-") && digit(at + 1) {
                at += 1;
            }
            let number: String = text[from..at].iter().collect();
            // In the morning or the afternoon.
            let half = (at..text.len()).find(|&i| !text[i].is_whitespace()).filter(|&i| is(i, "ap"));
            let m = half.map(|i| if is(i + 1, ".") { i + 2 } else { i + 1 });
            match (half, m) {
                (Some(half), Some(m)) if is(m, "m") && !word(m + 1) => {
                    found.push(format!("{number}{}m", text[half]));
                    at = m + 1;
                }
                _ => found.push(number),
            }
            continue;
        }
        at += 1;
        if text[from].is_ascii_lowercase() && (from == 0 || !word(from - 1)) {
            let rest: String = text[from..].iter().take(10).collect();
            if let Some(day) = DAY.first(&rest) {
                found.push(rest[day].into());
            }
        }
    }
    found
}

/// What is shown of an answer about a section, or none where the messages themselves are the better: it makes up a number,
/// speaks for somebody, takes the asker for another, or leaves out the condition the section ended on.
pub fn check(answer: &str, text: &str) -> Option<String> {
    let mut said = units::trim(answer);
    if NO_ANSWER.is_in(said) || !said.contains(letters::is_word) {
        return None;
    }
    let quoted = said.find(": ").filter(|&at| at > 0 && units::length(&said[..at]) <= 48);
    if quoted.is_some_and(|at| text.split('\n').any(|line| line.starts_with(&said[..at + 2]))) {
        return None;
    }
    if units::length(said) > 150 {
        said = two_sentences(said);
    }
    let bodies = || text.split('\n').map(asked::body);
    let stated: HashSet<String> = bodies().flat_map(details).collect();
    if details(said).iter().any(|detail| !stated.contains(detail)) {
        return None;
    }
    let last = bodies().rev().find(|body| substantive(body) && !AGREED.is_in(body)).unwrap_or("");
    if let Some(condition) = CONDITION.first(last) {
        let terms = |text: &str| [words(text), details(text)].concat();
        let (clause, kept) = (terms(&last[condition.end..]), terms(said));
        if !clause.is_empty() && !clause.iter().any(|term| kept.contains(term)) {
            return None;
        }
    }
    let lower = |text: &str| text.chars().map(small).collect::<String>();
    let asker = ASKER.first(said).map(|asks| lower(&said[..asks.start])).filter(|who| !who.is_empty() && units::length(who) <= 48);
    if let (Some(asker), Some(question)) = (asker, open_question(text)) {
        let speaker = lower(question.split(": ").next().unwrap_or(""));
        if speaker != asker && !speaker.starts_with(&format!("{asker} ")) {
            return None;
        }
    }
    brief(said)
}

/// A small model goes on with lesser things after the second.
fn two_sentences(text: &str) -> &str {
    let mut left = 2;
    let end = text.char_indices().find(|&(at, c)| {
        let ends = matches!(c, '.' | '!' | '?' | '。' | '！' | '？') && text[at + c.len_utf8()..].chars().next().is_none_or(char::is_whitespace);
        left -= i32::from(ends);
        ends && left == 0
    });
    end.map_or(text, |(at, c)| &text[..at + c.len_utf8()])
}

/// An answer as it is shown: without what it was introduced or decorated with, and cut at a word.
pub(super) fn brief(said: &str) -> Option<String> {
    let said = &said[INTRODUCED.first(said).map_or(0, |found| found.end)..];
    let said = tidy(said.trim_matches(|c: char| matches!(c, '“' | '”' | '"' | '*' | '_') || c.is_whitespace()));
    let mut short = said.as_str();
    if units::length(short) > BRIEF {
        short = letters::first(short, BRIEF - 1);
        short = short.rfind(' ').map(|at| &short[..at]).filter(|cut| units::length(cut) > BRIEF / 2).unwrap_or(short);
    }
    let first = short.chars().next()?;
    // Georgian has capitals for whole words alone.
    let mut capital = first.to_uppercase().filter(|_| !('ა'..='ჿ').contains(&first));
    let capital = capital.next().filter(|_| capital.next().is_none()).unwrap_or(first);
    let more = if short.len() < said.len() { "…" } else { "" };
    Some(format!("{capital}{}{more}", &short[first.len_utf8()..]))
}
