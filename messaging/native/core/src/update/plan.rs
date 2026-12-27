//! Platform-independent release selection, download and installation decisions.
//! The host resolves relative references with its platform URI parser and checks the resolved origin here.
use super::{HEADER, MAX_FILE, MAX_MAP};
use crate::calls::Refusal;
use crate::files::{hex, unhex};
use crate::json::Json;
use crate::{calls, names, wire};
use std::path::Path;

const BLOCK: i64 = 4 << 20;
const MINIMUM: i64 = 1 << 20;
pub(super) const FEED_MAX: usize = 64 << 10;

wire! {
    pub struct UpdateFile {
        pub url: String,
        pub bytes: i64,
        pub sha256: String,
    }
    pub struct UpdateRelease {
        pub version: String,
        pub build: i64,
        pub minimum: Option<String>,
        pub file: UpdateFile,
        pub signature: Option<String>,
        pub chunks: Option<UpdateFile>,
    }
    pub struct UpdateOrigin {
        pub scheme: String,
        pub host: String,
        pub port: i64,
    }
    pub struct UpdateRange {
        pub start: i64,
        pub end: i64,
    }
    pub struct UpdatePiece {
        pub offset: i64,
        pub length: u32,
    }
    pub struct UpdateMapInfo {
        pub file_size: i64,
        pub file_sha256: String,
        pub chunks: Vec<UpdatePiece>,
    }
    pub struct UpdatePlan {
        pub ranges: Vec<UpdateRange>,
        pub reused: i64,
        pub workers: u32,
        pub incremental: bool,
    }
    pub struct UpdateStatus {
        pub phase: String,
        pub installed: i64,
        pub busy: bool,
        pub stopped: bool,
        pub required: bool,
        pub restart: bool,
        pub password: bool,
    }
    pub struct UpdateDecision {
        pub action: UpdateAction,
        pub prune: bool,
        pub problem: Option<String>,
    }
}

names! {
    pub enum UpdateAction { Wait, Read, ReadMinimum, Current, Download, Manual, Ready, Restart, Restarting, Failed, Permission, Install }
    pub enum UpdateLook { Background, Page, Focus, Manual }
    pub enum UpdateNoticeKind { Hidden, Available, Getting, Ready, Installing }
    pub enum UpdateResponse { Accept, UseResponse, RetryTail, StartOver, Fail }
}

fn dotted(s: &str, exact: bool) -> bool {
    let mut count = 0;
    for part in s.split('.') {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        count += 1;
    }
    if exact { count == 3 } else { (2..=4).contains(&count) }
}

fn hex_field(j: &Json, field: &str, n: usize) -> Option<String> {
    let text = j.get(field)?.str()?;
    (text.len() == n && text.bytes().all(|b| b.is_ascii_hexdigit())).then(|| text.to_ascii_lowercase())
}

fn artifact(j: &Json, map: bool, android: bool) -> Option<UpdateFile> {
    let bytes = j.get("bytes")?.int()?;
    let url = j.get_text("url").filter(|s| !s.is_empty())?;
    let sha256 = hex_field(j, "sha256", 64)?;
    if map {
        if !(HEADER as i64..=MAX_MAP as i64).contains(&bytes) {
            return None;
        }
    } else if !android && !(MINIMUM..=MAX_FILE as i64).contains(&bytes) {
        return None;
    }
    if android && !url.starts_with("https://") {
        let safe = |b: u8| b.is_ascii_alphanumeric() || b"._-".contains(&b) || (map && b == b'/');
        if !url.bytes().all(safe) || (map && (url.starts_with('/') || url.contains(".."))) {
            return None;
        }
    }
    Some(UpdateFile { url, bytes, sha256 })
}

fn release(text: &str, own: Option<&str>, part: Option<&str>, android: bool) -> Option<UpdateRelease> {
    if text.len() > FEED_MAX {
        return None;
    }
    let said = Json::read(text)?;
    let top = own.and_then(|k| said.get(k)).filter(|x| x.map().is_some()).unwrap_or(&said);
    let j = match part {
        Some(k) => top.get(k)?,
        None => top,
    };
    let version = top.get_text("version")?;
    let build = top.get("versionCode")?.int()?;
    if !android && (!dotted(&version, false) || build <= 0) {
        return None;
    }
    let minimum = said.get_text("minVersion").filter(|s| dotted(s, true));
    let file = artifact(j, false, android)?;
    let signature = hex_field(j, "sig", 128);
    let chunks = j.get("chunks").and_then(|v| artifact(v, true, android));
    Some(UpdateRelease { version, build, minimum, file, signature, chunks })
}

fn statement(kind: &str, item: &UpdateRelease) -> Vec<u8> {
    format!("uplink-update v1\n{kind}\n{}\n{}\n{}\n{}\n", item.version, item.build, item.file.sha256, item.file.bytes).into_bytes()
}

fn trusted(item: &UpdateRelease, kind: &str, keys: &[String]) -> bool {
    let Some(signature) = item.signature.as_deref().and_then(unhex) else { return false };
    let bytes = statement(kind, item);
    keys.iter().filter_map(|s| unhex(s)).any(|key| crate::crypto::p256::verify(&key, &bytes, &signature))
}

fn ranges(parts: Vec<UpdateRange>, flags: &[u8], gap: i64, block: i64) -> Option<Vec<UpdateRange>> {
    if block <= 0 || parts.len() != flags.len() || parts.len() > MAX_MAP / super::ENTRY {
        return None;
    }
    let mut merged = Vec::<UpdateRange>::new();
    let mut next = 0;
    for (part, &flag) in parts.into_iter().zip(flags) {
        if part.start < next || part.end < part.start || part.end >= MAX_FILE as i64 {
            return None;
        }
        next = part.end + 1;
        if flag == 1 {
            continue;
        }
        if let Some(last) = merged.last_mut()
            && part.start - last.end - 1 <= gap
        {
            last.end = part.end;
        } else {
            merged.push(part);
        }
    }
    let mut out = Vec::new();
    for item in merged {
        let mut start = item.start;
        while start <= item.end {
            if out.len() >= MAX_MAP / super::ENTRY {
                return None;
            }
            let end = item.end.min(start.saturating_add(block - 1));
            out.push(UpdateRange { start, end });
            start = end + 1;
        }
    }
    Some(out)
}

fn incremental(bytes: i64, parts: Vec<UpdateRange>, flags: &[u8], gap: i64, block: i64, least: f64) -> Option<UpdatePlan> {
    if !(1..=MAX_FILE as i64).contains(&bytes) || !least.is_finite() {
        return None;
    }
    let ranges = ranges(parts, flags, gap, block)?;
    if ranges.last().is_some_and(|r| r.end >= bytes) {
        return None;
    }
    let reused = bytes - ranges.iter().map(|r| r.end - r.start + 1).sum::<i64>();
    let incremental = reused > 0 && (bytes < 256 * 1024 || reused >= (bytes as f64 * least).floor() as i64);
    let workers = ranges.len().min(4) as u32;
    Some(UpdatePlan { ranges, reused, workers, incremental })
}

fn map_info(raw: &[u8], bytes: Option<i64>, sha256: Option<&str>) -> Option<UpdateMapInfo> {
    super::parse(raw).ok()?;
    let size = i64::from_be_bytes(raw[20..28].try_into().ok()?);
    let digest = hex(&raw[32..64]);
    if bytes.is_some_and(|want| want != size) || sha256.is_some_and(|want| !want.eq_ignore_ascii_case(&digest)) {
        return None;
    }
    let mut offset = 0;
    let chunks = raw[HEADER..]
        .chunks_exact(super::ENTRY)
        .map(|entry| {
            let length = super::word(entry) as u32;
            let part = UpdatePiece { offset, length };
            offset += i64::from(length);
            part
        })
        .collect();
    Some(UpdateMapInfo { file_size: size, file_sha256: digest, chunks })
}

fn check(state: &UpdateStatus) -> UpdateAction {
    match state.phase.as_str() {
        _ if state.installed < 0 || state.busy || state.stopped => UpdateAction::Wait,
        "restarting" => UpdateAction::Wait,
        "ready" | "manual" => UpdateAction::ReadMinimum,
        _ => UpdateAction::Read,
    }
}

fn installed(state: &UpdateStatus, answer: &str, after_restart: bool) -> UpdateDecision {
    use UpdateAction::*;
    let mut problem = None;
    let mut prune = false;
    let action = if after_restart && answer == "restarting" {
        Restarting
    } else if !after_restart && answer == "ready" {
        prune = true;
        if (state.restart || state.required) && !state.password { Restart } else { Ready }
    } else if let Some(why) = answer.strip_prefix("manual: ") {
        problem = Some(why.into());
        prune = !after_restart;
        Manual
    } else {
        problem = Some(answer.into());
        Failed
    };
    UpdateDecision { action, problem, prune }
}

calls! {
    now {
        /// The relative references must be resolved against the feed before use.
        pub fn update_description(text: &str, own: Option<&str>, part: Option<&str>, android: bool) -> Option<UpdateRelease> {
            release(text, own, part, android)
        }
        pub fn update_same_origin(feed: UpdateOrigin, resolved: UpdateOrigin) -> bool {
            feed.scheme.eq_ignore_ascii_case(&resolved.scheme)
                && feed.host.eq_ignore_ascii_case(&resolved.host)
                && feed.port == resolved.port
        }
        pub fn update_chunk_ref(text: &str, android: bool) -> Option<UpdateFile> {
            artifact(&Json::read(text)?, true, android)
        }
        pub fn update_statement(kind: &str, item: UpdateRelease) -> Vec<u8> {
            statement(kind, &item)
        }
        pub fn update_trusted(kind: &str, item: UpdateRelease, keys: Vec<String>) -> bool {
            trusted(&item, kind, &keys)
        }
        /// A ready or manual install still learns whether a newer minimum is in force.
        pub fn update_check(state: UpdateStatus) -> UpdateAction {
            check(&state)
        }
        pub fn update_offer(state: UpdateStatus, item: Option<UpdateRelease>, kind: Option<&str>, keys: Vec<String>) -> UpdateAction {
            use UpdateAction::*;
            if state.phase == "ready" || state.phase == "manual" {
                return if state.phase == "ready" && state.required && !state.password { Restart } else { Wait };
            }
            let Some(item) = item.filter(|r| update_newer(r.build, state.installed)) else { return Current };
            if kind.is_some_and(|name| !trusted(&item, name, &keys)) { Manual } else { Download }
        }
        pub fn update_installed(state: UpdateStatus, answer: &str, after_restart: bool) -> UpdateDecision {
            installed(&state, answer, after_restart)
        }
        /// Read the same validated map on Android, desktop and the release tools.
        pub fn update_map_info(raw: &[u8], expected_size: Option<i64>, expected_sha256: Option<&str>) -> Option<UpdateMapInfo> {
            map_info(raw, expected_size, expected_sha256)
        }
        pub fn update_newer(build: i64, installed: i64) -> bool {
            build > installed
        }
        pub fn update_download(bytes: i64, allow: bool) -> Option<UpdatePlan> {
            if !(1..=MAX_FILE as i64).contains(&bytes) {
                return None;
            }
            let ranges = if allow && bytes >= BLOCK * 2 {
                ranges(vec![UpdateRange { start: 0, end: bytes - 1 }], &[0], 0, BLOCK)?
            } else {
                Vec::new()
            };
            Some(UpdatePlan { workers: ranges.len().clamp(1, 4) as u32, ranges, reused: 0, incremental: false })
        }
        pub fn update_response(status: i64, content: Option<&str>, interval: UpdateRange, bytes: i64, first: bool, incremental: bool) -> UpdateResponse {
            use UpdateResponse::*;
            if status == 206 && content == Some(&format!("bytes {}-{}/{}", interval.start, interval.end, bytes)) {
                return Accept;
            }
            if first && !incremental && status != 416 && status != 206 { UseResponse } else { StartOver }
        }
        pub fn update_interrupted(offset: i64, end: i64, attempt: u32, interrupted: bool, rejected: bool) -> UpdateResponse {
            if !interrupted {
                UpdateResponse::Fail
            } else if !rejected && attempt == 0 && offset <= end {
                UpdateResponse::RetryTail
            } else {
                UpdateResponse::StartOver
            }
        }
        pub fn update_due(look: UpdateLook, now: i64, last: i64, debug: bool, busy: bool) -> bool {
            if debug || busy {
                return false;
            }
            let wait = match look {
                UpdateLook::Background => 43_200_000,
                UpdateLook::Page => 300_000,
                UpdateLook::Focus => 60_000,
                UpdateLook::Manual => return true,
            };
            now.saturating_sub(last) >= wait
        }
        pub fn update_android(silent_only: bool, silent: bool, permission: bool) -> UpdateAction {
            if silent_only && !silent {
                UpdateAction::Ready
            } else if !silent_only && !permission {
                UpdateAction::Permission
            } else {
                UpdateAction::Install
            }
        }
        pub fn update_notice(version: Option<&str>, phase: &str, automatic: bool, can_install: bool) -> UpdateNoticeKind {
            use UpdateNoticeKind::*;
            if version.is_none_or(str::is_empty) {
                return Hidden;
            }
            match phase {
                "available" | "downloading" if automatic && can_install => Hidden,
                "available" => Available,
                "downloading" => Getting,
                "ready" => Ready,
                "installing" => Installing,
                _ => Hidden,
            }
        }
    }
    aside {
        /// Validate the release's map, populate a fresh partial file and return only the ranges still needed.
        /// No per-piece tables pass back through Dart or JNI during a real transfer.
        pub fn prepare_update(
            map: &[u8], out: &str, bases: Vec<&str>, bytes: i64, sha256: &str, gap: i64, least: f64,
        ) -> Result<UpdatePlan, Refusal> {
            let info = map_info(map, Some(bytes), Some(sha256)).ok_or_else(super::invalid)?;
            let bases = bases.into_iter().map(Path::new).collect::<Vec<_>>();
            let flags = super::stage(map, Path::new(out), &bases)?;
            let parts = info.chunks.into_iter().map(|piece| UpdateRange {
                start: piece.offset,
                end: piece.offset + i64::from(piece.length) - 1,
            }).collect();
            incremental(bytes, parts, &flags, gap, BLOCK, least).ok_or_else(|| super::invalid().into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_the_machine_build_but_the_minimum_is_global() {
        let text = format!(
            r#"{{"minVersion":"0.16.6","arm64":{{"version":"1.4","versionCode":19,"tar":{{"bytes":{},"sha256":"{}","url":"a.tar","chunks":{{"bytes":2}}}}}}}}"#,
            MINIMUM,
            "FA".repeat(32)
        );
        let found = release(&text, Some("arm64"), Some("tar"), false).unwrap();
        assert_eq!(found.minimum.as_deref(), Some("0.16.6"));
        assert!(found.chunks.is_none());
        assert_eq!(found.file.sha256, "fa".repeat(32));
        assert_eq!(statement("linux-tar", &found), format!("uplink-update v1\nlinux-tar\n1.4\n19\n{}\n1048576\n", "fa".repeat(32)).as_bytes());
        assert!(release(&text, Some("x64"), Some("tar"), false).is_none());
    }

    #[test]
    fn matched_gaps_count_against_reuse_and_long_ranges_split() {
        let parts = (0..5).map(|i| UpdateRange { start: 10 * i, end: 10 * i + 9 }).collect();
        let plan = incremental(50, parts, &[0, 1, 0, 1, 1], 10, 20, 0.05).unwrap();
        assert_eq!(plan.reused, 20);
        assert_eq!(plan.workers, 2);
        assert_eq!((plan.ranges[1].start, plan.ranges[1].end), (20, 29));
    }

    #[test]
    fn a_required_install_waits_for_the_person_to_give_the_password() {
        let state = UpdateStatus { phase: "ready".into(), installed: 10, required: true, password: true, restart: true, stopped: false, busy: false };
        assert!(matches!(check(&state), UpdateAction::ReadMinimum));
        assert!(matches!(installed(&state, "ready", false).action, UpdateAction::Ready));
        let manual = installed(&state, "manual: install", true);
        assert_eq!(manual.problem.as_deref(), Some("install"));
        assert!(!manual.prune);
    }
}
