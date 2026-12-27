//! What a model on a moderator's device is asked about a held message, and how its answer is read. It only advises:
//! nothing it says takes a message away. The host asks it, and never one that is not on the device itself.
use super::{Kind, Verdict};
use crate::text::units;
use crate::{names, wire};

names! {
    /// What a model makes of a held message.
    pub enum Opinion {
        /// It breaks no rule: a word quoted, reclaimed or meant in another sense.
        Fine,
        Breaks,
        Unsure,
    }
}

wire! {
    /// A model's answer.
    pub struct Review {
        pub opinion: Opinion,
        /// In a sentence.
        pub why: String,
    }
}

/// The question every model is asked. One word first, so that the answer is read alike from any of them.
pub const QUESTION: &str = "You check messages from a group chat that a word filter flagged. Decide whether the message really breaks the rules: \
    slurs or hate against people for who they are, abuse aimed at someone, threats, urging someone to hurt themselves, \
    sexual harassment, or scams. Quoting or discussing such words, condemning them, words used in another sense, jokes \
    with no one targeted, and ordinary swearing do not break the rules. \
    Answer with one word, FINE, BREAKS or UNSURE, then a dash and one short sentence saying why.";

fn in_words(kind: Kind) -> &'static str {
    match kind {
        Kind::Slur => "a slur",
        Kind::Hate => "hate against a group",
        Kind::Threat => "a threat",
        Kind::SelfHarm => "urging someone to hurt themselves",
        Kind::Harassment => "abuse aimed at someone",
        Kind::Sexual => "sexual harassment",
        Kind::Profanity => "swearing",
        Kind::Spam => "spam or a scam",
        Kind::Custom => "one of the space's own words",
    }
}

/// What it is asked it about: what was found, then the message.
pub fn prompt(text: &str, verdict: &Verdict) -> String {
    let mut found: Vec<_> = Vec::new();
    for words in verdict.reasons.iter().map(|reason| in_words(reason.kind)) {
        if !found.contains(&words) {
            found.push(words);
        }
    }
    format!("The filter flagged it for: {}.\nMessage:\n{text}", found.join(", "))
}

/// A model's answer: its first word, and the first line of what follows as why. None where it gave none of the three.
pub fn review(said: &str) -> Option<Review> {
    let sign = |c: char| !c.is_ascii_alphanumeric() && c != '_';
    let said = units::trim(said).trim_start_matches(sign);
    let (word, rest) = said.split_at(said.find(sign).unwrap_or(said.len()));
    let opinion = Opinion::named(word)?;
    let why = units::trim(rest.trim_start_matches(sign)).split('\n').next().unwrap_or_default();
    let why = if units::length(why) > 200 { format!("{}…", units::cut(why, 199)) } else { why.into() };
    Some(Review { opinion, why })
}
