//! Android's notifications: none for a text the list hides.
use super::codes;
use super::kinds::{self, KindChoice, KindChoices, TextKind};
use super::spam::{self, SpamChoices, SpamSign};
use serde::Deserialize;
use std::collections::HashMap;

/// What the person has chosen, as lib/plugins/notify_hush.dart writes it. A part is missing where its plugin is off. The
/// names are kept in Android's preferences, where an app that has just been updated finds what the last one wrote.
#[derive(Deserialize)]
struct Choices {
    kinds: Option<Kinds>,
    spam: Option<Spam>,
    /// The chats filed by hand, by their numbers: whether each is filed where the list hides it.
    #[serde(default)]
    filed: HashMap<String, bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Kinds {
    groups: bool,
    networks: bool,
    weak_needed: u32,
    spam_first: bool,
    list: Vec<Kind>,
}

#[derive(Deserialize)]
struct Kind {
    id: String,
    hide: bool,
    words: Vec<String>,
    /// Only versions up to 0.16.6 wrote it, and every word as a pattern of itself.
    strong: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Spam {
    hide: bool,
    groups: bool,
    networks: bool,
    #[serde(default)]
    off: Vec<String>,
    /// The signs that are looked for, as versions up to 0.16.6 wrote them in place of `off`. They wrote every word as a
    /// pattern of itself.
    rules: Option<Vec<Rule>>,
    base: u32,
    codes_lenient: bool,
    short_lenient: bool,
    strong_double: bool,
    always_words: Vec<String>,
    never_words: Vec<String>,
    always_senders: Vec<String>,
    never_senders: Vec<String>,
}

#[derive(Deserialize)]
struct Rule {
    id: String,
}

impl Choices {
    /// What an older version wrote, as this one does: the app may not have been opened since the update.
    fn renew(&mut self) {
        let plain = |words: &mut Vec<String>| words.iter_mut().for_each(|word| *word = unescaped(word));
        for kind in self.kinds.iter_mut().flat_map(|all| &mut all.list).filter(|kind| kind.strong.is_some()) {
            plain(&mut kind.words);
        }
        let Some(spam) = &mut self.spam else { return };
        let Some(rules) = spam.rules.take() else { return };
        let looked_for = |sign: &SpamSign| rules.iter().any(|rule| SpamSign::named(&rule.id) == Some(*sign));
        spam.off = SpamSign::ALL.iter().filter(|sign| !looked_for(sign)).map(|sign| format!("{sign:?}")).collect();
        plain(&mut spam.always_words);
        plain(&mut spam.never_words);
    }
}

/// A word as it was typed, from the pattern of it that Dart's `RegExp.escape` made.
fn unescaped(pattern: &str) -> String {
    let (mut word, mut rest) = (String::with_capacity(pattern.len()), pattern.chars());
    while let Some(c) = rest.next() {
        word.extend(if c == '\\' { rest.next() } else { Some(c) });
    }
    word
}

pub fn hushes(choices: &str, thread: i64, senders: &[&str], group: bool, stranger: bool, text: &str) -> bool {
    let Ok(mut choices) = serde_json::from_str::<Choices>(choices) else { return false };
    choices.renew();
    if let Some(&hidden) = choices.filed.get(&thread.to_string()) {
        return hidden;
    }
    // A sign-in code is in the Codes section, whatever else it is.
    if !stranger || text.trim().is_empty() || codes::code(text).is_some() {
        return false;
    }
    // A chat of another network has a number this low (lib/sms.dart).
    let network = thread <= -(1 << 40);
    let looks = |groups: bool, networks: bool| (groups || !group) && (networks || !network);
    if let Some(all) = choices.kinds.filter(|all| looks(all.groups, all.networks)) {
        let on = all.list.iter().filter_map(|one| Some(KindChoice { kind: TextKind::named(&one.id)?, words: lent(&one.words) }));
        let kind = kinds::kind(text, senders, &KindChoices { on: on.collect(), lesser: all.weak_needed, spam_first: all.spam_first });
        if let Some(kind) = kind {
            return all.list.iter().any(|one| one.hide && TextKind::named(&one.id) == Some(kind));
        }
    }
    choices.spam.filter(|all| all.hide && looks(all.groups, all.networks)).is_some_and(|all| {
        let own = SpamChoices {
            off: all.off.iter().filter_map(|id| SpamSign::named(id)).collect(),
            signs: all.base,
            spare_codes: all.codes_lenient,
            spare_short_codes: all.short_lenient,
            strong_double: all.strong_double,
            always_words: lent(&all.always_words),
            never_words: lent(&all.never_words),
            always_senders: lent(&all.always_senders),
            never_senders: lent(&all.never_senders),
        };
        spam::judge(text, senders, &own).spam
    })
}

fn lent(words: &[String]) -> Vec<&str> {
    words.iter().map(String::as_str).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_told_of_unless_the_list_hides_it() {
        let choices = r#"{"kinds": {"groups": false, "networks": true, "spamFirst": true, "weakNeeded": 2, "list": [
            {"id": "political", "hide": true, "words": ["rivera"]}, {"id": "deliveries", "hide": false, "words": []}]},
            "spam": {"hide": true, "groups": true, "networks": true, "base": 2, "codesLenient": true, "shortLenient": true,
            "strongDouble": true, "alwaysWords": ["crypto club"], "neverWords": [], "alwaysSenders": [], "neverSenders": []},
            "filed": {"41": false, "42": true}}"#;
        let hushed = |thread, group, text| hushes(choices, thread, &["+15559870001"], group, true, text);
        assert!(hushed(7, false, "Paid for by Friends of Pat"));
        assert!(hushed(7, false, "Vote RIVERA"));
        assert!(!hushed(7, true, "Paid for by Friends of Pat"), "groups aren't looked at");
        assert!(!hushed(41, false, "Paid for by Friends of Pat"), "filed where it is shown");
        assert!(hushed(42, false, "See you at 7"), "filed where it is hidden");
        assert!(!hushed(7, false, "Your package is out for delivery"));
        assert!(hushed(7, false, "Your package is held, pay the fee now: usps.top/x"), "spam, and no delivery");
        assert!(hushed(7, false, "Join our crypto club"));
        assert!(!hushed(7, false, "Paid for by Friends of Pat. Your code is 482913"));
        assert!(!hushes(choices, 7, &["+15559870001"], false, false, "Paid for by Friends of Pat"), "a contact");
        assert!(!hushes("", 7, &["+15559870001"], false, true, "Paid for by Friends of Pat"));
    }

    #[test]
    fn choices_from_before_the_update_count_until_the_app_is_opened() {
        // As 0.16.6 wrote them: the signs that are on, and each word as a pattern of itself.
        let choices = r#"{"v": 1, "kinds": {"groups": true, "networks": true, "spamFirst": true, "weakNeeded": 2, "list": [
            {"id": "political", "hide": true, "notSpam": false, "strong": ["paid for by"], "weak": [], "words": ["st\\. mark's"]}]},
            "spam": {"hide": true, "groups": true, "networks": true, "base": 1, "codesLenient": false, "shortLenient": false,
            "strongDouble": false, "rules": [{"id": "prize", "words": ["you won"], "sender": "", "strong": false}],
            "alwaysWords": ["50% off \\(today\\)"], "neverWords": ["dr\\. lee"], "alwaysSenders": [], "neverSenders": []}, "filed": {}}"#;
        let hushed = |text| hushes(choices, 7, &["+15559870001"], false, true, text);
        assert!(hushed("You have won a prize, claim it"));
        assert!(!hushed("See usps.top/x"), "the sign for links was switched off");
        assert!(hushed("Everything is 50% off (today)"));
        assert!(!hushed("Dr. Lee: you have won a prize"));
        assert!(hushed("Come and vote at St. Mark's"));
    }
}
