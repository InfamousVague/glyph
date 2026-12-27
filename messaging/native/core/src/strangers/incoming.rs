//! The rules applied to a batch of messages and exported to the phone for use while the app is closed.
use super::codes::code;
use super::kinds::{self, KindChoice, KindChoices, TextKind};
use super::spam::{self, SpamChoices, SpamSign, SpamVerdict};
use crate::json::{Json, Map};
use crate::running::Kept;
use crate::text::units;
use crate::{calls, json, wire};
use std::collections::{HashMap, HashSet};

wire! {
    pub struct PluginFilterChoice {
        pub key: String,
        pub fallback: bool,
        pub tab_shown: bool,
    }
    pub struct ClassificationRules {
        pub codes: bool,
        pub kinds: bool,
        pub spam: bool,
        pub choices: Vec<Kept>,
    }
    pub struct ClassifyText<'a> {
        pub thread: i64,
        pub senders: Vec<&'a str>,
        pub text: &'a str,
        pub contact: bool,
        pub group: bool,
        pub outgoing: Option<bool>,
    }
    pub struct ClassifiedText {
        pub code: Option<String>,
        pub kind: Option<TextKind>,
        pub spam: Option<SpamVerdict>,
    }
    pub struct TextSection {
        pub id: String,
        pub filter: bool,
        pub hidden: bool,
    }
    pub struct TextFiling {
        pub thread: i64,
        pub section: String,
    }
    pub struct IncomingEffects {
        pub mute: bool,
        pub read: bool,
    }
    pub struct SpamThreshold {
        pub signs: u32,
        pub spare_codes: bool,
        pub spare_short_codes: bool,
    }
    pub struct SpamSenders {
        pub keep: String,
        pub drop_from: String,
    }
}

fn words(raw: &str) -> Vec<&str> {
    raw.split([',', '\n']).map(units::trim).filter(|s| !s.is_empty()).collect()
}

struct Choices<'a>(HashMap<&'a str, &'a str>);

impl<'a> Choices<'a> {
    fn new(all: &'a [Kept]) -> Self {
        Self(all.iter().filter(|it| !it.value.is_empty()).map(|it| (it.name.as_str(), it.value.as_str())).collect())
    }

    fn flag(&self, key: &str) -> bool {
        self.0.get(key).is_none_or(|v| *v == "on")
    }

    fn words(&self, key: &str) -> Vec<&'a str> {
        words(self.0.get(key).copied().unwrap_or_default())
    }

    fn kinds(&self) -> KindChoices<'a> {
        let on = TextKind::ALL
            .iter()
            .filter_map(|&kind| {
                let id = format!("{kind:?}").to_ascii_lowercase();
                self.flag(&format!("plugin_kinds_kind_{id}")).then(|| KindChoice { kind, words: self.words(&format!("plugin_kinds_words_{id}")) })
            })
            .collect();
        let lesser = kind_threshold(self.0.get("plugin_kinds_level").copied());
        KindChoices { on, lesser, spam_first: self.flag("plugin_kinds_spam_first") }
    }

    fn spam(&self) -> SpamChoices<'a> {
        let level = self.0.get("plugin_spam_level").copied();
        let limits = spam_threshold(level, self.flag("plugin_spam_codes_lenient"), self.flag("plugin_spam_short_lenient"));
        SpamChoices {
            off: SpamSign::ALL.iter().copied().filter(|s| !self.flag(&format!("plugin_spam_rule_{s:?}").to_ascii_lowercase())).collect(),
            signs: limits.signs,
            spare_codes: limits.spare_codes,
            spare_short_codes: limits.spare_short_codes,
            strong_double: self.flag("plugin_spam_strong_double"),
            always_words: self.words("plugin_spam_always_words"),
            never_words: self.words("plugin_spam_never_words"),
            always_senders: self.words("plugin_spam_always_senders"),
            never_senders: self.words("plugin_spam_never_senders"),
        }
    }

    fn hidden(&self, section: &TextSection) -> bool {
        if !section.filter {
            return false;
        }
        let choice = plugin_filter(Some(&section.id), section.hidden, false);
        self.0.get(choice.key.as_str()).map_or(!choice.fallback, |v| *v != "on")
    }
}

fn classify(rules: &ClassificationRules, texts: Vec<ClassifyText>) -> Vec<ClassifiedText> {
    let prefs = Choices::new(&rules.choices);
    let kinds = rules.kinds.then(|| prefs.kinds());
    let spam = rules.spam.then(|| prefs.spam());
    let groups = [prefs.flag("plugin_kinds_groups"), prefs.flag("plugin_spam_groups")];
    let networks = [prefs.flag("plugin_kinds_networks"), prefs.flag("plugin_spam_networks")];
    texts
        .into_iter()
        .map(|it| {
            let check = |i: usize| text_filter_applies(it.contact, it.outgoing, it.group, it.thread, groups[i], networks[i]);
            let code = rules.codes.then(|| code(it.text)).flatten();
            let kind = kinds.as_ref().filter(|_| check(0)).and_then(|choices| kinds::kind(it.text, &it.senders, choices));
            let spam = spam.as_ref().filter(|_| check(1)).map(|choices| spam::judge(it.text, &it.senders, choices)).filter(|verdict| verdict.spam);
            ClassifiedText { code, kind, spam }
        })
        .collect()
}

fn notification(rules: &ClassificationRules, sections: &[TextSection], filed: &[TextFiling]) -> String {
    let prefs = Choices::new(&rules.choices);
    let ids = sections.iter().map(|s| s.id.as_str()).collect::<HashSet<_>>();
    let hidden = sections.iter().filter(|s| prefs.hidden(s)).map(|s| s.id.as_str()).collect::<HashSet<_>>();
    let kinds = rules.kinds.then(|| {
        let all = prefs.kinds();
        let list = all
            .on
            .into_iter()
            .map(|it| {
                let id = format!("{:?}", it.kind).to_ascii_lowercase();
                json!({"id": id.as_str(), "hide": hidden.contains(id.as_str()), "words": it.words})
            })
            .collect::<Vec<_>>();
        json!({"groups": prefs.flag("plugin_kinds_groups"),"networks": prefs.flag("plugin_kinds_networks"),
            "spamFirst": all.spam_first, "weakNeeded": i64::from(all.lesser), "list": list})
    });
    let spam = rules.spam.then(|| {
        let all = prefs.spam();
        let off: Vec<_> = all.off.iter().map(|s| format!("{s:?}").to_ascii_lowercase()).collect();
        json!({"hide": hidden.contains("spam"), "groups": prefs.flag("plugin_spam_groups"),"networks": prefs.flag("plugin_spam_networks"),
            "off": off, "base": i64::from(all.signs), "codesLenient": all.spare_codes, "shortLenient": all.spare_short_codes,
            "strongDouble": all.strong_double, "alwaysWords": all.always_words, "neverWords": all.never_words,
            "alwaysSenders": all.always_senders, "neverSenders": all.never_senders})
    });
    let known = filed.iter().filter(|it| it.section.is_empty() || ids.contains(it.section.as_str()));
    let by = Map(known.map(|it| (it.thread.to_string(), Json::Bool(hidden.contains(it.section.as_str())))).collect());
    json!({"v": 1,"kinds": kinds,"spam": spam,"filed": by}).to_string()
}

pub(crate) const QUIET_KINDS: &[&str] = &["spam", "political", "debt", "sales"];

calls! {
    now {
        /// The phone's notification filter and the list use the same preference
        /// and default. Conversations without a kind are initially visible.
        pub fn plugin_filter(id: Option<&str>, hidden: bool, leaves: bool) -> PluginFilterChoice {
            PluginFilterChoice {
                key: format!("filter_{}", id.unwrap_or("other")),
                fallback: id.is_none() || !hidden,
                tab_shown: !leaves,
            }
        }
        /// Use the same separators and whitespace as the notification classifier.
        pub fn plugin_word_display(raw: Option<&str>) -> String {
            words(raw.unwrap_or_default()).join(", ")
        }
        /// None leaves the preference alone. An empty string clears an old list.
        pub fn plugin_word_edit(typed: &str, previous: Option<&str>) -> Option<String> {
            let kept = words(typed).join("\n");
            (kept != previous.unwrap_or_default()).then_some(kept)
        }
        /// The SDK and batched classification share eligibility and strictness.
        pub fn text_filter_network(thread:i64)->bool { thread <= -(1 << 40) }
        pub fn text_filter_applies(contact:bool,outgoing:Option<bool>,group:bool,thread:i64,groups:bool,networks:bool)->bool {
            !contact && outgoing != Some(true) && (!group || groups) && (!text_filter_network(thread) || networks)
        }
        pub fn kind_threshold(level: Option<&str>) -> u32 {
            match level { Some("relaxed") => 0, Some("strict") => 1, _ => 2 }
        }
        pub fn spam_threshold(level:Option<&str>,codes:bool,short:bool)->SpamThreshold {
            let allows = !matches!(level,Some("strict"|"strictest"));
            let signs = match level { Some("relaxed")=>3,Some("strictest")=>1,_=>2 };
            SpamThreshold {signs,spare_codes:allows&&codes,spare_short_codes:allows&&short}
        }
        /// Tags in input order. The first batch can be shown before the list is drawn.
        pub fn classify_texts(rules: ClassificationRules, texts: Vec<ClassifyText>) -> Vec<ClassifiedText> {
            classify(&rules, texts)
        }
        /// Android's notify_hush preference, including the chats moved by hand.
        pub fn notification_choices(rules: ClassificationRules, sections: Vec<TextSection>, filed: Vec<TextFiling>) -> String {
            notification(&rules, &sections, &filed)
        }
        /// What the Spam and Quiet hours plugins do on arrival, after filing.
        pub fn incoming_effects(section: Option<&str>, mute_spam: bool, read_spam: bool, quiet: bool) -> IncomingEffects {
            let spam = section == Some("spam");
            let hush = section.is_some_and(|id| QUIET_KINDS.contains(&id));
            IncomingEffects { mute: (mute_spam && spam) || (quiet && hush), read: read_spam && spam }
        }
        /// The two lists after teaching the filter about a sender.
        pub fn spam_senders(keep: Vec<String>, drop_from: Vec<String>, senders: Vec<String>) -> SpamSenders {
            let (mut keep, mut drop_from) = (keep, drop_from);
            for sender in senders {
                if let Some(at) = drop_from.iter().position(|s| *s == sender) { drop_from.remove(at); }
                if !keep.contains(&sender) { keep.push(sender); }
            }
            SpamSenders { keep: keep.join("\n"), drop_from: drop_from.join("\n") }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strangers::hushes_text;

    #[test]
    fn list_filter_preferences_match_the_phone() {
        let data = Json::read(include_str!("../../vectors/plugin_remaining_v6.json")).unwrap();
        for row in data.get("filters").unwrap().list().unwrap() {
            let [id, hidden, leaves, key, fallback, shown] = row.list().unwrap() else { panic!() };
            let filter = plugin_filter(id.str(), hidden.bool().unwrap(), leaves.bool().unwrap());
            assert_eq!(filter.key, key.str().unwrap());
            assert_eq!(Some(filter.fallback), fallback.bool());
            assert_eq!(Some(filter.tab_shown), shown.bool());
        }
    }

    #[test]
    fn custom_words_use_the_same_separators_as_the_settings_field() {
        let data = Json::read(include_str!("../../vectors/plugin_composer_v3.json")).unwrap();
        for row in data.get("settings").unwrap().list().unwrap() {
            let [typed, prior, kept] = row.list().unwrap() else { panic!() };
            assert_eq!(plugin_word_edit(typed.str().unwrap(), prior.str()).as_deref(), kept.str());
            let normalized = kept.str().or_else(|| prior.str()).unwrap_or_default();
            assert_eq!(plugin_word_display(typed.str()), normalized.replace('\n', ", "));
        }
    }

    #[test]
    fn direct_kind_choices_match_the_notification_classifier() {
        let data = Json::read(include_str!("../../vectors/plugin_gate_v3.json")).unwrap();
        for row in data.get("kinds").unwrap().list().unwrap() {
            let [level, count] = row.list().unwrap() else { panic!() };
            assert_eq!(Some(i64::from(kind_threshold(level.str()))), count.int());
        }
    }

    #[test]
    fn direct_plugin_rules_match_batch_classification() {
        let data = Json::read(include_str!("../../vectors/plugin_inputs_v3.json")).unwrap();
        for (i, row) in data.get("filters").unwrap().list().unwrap().iter().enumerate() {
            let bit = |n: usize| i & (1usize << n) != 0;
            let thread = -(1 << 40) + i64::from(!bit(4));
            assert_eq!(Some(text_filter_applies(bit(0), Some(bit(1)), bit(2), thread, bit(3), bit(5))), row.bool());
        }
        for row in data.get("rules").unwrap().list().unwrap() {
            let [level, signs, allows] = row.list().unwrap() else { panic!() };
            let got = spam_threshold(level.str(), true, true);
            assert_eq!(Some(i64::from(got.signs)), signs.int());
            assert_eq!(Some(got.spare_codes), allows.bool());
            assert_eq!(Some(got.spare_short_codes), allows.bool());
        }
    }

    #[test]
    fn the_first_batch_and_phone_read_the_same_choices() {
        let rules = ClassificationRules {
            codes: true,
            kinds: true,
            spam: true,
            choices: vec![Kept { name: "plugin_kinds_words_political".into(), value: "first, voteforme\nthird".into() }],
        };
        let message = ClassifyText { thread: 11, senders: vec![], text: "voteforme", contact: false, group: false, outgoing: None };
        let tags = classify_texts(rules.clone(), vec![message.clone(), ClassifyText { contact: true, ..message.clone() }]);
        assert_eq!(tags[0].kind, Some(TextKind::Political));
        assert_eq!(tags[1].kind, None);
        let hidden = TextSection { id: "political".into(), filter: true, hidden: true };
        let own = TextFiling { thread: 10, section: String::new() };
        let pref = notification_choices(rules, vec![hidden], vec![own]);
        assert!(hushes_text(&pref, 11, vec![], false, true, message.text));
        assert!(!hushes_text(&pref, 10, vec![], false, true, message.text));
        assert!(!hushes_text(&pref, 11, vec![], false, true, "voteforme verification code: 482913"));
    }
}
