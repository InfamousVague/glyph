//! Finds emoji, by what they are called and by the codes written for them, as `:joy:`.
use super::query::{folded, words};
use crate::text::units;
use crate::{calls, wire};
use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::OnceLock;

wire! {
    /// An emoji as it is shown: the tab it is under, what it is called, and its five skin tones where it has them.
    pub struct EmojiShown {
        pub emoji: String,
        pub group: u32,
        pub label: String,
        pub tones: Vec<String>,
    }
    /// One that is offered for what is written, with the code of its that fits.
    pub struct EmojiOffered {
        pub emoji: String,
        pub label: String,
        pub code: String,
    }
}

/// The app's list, which it gives once. Each is known by its place in it.
static ALL: OnceLock<Vec<Emoji>> = OnceLock::new();

fn all() -> &'static [Emoji] {
    ALL.get().map_or(&[], |all| all)
}

calls! {
    now {
        /// Takes the app's list of emoji, and gives those that are drawn everywhere.
        pub fn emoji_read(list: &str) -> Vec<EmojiShown> {
            let shown = |it: &Emoji| EmojiShown { emoji: it.emoji.clone(), group: it.group, label: it.label.clone(), tones: it.tones.clone() };
            ALL.get_or_init(|| read(list)).iter().map(shown).collect()
        }
        /// The places of the `most` that answer best.
        pub fn emoji_find(typed: &str, most: u32) -> Vec<u32> {
            find(all(), typed, most as usize).into_iter().map(|at| at as u32).collect()
        }
        /// The `most` to offer for the start of a code. Those used `lately` come before others that fit as well.
        pub fn emoji_offered(written: &str, lately: Vec<&str>, most: u32) -> Vec<EmojiOffered> {
            let shown = |(at, code): (usize, &str)| EmojiOffered { emoji: all()[at].emoji.clone(), label: all()[at].label.clone(), code: code.into() };
            offered(all(), written, &lately, most as usize).into_iter().map(shown).collect()
        }
        /// The emoji a code is for.
        pub fn emoji_named(code: &str) -> Option<String> {
            named(all(), code).map(Into::into)
        }
    }
}

/// An emoji of the app's list. All that finds it is in small letters.
pub struct Emoji {
    pub emoji: String,
    /// The tab it is under.
    pub group: u32,
    pub label: String,
    name: String,
    /// The words of its name.
    parts: Vec<String>,
    tags: Vec<String>,
    codes: Vec<String>,
    tones: Vec<String>,
}

/// The newest version of Emoji whose emoji are drawn everywhere.
const NEWEST: f64 = 15.0;

/// The app's list: a line for each, of the emoji, its group, its version, its name, its tags, its skin tones and its codes.
/// A line that is not so is passed over.
pub fn read(list: &str) -> Vec<Emoji> {
    let read = |line: &str| {
        let [emoji, group, version, label, tags, tones, codes] = line.split('\t').collect::<Vec<_>>().get(..7)?.try_into().ok()?;
        let split = |text: &str| text.split(' ').filter(|it| !it.is_empty()).map(folded).collect::<Vec<_>>();
        let is_drawn = !emoji.is_empty() && version.parse().unwrap_or(0.0) <= NEWEST;
        is_drawn.then(|| Emoji {
            emoji: emoji.into(),
            group: group.parse().unwrap_or(0),
            label: label.into(),
            name: folded(label),
            parts: folded(label).split([' ', ':', '-']).map(Into::into).collect(),
            tags: split(tags).iter().map(|tag| tag.replace('_', " ")).collect(),
            codes: split(units::trim(codes)),
            tones: tones.split(' ').filter(|it| !it.is_empty()).map(Into::into).collect(),
        })
    };
    list.split('\n').filter_map(read).collect()
}

/// The places of the `most` that answer best. Every word must find it, and each counts for how well it does: by a code or
/// the whole name, by how a code begins, a word of the name, a whole tag, how a tag begins, and anything in the name.
pub fn find(all: &[Emoji], typed: &str, most: usize) -> Vec<usize> {
    let query = folded(units::trim(typed));
    let query = query.strip_prefix(':').unwrap_or(&query);
    let query: Vec<_> = words(query.strip_suffix(':').unwrap_or(query)).collect();
    if query.is_empty() {
        return Vec::new();
    }
    let how = |it: &Emoji, word: &str| {
        let any = |of: &[String], how: fn(&str, &str) -> bool| of.iter().any(|one| how(one, word));
        let (is, begins) = (|a: &str, b: &str| a == b, |a: &str, b: &str| a.starts_with(b));
        match () {
            _ if any(&it.codes, is) || it.name == word => Some(100),
            _ if any(&it.codes, begins) => Some(60),
            _ if any(&it.parts, begins) => Some(50),
            _ if any(&it.tags, is) => Some(45),
            _ if any(&it.tags, begins) => Some(30),
            _ => it.name.contains(word).then_some(15),
        }
    };
    let found = all.iter().enumerate().filter_map(|(at, it)| Some((at, query.iter().map(|word| how(it, word)).sum::<Option<u32>>()?)));
    let mut found: Vec<_> = found.collect();
    found.sort_by_key(|it| Reverse(it.1));
    found.into_iter().take(most).map(|it| it.0).collect()
}

/// The emoji a code is for, which is the first in the list that has it.
pub fn named<'a>(all: &'a [Emoji], code: &str) -> Option<&'a str> {
    let code = folded(code);
    all.iter().find(|it| it.codes.contains(&code)).map(|it| &*it.emoji)
}

/// The `most` to offer for the start of a code, each with the code of its that fits best: the one written, then those that
/// begin so, then those that have it. Among these those used `lately` come first, the last used before the others, then the
/// shorter code.
pub fn offered<'a>(all: &'a [Emoji], written: &str, lately: &[&str], most: usize) -> Vec<(usize, &'a str)> {
    let written = folded(written);
    if written.is_empty() {
        return Vec::new();
    }
    let used: HashMap<_, _> = lately.iter().enumerate().rev().map(|(at, emoji)| (*emoji, at)).collect();
    let mut found = Vec::new();
    for (at, it) in all.iter().enumerate() {
        let fits = it.codes.iter().filter_map(|code| Some((code.find(&written)?, code)));
        let fits = fits.map(|(place, code)| (if code.len() == written.len() { 0 } else { 1 + usize::from(place > 0) }, code.len(), code));
        // The first of those that are alike.
        if let Some((how, long, code)) = fits.min_by_key(|it| (it.0, it.1)) {
            found.push(((how, used.get(&*it.emoji).copied().unwrap_or(lately.len()), long, at), &**code));
        }
    }
    found.sort_unstable();
    found.into_iter().take(most).map(|((.., at), code)| (at, code)).collect()
}
