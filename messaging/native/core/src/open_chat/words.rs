//! What a text says besides its words. A phone that knows no reactions, answers, corrections, tips or effects is sent them as
//! plain words, which are read back here. Other phones write and read the same words, so none of them can change.
use crate::text::{fold, is_gap, units};
use crate::{calls, names, wire};

/// No longer text is read as a reaction or a tip.
const LONGEST: usize = 2000;
/// Words longer than this are quoted by their start.
const QUOTED_WHOLE: usize = 120;
const QUOTED_START: usize = 100;
/// The same for an answer, which quotes one line.
const ANSWERED: usize = 80;
/// The longest text looked through for words that set an effect off, and the most emoji.
const EFFECT_WORDS: usize = 300;
const EFFECT_EMOJI: u32 = 64;

pub const CORRECTION: &str = "Correction: ";

/// An iPhone's words for the six: what gives each, and what takes it off.
const NAMED: [(&str, &str, &str); 6] = [
    ("❤️", "Loved", "a heart"),
    ("👍", "Liked", "a like"),
    ("👎", "Disliked", "a dislike"),
    ("😂", "Laughed at", "a laugh"),
    ("‼️", "Emphasized", "an exclamation"),
    ("❓", "Questioned", "a question mark"),
];
/// The other ways it has to say one of them.
const EMPHASISED: &str = "Emphasised";
const EMPHASES: [&str; 2] = ["an exclamation mark", "an emphasis"];

const PICTURES: [&str; 10] = ["image", "photo", "picture", "video", "gif", "attachment", "movie", "sticker", "audio message", "voice message"];

names! {
    /// What a message sets off over the whole chat.
    pub enum ScreenEffect {
        Confetti, Balloons, Fireworks, Celebration, Hearts, Kisses, Snow, Lasers, Ghosts, Wow, Thanks, GoodNight, GoodMorning, GetWell, Bye,
        Hungry, Sorry, Party, Echo, Spotlight,
    }
    /// How the bubble of a message comes.
    pub enum BubbleEffect { Slam, Loud, Gentle, InvisibleInk }
}

wire! {
    /// A message without the "(sent with Lasers)" that an iPhone writes after one it sent with an effect, and that effect. One
    /// that is not known here is left as it was written.
    pub struct SentWith<'a> {
        pub text: &'a str,
        pub screen: Option<ScreenEffect>,
        pub bubble: Option<BubbleEffect>,
    }
    /// What sets an effect off: the reaction that is it, words in a message, and emoji in one of nothing else.
    pub struct SetsOff<'a> {
        pub reaction: &'a str,
        pub words: Vec<&'a str>,
        pub emoji: Vec<&'a str>,
    }
    /// A message that answers another: what it quotes of that, and the answer.
    pub struct Answer<'a> {
        pub quote: &'a str,
        pub text: &'a str,
    }
}

calls! {
    now {
        pub fn sent_with(body: &str) -> SentWith<'_> {
            read_sent_with(body).unwrap_or(SentWith { text: body, screen: None, bubble: None })
        }
        /// The effect a message sets off over the chat: the one that is named in it, else one by its words, else one by its emoji
        /// where there is nothing else in it.
        pub fn effect_for(body: &str) -> Option<ScreenEffect> {
            let said = sent_with(body);
            if said.screen.is_some() {
                return said.screen;
            }
            let said = units::trim(said.text);
            if said.is_empty() || units::length(said) > EFFECT_WORDS {
                return None;
            }
            let small: String = fold(said).collect();
            let by_words = EFFECTS.iter().find(|it| it.2.iter().any(|words| has_words(&small, words)));
            let by_emoji = || {
                let only = only_emoji(&said.replace(is_gap, ""), EFFECT_EMOJI);
                EFFECTS.iter().find(|it| only && it.3.iter().any(|emoji| said.contains(emoji)))
            };
            by_words.or_else(by_emoji).map(|it| it.0)
        }
        /// Whether a text is emoji and nothing else, with what joins them, and no more characters than `most`.
        pub fn only_emoji(text: &str, most: u32) -> bool {
            !text.is_empty() && text.chars().all(emoji_like) && text.chars().count() <= most as usize
        }
        pub fn sets_off(effect: ScreenEffect) -> SetsOff<'static> {
            let (_, reaction, words, emoji) = EFFECTS.iter().find(|it| it.0 == effect).expect("each of them is there");
            SetsOff { reaction, words: words.to_vec(), emoji: emoji.to_vec() }
        }
        /// The words that give a reaction, or take it off, to a message with these words, or to a picture or video of no words.
        pub fn reaction_text(emoji: &str, to: &str, video: bool, removed: bool) -> String {
            let to = quote(to).unwrap_or_else(|| if video { "a video".into() } else { "an image".into() });
            match NAMED.iter().find(|it| it.0 == emoji) {
                Some(it) if removed => format!("Removed {} from {to}", it.2),
                None if removed => format!("Removed {emoji} from {to}"),
                Some(it) => format!("{} {to}", it.1),
                None => format!("Reacted {emoji} to {to}"),
            }
        }
        /// How such a text is said in one line, as the list of chats has it. None for any other message.
        pub fn reaction_line(text: &str) -> Option<String> {
            let it = read_reaction(text)?;
            let to = it.quote.map_or("a picture".into(), |quote| format!("“{}”", sent_with(quote).text));
            Some(if it.removed { format!("Removed {} from {to}", it.emoji) } else { format!("Reacted {} to {to}", it.emoji) })
        }
        /// The start of a message as an answer to it quotes it: one line, and of an answer the answer.
        pub fn answer_quote(words: &str) -> String {
            let own = read_answer(words).map_or(words, |it| it.text);
            let line = units::trim(units::trim(own).split('\n').next().unwrap_or_default());
            match units::length(line) {
                0 => "A picture or a file".into(),
                1..=ANSWERED => line.into(),
                _ => units::start(line, ANSWERED - 1) + "…",
            }
        }
        /// What is sent to answer a message with these words.
        pub fn answer_text(to: &str, answer: &str) -> String {
            format!("> {}\n{answer}", answer_quote(to))
        }
        /// None for a message that is no answer.
        pub fn read_answer(body: &str) -> Option<Answer<'_>> {
            let (quote, text) = body.strip_prefix("> ")?.split_once('\n')?;
            Some(Answer { quote: units::trim(quote), text: units::trim(text) }).filter(|it| !it.quote.is_empty() && !it.text.is_empty())
        }
        /// What stands for a message in one line: an answer without what it quotes, and nothing of an effect.
        pub fn message_line(body: &str) -> &str {
            let said = sent_with(body).text;
            read_answer(said).map_or(said, |it| it.text)
        }
        /// What is sent of a message that was edited to say this.
        pub fn correction_text(words: &str) -> String {
            format!("{CORRECTION}{words}")
        }
        /// What tells a chat between two of a tip on a message with these words, or on a picture of none.
        pub fn tip_text(amount: u32, on: &str, id: &str) -> String {
            format!("Tipped ✦{amount} to {} · tip {id}", quote(on).unwrap_or_else(|| "a picture".into()))
        }
    }
}

/// An effect, the reaction that is it, the words that set it off, and the emoji that do in a message of nothing else. The
/// first that is found counts.
type Set = (ScreenEffect, &'static str, &'static [&'static str], &'static [&'static str]);
const EFFECTS: [Set; 20] = [
    (ScreenEffect::Balloons, "🎈", &["happy birthday", "happy bday", "happy b-day"], &["🎂", "🎈", "🥳"]),
    (ScreenEffect::Confetti, "🎊", &["congratulations", "congrats", "felicitations", "well done", "you did it", "we did it"], &["🎉", "🎊", "🏆"]),
    (
        ScreenEffect::Celebration,
        "🏮",
        &["happy lunar new year", "happy chinese new year", "gong xi fa cai", "happy eid", "eid mubarak"],
        &["🧧", "🐉", "🏮"],
    ),
    (ScreenEffect::Fireworks, "🎆", &["happy new year", "happy 4th", "happy fourth of july", "happy diwali"], &["🎆", "🎇", "🧨"]),
    (ScreenEffect::Kisses, "💋", &["kisses", "xoxo", "mwah"], &["💋", "😘", "😚"]),
    (
        ScreenEffect::Hearts,
        "💖",
        &["i love you", "love you", "love u", "happy valentine", "happy anniversary", "miss you"],
        &["❤", "😍", "🥰", "💕", "💖", "💗", "💘", "💝", "💞"],
    ),
    (
        ScreenEffect::Snow,
        "❄️",
        &["it's snowing", "its snowing", "let it snow", "merry christmas", "happy holidays", "snow day"],
        &["❄", "☃", "⛄", "🎄"],
    ),
    (ScreenEffect::Lasers, "⚡", &["pew pew"], &[]),
    (ScreenEffect::Ghosts, "👻", &["boo", "happy halloween", "trick or treat", "spooky"], &["👻", "🎃"]),
    (ScreenEffect::Wow, "🤩", &["wow", "woah", "whoa"], &["🤩", "🤯", "😮"]),
    (ScreenEffect::Thanks, "💐", &["thank you so much", "thanks so much", "thank you very much", "many thanks"], &["🙏", "💐"]),
    (ScreenEffect::GoodNight, "🌙", &["good night", "goodnight", "sweet dreams", "nighty night"], &["🌙", "😴", "💤", "🌛"]),
    (ScreenEffect::GoodMorning, "🌞", &["good morning", "rise and shine"], &["☀", "🌅", "🌞", "🌄"]),
    (ScreenEffect::GetWell, "🩹", &["get well soon", "feel better soon", "feel better"], &["🤒", "🩹", "🤧"]),
    (ScreenEffect::Bye, "👋", &["bye bye", "bye-bye", "goodbye", "see you later"], &["👋"]),
    (ScreenEffect::Hungry, "🍕", &["i'm hungry", "im hungry", "so hungry", "i'm starving", "im starving"], &["🍕", "🍔", "🌮", "🤤"]),
    (ScreenEffect::Sorry, "🥺", &["i'm sorry", "im sorry", "so sorry", "i apologize", "i apologise"], &["🥺", "😢", "😭"]),
    (ScreenEffect::Party, "🪩", &["party time", "let's party", "lets party"], &["🪩", "🕺", "💃"]),
    (ScreenEffect::Echo, "📣", &[], &[]),
    (ScreenEffect::Spotlight, "🔦", &[], &[]),
];

/// What an iPhone calls its effects.
const SENT_WITH: [(&str, ScreenEffect); 11] = [
    ("echo", ScreenEffect::Echo),
    ("spotlight", ScreenEffect::Spotlight),
    ("balloons", ScreenEffect::Balloons),
    ("confetti", ScreenEffect::Confetti),
    ("love", ScreenEffect::Hearts),
    ("heart", ScreenEffect::Hearts),
    ("lasers", ScreenEffect::Lasers),
    ("fireworks", ScreenEffect::Fireworks),
    ("celebration", ScreenEffect::Celebration),
    ("shooting star", ScreenEffect::Celebration),
    ("sparkles", ScreenEffect::Celebration),
];
const SENT_BUBBLES: [(&str, BubbleEffect); 4] =
    [("slam", BubbleEffect::Slam), ("loud", BubbleEffect::Loud), ("gentle", BubbleEffect::Gentle), ("invisible ink", BubbleEffect::InvisibleInk)];

/// The effect a reaction is, with its mark for being drawn in colour or without.
pub fn reacted_effect(emoji: &str) -> Option<ScreenEffect> {
    let same = |one: &str| one.chars().filter(|c| *c != COLOUR).eq(emoji.chars().filter(|c| *c != COLOUR));
    EFFECTS.iter().find(|it| same(it.1)).map(|it| it.0)
}

/// Whether `words` are in `text` with no letter right before or after them: "boo" is not in "book".
fn has_words(text: &str, words: &str) -> bool {
    let letter = |c: Option<char>| c.is_some_and(|c| c.is_ascii_lowercase());
    text.char_indices()
        .any(|(at, _)| text[at..].strip_prefix(words).is_some_and(|rest| !letter(text[..at].chars().next_back()) && !letter(rest.chars().next())))
}

fn read_sent_with(body: &str) -> Option<SentWith<'_>> {
    let (text, named) = body.trim_end_matches(is_gap).strip_suffix(')')?.rsplit_once('(')?;
    let named = after(named, "sent with ")?;
    let short = named.len().checked_sub(" effect".len()).filter(|at| *at > 0 && named.is_char_boundary(*at));
    let named = short.filter(|at| named[*at..].eq_ignore_ascii_case(" effect")).map_or(named, |at| &named[..at]).trim_matches(' ');
    let is = |name: &str| name.eq_ignore_ascii_case(named);
    let screen = SENT_WITH.iter().find(|it| is(it.0)).map(|it| it.1);
    let bubble = SENT_BUBBLES.iter().find(|it| is(it.0)).map(|it| it.1);
    (screen.is_some() || bubble.is_some()).then(|| SentWith { text: text.trim_end_matches(is_gap), screen, bubble })
}

/// What says that an emoji is drawn in colour.
const COLOUR: char = '\u{fe0f}';

/// An emoji, or a part of one.
fn emoji_like(c: char) -> bool {
    matches!(c, '\u{1f000}'..|'\u{2190}'..='\u{2bff}'| '\u{200d}' | COLOUR | '\u{20e3}' | '©' | '®' | '\u{203c}' | '\u{2049}')
}

/// What comes after `start`, whose letters may be great or small.
fn after<'a>(text: &'a str, start: &str) -> Option<&'a str> {
    let (head, rest) = text.split_at_checked(start.len())?;
    head.eq_ignore_ascii_case(start).then_some(rest)
}

/// What comes before the first ` word ` and after it, with something on either side.
fn around<'a>(text: &'a str, word: &str) -> Option<(&'a str, &'a str)> {
    let first = text.chars().next()?.len_utf8();
    let at = (first..text.len()).find(|at| text.is_char_boundary(*at) && after(&text[*at..], word).is_some())?;
    Some((&text[..at], &text[at + word.len()..])).filter(|(_, rest)| !rest.is_empty())
}

/// A reaction as a phone says it to one that knows none: what it is, the words it is to, or none where it is to a picture, and
/// whether it is taken off again.
#[derive(Clone, Debug, PartialEq)]
pub struct Reacted<'a> {
    pub emoji: &'a str,
    pub quote: Option<&'a str>,
    pub removed: bool,
}

/// Reads `Loved “…”`, `Reacted 🎉 to “…”`, `Removed a heart from “…”`, `❤️ to “…”` and `Liked an image`. None for any other
/// message.
pub fn read_reaction(text: &str) -> Option<Reacted<'_>> {
    let text = units::trim(text);
    if text.is_empty() || (text.len() > LONGEST && units::length(text) > LONGEST) {
        return None;
    }
    let to = |emoji, to, removed| quoted(to).map(|quote| Reacted { emoji, quote, removed });
    let verbs = NAMED.iter().map(|it| (it.0, it.1)).chain([(NAMED[4].0, EMPHASISED)]);
    for (emoji, verb) in verbs {
        if let Some(rest) = after_folded(text, verb).and_then(|rest| rest.strip_prefix(' ')) {
            return to(emoji, rest, false);
        }
    }
    let run = |emoji: &str| only_emoji(emoji, 12);
    if let Some((emoji, rest)) = after(text, "Reacted ").and_then(|it| around(it, " to ")).filter(|it| run(it.0)) {
        return to(emoji, rest, false);
    }
    if let Some((what, rest)) = after(text, "Removed ").and_then(|it| around(it, " from ")) {
        let nouns = NAMED.iter().map(|it| (it.0, it.2)).chain(EMPHASES.map(|it| (NAMED[4].0, it)));
        let named = nouns.into_iter().find(|it| after_folded(what, it.1) == Some("")).map(|it| it.0);
        return to(named.or_else(|| run(what).then_some(what))?, rest, true);
    }
    let (emoji, rest) = text.split_at(text.find(is_gap)?);
    let rest = rest.strip_prefix(" to ").filter(|_| run(emoji))?;
    to(emoji, rest, false)
}

/// The same as [`after`] by the letters as they are made small here, which are more than the plain ones.
fn after_folded<'a>(text: &'a str, start: &str) -> Option<&'a str> {
    let mut rest = text.chars();
    start
        .chars()
        .all(|c| rest.next().is_some_and(|it| fold(it.encode_utf8(&mut [0; 4])).next() == Some(c.to_ascii_lowercase())))
        .then_some(rest.as_str())
}

/// What a reaction is to: the words between quotation marks, or none for "an image" and the like. No answer for anything
/// else.
fn quoted(to: &str) -> Option<Option<&str>> {
    let to = units::trim(to);
    let within = to.strip_prefix(['"', '“', '”', '„', '‟', '\'', '‘', '’']);
    if let Some(words) = within.and_then(|it| it.strip_suffix(['"', '“', '”', '‟', '\'', '‘', '’'])).filter(|it| !units::trim(it).is_empty())
    {
        return Some(Some(words));
    }
    let what = after(to, "an ").or_else(|| after(to, "a "))?;
    PICTURES.iter().any(|it| it.eq_ignore_ascii_case(what)).then_some(None)
}

/// The start of a text as it is quoted, and none where it has no words.
fn quote(words: &str) -> Option<String> {
    let words = units::trim(words);
    let long = units::length(words) > QUOTED_WHOLE;
    let short = if long { units::trim(&units::start(words, QUOTED_START)).to_string() + "…" } else { words.into() };
    (!words.is_empty()).then(|| format!("“{short}”"))
}

/// A tip as a chat between two is told of it: how much, on which words, or none where it is on a picture, and its name at the
/// relay. That it was paid is the relay's to say.
#[derive(Clone, Debug, PartialEq)]
pub struct Tipped<'a> {
    pub amount: u32,
    pub quote: Option<&'a str>,
    pub id: &'a str,
}

pub fn read_tip(text: &str) -> Option<Tipped<'_>> {
    let (amount, rest) = units::trim(text).strip_prefix("Tipped ✦")?.split_once(" to ")?;
    let (on, id) = rest.rsplit_once(" · tip ")?;
    let digits = (1..=7).contains(&amount.len()) && amount.bytes().all(|it| it.is_ascii_digit());
    let hex = id.len() == 32 && id.bytes().all(|it| matches!(it, b'0'..=b'9' | b'a'..=b'f'));
    let amount = amount.parse().ok().filter(|it| *it > 0 && digits && hex && units::length(on) <= LONGEST)?;
    let on = units::trim(on);
    let quote = if on == "a picture" { None } else { Some(on.strip_prefix(['"', '“'])?.strip_suffix(['"', '”'])?) };
    Some(Tipped { amount, quote, id })
}

/// A message as quotes are held to it, and the same without its emoji, which some phones leave out of a quote. Of a long one
/// only what a quote could reach.
#[derive(Clone, Debug)]
pub struct Forms {
    whole: String,
    /// None where there are no emoji in it.
    bare: Option<String>,
    /// Those without "(sent with …)", where it ends so.
    said: Option<Box<Forms>>,
}

/// The words a text quotes, in the same forms, each with how much of it a message has to begin with where it was cut.
#[derive(Clone, Debug)]
pub struct Quote {
    whole: (String, Option<usize>),
    bare: Option<(String, Option<usize>)>,
    /// Without emoji there are words enough to go by.
    enough: bool,
}

impl Quote {
    pub fn of(words: &str) -> Self {
        let cut = |words: String| {
            let start = words.strip_suffix('…').or_else(|| words.strip_suffix("...")).map(units::trim);
            let start = start.filter(|it| units::length(it) >= 3).map(str::len);
            (words, start)
        };
        let (whole, bare) = (plain(words.chars()), without_emoji(words));
        let enough = units::length(bare.as_ref().unwrap_or(&whole)) >= 2;
        Self { whole: cut(whole), bare: bare.map(cut), enough }
    }
}

impl Forms {
    pub fn of(body: &str) -> Self {
        let said = sent_with(body).text;
        let forms = |text: &str, said| Self { whole: plain(text.chars()), bare: without_emoji(text), said };
        forms(body, (said.len() < body.len()).then(|| Box::new(forms(said, None))))
    }
    /// Whether these are the words that `quote` names: the same, or the start of them where it was cut.
    pub fn named_by(&self, quote: &Quote) -> bool {
        let same = |(words, start): &(String, Option<usize>), here: &str| {
            !words.is_empty() && !here.is_empty() && (words == here || start.is_some_and(|it| here.starts_with(&words[..it])))
        };
        let emoji = quote.enough && (quote.bare.is_some() || self.bare.is_some());
        same(&quote.whole, &self.whole) || emoji && same(quote.bare.as_ref().unwrap_or(&quote.whole), self.bare.as_ref().unwrap_or(&self.whole))
    }
    /// The same, however the message was sent.
    pub fn said_by(&self, quote: &Quote) -> bool {
        self.named_by(quote) || self.said.as_ref().is_some_and(|it| it.named_by(quote))
    }
}

/// A text as it is compared, less its emoji. None where it has none.
fn without_emoji(text: &str) -> Option<String> {
    text.contains(emoji_like).then(|| plain(text.chars().filter(|c| !emoji_like(*c))))
}

/// Small letters, straight quotation marks, and one space for any gap.
fn plain(text: impl Iterator<Item = char>) -> String {
    let mut to = String::new();
    let mut gap = false;
    let mut count = 0;
    for c in text {
        if is_gap(c) {
            gap = true;
            continue;
        }
        // More than a quote can have, so that no longer text is taken for the whole of one.
        if count > LONGEST {
            return to;
        }
        if std::mem::take(&mut gap) && !to.is_empty() {
            to.push(' ');
            count += 1;
        }
        count += 1;
        to.push(match c {
            '„' | '‟' => '"',
            _ => fold(c.encode_utf8(&mut [0; 4])).next().unwrap_or(c),
        });
    }
    units::trim(&to).into()
}
