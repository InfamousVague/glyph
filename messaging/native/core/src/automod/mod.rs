//! The automod: whether a message in a space is shown, held for a moderator or blocked, and whether a name is one to
//! show, worked out the same on every device from the words in `lexicon.json`. It is no language model. It undoes the usual
//! ways of hiding a word and weighs what it finds: swearing alone is let through, slurs and hate are blocked, and
//! threats, abuse aimed at someone and scams are held.
#![allow(dead_code, unused_imports)] // until the app asks it
mod finding;
mod lexicon;
mod reading;
mod rules;
mod second_look;
mod signed;
#[cfg(test)]
mod tests;
mod words;

use crate::{names, wire};
use lexicon::LEXICON;
use reading::{RIGHT_TO_LEFT, Reading, spelled};
pub use rules::Rules;
pub(crate) use rules::{LETTERS, WORDS};
pub use second_look::{Opinion, QUESTION, Review, prompt, review};
pub use signed::{Approval, Epoch, SignedRules, epoch_words, next_epoch};
use std::collections::HashMap;

names! {
    /// How hard the automod looks.
    pub enum Level { Off, Relaxed, Standard, Strict }

    /// What becomes of a message, the mildest first.
    pub enum Action { Allow, Hold, Block }

    /// What a model on a moderator's device may do about what is held: nothing, say what it thinks, or let it through.
    pub enum Helper { Off, Suggest, Act }

    /// What a word or a message is found to be.
    pub enum Kind {
        Slur,
        Hate,
        Threat,
        SelfHarm,
        Harassment,
        Sexual,
        Profanity,
        Spam,
        /// One of a space's own words.
        Custom,
    }
}

/// The names of these on the wire, in their order.
const LEVELS: [&str; 4] = ["off", "relaxed", "standard", "strict"];
const ACTIONS: [&str; 3] = ["allow", "hold", "block"];
const HELPERS: [&str; 3] = ["off", "suggest", "act"];
const KINDS: [&str; 9] = ["slur", "hate", "threat", "selfharm", "harassment", "sexual", "profanity", "spam", "custom"];

wire! {
    /// One thing found in a message.
    pub struct Reason {
        pub kind: Kind,
        /// 0 to 4.
        pub severity: u8,
        /// The word with its middle letters hidden, or the phrase as it was read.
        pub shown: String,
    }
    /// What becomes of a message, and why.
    pub struct Verdict {
        pub action: Action,
        /// The worst found.
        pub severity: u8,
        /// The worst first.
        pub reasons: Vec<Reason>,
    }
    /// Why a name is not shown.
    pub struct Unfit {
        pub kind: Kind,
        pub shown: String,
    }
}

/// What becomes of a message that says `text`.
pub fn check(text: &str, rules: &Rules) -> Verdict {
    if rules.level == Level::Off {
        return Verdict { action: Action::Allow, severity: 0, reasons: vec![] };
    }
    let verdict = checked(text, false, rules);
    if !text.contains(RIGHT_TO_LEFT) {
        return verdict;
    }
    // Read as it is seen too, and the harder verdict holds.
    let seen = checked(text, true, rules);
    let hard = |verdict: &Verdict| (verdict.action as u8, verdict.severity);
    if hard(&seen) > hard(&verdict) { seen } else { verdict }
}

/// Why `name` is not one to show, where it isn't.
pub fn check_name(name: &str, rules: &Rules) -> Option<Unfit> {
    if rules.level == Level::Off || !rules.names {
        return None;
    }
    checked_name(name, false, rules).or_else(|| name.contains(RIGHT_TO_LEFT).then(|| checked_name(name, true, rules))?)
}

fn checked(text: &str, turned: bool, rules: &Rules) -> Verdict {
    let spelled = spelled(text, turned);
    let reading = LEXICON.read(&spelled);
    let mut reasons = Vec::new();
    let mut add = |kind, severity, shown: &str| {
        if severity > 0 {
            reasons.push(Reason { kind, severity, shown: shown.into() });
        }
    };
    let (terms, scams) = LEXICON.found(&reading);
    for (number, shown) in &terms {
        add(LEXICON.terms[*number].kind, LEXICON.terms[*number].severity, shown);
    }
    for scam in scams {
        add(LEXICON.scams[scam].kind, LEXICON.scams[scam].severity, "scam");
    }
    if reading.links >= LEXICON.limits.links {
        add(Kind::Spam, 2, "links");
    }
    if reading.mentions >= LEXICON.limits.mentions {
        add(Kind::Spam, 3, "mentions");
    }
    if repeats(&reading) {
        add(Kind::Spam, 2, "repeat");
    }
    for (own, severity) in [(&rules.hold, 3), (&rules.block, 4)] {
        own.found(&reading).for_each(|shown| add(Kind::Custom, severity, shown));
    }
    // Abuse aimed at someone weighs one more, up to held.
    if reading.mentions > 0 || reading.plain.iter().any(|&word| LEXICON.you.contains(reading.words[word].text())) {
        reasons.iter_mut().filter(|it| it.kind == Kind::Harassment && it.severity < 3).for_each(|it| it.severity += 1);
    }
    reasons.sort_by_key(|it| std::cmp::Reverse(it.severity));
    let level = LEXICON.levels[rules.level as usize];
    let action = |it: &Reason| {
        rules.kinds[it.kind as usize].unwrap_or(match it.severity {
            severity if severity >= level.block => Action::Block,
            severity if severity >= level.hold => Action::Hold,
            _ => Action::Allow,
        })
    };
    Verdict {
        action: reasons.iter().map(action).max_by_key(|action| *action as u8).unwrap_or(Action::Allow),
        severity: reasons.first().map_or(0, |it| it.severity),
        reasons,
    }
}

/// Whether a word of two letters or more is said over and over.
fn repeats(reading: &Reading) -> bool {
    let mut times = HashMap::new();
    let words = reading.plain.iter().map(|&word| reading.words[word].text()).filter(|word| word.chars().nth(1).is_some());
    reading.plain.len() >= LEXICON.limits.repeat
        && words.map(|word| *times.entry(word).and_modify(|n| *n += 1).or_insert(1)).any(|n: usize| n >= LEXICON.limits.repeat)
}

fn checked_name(name: &str, turned: bool, rules: &Rules) -> Option<Unfit> {
    let spelled = spelled(name, turned);
    let reading = LEXICON.read(&spelled);
    if reading.plain.is_empty() {
        return None;
    }
    let name = LEXICON.name(&reading);
    let unfit = LEXICON.unfit(&name, |kind| rules.kinds[kind as usize] != Some(Action::Allow));
    let (kind, shown) = unfit.or_else(|| Some((Kind::Custom, rules.block.in_name(&name)?)))?;
    Some(Unfit { kind, shown })
}
