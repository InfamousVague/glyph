//! What a pack does with a text: the tags it gives it, the section it takes it into, how it draws it there, the buttons it
//! has for it, and what it does as it comes. All of it is worked out of what the pack says, and none of it is code of the
//! pack's own.
use super::format::{Kind, Pack};
use super::names::{section_of, tag_of};
use super::phrases::{Phrase, Text};
use super::program::Value;
use super::rules::{Action, Detail, Piece, Row, Section, Template, Verb, When, sender};
use super::words::{is_plain, may_hold_code};
use crate::strangers::sign_in_code;
use crate::text::units;

/// The longest a tag's words may be.
const DETAIL: usize = 200;

/// What is known of a text, or of the last one of a conversation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    /// The conversation. One of another app, a space or a circle is below 0.
    pub thread: i64,
    pub senders: Vec<String>,
    pub text: String,
    /// Whether one of the senders is in the contacts, as far as that can be told.
    pub is_contact: bool,
    pub knows_contacts: bool,
    /// Whether the person wrote it; none where that isn't known.
    pub is_own: Option<bool>,
    pub is_group: bool,
    pub is_encrypted: bool,
    /// The app it came by; none for texts.
    pub network: Option<String>,
    /// Whether a text with a sign-in code waits unread before it.
    pub has_code_waiting: bool,
}

impl Facts {
    /// Whether packs are shown it at all: a text from one number that isn't in the contacts, and nothing else. Without
    /// contacts to look in, nobody can be told to be a stranger.
    pub fn is_for_packs(&self) -> bool {
        !self.is_contact
            && self.knows_contacts
            && self.is_own == Some(false)
            && !self.is_group
            && !self.is_encrypted
            && self.thread >= 0
            && self.network.as_deref().is_none_or(|network| network == "sms")
            && matches!(&self.senders[..], [one] if !one.starts_with('@'))
    }
    /// Whether a pack may put it anywhere, mark it read or keep it quiet: never a text that may hold a sign-in code, nor
    /// one after such a text.
    pub fn may_be_moved(&self) -> bool {
        self.is_for_packs() && !self.has_code_waiting && sign_in_code(&self.text).is_none() && !may_hold_code(&self.text)
    }
}

/// What the person chose in a pack's settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chosen {
    values: Vec<(String, String)>,
    /// Their own words, by the setting they are for.
    words: Vec<(String, Vec<Phrase>)>,
}

impl Chosen {
    /// Of `value`, which gives what is kept for a setting. Nothing was chosen where that is empty.
    pub fn of(pack: &Pack, value: impl Fn(&str) -> Option<String>) -> Self {
        let mut chosen = Self::default();
        for setting in &pack.settings {
            let Some((key, value)) = setting.key.as_ref().and_then(|key| Some((key.clone(), value(key).filter(|value| !value.is_empty())?))) else {
                continue;
            };
            if setting.kind == Kind::Words {
                chosen.words.push((key, phrases(&value)));
            } else {
                chosen.values.push((key, value));
            }
        }
        chosen
    }
    fn value(&self, key: &str) -> Option<&str> {
        self.values.iter().find(|(own, _)| own == key).map(|(_, value)| value.as_str())
    }
    fn is_on(&self, key: &str, from_the_start: bool) -> bool {
        self.value(key).map_or(from_the_start, |value| value == "on")
    }
    /// Whether a setting has that value; whether it is on, where none is asked for.
    fn has(&self, pack: &Pack, key: &str, value: Option<&str>) -> bool {
        match pack.setting(key).map(|setting| &setting.kind) {
            Some(Kind::Toggle(first)) => self.is_on(key, *first) == (value.unwrap_or("on") == "on"),
            Some(Kind::Choice(_, first)) => Some(self.value(key).unwrap_or(first)) == value,
            _ => false,
        }
    }
}

/// The words a person typed, one to a line or with commas between them. What can't be looked for is left out.
fn phrases(typed: &str) -> Vec<Phrase> {
    let words = typed.split(['\n', ',']).map(units::trim).filter(|words| !words.is_empty());
    words.take(50).filter_map(|words| Phrase::typed(units::trim(units::cut(words, 60))).ok()).collect()
}

/// The tags a pack gave a text, by the names it has for them, and what each says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tags(pub Vec<(String, Option<String>)>);

impl Tags {
    fn has(&self, tag: &str) -> bool {
        self.0.iter().any(|(own, _)| own == tag)
    }
    fn detail(&self, tag: &str) -> Option<&str> {
        self.0.iter().find(|(own, _)| own == tag)?.1.as_deref()
    }
    /// Gives one. Given twice, it keeps the first thing it said.
    fn put(&mut self, tag: &str, detail: Option<String>) {
        match self.0.iter_mut().find(|(own, _)| own == tag) {
            Some((_, had)) if had.is_none() => *had = detail,
            Some(_) => {}
            None => self.0.push((tag.into(), detail)),
        }
    }
    /// As the app knows them, beside those of others.
    pub fn listed(&self, pack: &Pack) -> Vec<(String, Option<String>)> {
        self.0.iter().map(|(tag, detail)| (tag_of(&pack.id, tag), detail.clone())).collect()
    }
}

/// The tags of a text. The rules go one after another, and each knows what those before it gave.
pub fn tags(pack: &Pack, facts: &Facts, chosen: &Chosen) -> Tags {
    let mut tags = Tags::default();
    let Some(rules) = pack.rules().filter(|_| facts.is_for_packs()) else { return tags };
    let text = Text::of(&facts.text);
    let is_in = |phrase: &&Phrase| phrase.find(&text).is_some();
    for rule in &rules.tags {
        let typed = rule.words_from.as_ref().and_then(|key| chosen.words.iter().find(|(own, _)| own == key));
        let any = || rule.any.iter().flatten().chain(typed.iter().flat_map(|(_, words)| words));
        let at_least = if rule.any.is_some() || rule.words_from.is_some() { rule.at_least as usize } else { 0 };
        let is_given = holds(pack, rule.when.as_ref(), facts, &tags, chosen, None)
            && any().filter(is_in).take(at_least).count() == at_least
            && rule.all.iter().all(|phrase| is_in(&phrase))
            && !rule.none.iter().any(|phrase| is_in(&phrase));
        if !is_given {
            continue;
        }
        let detail = match &rule.detail {
            None => None,
            Some(Detail::Words(words)) => Some(words.clone()),
            Some(Detail::Match) => any().find_map(|phrase| phrase.find(&text)).map(|found| found.whole),
            Some(Detail::Token) => any().filter(|one| one.has_token()).find_map(|phrase| phrase.find(&text)?.token),
        };
        tags.put(&rule.tag, detail.as_deref().and_then(tidy));
    }
    if !rules.compute.is_empty() && facts.may_be_moved() {
        let given = tags.clone();
        let of = |name: &str| match name.split_once('.') {
            Some(("tag", tag)) => Some(Value::Text(given.detail(tag).unwrap_or_default().into())),
            Some((_, tag)) => Some(Value::Flag(given.has(tag))),
            None => Some(Value::Text(text.whole())),
        };
        for (tag, program) in &rules.compute {
            match program.run(of) {
                Some(Value::Flag(true)) => tags.put(tag, None),
                Some(Value::Flag(false)) | None => {}
                Some(value) => {
                    let detail = tidy(&value.said()).filter(|detail| is_plain(detail, false));
                    detail.into_iter().for_each(|detail| tags.put(tag, Some(detail)));
                }
            }
        }
    }
    tags
}

fn tidy(detail: &str) -> Option<String> {
    let detail = units::cut(units::trim(detail), DETAIL);
    (!detail.is_empty()).then(|| detail.into())
}

/// The section of the list something is in: the id of one, or nothing for the list of all. None for what is in no list.
pub type Place<'a> = Option<&'a str>;

pub(super) fn holds(pack: &Pack, when: Option<&When>, facts: &Facts, tags: &Tags, chosen: &Chosen, place: Place) -> bool {
    let Some(when) = when else { return true };
    let is_from = |address: &String| {
        let address = sender(address);
        !address.is_empty() && when.from.contains(&address)
    };
    let is_there = |key: &String| place.is_some_and(|place| if key == "main" { place.is_empty() } else { place == section_of(&pack.id, key) });
    (when.from.is_empty() || facts.senders.iter().any(is_from))
        && when.tagged.iter().all(|tag| tags.has(tag))
        && !when.untagged.iter().any(|tag| tags.has(tag))
        && when.setting.as_ref().is_none_or(|(key, value)| chosen.has(pack, key, value.as_deref()))
        && when.section.as_ref().is_none_or(is_there)
}

/// The first of a pack's sections that takes a text.
pub fn section<'a>(pack: &'a Pack, facts: &Facts, tags: &Tags, chosen: &Chosen) -> Option<&'a Section> {
    let sections = &pack.rules().filter(|_| facts.may_be_moved())?.sections;
    sections.iter().find(|section| holds(pack, Some(&section.takes), facts, tags, chosen, None))
}

/// A button, with what it would copy.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub action: String,
    pub copies: Option<String>,
}

/// How a conversation is drawn in a section.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub value: Option<String>,
    pub caption: Option<String>,
    pub face: Option<(String, u32)>,
    pub end: Option<Offer>,
    pub word: Option<Offer>,
    pub tap: Option<Offer>,
}

/// How a pack draws a text in its section of that key; none where it leaves that to the app.
pub fn look(pack: &Pack, key: &str, facts: &Facts, tags: &Tags, chosen: &Chosen) -> Option<Look> {
    let rules = pack.rules().filter(|_| facts.may_be_moved())?;
    let Row { value, caption, face, end, word, tap } = rules.sections.iter().find(|section| section.key == key)?.row.as_ref()?;
    let place = section_of(&pack.id, key);
    let shown = |template: &Option<Template>, most: usize| {
        let text = template.as_ref()?.fill(tags)?;
        let is_long = units::length(&text) > most;
        Some(if is_long { format!("{}…", units::cut(&text, most - 1)) } else { text })
    };
    let button = |id: &Option<String>| {
        let action = rules.actions.iter().find(|action| Some(&action.id) == id.as_ref())?;
        offer(pack, action, facts, tags, chosen, Some(&place))
    };
    let look =
        Look { value: shown(value, 24), caption: shown(caption, 60), face: face.clone(), end: button(end), word: button(word), tap: button(tap) };
    (look != Look::default()).then_some(look)
}

impl Template {
    /// With the words of the tags in it; none where one of them has none.
    fn fill(&self, tags: &Tags) -> Option<String> {
        let piece = |piece: &Piece| match piece {
            Piece::Text(text) => Some(text.clone()),
            Piece::Tag(tag) => tags.detail(tag).map(Into::into),
        };
        self.0.iter().map(piece).collect()
    }
}

/// What a pack shows under a text.
pub fn card<'a>(pack: &Pack, facts: &Facts, tags: &'a Tags) -> Option<&'a str> {
    let tag = pack.rules().filter(|_| facts.may_be_moved())?.card.as_ref()?;
    tags.detail(tag).filter(|text| !text.is_empty() && is_plain(text, false))
}

/// The buttons a pack has for a text in one of the app's menus.
pub fn buttons(pack: &Pack, slot: &str, facts: &Facts, tags: &Tags, chosen: &Chosen, place: Place) -> Vec<Offer> {
    let actions = pack.rules().filter(|_| facts.is_for_packs()).map_or(&[][..], |rules| &rules.actions);
    let actions = actions.iter().filter(|action| action.slots.iter().any(|own| own == slot));
    actions.filter_map(|action| offer(pack, action, facts, tags, chosen, place)).collect()
}

fn offer(pack: &Pack, action: &Action, facts: &Facts, tags: &Tags, chosen: &Chosen, place: Place) -> Option<Offer> {
    let copies = match &action.does {
        _ if !holds(pack, action.when.as_ref(), facts, tags, chosen, place) => return None,
        Verb::Copy(text, _) => Some(units::cut(&text.fill(tags)?, DETAIL).into()),
        _ => None,
    };
    Some(Offer { action: action.id.clone(), copies })
}

/// What the app does as a button is pressed.
#[derive(Clone, Debug, PartialEq)]
pub enum Press {
    Say(String),
    /// Copies the first, and says the second or what the app says then.
    Copy(String, Option<String>),
    /// Puts it into what the person is writing.
    Write(String),
    MarkRead,
    /// Files the conversation in the section of that id; in the list of all, where it is empty.
    Move(String),
    Open(String),
}

/// How often a pack has spoken and copied lately.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lately {
    pub(super) said: Option<i64>,
    pub(super) copied: Vec<i64>,
}

impl Lately {
    pub(super) fn allow(&mut self, now: i64, copy: bool) -> bool {
        if copy {
            self.copied.retain(|copied| now - copied < crate::time::MINUTE);
            if self.copied.len() >= 10 {
                return false;
            }
            self.copied.push(now);
        } else {
            if self.said.is_some_and(|said| now - said < 1500) {
                return false;
            }
            self.said = Some(now);
        }
        true
    }
}

/// Presses a button. None where the pack may not do it to that text, or does it too often.
pub fn press(pack: &Pack, offer: &Offer, facts: &Facts, lately: &mut Lately, now: i64) -> Option<Press> {
    let action = button(pack, offer, facts)?;
    match &action {
        Press::Say(_) if !lately.allow(now, false) => None,
        Press::Copy(..) if !lately.allow(now, true) => None,
        _ => Some(action),
    }
}

/// The action for this text. The host accounts for it beside the same tool's presses.
pub(super) fn button(pack: &Pack, offer: &Offer, facts: &Facts) -> Option<Press> {
    let action = pack.rules().filter(|_| facts.is_for_packs())?.actions.iter().find(|action| action.id == offer.action)?;
    Some(match &action.does {
        Verb::Say(text) => Press::Say(text.clone()),
        Verb::Copy(_, say) => Press::Copy(offer.copies.clone()?, say.clone()),
        Verb::Write(text) => Press::Write(text.clone()),
        Verb::Link(url) => Press::Open(url.clone()),
        Verb::MarkRead | Verb::Move(_) if !facts.may_be_moved() => return None,
        Verb::MarkRead => Press::MarkRead,
        Verb::Move(to) => Press::Move(if to == "main" { String::new() } else { section_of(&pack.id, to) }),
    })
}

/// What a pack does with a text that has just come into the section of that id.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Coming {
    pub marks_read: bool,
    pub mutes: bool,
}

pub fn coming(pack: &Pack, facts: &Facts, tags: &Tags, section: &str, chosen: &Chosen) -> Coming {
    let mut all = Coming::default();
    for one in pack.rules().filter(|_| facts.may_be_moved()).map_or(&[][..], |rules| &rules.incoming) {
        // Off until the person switches it on.
        let is_on = section == section_of(&pack.id, &one.section) && chosen.is_on(&one.setting, false);
        if is_on && holds(pack, one.when.as_ref(), facts, tags, chosen, None) {
            all = Coming { marks_read: all.marks_read || one.marks_read, mutes: all.mutes || one.mutes };
        }
    }
    all
}

/// How much a pack slows the app down, in microseconds. One that does it again and again is paused.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Strain {
    /// When the second began that is being counted, how much was spent in it and on how many texts.
    pub(super) second: Option<i64>,
    pub(super) spent: i64,
    pub(super) texts: i64,
    pub(super) is_struck: bool,
    pub(super) strikes: Vec<i64>,
}

const SECOND: i64 = 1_000_000;

impl Strain {
    /// A text took `took` from `at` on. Whether it is to be done again, to tell a slow pack from a slow moment.
    pub fn took(&mut self, at: i64, took: i64) -> bool {
        self.took_many(at, took, 1)
    }
    pub fn took_many(&mut self, at: i64, took: i64, count: i64) -> bool {
        if self.second.is_none_or(|second| at - second >= SECOND) {
            *self = Self { second: Some(at), strikes: std::mem::take(&mut self.strikes), ..Self::default() };
        }
        self.spent += took;
        self.texts += count;
        // Many texts that took little each are the app's doing, up to half a second of them.
        let is_much = self.spent > SECOND / 10 && (self.spent >= self.texts * 1000 || self.spent > SECOND / 2);
        if is_much && !self.is_struck {
            self.is_struck = true;
            self.strike(at);
        }
        Self::is_slow(took / count) && !self.is_too_much()
    }
    /// The same text again, from `again` on.
    pub fn took_again(&mut self, at: i64, again: i64, took: i64) {
        self.took_many_again(at, again, took, 1);
    }
    pub fn took_many_again(&mut self, at: i64, again: i64, took: i64, count: i64) {
        self.took_many(again, took, count);
        if Self::is_slow(took / count) {
            self.strike(at);
        }
    }
    fn is_slow(took: i64) -> bool {
        took >= SECOND / 50
    }
    fn strike(&mut self, at: i64) {
        self.strikes.push(at);
        self.strikes.retain(|strike| at - strike < 600 * SECOND);
    }
    /// Whether it is to be paused.
    pub fn is_too_much(&self) -> bool {
        self.strikes.len() >= 5
    }
}
