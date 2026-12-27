//! Cards an app built with the SDK puts under a message's words: a trade, an order. What holds here holds in the SDK, by
//! `vectors/embeds_v1.json`.
use super::{filled, is_word, put};
use crate::json::{Json, Map};
use crate::text::{is_gap, units};

/// The most cards a message has.
const MOST: usize = 4;
/// The most bytes of an app's own data.
const DATA_MOST: usize = 2048;

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    /// The app's word for what it is.
    pub kind: String,
    pub title: String,
    pub words: String,
    /// What pressing it opens: `https://` and nothing else.
    pub link: Option<String>,
    /// `#rrggbb`, in small letters.
    pub color: Option<String>,
    /// A name, which may be empty, and a value.
    pub facts: Vec<(String, String)>,
    pub buttons: Vec<Button>,
    pub footer: String,
    /// The app's own data, as it came.
    pub data: Option<Json>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub label: String,
    pub link: Option<String>,
    /// What the app that made the card knows it by.
    pub id: Option<String>,
}

/// The first four that read as cards.
pub fn read(all: &Json) -> Vec<Card> {
    all.list().unwrap_or_default().iter().filter_map(Card::read).take(MOST).collect()
}

/// What a message with cards says to an app that knows none: a line for each, then its words.
pub fn fallback(words: &str, cards: &[Card]) -> String {
    let mut lines: Vec<_> = cards.iter().map(Card::line).collect();
    lines.extend((!words.is_empty()).then(|| words.into()));
    lines.join("\n")
}

impl Card {
    fn read(j: &Json) -> Option<Self> {
        j.map()?;
        let list = |key| j.get(key).and_then(Json::list).unwrap_or_default().iter();
        let fact = |one: &Json| {
            let value = short(one, "v", 200);
            (!value.is_empty()).then(|| (short(one, "n", 40), value))
        };
        let it = Self {
            kind: j.get_text("k").filter(|it| is_kind(it)).unwrap_or_else(|| "card".into()),
            title: short(j, "ti", 120),
            words: short(j, "ds", 1000),
            link: link(j),
            color: j.get_text("c").filter(|it| is_color(it)).map(|it| it.to_ascii_lowercase()),
            facts: list("fl").filter_map(fact).take(8).collect(),
            buttons: list("ac").filter_map(Button::read).take(3).collect(),
            footer: short(j, "ft", 120),
            data: j.get("d").filter(|it| it.map().is_some() && it.to_string().len() <= DATA_MOST).cloned(),
        };
        (!it.title.is_empty() || !it.words.is_empty() || !it.facts.is_empty() || it.link.is_some()).then_some(it)
    }

    pub fn write(&self) -> Json {
        let mut out = Map::default();
        out.set("k", &*self.kind);
        put(&mut out, "ti", filled(&self.title).map(String::as_str));
        put(&mut out, "ds", filled(&self.words).map(String::as_str));
        put(&mut out, "u", self.link.as_deref());
        put(&mut out, "c", self.color.as_deref());
        let fact = |(name, value): &(String, String)| crate::json!({"n": &**name, "v": &**value});
        put(&mut out, "fl", filled(&self.facts).map(|all| all.iter().map(fact).collect::<Vec<_>>()));
        put(&mut out, "ac", filled(&self.buttons).map(|all| all.iter().map(Button::write).collect::<Vec<_>>()));
        put(&mut out, "ft", filled(&self.footer).map(String::as_str));
        put(&mut out, "d", self.data.clone());
        out.into()
    }

    /// What it is called in a line.
    pub fn head(&self) -> &str {
        if self.title.is_empty() { &self.kind } else { &self.title }
    }

    fn line(&self) -> String {
        self.link.as_ref().map_or_else(|| self.head().into(), |link| format!("{} · {link}", self.head()))
    }
}

impl Button {
    fn read(j: &Json) -> Option<Self> {
        let id = |it: &String| is_word(it, 64, |c| c.is_ascii_alphanumeric() || b"_.:-".contains(&c));
        let it = Self { label: short(j, "l", 40), link: link(j), id: j.get_text("id").filter(id) };
        (!it.label.is_empty() && (it.link.is_some() || it.id.is_some())).then_some(it)
    }

    fn write(&self) -> Json {
        let mut out = Map::default();
        out.set("l", &*self.label);
        put(&mut out, "u", self.link.as_deref());
        put(&mut out, "id", self.id.as_deref());
        out.into()
    }
}

/// A field's text, trimmed, and cut to `most` letters as the SDK counts them.
fn short(j: &Json, key: &str, most: usize) -> String {
    j.get_text(key).map_or_else(String::new, |it| units::trim(&it).chars().take(most).collect())
}

fn link(j: &Json) -> Option<String> {
    let it = j.get_text("u")?;
    let it = units::trim(&it);
    let good = it.get(..8).is_some_and(|start| start.eq_ignore_ascii_case("https://"))
        && it.len() > 8
        && it.chars().count() <= 1024
        && !it.chars().any(|c| is_gap(c) || c.is_control());
    good.then(|| it.into())
}

fn is_kind(it: &str) -> bool {
    !it.starts_with(['_', '.', '-']) && is_word(it, 32, |c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-".contains(&c))
}

pub fn is_color(it: &str) -> bool {
    it.len() == 7 && it.starts_with('#') && it[1..].bytes().all(|c| c.is_ascii_hexdigit())
}
