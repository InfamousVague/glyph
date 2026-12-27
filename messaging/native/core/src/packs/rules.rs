//! What a pack does with texts: the tags it gives them and by which words, the sections it puts them in, the buttons it adds,
//! and what it does as they come. A rule may name only what the pack itself has.
use super::format::{Check, Kind, Words, at, said, upto};
use super::names::is_key;
use super::phrases::Phrase;
use super::program;
use super::program::Program;
use crate::json::{Json, Map};
use crate::text::units;
use std::collections::HashSet;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rules {
    pub tags: Vec<TagRule>,
    /// Tags worked out of the others, by name.
    pub compute: Vec<(String, Program)>,
    pub sections: Vec<Section>,
    pub actions: Vec<Action>,
    pub incoming: Vec<Incoming>,
    /// The tag whose words are shown under a message.
    pub card: Option<String>,
}

/// When something holds: every part of it that is given must.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct When {
    /// The senders, as [`sender`] has them.
    pub from: Vec<String>,
    pub tagged: Vec<String>,
    pub untagged: Vec<String>,
    /// A setting, and the value it must have where it is not enough that it is on.
    pub setting: Option<(String, Option<String>)>,
    /// The section a button is asked for in: one of the pack's, or `main`.
    pub section: Option<String>,
}

/// A tag, and what gives it to a text.
#[derive(Clone, Debug, PartialEq)]
pub struct TagRule {
    pub tag: String,
    /// Phrases of which `at_least` so many must be there. None where the rule doesn't count.
    pub any: Option<Vec<Phrase>>,
    pub at_least: i64,
    pub all: Vec<Phrase>,
    pub none: Vec<Phrase>,
    /// The setting whose words count as phrases too.
    pub words_from: Option<String>,
    pub when: Option<When>,
    pub detail: Option<Detail>,
}

/// What a tag says with it.
#[derive(Clone, Debug, PartialEq)]
pub enum Detail {
    Words(String),
    /// What stood in the text where the first phrase was found.
    Match,
    /// The same, where its first token was.
    Token,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub key: String,
    pub label: String,
    pub icon: String,
    /// A tab of its own, and not only a kind in the list's filter.
    pub is_tab: bool,
    pub leaves_main: bool,
    pub takes: When,
    pub row: Option<Row>,
}

/// How a conversation is drawn in a section, and which buttons it has there.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub value: Option<Template>,
    pub caption: Option<Template>,
    /// Words, on a colour.
    pub face: Option<(String, u32)>,
    pub end: Option<String>,
    pub word: Option<String>,
    pub tap: Option<String>,
}

/// A text with places for the words of tags.
#[derive(Clone, Debug, PartialEq)]
pub struct Template(pub Vec<Piece>);

#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text(String),
    Tag(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub id: String,
    pub label: String,
    pub icon: String,
    pub slots: Vec<String>,
    pub when: Option<When>,
    pub does: Verb,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Verb {
    Say(String),
    /// Copies a text, and says something then.
    Copy(Template, Option<String>),
    Write(String),
    MarkRead,
    /// Files the conversation in a section, or in `main`.
    Move(String),
    Link(String),
}

/// What is done to texts of a section as they come, once the person has switched it on.
#[derive(Clone, Debug, PartialEq)]
pub struct Incoming {
    pub section: String,
    pub marks_read: bool,
    pub mutes: bool,
    pub setting: String,
    pub when: Option<When>,
}

pub const ROW: &str = "row";
const HEADER: &str = "conversation.header";
const MESSAGE: &str = "conversation.message.menu";
const SLOTS: [&str; 4] = [ROW, "list.conversation.menu", HEADER, MESSAGE];
const VERBS: [(&str, &[&str], &[&str]); 6] = [
    ("say", &["text"], &["text"]),
    ("copy", &["text", "say"], &["text"]),
    ("write", &["text"], &["text"]),
    ("markread", &[], &[]),
    ("move", &["to"], &["to"]),
    ("link", &["url"], &["url"]),
];

/// A sender as it is compared: a number by its digits, however it is written.
pub fn sender(address: &str) -> String {
    let in_number = |c: char| c.is_ascii_digit() || matches!(c, ' ' | '+' | '(' | ')' | '.' | '-');
    if !address.is_empty() && address.chars().all(in_number) {
        address.chars().filter(char::is_ascii_digit).collect()
    } else {
        units::trim(address).chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect()
    }
}

impl Template {
    /// The pieces up to where it can't be read any further, and whether that is its end. Two braces are one.
    fn read(text: &str) -> (Self, bool) {
        let (mut pieces, mut plain, mut rest) = (Vec::new(), String::new(), text);
        let is_whole = loop {
            let Some(brace) = rest.find(['{', '}']) else {
                plain += rest;
                break true;
            };
            plain += &rest[..brace];
            let (c, after) = rest[brace..].split_at(1);
            if after.starts_with(c) {
                plain += c;
                rest = &after[1..];
                continue;
            }
            let tag = after.split_once('}').filter(|_| c == "{").and_then(|(inside, after)| Some((inside.strip_prefix("tag:")?, after)));
            let Some((tag, after)) = tag else { break false };
            pieces.extend([Piece::Text(std::mem::take(&mut plain)), Piece::Tag(tag.into())]);
            rest = after;
        };
        pieces.push(Piece::Text(plain));
        pieces.retain(|piece| *piece != Piece::Text(String::new()));
        (Self(pieces), is_whole)
    }
    fn tags(&self) -> impl Iterator<Item = &str> {
        self.0.iter().filter_map(|piece| if let Piece::Tag(tag) = piece { Some(tag.as_str()) } else { None })
    }
}

/// Where a condition stands, by which it is told what it may name.
#[derive(Clone, Copy, PartialEq)]
enum Where {
    /// In the tag rule of that place, which knows only the tags of those before it.
    Tag(usize),
    Button,
    Elsewhere,
}

/// What the rules have, read before any of them is checked, so that one that is broken doesn't make those that name it
/// broken too.
struct Reader<'c, 'a> {
    check: &'c mut Check<'a>,
    /// The tag of each rule.
    tag_of: Vec<Option<String>>,
    /// Those and the ones worked out.
    tags: HashSet<String>,
    /// The sections and what kind each says it is.
    sections: Vec<(String, Option<String>)>,
    /// The buttons, with what each does and where.
    actions: Vec<(String, Option<String>, Vec<String>)>,
    has_incoming: bool,
    has_link: bool,
    phrases: usize,
    /// How many of them have to be looked for in every text.
    costly: usize,
}

impl Rules {
    /// Reads the rules at `path`. `all`: a pack may have worked-out tags and a card.
    pub(super) fn read(check: &mut Check, it: &Map, path: &str, all: bool) -> Self {
        let mut names = vec!["tags", "sections", "actions", "incoming"];
        if all {
            names.extend(["compute", "card"]);
        }
        check.known(it, path, &names);
        let mut list = |key, most| check.list(it, key, path, false, (0, most)).unwrap_or_default();
        let [tags, sections, actions, incoming] = [list("tags", 32), list("sections", 4), list("actions", 12), list("incoming", 8)];
        let compute = it.get("compute").filter(|_| all);
        if tags.is_empty() && sections.is_empty() && compute.is_none() {
            check.error("empty_pack", path);
        }
        let text = |it: &Json, key: &str| it.get(key).and_then(said);
        let tag_of: Vec<_> = tags.iter().map(|it| text(it, "tag")).collect();
        let slots = |it: &Json| it.get("slots").and_then(Json::list).unwrap_or_default().iter().filter_map(said).collect();
        let mut read = Reader {
            tags: tag_of.iter().flatten().cloned().collect(),
            tag_of,
            sections: sections.iter().filter_map(|it| Some((text(it, "key")?, text(it, "kind")))).collect(),
            actions: actions.iter().filter_map(|it| Some((text(it, "id")?, text(it, "do"), slots(it)))).collect(),
            has_incoming: !incoming.is_empty(),
            has_link: actions.iter().any(|it| it.get_str("do") == Some("link")),
            phrases: 0,
            costly: 0,
            check,
        };
        let place = |key: &str, i: usize| format!("{path}.{key}[{i}]");
        let tags = tags.iter().enumerate().filter_map(|(i, it)| read.tag(it, &place("tags", i), i)).collect();
        if read.phrases > 200 {
            read.check.error("too_many_phrases", at(path, "tags"));
        }
        if read.costly > 8 {
            read.check.error("too_many_anchorless", at(path, "tags"));
        }
        let compute = compute.map(|it| read.compute(it, &at(path, "compute"))).unwrap_or_default();
        let card = if all { read.check.string(it, "card", path, false) } else { None };
        if card.as_ref().is_some_and(|card| !read.tags.contains(card)) {
            read.check.error("unknown_tag", at(path, "card"));
        }
        let mut names = HashSet::new();
        let sections = sections.iter().enumerate().filter_map(|(i, it)| read.section(it, &place("sections", i), &mut names)).collect();
        let (mut names, mut full) = (HashSet::new(), [0; SLOTS.len()]);
        let actions = actions.iter().enumerate().filter_map(|(i, it)| read.action(it, &place("actions", i), &mut names, &mut full)).collect();
        let incoming = incoming.iter().enumerate().filter_map(|(i, it)| read.incoming(it, &place("incoming", i))).collect();
        Self { tags, compute, sections, actions, incoming, card }
    }

    /// What they ask the person for. `all`: that it sees texts is said too.
    pub(super) fn uses(&self, all: bool) -> Vec<&'static str> {
        let does = |is: fn(&Verb) -> bool| self.actions.iter().any(|action| is(&action.does));
        let incoming = |is: fn(&Incoming) -> bool| self.incoming.iter().any(is);
        let is_so = [
            ("sms.read", all),
            ("ui.card", self.card.is_some()),
            ("sort", !self.sections.is_empty()),
            ("move", does(|it| matches!(it, Verb::Move(_)))),
            ("markread", does(|it| *it == Verb::MarkRead) || incoming(|it| it.marks_read)),
            ("mute", incoming(|it| it.mutes)),
            ("copy", does(|it| matches!(it, Verb::Copy(..)))),
            ("write", does(|it| matches!(it, Verb::Write(_)))),
            ("links", does(|it| matches!(it, Verb::Link(_)))),
        ];
        is_so.into_iter().filter(|(_, is_so)| *is_so).map(|(name, _)| name).collect()
    }

    /// The tags that something asks for.
    pub(super) fn tags_used(&self) -> HashSet<&str> {
        let reads = self.compute.iter().flat_map(|(_, program)| program.reads()).filter_map(|name| name.rsplit_once('.')).map(|(_, tag)| tag);
        let when = self.tags.iter().map(|it| it.when.as_ref()).chain(self.sections.iter().map(|it| Some(&it.takes)));
        let when = when.chain(self.actions.iter().map(|it| it.when.as_ref())).chain(self.incoming.iter().map(|it| it.when.as_ref()));
        let shown = self.sections.iter().filter_map(|it| it.row.as_ref()).flat_map(|row| [&row.value, &row.caption]).flatten();
        let copied = self.actions.iter().filter_map(|it| if let Verb::Copy(text, _) = &it.does { Some(text) } else { None });
        reads
            .chain(when.flatten().flat_map(|when| when.tagged.iter().chain(&when.untagged)).map(String::as_str))
            .chain(shown.chain(copied).flat_map(Template::tags))
            .chain(self.card.as_deref())
            .collect()
    }
}

impl Reader<'_, '_> {
    fn error(&mut self, code: &'static str, path: impl Into<String>) {
        self.check.error(code, path);
    }

    /// The phrases of a list. Each counts, whether it is one or not.
    fn phrases(&mut self, it: &Map, key: &str, path: &str, many: (usize, usize)) -> Vec<Phrase> {
        let all = self.check.list(it, key, path, false, many).unwrap_or_default();
        self.phrases += all.len();
        let mut phrases = Vec::new();
        for (i, one) in all.iter().enumerate() {
            let path = format!("{path}.{key}[{i}]");
            match said(one).map(|text| Phrase::read(&text)) {
                None => self.check.wrong(one, "wrong_type", path),
                Some(Err(code)) => self.error(code, path),
                Some(Ok(phrase)) => {
                    self.costly += usize::from(phrase.is_costly());
                    phrases.push(phrase);
                }
            }
        }
        phrases
    }

    fn tag(&mut self, it: &Json, path: &str, i: usize) -> Option<TagRule> {
        let it = self.check.object(it, path)?;
        self.check.known(it, path, &["tag", "any", "atLeast", "all", "none", "wordsFrom", "when", "detail"]);
        let tag = self.check.string(it, "tag", path, true);
        if tag.as_ref().is_some_and(|tag| !is_key(tag, 16)) {
            self.error("bad_key", at(path, "tag"));
        }
        let any = self.phrases(it, "any", path, (0, 30));
        let all = self.phrases(it, "all", path, (1, 8));
        let none = self.phrases(it, "none", path, (1, 20));
        let words_from = self.check.string(it, "wordsFrom", path, false);
        if words_from.as_ref().is_some_and(|key| self.check.kind_of(key) != Some(&Kind::Words)) {
            self.error("unknown_setting", at(path, "wordsFrom"));
        }
        let given = it.get("any").and_then(Json::list).unwrap_or_default().len();
        let mut at_least = 1;
        if let Some(least) = it.get("atLeast") {
            let path = at(path, "atLeast");
            match least.int() {
                None => self.check.wrong(least, "wrong_type", path),
                Some(..1) => self.error("too_few", path),
                Some(6..) => self.error("too_many", path),
                Some(least) if words_from.is_none() && least > given as i64 => self.error("too_many", path),
                Some(least) => at_least = least,
            }
        }
        let when = it.get("when").and_then(|when| self.when(when, &at(path, "when"), Where::Tag(i)));
        let detail = it.get("detail").and_then(|detail| self.detail(detail, &at(path, "detail")));
        let is_given = given > 0
            || it.get("all").is_some()
            || words_from.is_some()
            || when.as_ref().is_some_and(|when| !(when.from.is_empty() && when.tagged.is_empty()));
        if !is_given {
            self.error("tag_rule_no_trigger", path);
        }
        Some(TagRule { tag: tag?, any: it.get("any").map(|_| any), at_least, all, none, words_from, when, detail })
    }

    fn detail(&mut self, it: &Json, path: &str) -> Option<Detail> {
        if let Some(text) = said(it) {
            self.check.words(&text, path, upto(200));
            return Some(Detail::Words(text));
        }
        let Some(it) = it.map() else {
            if !it.is_null() {
                self.check.wrong(it, "wrong_type", path);
            }
            return None;
        };
        self.check.known(it, path, &["from"]);
        match self.check.string(it, "from", path, true)?.as_str() {
            "token" => Some(Detail::Token),
            "match" => Some(Detail::Match),
            _ => {
                self.error("wrong_type", at(path, "from"));
                None
            }
        }
    }

    fn compute(&mut self, it: &Json, path: &str) -> Vec<(String, Program)> {
        let Some(it) = self.check.object(it, path) else { return Vec::new() };
        if !(1..=8).contains(&it.0.len()) {
            self.error("bad_program", path);
        }
        // They read what phrases gave and not each other, so that their order says nothing.
        let known = self.tags.clone();
        let kind = |name: &str| match name.split_once('.') {
            None => (name == "text").then_some(program::Kind::Text),
            Some(("tag", tag)) => known.contains(tag).then_some(program::Kind::Text),
            Some(("has", tag)) => known.contains(tag).then_some(program::Kind::Flag),
            _ => None,
        };
        let mut all = Vec::new();
        for (name, code) in it.0.iter().take(8) {
            if !is_key(name, 16) || !self.tags.insert(name.clone()) {
                self.error("bad_key", at(path, name));
            } else if let Some(program) = Program::read(code, kind) {
                all.push((name.clone(), program));
            } else {
                self.error("bad_program", at(path, name));
            }
        }
        all
    }

    fn when(&mut self, it: &Json, path: &str, place: Where) -> Option<When> {
        let it = self.check.object(it, path)?;
        self.check.known(it, path, &["from", "tagged", "untagged", "setting", "section"]);
        let mut from = Vec::new();
        if let Some(all) = self.check.list(it, "from", path, false, (1, 50)) {
            let path = at(path, "from");
            // Whoever reviews a pack can't judge numbers, and a page could tell by its button who wrote.
            if self.has_incoming {
                self.error("from_with_incoming", &path);
            }
            if self.has_link {
                self.error("bad_link_when", &path);
            }
            for (i, one) in self.check.strings(all, &path, false).iter().enumerate() {
                self.check.words(one, &format!("{path}[{i}]"), Words { least: 3, ..upto(64) });
                let one = sender(one);
                if !from.contains(&one) {
                    from.push(one);
                }
            }
        }
        let [tagged, untagged] = ["tagged", "untagged"].map(|key| self.tags_of(it, key, path, place));
        let setting = it.get("setting").and_then(|setting| self.setting(setting, &at(path, "setting")));
        let mut section = None;
        if it.get("section").is_some() && place != Where::Button {
            self.error("section_condition", at(path, "section"));
        } else if it.get("section").is_some() {
            section = self.check.string(it, "section", path, false);
            if section.as_ref().is_some_and(|key| key != "main" && self.section_kind(key).is_none()) {
                self.error("unknown_section", at(path, "section"));
            }
        }
        Some(When { from, tagged, untagged, setting, section })
    }

    fn tags_of(&mut self, it: &Map, key: &str, path: &str, place: Where) -> Vec<String> {
        let all = self.check.list(it, key, path, false, (1, 8)).unwrap_or_default();
        let tags = self.check.strings(all, &at(path, key), true);
        for (i, tag) in tags.iter().enumerate() {
            let is_known = match place {
                Where::Tag(rule) => self.tag_of[..rule].iter().any(|one| one.as_ref() == Some(tag)),
                _ => self.tags.contains(tag),
            };
            if !is_known {
                self.error("unknown_tag", format!("{path}.{key}[{i}]"));
            }
        }
        tags
    }

    /// A switch, or a setting and the value it must have.
    fn setting(&mut self, it: &Json, path: &str) -> Option<(String, Option<String>)> {
        if let Some(key) = said(it) {
            if !matches!(self.check.kind_of(&key), Some(Kind::Toggle(_))) {
                self.error("unknown_setting", path);
            }
            return Some((key, None));
        }
        let Some(it) = it.map() else {
            self.check.wrong(it, "wrong_type", path);
            return None;
        };
        self.check.known(it, path, &["key", "is"]);
        let [key, value] = ["key", "is"].map(|name| self.check.string(it, name, path, true));
        let kind = self.check.kind_of(key.as_ref()?).cloned();
        let is_one = |value: &String| match &kind {
            Some(Kind::Toggle(_)) => value == "on" || value == "off",
            Some(Kind::Choice(values, _)) => values.contains(value),
            _ => false,
        };
        if !matches!(kind, Some(Kind::Toggle(_) | Kind::Choice(..))) {
            self.error("unknown_setting", at(path, "key"));
        } else if value.as_ref().is_some_and(|value| !is_one(value)) {
            self.error("unknown_setting", at(path, "is"));
        }
        Some((key?, value))
    }

    /// What kind a section says it is; none where there is no such section.
    fn section_kind(&self, key: &str) -> Option<&Option<String>> {
        self.sections.iter().find(|(own, _)| own == key).map(|(_, kind)| kind)
    }

    /// A key that no other of its kind may have.
    fn key(&mut self, key: Option<&String>, path: String, is: impl Fn(&str) -> bool, names: &mut HashSet<String>) {
        let Some(key) = key else { return };
        if !is(key) {
            self.error("bad_key", path);
        } else if !names.insert(key.clone()) {
            self.error("duplicate", path);
        }
    }

    fn icon(&mut self, it: &Map, path: &str) -> Option<String> {
        let icon = self.check.string(it, "icon", path, true)?;
        self.check.icon(&icon, &at(path, "icon"));
        Some(icon)
    }

    fn section(&mut self, it: &Json, path: &str, names: &mut HashSet<String>) -> Option<Section> {
        let it = self.check.object(it, path)?;
        self.check.known(it, path, &["key", "label", "icon", "kind", "leavesMain", "takes", "row"]);
        let key = self.check.string(it, "key", path, true);
        let is = |key: &str| (1..=12).contains(&key.len()) && key.bytes().all(|c| c.is_ascii_lowercase());
        self.key(key.as_ref(), at(path, "key"), is, names);
        let label = self.check.text(it, "label", path, true, upto(24));
        label.iter().for_each(|label| self.check.name(label, &at(path, "label")));
        let icon = self.icon(it, path);
        let kind = self.check.string(it, "kind", path, true);
        if kind.as_ref().is_some_and(|kind| kind != "tab" && kind != "filter") {
            self.error("bad_verb", at(path, "kind"));
        }
        let is_filter = kind.as_deref() == Some("filter");
        let leaves_main = self.check.boolean(it, "leavesMain", path, false);
        if leaves_main.is_some() && is_filter {
            self.error("leaves_main_on_filter", at(path, "leavesMain"));
        }
        let mut takes = None;
        if let Some(when) = it.get("takes") {
            takes = self.when(when, &at(path, "takes"), Where::Elsewhere);
            if takes.as_ref().is_some_and(|takes| takes.tagged.is_empty() && takes.from.is_empty()) {
                self.error("takes_nothing", at(path, "takes"));
            }
        } else {
            self.error("missing", at(path, "takes"));
        }
        let row = it.get("row").and_then(|row| self.row(row, &at(path, "row")));
        kind?;
        let leaves_main = leaves_main.unwrap_or(true);
        Some(Section { key: key?, label: label?, icon: icon?, is_tab: !is_filter, leaves_main, takes: takes?, row })
    }

    fn row(&mut self, it: &Json, path: &str) -> Option<Row> {
        let it = self.check.object(it, path)?;
        self.check.known(it, path, &["value", "caption", "face", "end", "word", "tap"]);
        let value = self.template(it, "value", path, 24);
        let caption = self.template(it, "caption", path, 60);
        let face = it.get("face").and_then(|face| self.face(face, &at(path, "face")));
        let [end, word, tap] = ["end", "word", "tap"].map(|key| {
            let id = self.check.string(it, key, path, false)?;
            let code = match self.actions.iter().find(|(own, ..)| *own == id) {
                Some((_, does, slots)) if slots.iter().any(|slot| slot == ROW) => {
                    let does = does.as_deref();
                    // What looks like a conversation never opens a page or changes anything.
                    (does == Some("write") || key == "tap" && does != Some("copy")).then_some("verb_not_here")
                }
                _ => Some("unknown_action"),
            };
            code.into_iter().for_each(|code| self.check.error(code, at(path, key)));
            Some(id)
        });
        Some(Row { value, caption, face, end, word, tap })
    }

    fn face(&mut self, it: &Json, path: &str) -> Option<(String, u32)> {
        let it = self.check.object(it, path)?;
        self.check.known(it, path, &["name", "color"]);
        let name = self.check.text(it, "name", path, true, Words { as_is: true, ..upto(24) });
        let colour = self.check.string(it, "color", path, true)?;
        let digits = colour.strip_prefix('#').filter(|digits| digits.len() == 6 && digits.bytes().all(|c| c.is_ascii_hexdigit()));
        let Some(colour) = digits.and_then(|digits| u32::from_str_radix(digits, 16).ok()) else {
            self.error("bad_color", at(path, "color"));
            return None;
        };
        Some((name?, colour))
    }

    fn template(&mut self, it: &Map, key: &str, path: &str, most: usize) -> Option<Template> {
        let text = self.check.text(it, key, path, false, Words { holes: true, ..upto(most) })?;
        let (template, is_whole) = Template::read(&text);
        for _ in template.tags().filter(|tag| !self.tags.contains(*tag)) {
            self.check.error("unknown_tag", at(path, key));
        }
        if !is_whole {
            self.error("bad_template", at(path, key));
        }
        Some(template)
    }

    /// A button. `full` counts how many each place has.
    fn action(&mut self, it: &Json, path: &str, names: &mut HashSet<String>, full: &mut [usize; SLOTS.len()]) -> Option<Action> {
        let it = self.check.object(it, path)?;
        self.check.known(it, path, &["id", "label", "icon", "slots", "when", "do", "text", "say", "to", "url"]);
        let id = self.check.string(it, "id", path, true);
        self.key(id.as_ref(), at(path, "id"), |id| is_key(id, 24), names);
        let label = self.check.text(it, "label", path, true, Words { as_is: true, ..upto(32) });
        let icon = self.icon(it, path);
        let slots = self.check.list(it, "slots", path, true, (1, 4)).unwrap_or_default();
        let slots = self.check.strings(slots, &at(path, "slots"), true);
        let slot = |j: usize| format!("{path}.slots[{j}]");
        for (j, _) in slots.iter().enumerate().filter(|(_, name)| !SLOTS.contains(&name.as_str())) {
            self.error("bad_slot", slot(j));
        }
        let verb = self.check.string(it, "do", path, true);
        let known = verb.as_ref().and_then(|verb| VERBS.iter().find(|(name, ..)| name == verb));
        if verb.is_some() && known.is_none() {
            self.error("bad_verb", at(path, "do"));
        }
        let when = it.get("when").and_then(|when| self.when(when, &at(path, "when"), Where::Button));
        let mut does = None;
        if let Some((name, fields, needs)) = known {
            for field in ["text", "say", "to", "url"] {
                if it.get(field).is_some() && !fields.contains(&field) {
                    self.error("verb_fields", at(path, field));
                }
            }
            for field in needs.iter().filter(|field| it.get(field).is_none()) {
                self.error("verb_fields", at(path, field));
            }
            does = Some(self.verb(it, name, path));
            for (j, place) in slots.iter().enumerate() {
                let is_wrong = match *name {
                    "write" => place != HEADER && place != MESSAGE,
                    "move" => place == MESSAGE,
                    _ => false,
                };
                if is_wrong {
                    self.error("verb_not_here", slot(j));
                }
            }
        }
        for (j, place) in slots.iter().enumerate() {
            let Some(place) = SLOTS.iter().position(|one| one == place).filter(|place| SLOTS[*place] != ROW) else { continue };
            full[place] += 1;
            match SLOTS[place] {
                HEADER if full[place] > 1 => self.error("header_full", slot(j)),
                HEADER => {}
                _ if full[place] > 3 => self.error("slot_full", slot(j)),
                _ => {}
            }
        }
        Some(Action { id: id?, label: label?, icon: icon?, slots, when, does: does? })
    }

    /// What it does. A pack that doesn't say it all is no pack, but asks for the permission of it.
    fn verb(&mut self, it: &Map, verb: &str, path: &str) -> Verb {
        let as_is = |most| Words { as_is: true, ..upto(most) };
        match verb {
            "say" => Verb::Say(self.check.text(it, "text", path, false, as_is(80)).unwrap_or_default()),
            "copy" => {
                let text = self.template(it, "text", path, 200).unwrap_or(Template(Vec::new()));
                Verb::Copy(text, self.check.text(it, "say", path, false, as_is(80)))
            }
            "write" => Verb::Write(self.check.text(it, "text", path, false, as_is(300)).unwrap_or_default()),
            "markread" => Verb::MarkRead,
            "move" => {
                let to = self.check.string(it, "to", path, false).unwrap_or_else(|| "main".into());
                match self.section_kind(&to) {
                    _ if to == "main" => {}
                    None => self.error("unknown_section", at(path, "to")),
                    Some(kind) if kind.as_deref() == Some("filter") => self.error("verb_not_here", at(path, "to")),
                    _ => {}
                }
                Verb::Move(to)
            }
            _ => {
                let url = self.check.string(it, "url", path, false);
                if url.is_some() && self.check.links.first() != url.as_ref() {
                    self.error("link_not_declared", at(path, "url"));
                }
                Verb::Link(url.unwrap_or_default())
            }
        }
    }

    fn incoming(&mut self, it: &Json, path: &str) -> Option<Incoming> {
        let it = self.check.object(it, path)?;
        self.check.known(it, path, &["in", "do", "setting", "when"]);
        let section = self.check.string(it, "in", path, true);
        if section.as_ref().is_some_and(|key| self.section_kind(key).is_none()) {
            self.error("unknown_section", at(path, "in"));
        }
        let verbs = self.check.list(it, "do", path, true, (1, 2)).unwrap_or_default();
        let verbs = self.check.strings(verbs, &at(path, "do"), true);
        for (j, _) in verbs.iter().enumerate().filter(|(_, verb)| *verb != "markread" && *verb != "mute") {
            self.error("bad_verb", format!("{path}.do[{j}]"));
        }
        let setting = self.check.string(it, "setting", path, true);
        if let Some(key) = &setting {
            match self.check.kind_of(key) {
                None => self.error("unknown_setting", at(path, "setting")),
                // Nothing is marked read or silenced until the person says so.
                Some(Kind::Toggle(false)) => {}
                Some(_) => self.error("incoming_needs_toggle", at(path, "setting")),
            }
        }
        let when = it.get("when").and_then(|when| self.when(when, &at(path, "when"), Where::Elsewhere));
        let does = |name: &str| verbs.iter().any(|verb| verb == name);
        Some(Incoming { marks_read: does("markread"), mutes: does("mute"), section: section?, setting: setting?, when })
    }
}

impl Action {
    pub fn is_link(&self) -> bool {
        matches!(self.does, Verb::Link(_))
    }
}
