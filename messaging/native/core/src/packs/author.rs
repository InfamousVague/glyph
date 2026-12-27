//! Preparing a submission. The saved draft keeps only the fields the person touched over the next file.
//! The checker, author command and reviewer all consume the same bytes.
use super::{
    asks,
    format::{self, Asked},
    names::version,
};
use crate::{calls, json::Json, wire};
use std::collections::HashSet;

wire! {
    pub struct AuthorIssue {
        pub code: String,
        pub path: String,
        pub section: String,
    }
    pub struct AuthorCheck {
        pub valid: bool,
        pub issues: Vec<AuthorIssue>,
        pub more: u32,
        pub canonical: Option<Vec<u8>>,
        pub sha256: Option<String>,
    }
    pub struct AuthorVersion {
        pub next: String,
        pub bump: bool,
        pub suggested: String,
    }
    pub struct AuthorEarlier {
        pub plugin: String,
        pub shots: Vec<String>,
        pub listed: bool,
        pub approved: bool,
    }
    pub struct AuthorDraft {
        /// The same fields as the saved draft. New pictures stay on the device.
        pub fields: String,
        pub keep: Vec<String>,
        pub own_shots: bool,
    }
    pub struct AuthorForm {
        /// A submission, including its unchanged rules.
        pub merged: String,
        pub check: AuthorCheck,
        pub version_needed: bool,
        pub news_needed: bool,
        pub notes_problem: Option<String>,
        pub ready: bool,
    }
}

pub(super) fn field(path: &str) -> &str {
    path.split(['.', '[']).next().unwrap_or_default()
}

fn section(path: &str) -> &'static str {
    match field(path) {
        "name" | "tagline" | "description" | "icon" | "symbol" | "hue" | "shelf" | "labels" => "listed",
        "version" | "whatsNew" | "support" | "minApp" => "version",
        "shots" => "shots",
        "developer" => "send",
        _ => "plugin",
    }
}

fn check(bytes: &[u8], app: &str, submission: bool) -> AuthorCheck {
    let result = format::read(bytes, Asked { app, to_send: submission });
    let (canonical, sha256) = result.canonical.unzip();
    let issues = result.issues.into_iter().map(|i| AuthorIssue { section: section(&i.path).into(), code: i.code.into(), path: i.path }).collect();
    AuthorCheck { valid: result.pack.is_some(), issues, more: result.more as u32, canonical, sha256 }
}

fn next(v: &str) -> String {
    match version(v) {
        Some([a, b, c]) if c < 99_999 => format!("{a}.{b}.{}", c + 1),
        _ => v.into(),
    }
}
fn bump(v: &str, current: Option<&str>) -> bool {
    version(v).zip(current.and_then(version)).is_some_and(|(a, b)| a <= b)
}
fn proposed(v: &str, current: Option<&str>, approved: bool) -> AuthorVersion {
    let next = next(v);
    let resubmitting = if approved { next.as_str() } else { v };
    let suggested = match current {
        Some(cur) if bump(resubmitting, current) => self::next(cur),
        _ => resubmitting.into(),
    };
    AuthorVersion { next, bump: bump(v, current), suggested }
}
fn values<'a>(json: &'a Json, key: &str) -> &'a [Json] {
    json.get(key).and_then(Json::list).unwrap_or_default()
}

fn open(
    base: &str,
    draft: Option<&str>,
    current: Option<&str>,
    start: Option<&str>,
    from: Option<AuthorEarlier>,
    earlier: Vec<AuthorEarlier>,
) -> Option<AuthorDraft> {
    let base = format::json(base.as_bytes()).ok()?;
    let id = base.get_str("id")?;
    let saved = draft.and_then(Json::read).filter(|d| d.get_str("packId") == Some(id)).unwrap_or_default();
    let changed = values(&saved, "changed").iter().filter_map(Json::str).collect::<HashSet<_>>();
    let mut fields = saved.clone().into_map();
    fields.set("packId", id);
    for key in ["name", "tagline", "description", "icon", "hue", "shelf", "labels", "version", "whatsNew", "support"] {
        if changed.contains(key) && (matches!(key, "icon" | "labels" | "whatsNew" | "support") || saved.get_str(key).is_some()) {
            continue;
        }
        let mut value = base.get(key).cloned().unwrap_or_default();
        if key == "version" {
            let suggested = proposed(value.str()?, current, false).suggested;
            value = Json::from(start.unwrap_or(&suggested));
        }
        fields.set(key, value);
    }
    let own_shots = changed.contains("shots");
    let keep = if own_shots {
        vec![]
    } else {
        let holders = from.iter().chain(&earlier).filter(|h| h.plugin == id);
        let known = holders.clone().flat_map(|h| h.shots.iter().map(String::as_str)).collect::<HashSet<_>>();
        let named =
            values(&base, "shots").iter().filter_map(Json::str).filter(|sha| known.contains(sha)).take(4).map(String::from).collect::<Vec<_>>();
        if !named.is_empty() {
            named
        } else {
            from.as_ref()
                .filter(|h| h.plugin == id)
                .or_else(|| holders.into_iter().find(|h| (h.listed || h.approved) && !h.shots.is_empty()))
                .into_iter()
                .flat_map(|h| h.shots.iter())
                .take(4)
                .cloned()
                .collect()
        }
    };
    Some(AuthorDraft { fields: Json::Map(fields).to_string(), keep, own_shots })
}

fn merged(base: &str, draft: &Json, user: Option<&str>, shots: Vec<String>) -> Option<String> {
    let source = format::json(base.as_bytes()).ok()?;
    if source.get_str("id")? != draft.get_str("packId")? {
        return None;
    }
    let mut all = source.into_map();
    for key in ["name", "tagline", "version", "support"] {
        all.set(key, draft.get_str(key).unwrap_or_default().trim());
    }
    for key in ["hue", "shelf", "labels"] {
        all.set(key, draft.get(key).cloned().unwrap_or_default());
    }
    for key in ["description", "whatsNew"] {
        let words = asks::words(draft.get_str(key).unwrap_or_default());
        if key == "whatsNew" && words.is_empty() {
            all.remove(key);
        } else {
            all.set(key, words);
        }
    }
    if let Some(icon) = draft.get_str("icon") {
        all.set("icon", icon);
    } else {
        all.remove("icon");
    }
    if let Some(user) = user {
        all.set("developer", user);
    }
    all.set("shots", shots);
    Some(Json::Map(all).to_string())
}

calls! {
    now {
        /// Check a file or the bytes a reviewer received. Only valid packs can be signed.
        pub fn author_check(bytes:&[u8], app:&str, submission:bool) -> AuthorCheck {
            check(bytes,app,submission)
        }
        pub fn author_version(value:&str, current:Option<&str>, approved:bool) -> AuthorVersion {
            proposed(value,current,approved)
        }
        /// Take edits from a saved draft only for the same plugin. The rest comes from its new file.
        pub fn author_open(base:&str, draft:Option<&str>, current:Option<&str>, start:Option<&str>, from:Option<AuthorEarlier>, earlier:Vec<AuthorEarlier>) -> Option<AuthorDraft> {
            open(base,draft,current,start,from,earlier)
        }
        pub fn author_form(base:&str, fields:&str, user:Option<&str>, shots:Vec<String>, app:&str, current:Option<&str>, available:bool) -> Option<AuthorForm> {
            let draft = Json::read(fields)?;
            let merged = merged(base,&draft,user,shots)?;
            let check = check(merged.as_bytes(),app,true);
            let version_needed = bump(draft.get_str("version").unwrap_or_default().trim(),current);
            let news_needed = current.is_some() && draft.get_str("whatsNew").is_none_or(|s|s.trim().is_empty());
            let notes = asks::words(draft.get_str("notes").unwrap_or_default());
            let notes_problem = asks::check_words(&notes,1000).err().map(String::from);
            let ready = available && check.valid && check.canonical.is_some() && !version_needed && !news_needed
                && notes_problem.is_none() && user.is_some() && draft.get("agree").and_then(Json::bool)==Some(true);
            Some(AuthorForm {merged,check,version_needed,news_needed,notes_problem,ready})
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edits_belong_to_one_plugin_and_kept_shots_to_its_own_history() {
        let source = r#"{"id":"demo","version":"1.0.0","name":"New","icon":"file","shots":["unknown","mine"]}"#;
        let draft = r#"{"packId":"demo","changed":["name","icon"],"name":"Edited","version":"0.1.0","icon":null}"#;
        let earlier = AuthorEarlier { plugin: "demo".into(), shots: vec!["mine".into(), "more".into()], listed: true, approved: true };
        let d = open(source, Some(draft), Some("1.0.2"), None, None, vec![earlier]).unwrap();
        assert_eq!(d.keep, ["mine"]);
        let fields = Json::read(&d.fields).unwrap();
        assert_eq!(fields.get_str("version"), Some("1.0.3"));
        assert_eq!(fields.get_str("name"), Some("Edited"));
        assert_eq!(fields.get_str("icon"), None);
        let other = open(source, Some(&draft.replace("demo", "other")), None, None, None, vec![]).unwrap();
        assert_eq!(Json::read(&other.fields).unwrap().get_str("name"), Some("New"));
        assert!(other.keep.is_empty());
    }
    #[test]
    fn merge_preserves_rules_and_normalizes_windows_text() {
        let base = r#"{"id":"test","rules":{"x":2},"icon":"old","whatsNew":"old"}"#;
        let d = crate::json!({"packId":"test","name":" Name ","description":"\r\nA\r\nB ","whatsNew":" "});
        let v = Json::read(&merged(base, &d, Some("author"), vec![]).unwrap()).unwrap();
        assert_eq!(v.get_str("name"), Some("Name"));
        assert_eq!(v.get_str("developer"), Some("author"));
        assert_eq!(v.get_str("description"), Some("A\nB"));
        assert_eq!(v.get("rules").unwrap().to_string(), r#"{"x":2}"#);
        assert!(v.get("icon").is_none() && v.get("whatsNew").is_none());
    }
    #[test]
    fn malformed_or_full_versions_remain_the_authors_choice() {
        assert_eq!(next("2.3.99999"), "2.3.99999");
        assert!(!bump("1.01.1", Some("2.0.1")));
        assert_eq!(proposed("2.1.0", Some("2.2.0"), true).suggested, "2.2.1");
    }
}
