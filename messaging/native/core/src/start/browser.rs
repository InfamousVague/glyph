//! One browser tab holds the device. The browser supplies Web Locks, the
//! broadcast channel, IndexedDB and its non-exportable WebCrypto key.
use crate::time::{MINUTE, SECOND};
use crate::{calls, names, wire};

names! {
    pub enum PageLockFailure { Reject, Taken, Ignore }
    pub enum PageLock { Free, Ask, Wait, Steal, Held, Failed }
}
wire! {
    pub struct PageSoundRequest {
        pub exclusive: bool,
        pub sink: String,
        pub wait_ms: i64,
    }

    pub struct PageLockRequest {
        pub action: PageLock,
        pub wait_ms: i64,
    }
    pub struct PageWatch {
        pub ever: bool,
        pub up: bool,
        pub last: Option<i64>,
        pub check: bool,
    }
    pub struct PageBlocks {
        pub names: Vec<String>,
        pub history: bool,
        pub old: String,
    }
    pub struct PageSchema {
        pub records: String,
        pub seal: String,
        pub version: u32,
        pub algorithm: String,
        pub bits: u32,
        pub extractable: bool,
        pub request: String,
        pub yielding: String,
        pub yielded: String,
    }
    pub struct PageClear {
        pub path: String,
        pub method: String,
        pub cache: String,
        pub credentials: String,
        pub database_ms: i64,
        pub site_ms: i64,
    }
    pub struct PageRecord {
        pub prefix: Vec<u8>,
        pub nonce_bytes: u32,
        pub valid: bool,
    }
}

const CHATS: &str = "chats:";
const OLD: &str = "old";
const REQUEST: &str = "yield";
const YIELDING: &str = "yielding";
const YIELDED: &str = "yielded";
const NONCE: u32 = 12;

calls! {
    now {
        pub fn page_sound(repeat: bool, preview: bool, output: &str) -> PageSoundRequest {
            let sink = if output == "default" { String::new() } else { output.to_owned() };
            PageSoundRequest { exclusive: repeat || preview, sink, wait_ms: SECOND }
        }
        pub fn page_http_headers() -> Vec<String> {
            ["content-type", "etag", "x-relay-pass"].map(String::from).into()
        }
        pub fn page_http_accept(length: &str, most: i64) -> bool {
            crate::text::units::integer(length).is_none_or(|n| n <= most)
        }

        pub fn browser_name(ua: &str) -> String {
            let has = |words: &[&str]| words.iter().any(|s| ua.contains(s));
            let mut names = vec!["Browser"];
            for (needles, name) in [
                (&["Firefox/", "FxiOS/"][..], "Firefox"),
                (&["Edg/", "EdgA/", "EdgiOS/"], "Edge"),
                (&["OPR/"], "Opera"),
                (&["Chrome/", "CriOS/"], "Chrome"),
                (&["Safari/"], "Safari"),
            ] {
                if has(needles) {
                    names.push(name);
                    break;
                }
            }
            for (needles, name) in [
                (&["Android"][..], "Android"),
                (&["iPhone", "iPad"], "iOS"),
                (&["Windows"], "Windows"),
                (&["CrOS"], "ChromeOS"),
                (&["Mac OS X", "Macintosh"], "Mac"),
                (&["Linux"], "Linux"),
            ] {
                if has(needles) {
                    names.push(name);
                    break;
                }
            }
            names.join(" · ")
        }
        pub fn page_note(fragment: &str) -> Option<String> {
            let note = fragment.strip_prefix('#').unwrap_or(fragment);
            matches!(note, "signed-out" | "removed" | "lost").then(|| note.to_owned())
        }
        pub fn page_open_link(url: &str, scheme: &str, host: &str) -> bool {
            url.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}') == url && matches!(scheme, "http" | "https") && !host.is_empty()
        }
        pub fn page_schema() -> PageSchema {
            PageSchema {
                records: "kept".into(), seal: "seal-key".into(), version: 1,
                algorithm: "AES-GCM".into(), bits: 256, extractable: false,
                request: REQUEST.into(), yielding: YIELDING.into(), yielded: YIELDED.into(),
            }
        }
        pub fn page_tab(database: &str) -> String {
            format!("{database}-tab")
        }
        pub fn page_range_end(prefix: &str) -> String {
            format!("{prefix}\u{ffff}")
        }
        pub fn page_reload_note(path: &str, search: &str, note: Option<&str>) -> Option<String> {
            let value = note?;
            (page_note(value).as_deref() == note).then(|| format!("{path}{search}#{value}"))
        }
        pub fn page_lock_failure(answered: bool, mine: bool) -> PageLockFailure {
            match (answered, mine) {
                (false, _) => PageLockFailure::Reject,
                (true, true) => PageLockFailure::Taken,
                (true, false) => PageLockFailure::Ignore,
            }
        }
        pub fn page_lock(after: Option<PageLock>, ok: bool, take: bool) -> PageLockRequest {
            use PageLock::*;
            let action = match after {
                None => Free,
                Some(Ask) if ok => Wait,
                Some(Free | Wait | Steal) if ok => Held,
                Some(Free) if take => Ask,
                Some(Ask | Wait) => Steal,
                Some(Held) => Held,
                _ => Failed,
            };
            let wait_ms = match action {
                Ask => 1500,
                Wait => 15 * SECOND,
                _ => 0,
            };
            PageLockRequest { action, wait_ms }
        }
        pub fn page_yield(mine: bool, going: bool, word: &str) -> Option<i64> {
            (mine && !going && word == REQUEST).then_some(10 * SECOND)
        }
        pub fn page_yielded(word: &str) -> bool {
            matches!(word, YIELDING | YIELDED)
        }
        pub fn page_clear() -> PageClear {
            PageClear {
                database_ms: 15 * SECOND, site_ms: 10 * SECOND,
                path: "clear-site-data".into(), method: "GET".into(),
                cache: "no-store".into(), credentials: "same-origin".into(),
            }
        }
        pub fn page_watch_interval() -> i64 {
            3 * MINUTE
        }
        /// No initial check on the first connection. A replacement route counts
        /// as a reconnection. All triggers share the same minimum interval.
        pub fn page_watch(previous: Option<PageWatch>, now: i64, up: Option<bool>, changed: bool) -> PageWatch {
            let mut state = previous.unwrap_or(PageWatch { ever: false, up: false, last: None, check: false });
            let ask = match up {
                None => true,
                Some(online) => {
                    let reconnect = online && (!state.up || changed) && state.ever;
                    state.up = online;
                    state.ever |= online;
                    reconnect
                }
            };
            state.check = ask && state.last.is_none_or(|last| now.saturating_sub(last) >= 30 * SECOND);
            if state.check {
                state.last = Some(now);
            }
            state
        }
        pub fn page_secret(name: &str) -> String {
            format!("secret:{name}")
        }
        pub fn page_block(name: &str) -> String {
            if name == OLD { "history".into() } else { format!("{CHATS}{name}") }
        }
        pub fn page_blocks(keys: Vec<String>, old: bool) -> PageBlocks {
            let history = old || keys.is_empty();
            let names = keys.iter().map(|s| s.strip_prefix(CHATS).unwrap_or(s).to_owned()).collect();
            PageBlocks { names, history, old: OLD.into() }
        }
        pub fn page_identity_lost(state: bool, identity: bool) -> bool {
            state && !identity
        }
        pub fn page_reseal(plain: Option<bool>) -> bool {
            plain == Some(true)
        }
        /// Format used by the released page. Keep the large ciphertext in the browser.
        pub fn page_record(name: &str, size: Option<u32>) -> PageRecord {
            PageRecord {
                prefix: format!("ghost-messaging kept v1|{name}").into_bytes(),
                nonce_bytes: NONCE,
                valid: size.is_none_or(|n| n >= NONCE + 16),
            }
        }
    }
}

#[cfg(test)]
mod device_answers {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn browser_reply_sizes() {
        let cases: Value = serde_json::from_str(include_str!("../../vectors/web_decode_v9.json")).unwrap();
        for r in cases["size"].as_array().unwrap() {
            assert_eq!(page_http_accept(r[0].as_str().unwrap(), r[1].as_i64().unwrap()), r[2].as_bool().unwrap());
        }
    }

    #[test]
    fn a_tab_keeps_its_database_and_lock_protocol() {
        let dart: Value = serde_json::from_str(include_str!("../../vectors/network_device_v1.json")).unwrap();
        let schema = page_schema();
        assert_eq!(
            dart["schema"],
            json!([
                page_tab("ghost-messaging"),
                schema.records,
                schema.seal,
                schema.version,
                schema.algorithm,
                schema.bits,
                schema.extractable,
                page_range_end("secret:"),
                schema.request,
                schema.yielding,
                schema.yielded
            ])
        );
        let clear = page_clear();
        assert_eq!(dart["wipe"], json!([clear.path, clear.method, clear.cache, clear.credentials]));
        for row in dart["lock"].as_array().unwrap() {
            let error = page_lock_failure(row[0].as_bool().unwrap(), row[1].as_bool().unwrap());
            assert_eq!(
                row[2],
                match error {
                    PageLockFailure::Reject => "reject",
                    PageLockFailure::Taken => "taken",
                    PageLockFailure::Ignore => "ignore",
                }
            );
        }
        for row in dart["notes"].as_array().unwrap() {
            assert_eq!(row[1].as_str(), page_reload_note("/chat", "?page=new", row[0].as_str()).as_deref());
        }
    }
}
