//! A text as the words it shows, once the usual ways of hiding them are undone: look-alike letters, accents, digits for
//! letters, letters set apart, repeated or starred out, and words split in two.
use super::lexicon::{LEXICON, Lexicon};
use super::words::runs;
use std::borrow::Cow;

/// Turns what comes after it the other way round, up to where it is taken back.
pub const RIGHT_TO_LEFT: char = '\u{202e}';
const TAKEN_BACK: char = '\u{202c}';

/// What a web address reads as in a text.
const LINK: &str = " httplink ";

/// One way a word may be read, looked for only among what is of severity `least` or more.
pub struct Form<'a> {
    pub text: Cow<'a, str>,
    pub least: u8,
}

/// Each way a word may be read, the likeliest first.
#[derive(Default)]
pub struct Word<'a> {
    pub forms: Vec<Form<'a>>,
    /// Part of a phrase that is fine ("maine coon"): looked for in nothing but a space's own words and the scams.
    pub cleared: bool,
}

impl<'a> Word<'a> {
    fn add(&mut self, text: Cow<'a, str>, least: u8) {
        if !text.is_empty() && !self.forms.iter().any(|form| form.text == text && form.least <= least) {
            self.forms.push(Form { text, least });
        }
    }

    /// As it most likely reads.
    pub fn text(&self) -> &str {
        self.forms.first().map_or("", |form| &form.text)
    }

    /// With its digits, where it has any.
    pub fn with_digits(&self) -> Option<&str> {
        self.forms.iter().map(|form| &*form.text).find(|text| has_digits(text))
    }
}

/// A text's words, and the orders they are looked through in: each a list of places in `words`.
#[derive(Default)]
pub struct Reading<'a> {
    pub words: Vec<Word<'a>>,
    pub plain: Vec<usize>,
    /// The same with each word hidden behind marks ("n-gger", "k.i.l.l") one word, and letters written apart ("n i c e") too.
    /// Empty where that is no different.
    pub joined: Vec<usize>,
    /// The words in its web addresses.
    pub linked: Vec<usize>,
    pub links: usize,
    pub mentions: usize,
}

/// A text in letters that can be compared, and its web addresses taken out of it.
pub struct Spelled {
    text: String,
    links: Vec<String>,
}

/// `text` in small letters, with what isn't seen left out and what is no plain letter as the letters it stands for.
/// `turned`: with what a right-to-left mark turns round as it is seen.
pub fn spelled(text: &str, turned: bool) -> Spelled {
    let letters = &LEXICON.letters;
    let text = if turned { Cow::Owned(turn(text)) } else { Cow::Borrowed(text) };
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c.to_ascii_lowercase());
        } else if !within(&letters.drop, c) {
            match letters.fold.get(&c) {
                Some(shown) => out.push_str(shown),
                None => out.push(c),
            }
        }
    }
    take_links(out)
}

fn turn(text: &str) -> String {
    let (mut out, mut rest) = (String::with_capacity(text.len()), text);
    while let Some((before, after)) = rest.split_once(RIGHT_TO_LEFT) {
        let (shown, left) = after.split_at(after.find([TAKEN_BACK, '\n']).unwrap_or(after.len()));
        out.push_str(before);
        out.extend(shown.chars().rev());
        rest = left;
    }
    out + rest
}

/// A web address begins where a word may, and ends where ASCII does.
fn take_links(text: String) -> Spelled {
    const STARTS: [&str; 3] = ["http://", "https://", "www."];
    if !STARTS.iter().any(|start| text.contains(start)) {
        return Spelled { text, links: vec![] };
    }
    let bytes = text.as_bytes();
    let (mut out, mut links, mut from, mut at) = (String::with_capacity(text.len()), Vec::new(), 0, 0);
    while at < bytes.len() {
        if at > 0 && bytes[at - 1].is_ascii_alphanumeric() || !STARTS.iter().any(|start| bytes[at..].starts_with(start.as_bytes())) {
            at += 1;
            continue;
        }
        let end = at + bytes[at..].iter().take_while(|b| b.is_ascii_graphic()).count();
        out.push_str(&text[from..at]);
        out.push_str(LINK);
        links.push(text[at..end].into());
        (from, at) = (end, end);
    }
    out.push_str(&text[from..]);
    Spelled { text: out, links }
}

/// Whether `c` is in one of `ranges`, which are in order.
fn within(ranges: &[(u32, u32)], c: char) -> bool {
    let c = u32::from(c);
    let after = ranges.partition_point(|&(from, _)| from <= c);
    after > 0 && c <= ranges[after - 1].1
}

fn has_digits(text: &str) -> bool {
    text.bytes().any(|b| b.is_ascii_digit())
}

/// The small letter of a Latin, Greek or Cyrillic one.
fn small(c: char) -> char {
    if matches!(c, 'A'..='Z' | 'Α'..='Ω' | 'Ѐ'..='Я') { c.to_lowercase().next().unwrap_or(c) } else { c }
}

/// `text` with each letter as `to` has it.
fn each<'a>(text: &Cow<'a, str>, to: impl Fn(char) -> char) -> Cow<'a, str> {
    if text.chars().all(|c| to(c) == c) { text.clone() } else { text.chars().map(to).collect() }
}

impl Lexicon {
    fn in_word(&self, c: char) -> bool {
        c.is_ascii_lowercase() || c.is_ascii_digit() || self.is_symbol(c) || self.hides(c) || c >= '\u{c0}' && !within(&self.letters.breaks, c)
    }

    fn is_symbol(&self, c: char) -> bool {
        c.is_ascii() && self.letters.symbols.contains(c)
    }

    fn hides(&self, c: char) -> bool {
        !c.is_ascii_alphanumeric() && self.hiders.binary_search(&c).is_ok()
    }

    /// The Latin letter that one of another alphabet looks like.
    fn alike(&self, c: char) -> Option<char> {
        if c.is_ascii() { None } else { self.letters.homoglyphs.get(&c).copied() }
    }

    /// `c` as the Latin letter it shows.
    fn latin(&self, c: char) -> char {
        if c.is_ascii_lowercase() { c } else { self.alike(c).or_else(|| self.letters.leet.get(&c).copied()).unwrap_or_else(|| small(c)) }
    }

    fn respelled<'a>(&self, mut text: Cow<'a, str>) -> Cow<'a, str> {
        for (from, to) in &self.letters.respell {
            // Most words have not even the first letter, and that is quicker to see.
            if from.chars().next().is_some_and(|c| text.contains(c)) && text.contains(from.as_str()) {
                text = Cow::Owned(text.replace(from, to));
            }
        }
        text
    }

    /// Three letters or more with the same sign between them all ("n*i*c*e"): the letters.
    fn put_together(&self, text: &str) -> Option<String> {
        let apart = |c: char| c.is_ascii() && self.letters.apart.contains(c);
        let sign = text.chars().nth(1).filter(|&c| apart(c))?;
        let mut letters = String::new();
        let mut count = 0;
        for c in text.chars() {
            if count % 2 == 0 && !apart(c) {
                letters.push(c);
            } else if count % 2 == 0 || c != sign {
                return None;
            }
            count += 1;
        }
        (count >= 5 && count % 2 == 1).then_some(letters)
    }

    /// `text` with the digits that stand for vowels in one of the worst words as those: only in a long word whose first
    /// letter and two more are there to see.
    pub fn unmasked(&self, text: &str) -> Option<String> {
        if !has_digits(text) {
            return None;
        }
        let read = runs(&self.respelled(text.into()));
        let mut shown = read.clone();
        let mut any = false;
        for (_, word) in &self.worst_runs {
            for at in 0..read.len() {
                for (run, letter) in shown[at..].iter_mut().zip(self.masks(&read[at..], word).unwrap_or_default()) {
                    run.0 = letter;
                    any = true;
                }
            }
        }
        any.then(|| shown.into_iter().flat_map(|(c, count)| std::iter::repeat_n(c, count)).collect())
    }

    /// The letters that the runs `text` begins with stand for, where those are `word` with digits for some of its vowels.
    fn masks(&self, text: &[(char, usize)], word: &[(char, usize)]) -> Option<Vec<char>> {
        text.first().filter(|first| first.0 == word[0].0)?;
        let (mut letters, mut showing, mut masked) = (Vec::new(), 0, false);
        for &(letter, count) in word {
            let mut need = count;
            // A double letter may be two runs, as in "g9".
            while need > 0 {
                let &(c, count) = text.get(letters.len())?;
                if c == letter {
                    showing += count.min(need);
                } else if !c.is_ascii_digit() {
                    return None;
                } else if self.letters.leet.get(&c) != Some(&letter) {
                    masked = true;
                    "aeiou".contains(letter).then_some(())?;
                }
                letters.push(letter);
                need = need.saturating_sub(count);
            }
        }
        (masked && showing >= 3).then_some(letters)
    }

    /// A piece of a text between spaces and hidden letters, each way it may be read.
    fn word<'a>(&self, raw: Cow<'a, str>, least: u8) -> Word<'a> {
        let mut word = Word::default();
        if raw.contains(['*', '|']) {
            // Most likely without its markup and the signs at its ends. But a bar may be an l, and a star a hidden letter.
            let bare = raw.replace("**", "").replace("||", "");
            self.read_as(&mut word, Cow::Owned(bare.trim_matches(['*', '|']).into()), least);
            self.read_as(&mut word, Cow::Owned(raw.trim_matches('*').into()), least);
        }
        self.read_as(&mut word, raw, least);
        word
    }

    fn read_as<'a>(&self, word: &mut Word<'a>, text: Cow<'a, str>, least: u8) {
        let letters = &self.letters;
        let mut add = |text, at: u8| word.add(text, at.max(least));
        let text = self.put_together(&text).map_or(text, Cow::Owned);
        if !text.contains(|c: char| c.is_ascii_lowercase()) {
            let plain: String = text.chars().filter(|&c| !self.is_symbol(c)).map(small).collect();
            let alike = text.chars().map(|c| self.alike(c)).collect::<Option<String>>().filter(|_| !self.allows(&plain));
            add(plain.into(), 1);
            add(alike.unwrap_or_default().into(), 4);
            return;
        }
        let plain = each(&text, |c| self.latin(c));
        add(plain.clone(), 1);
        if has_digits(&text) {
            let kept = each(&text, |c| self.alike(c).unwrap_or(small(c)));
            let unmasked = self.unmasked(&kept);
            add(kept, 1);
            add(unmasked.unwrap_or_default().into(), 3);
        }
        if text.contains('*') {
            add(text.chars().filter(|&c| c != '*').map(|c| self.latin(c)).collect(), 3);
        }
        add(self.respelled(each(&text, |c| if c.is_ascii_lowercase() { c } else { *letters.leet2.get(&c).unwrap_or(&self.latin(c)) })), 3);
        if letters.loose.keys().any(|&c| plain.contains(c)) {
            add(each(&plain, |c| *letters.loose.get(&c).unwrap_or(&c)), 4);
        }
    }

    /// Letters written apart, as the one word they make.
    fn joined<'a>(&self, letters: &[char]) -> Word<'a> {
        let mut word = Word::default();
        let kept: String = letters.iter().map(|&c| small(c)).collect();
        let unmasked = self.unmasked(&kept);
        word.add(letters.iter().map(|&c| self.latin(c)).collect(), 1);
        word.add(kept.into(), 1);
        word.add(unmasked.unwrap_or_default().into(), 3);
        word
    }

    pub fn read<'a>(&self, from: &'a Spelled) -> Reading<'a> {
        let mut it = Reading { links: from.links.len(), ..Default::default() };
        let mut joined = false;
        // The letters that stood alone up to here.
        let mut alone: Vec<char> = vec![];
        for chunk in from.text.split(|c| !self.in_word(c)) {
            let named = chunk.trim_start_matches('@');
            it.mentions += usize::from(named.len() < chunk.len() && !named.is_empty());
            let chunk = named.trim_matches(|c| self.hides(c)).trim_end_matches('!');
            let pieces: Vec<_> = chunk.split(|c| self.hides(c)).filter(|piece| !piece.is_empty()).collect();
            let from = it.words.len();
            it.words.extend(pieces.iter().map(|piece| self.word(Cow::Borrowed(piece), 1)).filter(|word| !word.forms.is_empty()));
            let new = from..it.words.len();
            it.plain.extend(new.clone());
            let alone_too = pieces.len() == 1 && pieces[0].chars().nth(1).is_none();
            if new.is_empty() && pieces.len() < 2 {
                continue;
            }
            if alone_too {
                alone.extend(pieces[0].chars());
                it.joined.extend(new);
                continue;
            }
            joined |= self.join(&mut it, &mut alone);
            if pieces.len() == 1 {
                it.joined.extend(new);
                continue;
            }
            let mut word = self.word(pieces.concat().into(), 3);
            let starred = chunk.chars().map(|c| if self.hides(c) { '*' } else { c }).collect::<String>();
            word.forms.extend(self.word(starred.into(), 3).forms);
            if !word.forms.is_empty() {
                it.joined.push(it.words.len());
                it.words.push(word);
            }
            joined = true;
        }
        joined |= self.join(&mut it, &mut alone);
        if !joined {
            it.joined.clear();
        }
        self.clear(&mut it);
        let own = it.words.len();
        for link in &from.links {
            let words = link.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty());
            it.words.extend(words.map(|word| self.word(Cow::Borrowed(word), 4)));
        }
        it.linked = (own..it.words.len()).collect();
        it
    }

    /// Each way a name may be read: its words, but for the cleared, and those run together.
    pub fn name<'a>(&self, reading: &Reading<'a>) -> Word<'a> {
        let words = |places: &[usize]| places.iter().map(|&word| &reading.words[word]).filter(|word| !word.cleared).collect::<Vec<_>>();
        let mut name = Word::default();
        for form in [&reading.plain, &reading.joined, &reading.linked].into_iter().flat_map(|places| words(places)).flat_map(|word| &word.forms) {
            name.forms.push(Form { text: form.text.clone(), least: form.least });
        }
        let plain = words(&reading.plain);
        let together = |form: fn(&Word) -> Option<usize>| -> String {
            plain.iter().map(|word| form(word).map_or(word.text(), |at| &word.forms[at].text)).collect()
        };
        let second = together(|word| word.forms.iter().skip(1).position(|form| form.least == 1).map(|at| at + 1));
        let unmasked = self.unmasked(&second);
        name.add(together(|_| None).into(), 1);
        name.add(second.into(), 1);
        name.add(unmasked.unwrap_or_default().into(), 3);
        name.add(together(|word| word.forms.iter().position(|form| form.least == 3)).into(), 3);
        name
    }

    /// Three letters or more that stood alone, at the end of `joined`, make one word there instead.
    fn join(&self, it: &mut Reading, alone: &mut Vec<char>) -> bool {
        let is_word = alone.len() >= 3;
        if is_word {
            it.joined.truncate(it.joined.len() - alone.len());
            it.joined.push(it.words.len());
            it.words.push(self.joined(alone));
        }
        alone.clear();
        is_word
    }

    /// Clears the words of the phrases that are fine.
    fn clear(&self, it: &mut Reading) {
        for at in 0..it.plain.len() {
            for after in self.cleared.get(it.words[it.plain[at]].text()).into_iter().flatten() {
                let Some(words) = it.plain.get(at..=at + after.len()) else { continue };
                if words[1..].iter().zip(after).all(|(&word, text)| it.words[word].text() == text) {
                    words.iter().for_each(|&word| it.words[word].cleared = true);
                }
            }
        }
    }
}
