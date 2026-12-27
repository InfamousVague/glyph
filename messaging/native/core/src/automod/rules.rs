//! What a space's owner set the automod to. On the wire: `{l, b, h, n, ai}`, and `cat` where a kind of message has a
//! setting of its own.
use super::lexicon::{LEXICON, hidden};
use super::reading::{Reading, Word, spelled};
use super::words::{Words, from_each_run};
use super::{ACTIONS, Action, HELPERS, Helper, KINDS, LEVELS, Level};
use crate::json;
use crate::json::{Json, Map};
use crate::text::is_gap;
use std::collections::BTreeSet;

/// How many words of its own a list may have, and how long one may be, in letters.
pub(crate) const WORDS: usize = 200;
pub(crate) const LETTERS: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    pub level: Level,
    /// The space's own words, those that are blocked and those that are held.
    pub block: Own,
    pub hold: Own,
    /// Whether names are looked at too.
    pub names: bool,
    pub helper: Helper,
    /// What becomes of each kind but `Custom`, where the owner chose otherwise than the level does.
    pub kinds: [Option<Action>; 9],
}

impl Rules {
    /// What is missing or not understood is as it ships: the standard level, names looked at, and a model that only
    /// suggests.
    pub fn read(from: &Json) -> Self {
        let cat = from.get("cat");
        let kinds = |name| if name == "custom" { None } else { named(Action::ALL, &ACTIONS, cat?.get(name)) };
        Self {
            level: named(Level::ALL, &LEVELS, from.get("l")).unwrap_or(Level::Standard),
            block: Own::read(from.get("b")),
            hold: Own::read(from.get("h")),
            names: from.get("n").and_then(Json::bool).unwrap_or(true),
            helper: named(Helper::ALL, &HELPERS, from.get("ai")).unwrap_or(Helper::Suggest),
            kinds: KINDS.map(kinds),
        }
    }

    pub fn write(&self) -> Json {
        let mut to = json!({
            "l": LEVELS[self.level as usize],
            "b": self.block.said.clone(),
            "h": self.hold.said.clone(),
            "n": self.names,
            "ai": HELPERS[self.helper as usize],
        });
        let set: Vec<_> =
            KINDS.iter().zip(self.kinds).filter_map(|(kind, action)| Some((String::from(*kind), ACTIONS[action? as usize].into()))).collect();
        if let (Json::Map(to), false) = (&mut to, set.is_empty()) {
            to.set("cat", Map(set));
        }
        to
    }
}

impl Default for Rules {
    fn default() -> Self {
        Self::read(&Json::Null)
    }
}

/// The one of `all` that goes by the name `said` on the wire.
fn named<T: Copy>(all: &[T], names: &[&str], said: Option<&Json>) -> Option<T> {
    let said = said?.str()?;
    names.iter().position(|name| *name == said).map(|at| all[at])
}

/// Words or phrases of a space's own, ready to be looked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Own {
    said: Vec<Json>,
    all: Vec<OwnWord>,
    /// Every word of them all, by its place in `of`: which of `all` it is of, and which word of it.
    words: Words,
    of: Vec<(usize, usize)>,
    /// Each in one word.
    flat: Words,
}

#[derive(Clone, Debug, PartialEq)]
struct OwnWord {
    /// How many words it is.
    long: usize,
    shown: String,
    shown_flat: String,
}

impl Own {
    fn read(from: Option<&Json>) -> Self {
        let said: Vec<_> = from.and_then(Json::list).unwrap_or_default().iter().filter_map(tidy).take(WORDS).collect();
        let mut it = Self::default();
        for said in &said {
            let spelled = spelled(&said.text().unwrap_or_default(), false);
            let reading = LEXICON.read(&spelled);
            let words: Vec<_> = reading.plain.iter().map(|&word| reading.words[word].text()).collect();
            if words.is_empty() {
                continue;
            }
            for (at, word) in words.iter().enumerate() {
                it.words.add(word, it.of.len());
                it.of.push((it.all.len(), at));
            }
            let flat = words.concat();
            it.flat.add(&flat, it.all.len());
            let shown_flat = hidden(&flat);
            let shown = if words.len() == 1 { shown_flat.clone() } else { words.join(" ") };
            it.all.push(OwnWord { long: words.len(), shown, shown_flat });
        }
        Self { said, ..it }
    }

    /// What to show for each of them that is in a text, in their order.
    pub fn found(&self, reading: &Reading) -> impl Iterator<Item = &str> {
        let mut found = BTreeSet::new();
        if !self.all.is_empty() {
            let known: Vec<_> = reading.words.iter().map(|word| self.known(word)).collect();
            for places in [&reading.plain, &reading.joined] {
                for (at, &place) in places.iter().enumerate() {
                    for &number in known[place].iter().filter(|&&number| self.of[number].1 == 0) {
                        let own = self.of[number].0;
                        let goes_on = |next: usize| places.get(at + next).is_some_and(|&place| known[place].contains(&(number + next)));
                        if (1..self.all[own].long).all(goes_on) {
                            found.insert(own);
                        }
                    }
                }
            }
        }
        found.into_iter().map(|own| &*self.all[own].shown)
    }

    /// Which of `words` a word of a text may be. One that stands alone may have a suffix.
    fn known(&self, word: &Word) -> Vec<usize> {
        let mut all = Vec::new();
        for form in word.forms.iter().filter(|form| !LEXICON.allows(&form.text)) {
            self.words.at_start(&form.text, &mut |number, rest| {
                if rest.is_empty() || self.all[self.of[number].0].long == 1 && LEXICON.is_end(rest) {
                    all.push(number);
                }
            });
        }
        all
    }

    /// What to show for the first of them that is anywhere in a name.
    pub fn in_name(&self, name: &Word) -> Option<String> {
        let mut first = None;
        for form in name.forms.iter().filter(|form| !LEXICON.allows(&form.text)) {
            for from in from_each_run(&form.text) {
                self.flat.at_start(from, &mut |own, _| first = Some(first.map_or(own, |had: usize| had.min(own))));
            }
        }
        first.map(|own| self.all[own].shown_flat.clone())
    }
}

/// A word as it is kept: with no gaps around it, and no longer than it may be. One that is cut loses the gap it may then end
/// in too, or it would be read back as another than was signed.
fn tidy(word: &Json) -> Option<Json> {
    let units = match word {
        Json::Text(text) => text.encode_utf16().collect(),
        Json::Halves(units) => units.clone(),
        _ => return None,
    };
    let gap = |letter: &Result<char, u16>| letter.is_ok_and(is_gap);
    let letters = char::decode_utf16(units).map(|letter| letter.map_err(|half| half.unpaired_surrogate()));
    let letters: Vec<_> = letters.skip_while(gap).take(LETTERS).collect();
    let end = letters.iter().rposition(|letter| !gap(letter))?;
    let letters = letters[..=end].iter();
    let whole: Option<String> = letters.clone().map(|letter| letter.ok()).collect();
    let units = || letters.flat_map(|letter| letter.map_or_else(|half| vec![half], |c| c.encode_utf16(&mut [0; 2]).to_vec())).collect();
    Some(whole.map_or_else(|| Json::Halves(units()), Json::Text))
}
