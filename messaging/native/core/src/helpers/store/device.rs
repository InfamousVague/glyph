//! Device effects for helper_store_test.dart, helper_start_test.dart, and the
//! signed-out migration traces in helper_watch_test.dart (464–512).
use crate::helpers::kept::MARK;
use crate::text::base64;
use crate::{crypto, names, wire};
use serde_json::{Value, json};

names! {
    pub enum HelperCleanup { Keep, Read, Files, Clear }
    pub enum HelperLaunch { Skip, Join, Start }
    pub enum HelperLocation { None, Beside, Pin }
}
wire! {
    pub struct HelperDevice {
        pub platform: Option<String>, pub android: bool,
        pub sessions: Vec<String>, pub mark: String, pub probe: u32,
        pub environment: String, pub input: String,
    }
    pub struct HelperProgram {
        pub binary: String, pub args: Vec<String>,
    }
    pub struct HelperPermissions {
        pub command: String, pub mode: String,
    }
    pub struct HelperFetchProgress {
        pub part: f64, pub tell: bool,
    }
    pub struct HelperChoice {
        pub place: HelperLocation, pub binary: Option<String>,
    }
    pub struct HelperLocal {
        pub kept: bool, pub wanting: bool,
    }
    pub struct HelperKeys {
        pub name: String, pub key: Option<Vec<u8>>, pub keep: Option<String>,
    }
    pub struct HelperPaths<'a> {
        pub name: &'a str, pub os: &'a str, pub beside: &'a str, pub folder: &'a str,
        pub release: bool, pub named: Option<&'a str>,
    }
    pub struct HelperRuntime {
        pub disposed: bool, pub active: bool, pub running: bool, pub wanted: bool, pub soon: bool,
        pub starting: bool, pub same: bool, pub talking: bool, pub busy: bool,
    }
    pub struct HelperLife {
        pub launch: HelperLaunch, pub reconnect: bool, pub accept: bool,
    }
}

pub fn device(os: &str, version: &str) -> HelperDevice {
    let platform = match os {
        "macos" => Some("mac"),
        "linux" | "windows" | "android" => Some(os),
        _ => None,
    };
    HelperDevice {
        platform: platform.map(|os| format!("{os}-{}", if version.contains("arm64") { "arm64" } else { "x64" })),
        android: os == "android",
        sessions: vec!["session.json".into(), "sessions.json".into()],
        mark: MARK.into(),
        probe: 200,
        environment: "UPLINK_SEAL".into(),
        input: "stdin".into(),
    }
}

pub fn paths(p: HelperPaths) -> Vec<String> {
    let mut paths = vec![];
    let name = p.name;
    let beside = p.beside;
    let target = match p.os {
        "windows" | "linux" => p.os,
        _ => "mac",
    };
    let file = if target == "windows" { format!("{name}.exe") } else { name.to_owned() };
    if let Some(named) = p.named.filter(|s| !p.release && !s.is_empty()) {
        paths.push(named.to_owned());
    }
    paths.push(match target {
        "windows" => format!(r"{beside}\{file}"),
        "linux" => format!("{beside}/{file}"),
        _ => format!("{beside}/../Helpers/{file}"),
    });
    if !p.release {
        paths.push(format!("{}/build/{name}/{target}/{file}", p.folder));
    }
    paths
}

pub fn program(binary: String, mut args: Vec<String>, android: bool) -> HelperProgram {
    if !android {
        return HelperProgram { binary, args };
    }
    args.insert(0, binary);
    HelperProgram { binary: "/system/bin/linker64".into(), args }
}

pub fn permissions(os: &str, mode: i64) -> Option<HelperPermissions> {
    if os == "windows" || mode & 0o111 == 0o111 {
        return None;
    }
    let (command, mode) = if os == "android" { ("/system/bin/chmod", "555") } else { ("/bin/chmod", "755") };
    Some(HelperPermissions { command: command.into(), mode: mode.into() })
}

pub fn choose(name: &str, release: bool, beside: Option<&str>, offered: bool, fetch: bool, kept: bool) -> HelperChoice {
    if let Some(path) = beside.filter(|p| !p.is_empty() && (!release || name == "gm")) {
        return HelperChoice { place: HelperLocation::Beside, binary: Some(path.to_owned()) };
    }
    let place = if offered && (fetch || kept) { HelperLocation::Pin } else { HelperLocation::None };
    HelperChoice { place, binary: None }
}

pub fn life(q: HelperRuntime) -> HelperLife {
    let launch = if q.soon || q.disposed {
        HelperLaunch::Skip
    } else if q.starting && q.wanted {
        HelperLaunch::Join
    } else if q.running {
        HelperLaunch::Skip
    } else {
        HelperLaunch::Start
    };
    HelperLife { launch, reconnect: q.active && q.running && !q.talking && !q.busy && q.same, accept: !q.disposed && !q.running && q.wanted }
}

pub fn keys(network: &str, stored: Option<&str>, locked: Option<bool>, made: Option<&str>) -> HelperKeys {
    let name = format!("helper_seal_{network}");
    let key = stored.and_then(base64::from_link).filter(|k| k.len() == 32);
    if let Some(expected) = made {
        return HelperKeys { name, key: key.filter(|k| base64::encode(k) == expected), keep: None };
    }
    // Missing storage is not proof that the old key has gone. Inspect both
    // session files first. Only an explicit negative allows making a new key.
    let keep = (key.is_none() && locked == Some(false)).then(|| base64::encode(&crypto::random::<32>()));
    HelperKeys { name, key, keep }
}

pub fn line(key: &[u8]) -> String {
    json!({"op":"seal_key", "key":base64::encode(key)}).to_string()
}

/// A partial, unreadable or unknown old file is never evidence for deletion.
pub fn cleanup(session: bool, head: Option<&[u8]>, body: Option<&str>, files: Option<bool>) -> HelperCleanup {
    use HelperCleanup::*;
    if session {
        return Keep;
    }
    if let Some(head) = head {
        let looks_empty = [br#""chats":{}"#, br#""rooms":{}"#].iter().any(|pat| head.windows(pat.len()).any(|v| v == *pat));
        if !looks_empty {
            return Keep;
        }
        let Some(body) = body else {
            return Read;
        };
        let Ok(Value::Object(v)) = serde_json::from_str(body) else {
            return Keep;
        };
        let empty = |k: &str| match v.get(k) {
            None | Some(Value::Null) => true,
            Some(Value::Object(map)) => map.is_empty(),
            Some(Value::Array(list)) => list.is_empty(),
            _ => false,
        };
        if !["chats", "rooms", "messages", "workspaces"].into_iter().all(empty) {
            return Keep;
        }
        if !["names", "numbers", "avatars", "groups"].into_iter().all(empty) {
            return Clear;
        }
    }
    match files {
        None => Files,
        Some(true) => Clear,
        Some(false) => Keep,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_erase_an_unreadable_or_live_session() {
        let old = r#"{"rooms":{},"numbers":{"id":"123"}}"#;
        let head = Some(old.as_bytes());
        assert_eq!(cleanup(false, head, None, None), HelperCleanup::Read);
        assert_eq!(cleanup(false, head, Some(old), None), HelperCleanup::Clear);
        assert_eq!(cleanup(true, head, Some(old), Some(true)), HelperCleanup::Keep);
        assert_eq!(cleanup(false, head, Some("{"), Some(true)), HelperCleanup::Keep);
        assert_eq!(cleanup(false, head, Some(r#"{"chats":{},"messages":[1]}"#), Some(true)), HelperCleanup::Keep);
        assert_eq!(cleanup(false, None, None, None), HelperCleanup::Files);
    }
    #[test]
    fn sign_in_key_requires_a_read_back() {
        assert!(keys("slack", None, None, None).keep.is_none());
        assert!(keys("slack", None, Some(true), None).keep.is_none());
        let saved = keys("slack", None, Some(false), None).keep.unwrap();
        assert!(keys("slack", None, None, Some(&saved)).key.is_none());
        let key = keys("slack", Some(&saved), None, Some(&saved)).key.unwrap();
        assert_eq!(key.len(), 32);
        assert_eq!(serde_json::from_str::<Value>(&line(&key)).unwrap()["key"], saved);
    }
    #[test]
    fn release_uses_only_eligible_locations() {
        let p = HelperPaths { name: "test", os: "linux", folder: "/source", named: Some("/tmp/test"), release: true, beside: "/app" };
        assert_eq!(paths(p), ["/app/test"]);
        assert_eq!(choose("signal", true, Some("/tmp/test"), true, true, false).place, HelperLocation::Pin);
        assert_eq!(choose("signal", true, None, true, false, false).place, HelperLocation::None);
        assert_eq!(choose("gm", true, Some("/app/gm"), false, false, false).place, HelperLocation::Beside);
        assert_eq!(program("test".into(), vec![], true).binary, "/system/bin/linker64");
    }
}
