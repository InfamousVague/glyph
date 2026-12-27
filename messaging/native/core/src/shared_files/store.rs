//! Adapter decisions shared by the live files store, a saved list and direct
//! relay calls. The device holds the signer, sockets and file handles.
use super::book::{FileAnswer, FileFailure, FileRequest};
use super::client::{Body, Info, Part, Request};
use super::send::UploadState;
use super::{list, log};
use crate::json::Json;
use crate::running::Core;
use crate::spaces::file;
use crate::text::{base64, units};
use crate::{calls, json, names, wire};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct Relay {
    seen: HashMap<String, i64>,
    drive: Option<i64>,
    kept: bool,
    account: Option<i64>,
}

names! {
    pub enum FileIssue { Connection, Timeout, Secure, Fetch, Missing, Keys, Stopped, Incomplete }
    pub enum FileWatchEvent { Open, Close, Missing, Reading, Keys }
    pub enum FilesFetchPath { Local, Join, Player, Download }
    pub enum FileReplyKind { Info, Log, Other }
    pub enum FileRetention { Move, Copy, Skip }
}

wire! {
    pub struct FileService {
        pub scheme: String,
        pub segments: Vec<String>,
    }
    pub struct FileRequestPath {
        pub full: String,
        pub path: String,
        pub query: Option<String>,
        pub signed: bool,
    }
    pub struct FilesPace {
        pub connect: i64,
        pub idle: i64,
        pub piece: i64,
    }
    pub struct FileWatch {
        pub holds: u32,
        pub waiting: bool,
        pub tried: i64,
        pub release: bool,
    }
    pub struct FileWatchSeen {
        pub watch: Option<FileWatch>,
        pub offline: bool,
    }
    pub struct FileWake {
        pub index: u32,
        pub refresh: bool,
    }
    pub struct FileContributor<'a> {
        pub id: &'a str,
        pub name: &'a str,
    }
    pub struct FileUploader {
        pub mine: bool,
        pub name: Option<String>,
    }
    pub struct FilesBusyTransfer {
        pub up: bool,
        pub state: UploadState,
        pub blob: Option<String>,
        pub path: Option<String>,
    }
    pub struct FileDescriptor {
        pub id: String,
        pub name: String,
        pub size: i64,
        pub mime: String,
        pub sha: String,
        pub key: Vec<u8>,
        pub prefix: Vec<u8>,
        pub chunk: i64,
        pub author: String,
        pub at: i64,
        pub folder: Option<String>,
        pub thumb: Option<Vec<u8>>,
        pub width: i64,
        pub height: i64,
    }
    pub struct FileSortKey {
        pub name: String,
        pub mime: String,
        pub size: i64,
        pub at: i64,
    }
    pub struct FileMeasure {
        pub folder: Option<String>,
        pub size: i64,
    }
    pub struct FileCount {
        pub path: String,
        pub files: u32,
        pub folders: u32,
    }
    pub struct FileTotals {
        pub bytes: i64,
        pub counts: Vec<FileCount>,
    }
    pub struct FileHeader {
        pub name: String,
        pub value: String,
    }
    pub struct RelayPart {
        pub id: String,
        pub by: String,
        pub size: i64,
        pub have: i64,
        pub at: i64,
    }
    pub struct RelayFiles {
        pub seq: i64,
        pub used: i64,
        pub quota: i64,
        pub max_file: i64,
        pub files: i64,
        pub owner: String,
        pub rv: i64,
        pub cas: bool,
        pub parts: Vec<RelayPart>,
    }
    pub struct FileRelayReply {
        pub status: i64,
        pub error: Option<String>,
        pub have: Option<i64>,
        pub seq: Option<i64>,
        pub size: Option<i64>,
        pub id: Option<String>,
        pub done: bool,
        pub more: bool,
        pub ops: Vec<String>,
        pub info: Option<RelayFiles>,
    }
    pub struct FileRelaySlice {
        pub skip: i64,
        pub left: Option<i64>,
        pub first: i64,
        pub until: i64,
    }
    pub struct FileUploadName {
        pub name: String,
        pub mime: String,
        pub folder: Option<String>,
    }
    pub struct FilePing {
        pub seq: Option<i64>,
    }
    pub struct FileRosterSeen {
        pub seed: String,
        pub version: i64,
        pub manage: bool,
    }
    pub struct FileRelayWork {
        pub push: Vec<u32>,
        pub drive: bool,
    }
}

impl From<Info> for RelayFiles {
    fn from(it: Info) -> Self {
        Self {
            seq: it.seq,
            used: it.used,
            quota: it.quota,
            max_file: it.largest,
            files: it.files,
            owner: it.owner,
            rv: it.revision,
            cas: it.exact,
            parts: it.parts.into_iter().map(|p| RelayPart { id: p.id, by: p.by, size: p.size, have: p.have, at: p.at }).collect(),
        }
    }
}
impl From<RelayFiles> for Info {
    fn from(it: RelayFiles) -> Self {
        Self {
            seq: it.seq,
            used: it.used,
            quota: it.quota,
            largest: it.max_file,
            files: it.files,
            owner: it.owner,
            revision: it.rv,
            exact: it.cas,
            parts: it.parts.into_iter().map(|p| Part { id: p.id, by: p.by, size: p.size, have: p.have, at: p.at }).collect(),
        }
    }
}

fn parse_wait(text: &str) -> Option<i64> {
    let text = units::trim(text);
    let number = text.strip_prefix(['+', '-']).unwrap_or(text);
    let value = if let Some(hex) = number.strip_prefix("0x").or_else(|| number.strip_prefix("0X")) {
        i64::from_str_radix(hex, 16).ok()?
    } else {
        text.parse().ok()?
    };
    (value >= 0 && (!text.starts_with('-') || value == 0)).then_some(value)
}

fn fetch_reason(text: &str) -> String {
    let line = text.split('\n').next().unwrap_or_default();
    if units::length(line) <= 120 { line.into() } else { format!("{}…", units::start(line, 120)) }
}

/// Validate an upload completion and a kept entry with the same descriptor limits.
pub(super) fn descriptor(json: &Json, at: i64) -> Option<FileDescriptor> {
    let listed = list::Listed::read(json, "", at, false)?;
    let file = listed.file;
    Some(FileDescriptor {
        id: file.id,
        name: file.name,
        size: file.size,
        mime: file.mime,
        sha: file.sha,
        key: file.key.to_vec(),
        prefix: file.prefix.to_vec(),
        chunk: file.chunk,
        author: listed.by_name,
        at: listed.at,
        folder: file.folder,
        thumb: file.thumb,
        width: file.width,
        height: file.height,
    })
}

calls! {
    now {
        /// Read a description using the same limits as a sealed log entry.
        pub fn files_read_descriptor(text: &str, at: i64) -> Option<FileDescriptor> {
            descriptor(&Json::read(text)?, at)
        }
        /// Older signed chat attachments place the sender and time before the
        /// folder, thumbnail and dimensions. Preserve that exact order.
        pub fn files_write_descriptor(file: FileDescriptor) -> String {
            json!({"id":file.id, "n":file.name, "z":file.size, "m":file.mime, "h":file.sha,
                "k":base64::encode(&file.key), "p":base64::encode(&file.prefix)})
                .and("c", (file.chunk != super::CHUNK).then_some(file.chunk))
                .and("u", Some(file.author))
                .and("at", Some(file.at))
                .and("d", file.folder)
                .and("th", file.thumb.as_deref().map(base64::encode))
                .and("w", (file.width > 0).then_some(file.width))
                .and("ht", (file.height > 0).then_some(file.height)).to_string()
        }
        pub fn files_order(files: Vec<FileSortKey>, sort: &str) -> Vec<u32> {
            let mut indexes: Vec<_> = (0..files.len() as u32).collect();
            list::Sort::named(sort).order(&mut indexes, |&i| {
                let it = &files[i as usize];
                (&it.name, &it.mime, it.size, it.at)
            });
            indexes
        }
        pub fn files_subfolders(folders: Vec<&str>, parent: Option<&str>) -> Vec<String> {
            list::by_letters(folders.into_iter().filter(|f| list::parent(f) == parent), list::own_name)
                .into_iter().map(str::to_owned).collect()
        }
        pub fn files_totals(files: Vec<FileMeasure>, folders: Vec<&str>) -> FileTotals {
            let bytes = files.iter().fold(0i64, |total,f| total.saturating_add(f.size));
            let paths = list::counts(files.iter().filter_map(|it| it.folder.as_deref()), folders.into_iter());
            let mut counts: Vec<_> = paths.into_iter().map(|(path,(f,d))| FileCount { path, files:f as u32, folders:d as u32 }).collect();
            counts.sort_by(|a,b| units::order(&a.path,&b.path));
            FileTotals { bytes, counts }
        }
        /// The device's URI parser handles escaped segments, host, query and fragment. Replace only
        /// the last service segment, leaving a relay mounted under a prefix on that same prefix.
        pub fn files_service(scheme: &str, segments: Vec<String>, share: bool) -> FileService {
            let mut segments = segments.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>();
            let (old, new) = if share { ("files", "share") } else { ("hub", "files") };
            if segments.last().is_some_and(|last| last == old) { segments.pop(); }
            segments.push(new.into());
            let scheme = match scheme {
                "ws" if !share => "http",
                "wss" if !share => "https",
                other => other,
            };
            FileService { scheme: scheme.into(), segments }
        }
        /// The exact query belongs to the signed path. Only ordinary file reads are unsigned.
        pub fn files_request_path(base: &str, room: &str, rest: &str, method: &str) -> FileRequestPath {
            let prefix = base.strip_suffix('/').unwrap_or(base);
            let full = format!("{prefix}/{room}{rest}");
            let (path, query) = match full.split_once('?') {
                Some((path, query)) => (path.to_owned(), Some(query.to_owned())),
                None => (full.clone(), None),
            };
            FileRequestPath { full, path, query, signed: method != "GET" }
        }
        /// The HTTP adapter owns the timers. It uses the same idle deadline as an ordinary relay request.
        pub fn files_pace() -> FilesPace {
            FilesPace { connect: 15_000, idle: Request::info().patience(), piece: super::uploads::PIECE }
        }
        /// Fetch supplies its own Content-Length and refuses one specified by the app.
        pub fn files_fetch_headers(names: Vec<&str>) -> Vec<u32> {
            names.into_iter().enumerate().filter_map(|(i, name)| (!name.eq_ignore_ascii_case("content-length")).then_some(i as u32)).collect()
        }
        /// A cut response, a failed fetch and a failed connection can all be retried as offline.
        pub fn files_issue(kind: FileIssue, detail: &str) -> FileFailure {
            let message = match kind {
                FileIssue::Connection => format!("Can't reach the files server ({detail})."),
                FileIssue::Timeout => "The files server didn't answer.".into(),
                FileIssue::Secure => "Can't reach the files server securely.".into(),
                FileIssue::Fetch => format!("Can't reach the files server ({}).", fetch_reason(detail)),
                FileIssue::Missing => "Not connected to the relay yet.".into(),
                FileIssue::Keys => "Waiting for keys…".into(),
                FileIssue::Stopped => "Stopped.".into(),
                FileIssue::Incomplete => "Incomplete files log.".into(),
            };
            FileFailure { status: 0, message }
        }
        pub fn files_retry_after(header: Option<&str>) -> Option<i64> {
            header.and_then(parse_wait)
        }
        pub fn files_header_extra(bytes: i64) -> i64 {
            let request = Request::piece("", 0, Body::Piece { number: 0, sha: String::new(), length: bytes });
            request.patience() - Request::info().patience()
        }
        pub fn files_http_headers(token: &str, key: &[u8], time: i64, signature: Option<&[u8]>, sha: Option<&str>, length: i64) -> Vec<FileHeader> {
            let request = match sha {
                None => Request::info(),
                Some(sha) => Request::piece("", 0, Body::Piece { number: 0, sha: sha.into(), length }),
            };
            request.headers(Some(token), signature.map(|s| (key,time,s))).into_iter()
                .map(|(name, value)| FileHeader { name: name.into(), value }).collect()
        }
        /// Read the same on-disk metadata that the signed log keeps.
        pub fn files_read_info(text: &str) -> RelayFiles {
            Info::read(&Json::read(text).unwrap_or_default()).into()
        }
        pub fn files_write_info(info: RelayFiles) -> String {
            Info::from(info).write().to_string()
        }
        /// A direct request exposes the relay's original status, counters and
        /// error words. The transport reports the pause with that same response.
        pub fn files_relay_reply(answer: FileAnswer, kind: FileReplyKind) -> FileRelayReply {
            let j = Json::read(&String::from_utf8_lossy(&answer.body)).unwrap_or_default();
            let number = |key| j.get(key).and_then(Json::whole);
            let mut reply = FileRelayReply {
                status: answer.status, error: j.get_text("err"), have: number("have"), seq: number("seq"),
                size: number("size"), id: j.get_text("id"), done: j.get("done").and_then(Json::bool) == Some(true),
                more: j.get("more").and_then(Json::bool) == Some(true), ops: Vec::new(), info: None,
            };
            if answer.status >= 300 {
                reply.error.get_or_insert_with(|| format!("The files server said {}.", answer.status));
                return reply;
            }
            match kind {
                FileReplyKind::Info => reply.info = Some(Info::read(&j).into()),
                FileReplyKind::Log => {
                    let ops = j.get("ops").and_then(Json::list);
                    if j.get("seq").and_then(Json::int).is_none() || !ops.is_some_and(|ops| ops.iter().all(|o| o.map().is_some())) {
                        reply.status = 0;
                        reply.error = Some(files_issue(FileIssue::Incomplete, "").message);
                        return reply;
                    }
                    reply.ops = ops.unwrap_or_default().iter().map(ToString::to_string).collect();
                    reply.info = j.get("info").filter(|m| m.map().is_some()).map(|m| Info::read(m).into());
                }
                FileReplyKind::Other => {}
            }
            reply.status = 200;
            reply
        }
        /// A relay that ignored Range sends the entire file. Skip the unwanted
        /// prefix just once, even when it spans several network packets.
        pub fn files_read_start(status: i64, whole: i64) -> Option<i64> {
            match status { 200 => Some(whole), 206 => Some(0), _ => None }
        }
        pub fn files_read_slice(skip: i64, left: Option<i64>, length: i64) -> FileRelaySlice {
            let first = skip.clamp(0, length.max(0));
            let available = length - first;
            let count = left.unwrap_or(available).clamp(0, available.max(0));
            FileRelaySlice { skip: skip - first, left: left.map(|it| it - count), first, until: first + count }
        }

        pub fn files_ping(seq: i64, own: bool) -> Option<Vec<u8>> {
            (!own).then(|| json!({"t":"files","seq":seq}).to_string().into_bytes())
        }
        pub fn files_heard(clear: &[u8]) -> Option<FilePing> {
            let j = Json::read(std::str::from_utf8(clear).ok()?)?;
            (j.get_str("t") == Some("files")).then(|| FilePing { seq: j.get("seq").and_then(Json::int) })
        }
        pub fn files_poll_millis() -> i64 {log::EVERY}
        /// Poll and subscribe while at least one page holds this space. A missing key should retry
        /// as soon as it arrives, without starting another offline backoff window.
        pub fn files_watch(previous: Option<FileWatch>, event: FileWatchEvent, now: i64) -> FileWatch {
            let mut watch = previous.unwrap_or(FileWatch {holds:0,waiting:false,tried:0,release:false});
            watch.release = false;
            match event {
                FileWatchEvent::Open => watch.holds = watch.holds.saturating_add(1),
                FileWatchEvent::Close => {
                    watch.release = watch.holds == 1;
                    watch.holds = watch.holds.saturating_sub(1);
                }
                FileWatchEvent::Keys => watch.waiting = true,
                FileWatchEvent::Missing | FileWatchEvent::Reading => {
                    watch.tried = now;
                    watch.waiting = event == FileWatchEvent::Missing;
                }
            }
            watch
        }
        pub fn files_wakeups(spaces: Vec<FileWatchSeen>, now: i64) -> Vec<FileWake> {
            spaces.into_iter().enumerate().filter_map(|(i,s)| {
                let watch = s.watch.filter(|w| w.holds > 0)?;
                Some(FileWake {index: i as u32, refresh: files_refresh(watch.waiting, s.offline, now.saturating_sub(watch.tried))})
            }).collect()
        }
        pub fn files_notice(target: Option<i64>, current: i64) -> bool {target.is_none_or(|seq| seq > current)}
        /// Where a partial upload has no name, use the first nonempty name by that author in the log.
        pub fn files_uploader(by: &str, me: Option<&str>, authors: Vec<FileContributor>) -> FileUploader {
            let mine = me == Some(by);
            let name = authors.iter().find(|a| a.id == by && !a.name.is_empty()).map(|a| a.name.into());
            FileUploader {mine,name}
        }
        pub fn files_needs_proof(me: Option<&str>, by: &str, owner: Option<&str>) -> bool {
            log::needs_proof(me,by,owner)
        }
        pub fn files_release_part(blob: &str, roster: Option<&str>) -> FileRequest {
            let proof = roster.and_then(Json::read).as_ref().and_then(crate::spaces::roster::Roster::read).as_ref().map(log::proof);
            Request::remove(blob,proof).into()
        }
        /// A 404 means this upload has already finished or been discarded elsewhere.
        pub fn files_part_gone(status: i64) -> bool {matches!(status,200|404)}
        pub fn files_refresh(waiting: bool, offline: bool, elapsed: i64) -> bool {
            waiting || offline && elapsed > log::REST * 1000
        }
        /// A cached file can also be the source of an upload waiting for
        /// the relay or a retry. An id must occupy a whole path component.
        pub fn files_cache_busy(id: &str, downloading: bool, streaming: bool, transfers: Vec<FilesBusyTransfer>) -> bool {
            if downloading || streaming { return true }
            let part = format!("/{id}/");
            transfers.iter().any(|t| t.up && t.state != UploadState::Done &&
                (t.blob.as_deref() == Some(id) || t.path.as_ref().is_some_and(|s| s.replace('\\', "/").contains(&part))))
        }

        /// One transfer per file. If the player already holds chunks, finish
        /// its stream instead of starting another download beside it.
        pub fn files_fetch_path(cached: bool, pending: bool, playing: bool, closed: bool) -> FilesFetchPath {
            use FilesFetchPath::*;
            if cached { Local } else if pending { Join } else if playing && !closed { Player } else { Download }
        }
        pub fn files_cached_name(name: &str) -> String {
            name.replace(['/', '\\', ':'], "_")
        }
        pub fn files_retain(owned: bool, size: i64) -> FileRetention {
            if owned { FileRetention::Move } else if size <= 64 << 20 { FileRetention::Copy } else { FileRetention::Skip }
        }
        pub fn files_upload_name(path: &str, windows: bool, browser: bool, folder: Option<&str>) -> FileUploadName {
            let last = path.rsplit('/').next().unwrap_or_default();
            let raw = if browser {
                last.rsplit("\\\\").next().unwrap_or_default()
            } else if windows {
                last.rsplit('\\').next().unwrap_or_default()
            } else { last };
            let name = file::clean_name(raw);
            FileUploadName { mime: file::mime_of(&name).into(), name, folder: folder.and_then(file::clean_folder) }
        }
        pub fn files_other_parts(parts: Vec<&str>, going: Vec<&str>) -> Vec<u32> {
            let held: HashSet<_> = going.into_iter().collect();
            parts.into_iter().enumerate().filter_map(|(i, id)| (!held.contains(id)).then_some(i as u32)).collect()
        }
    }
    turn {
        /// A live relay change reports signed rosters in channel order. The
        /// initial observation is passive. Only a newer version can be pushed.
        pub fn files_relay_work(core: &mut Core, account: i64, rosters: Vec<FileRosterSeen>) -> FileRelayWork {
            let now = core.now;
            let relay = &mut core.files.relay;
            if relay.account != Some(account) {
                relay.account = Some(account);
                relay.drive = None;
                relay.kept = false;
            }
            let mut push = Vec::new();
            for (i, roster) in rosters.into_iter().enumerate() {
                let previous = relay.seen.get(&roster.seed).copied();
                relay.seen.insert(roster.seed, roster.version.max(previous.unwrap_or(-1)));
                if roster.manage && previous.is_some_and(|version| roster.version > version) {
                    push.push(i as u32);
                }
            }
            let drive = !relay.kept && relay.drive.is_none_or(|at| now.saturating_sub(at) >= 10 * 60_000);
            if drive { relay.drive = Some(now) }
            FileRelayWork { push, drive }
        }
        pub fn files_drive_kept(core: &mut Core, account: i64) {
            let relay = &mut core.files.relay;
            if relay.account == Some(account) { relay.kept = true }
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod recorded;
