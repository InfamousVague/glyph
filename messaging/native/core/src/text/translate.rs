//! Language choices, which texts to translate and when to ask the device again.
use crate::strangers::sign_in_code;
use crate::text::{is_gap, units};
use crate::time::SECOND;

const FETCHING: i64 = 4 * SECOND;
const WIFI: i64 = 30 * SECOND;
const RETRY: i64 = 20 * SECOND;
use crate::{calls, names, patterns, wire};
#[rustfmt::skip]
const LANGUAGES: &[(&str,&str,&str)] = &[
    ("af", "Afrikaans", "Afrikaans"),
    ("ar", "Arabic", "العربية"),
    ("be", "Belarusian", "Беларуская"),
    ("bg", "Bulgarian", "Български"),
    ("bn", "Bengali", "বাংলা"),
    ("ca", "Catalan", "Català"),
    ("cs", "Czech", "Čeština"),
    ("cy", "Welsh", "Cymraeg"),
    ("da", "Danish", "Dansk"),
    ("de", "German", "Deutsch"),
    ("el", "Greek", "Ελληνικά"),
    ("en", "English", "English"),
    ("eo", "Esperanto", "Esperanto"),
    ("es", "Spanish", "Español"),
    ("et", "Estonian", "Eesti"),
    ("fa", "Persian", "فارسی"),
    ("fi", "Finnish", "Suomi"),
    ("fr", "French", "Français"),
    ("ga", "Irish", "Gaeilge"),
    ("gl", "Galician", "Galego"),
    ("gu", "Gujarati", "ગુજરાતી"),
    ("he", "Hebrew", "עברית"),
    ("hi", "Hindi", "हिन्दी"),
    ("hr", "Croatian", "Hrvatski"),
    ("ht", "Haitian Creole", "Kreyòl ayisyen"),
    ("hu", "Hungarian", "Magyar"),
    ("id", "Indonesian", "Bahasa Indonesia"),
    ("is", "Icelandic", "Íslenska"),
    ("it", "Italian", "Italiano"),
    ("ja", "Japanese", "日本語"),
    ("ka", "Georgian", "ქართული"),
    ("kn", "Kannada", "ಕನ್ನಡ"),
    ("ko", "Korean", "한국어"),
    ("lt", "Lithuanian", "Lietuvių"),
    ("lv", "Latvian", "Latviešu"),
    ("mk", "Macedonian", "Македонски"),
    ("mr", "Marathi", "मराठी"),
    ("ms", "Malay", "Bahasa Melayu"),
    ("mt", "Maltese", "Malti"),
    ("nl", "Dutch", "Nederlands"),
    ("no", "Norwegian", "Norsk"),
    ("pl", "Polish", "Polski"),
    ("pt", "Portuguese", "Português"),
    ("ro", "Romanian", "Română"),
    ("ru", "Russian", "Русский"),
    ("sk", "Slovak", "Slovenčina"),
    ("sl", "Slovenian", "Slovenščina"),
    ("sq", "Albanian", "Shqip"),
    ("sv", "Swedish", "Svenska"),
    ("sw", "Swahili", "Kiswahili"),
    ("ta", "Tamil", "தமிழ்"),
    ("te", "Telugu", "తెలుగు"),
    ("th", "Thai", "ไทย"),
    ("tl", "Tagalog", "Tagalog"),
    ("tr", "Turkish", "Türkçe"),
    ("uk", "Ukrainian", "Українська"),
    ("ur", "Urdu", "اردو"),
    ("vi", "Vietnamese", "Tiếng Việt"),
    ("zh", "Chinese", "中文"),
];

patterns! {
    LINK = r"(?i)(?:https?://|www\.)\S+";
    EMAIL = r"\S+@\S+\.\S+";
    HANDLE = r"[@#][\w.]+";
    SHORT = r":[a-z0-9_+-]+:";
    DIGITS = r"\S*\d\S*";
}

fn base(tag: &str) -> Option<&'static str> {
    let tag = tag.split(['-', '_']).next()?.to_ascii_lowercase();
    let tag = match tag.as_str() {
        "nb" | "nn" => "no",
        "fil" => "tl",
        "iw" => "he",
        "in" => "id",
        "ji" => "yi",
        it => it,
    };
    LANGUAGES.iter().find(|it| it.0 == tag).map(|it| it.0)
}

pub fn worth(text: &str) -> bool {
    let text = units::trim(text);
    if text.is_empty() || units::length(text) > 4000 {
        return false;
    }
    let mut s: String = text.chars().map(|c| if is_gap(c) { ' ' } else { c }).collect();
    for pattern in [&LINK, &EMAIL, &HANDLE, &SHORT, &DIGITS] {
        for range in pattern.all(&s).into_iter().rev() {
            s.replace_range(range, " ");
        }
    }
    let (mut visible, mut letters, mut unspaced, mut words, mut run) = (0, 0, 0, 0, 0);
    for c in s.chars() {
        if c != ' ' {
            visible += c.len_utf16();
        }
        if matches!(c, '぀'..='ヿ' | '㐀'..='䶿' | '一'..='鿿' | '가'..='힯' | '฀'..='๿') {
            unspaced += 1;
        }
        if super::letters::is_letter(c) {
            letters += 1;
            run += 1;
            if run == 2 {
                words += 1;
            }
        } else {
            run = 0;
        }
    }
    letters > 0
        && letters * 2 >= visible
        && (unspaced >= 4 || words >= 3 || letters >= 12 || words >= 2 && letters >= 8 && !text.bytes().any(|b| b.is_ascii_digit()))
}

names! {
    pub enum TranslationProvider { Apple, Phone, Unavailable }
    pub enum TranslationMenu { None, Ask, ShowOriginal, ShowTranslation }
    pub enum TranslationNote { Done, Fetching, Wifi, Same, Unknown, Unsupported, Unavailable, NeedsModel, Offline, Failed, Retry }
}
wire! {
    pub struct TranslationWaits {
        pub fetching: i64,
        pub wifi: i64,
        pub retry: i64,
    }
    pub struct TranslationModel {
        pub tag: String,
        pub downloaded: bool,
        pub fetching: bool,
    }
    pub struct TranslationModelRow {
        pub tag: String,
        pub busy: bool,
        pub delete: bool,
    }
    pub struct TranslationLanguage {
        pub tag: String,
        pub english: String,
        pub native_name: String,
    }
    pub struct TranslationInput<'a> {
        pub text: &'a str,
        pub outgoing: Option<bool>,
        pub has_id: bool,
        pub can_translate: bool,
        pub auto: bool,
        pub asked: bool,
        pub held: bool,
        pub translated: bool,
        pub flipped: bool,
    }
    pub struct TranslationDecision {
        pub request: bool,
        pub words: Option<String>,
        pub menu: TranslationMenu,
    }
    pub struct TranslationView {
        pub note: TranslationNote,
        pub words: String,
        pub again: Option<i64>,
    }
}

fn known(raw: &str) -> Vec<String> {
    raw.split([',', '\n']).filter_map(|word| translation_tag(word, true)).collect()
}

calls! {
    now {
        pub fn translation_waits() -> TranslationWaits {
            TranslationWaits { fetching: FETCHING, wifi: WIFI, retry: RETRY }
        }
        pub fn translation_known(raw: &str) -> Vec<String> {
            known(raw)
        }
        pub fn translation_knows(raw: &str, tag: &str, on: bool) -> String {
            let mut tags=vec![];
            for item in known(raw).into_iter().chain(on.then(||tag.to_owned())) {
                if (on || item != tag) && !tags.contains(&item) { tags.push(item); }
            }
            tags.join("\n")
        }
        pub fn translation_models(models: Vec<TranslationModel>, target: &str) -> Vec<TranslationModelRow> {
            models.into_iter().filter(|m| m.downloaded || m.fetching).map(|m|TranslationModelRow {
                delete: m.downloaded && m.tag != "en" && m.tag != target, busy: !m.downloaded, tag: m.tag,
            }).collect()
        }
        pub fn translation_find(query: &str) -> Vec<String> {
            let q=units::trim(query).to_lowercase();
            let mut rows=LANGUAGES.iter().copied().filter(|(tag,english,native)|{
                q.is_empty() || *tag == q || english.to_lowercase().contains(&q) || native.to_lowercase().contains(&q)
            }).collect::<Vec<_>>();
            rows.sort_by(|a,b|units::order(a.1,b.1));
            rows.into_iter().map(|row|row.0.to_owned()).collect()
        }
        /// The models available on a phone, in display order.
        pub fn translation_languages() -> Vec<TranslationLanguage> {
            LANGUAGES.iter().map(|&(tag, english, local)| TranslationLanguage { tag: tag.into(), english: english.into(), native_name: local.into() }).collect()
        }
        /// A model's tag, from a language code or a name that was typed.
        pub fn translation_tag(said: &str, names: bool) -> Option<String> {
            let lower = units::trim(said).to_lowercase();
            base(&lower).or_else(|| LANGUAGES.iter().find(|it| names && (it.1.to_lowercase() == lower || it.2.to_lowercase() == lower)).map(|it| it.0)).map(Into::into)
        }
        /// The device locale can name a language without a downloadable model.
        /// Preserve it here, deferring model selection to translation_target.
        pub fn translation_device_language(language: &str) -> String {
            let code = language.to_lowercase();
            if code.is_empty() || code == "und" { "en".into() } else { translation_tag(&code, false).unwrap_or(code) }
        }
        pub fn translation_provider(apple: bool, texts: bool) -> TranslationProvider {
            use TranslationProvider::*;
            match (apple, texts) {
                (true, _) => Apple,
                (false, true) => Phone,
                _ => Unavailable,
            }
        }
        /// The chosen model with the device's own language as fallback.
        pub fn translation_target(chosen: Option<&str>, language: Option<&str>) -> String {
            chosen.and_then(base).or_else(|| language.and_then(base)).unwrap_or("en").into()
        }
        /// Whether there are enough words to identify their language.
        pub fn translation_worth(text: &str) -> bool {
            worth(text)
        }
        /// Whether to translate automatically and which action to put in the message menu.
        pub fn translation_decision(input: TranslationInput) -> TranslationDecision {
            use TranslationMenu as Menu;
            let TranslationInput { text, outgoing, has_id, can_translate, auto, asked, held, translated, flipped } = input;
            let words = units::trim(text);
            let incoming = outgoing == Some(false);
            let automatic = incoming && auto && worth(words) && sign_in_code(words).is_none();
            let request = incoming && can_translate && !words.is_empty() && (asked || automatic);
            let menu = match () {
                _ if !incoming || !has_id => Menu::None,
                _ if translated && flipped => Menu::ShowTranslation,
                _ if translated => Menu::ShowOriginal,
                _ if held || asked || words.is_empty() || automatic => Menu::None,
                _ => Menu::Ask,
            };
            TranslationDecision { request, words: request.then(|| words.to_owned()), menu }
        }
        /// A device translation, a progress note, or another try after a wait in milliseconds.
        pub fn translation_view(original: &str, state: &str, text: Option<&str>, asked: bool) -> Option<TranslationView> {
            use TranslationNote::*;
            let words = units::trim(text.unwrap_or_default());
            let (note, again) = match state {
                "done" if words.is_empty() || words == original => return None,
                "done" => (Done, None),
                "fetching" => (Fetching, Some(FETCHING)),
                "waiting-wifi" => (Wifi, Some(WIFI)),
                "same" | "und" | "unsupported" | "needs-model" if !asked => return None,
                "same" => (Same, None),
                "und" => (Unknown, None),
                "unsupported" => (Unsupported, None),
                "needs-model" => (NeedsModel, None),
                _ if !asked => (Retry, Some(RETRY)),
                "offline" => (Offline, Some(RETRY)),
                "unavailable" => (Unavailable, Some(RETRY)),
                _ => (Failed, Some(RETRY)),
            };
            Some(TranslationView { note, words: if note == Done { words } else { original }.into(), again })
        }
    }
}

#[cfg(test)]
mod picker_tests {
    use super::*;
    use crate::json::Json;

    #[test]
    fn device_languages_and_backends_match_the_host() {
        let data = Json::read(include_str!("../../vectors/plugin_host_v3.json")).unwrap();
        for row in data.get("locales").unwrap().list().unwrap() {
            let [code, expected] = row.list().unwrap() else { panic!() };
            assert_eq!(translation_device_language(code.str().unwrap()), expected.str().unwrap());
        }
        for row in data.get("providers").unwrap().list().unwrap() {
            let [apple, texts, available, name] = row.list().unwrap() else { panic!() };
            let route = translation_provider(apple.bool().unwrap(), texts.bool().unwrap());
            assert_eq!(Some(route), TranslationProvider::named(name.str().unwrap()));
            assert_eq!(Some(route != TranslationProvider::Unavailable), available.bool());
        }
    }

    #[test]
    fn language_picker_matches_the_phone() {
        let data = Json::read(include_str!("../../vectors/plugin_dispatch_v1.json")).unwrap();
        for row in data.get("langs").unwrap().list().unwrap() {
            let [query, want] = row.list().unwrap() else { panic!() };
            assert_eq!(Json::from(translation_find(query.str().unwrap())), *want);
        }
        assert_eq!(translation_knows(" es,FR,Spanish\nnot a language", "de", true), "es\nfr\nde");
        assert_eq!(translation_knows("es,fr,es", "es", false), "fr");
    }
}
