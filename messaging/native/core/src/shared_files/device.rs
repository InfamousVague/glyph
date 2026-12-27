//! Choosing work for the device's handles. No file data, signers or Flutter objects are needed.
use super::Kind;
use super::book::FileFailure;
use super::send::{UploadState, UploadView};
use super::store::{FileIssue, FileWake, files_issue};
use crate::{calls, names, wire};
use std::collections::HashSet;

pub(super) const RESTORE: usize = 128;
const PAGE: u64 = 256 << 10;
const IMAGE: i64 = crate::pictures::thumbnail::FILE as i64;

pub(super) fn page_count(lengths: Vec<u32>, window: usize, page: u64) -> u32 {
    let (mut n, mut size) = (0, 0);
    for len in lengths.into_iter().take(window) {
        size += u64::from(len);
        n += 1;
        if size >= page {
            break;
        }
    }
    n
}

names! {
    pub enum FileThumbRoute { Skip, Frame, Disk, Memory }
    pub enum FileJournalEvent { Add, Flush, Saved, Failed }
    pub enum FileDelta { Same, Stage, Finish, Splice }
    pub enum FileExitQueue { Skip, Leave, Scrub }
    pub enum FileThumbSource { Skip, Disk, Bytes }
    pub enum FileChatAction { Reuse, Retry, Queue }
}
wire! {
    pub struct FileTransferSeen<'a> {
        pub seed: &'a str,
        pub blob: Option<&'a str>,
    }
    pub struct FilesCount {
        pub count: Option<u32>,
        pub loading: bool,
    }
    pub struct DeferredFiles {
        pub deferred: bool,
        pub circle: bool,
        pub waiting: bool,
    }
    pub struct FileAuthorSearch {
        pub next: Option<u32>,
        pub name: Option<String>,
    }
    pub struct FileStoredCopy {
        pub keep: bool,
        pub rename: Option<u32>,
    }
    /// The large strings stay in the device's buffer. Only the generation and
    /// these instructions need to cross for each new line or completion.
    pub struct FileJournal {
        pub mark: i64,
        pub damaged: bool,
        pub reset: bool,
        pub rebuild: bool,
        pub retry: bool,
    }
    pub struct FileBatch {
        pub mark: i64,
        pub whole: bool,
        pub tail: bool,
    }
    pub struct FilePatch {
        pub reset: bool,
        pub apply: FileDelta,
    }
    pub struct FileWriterDelays {
        pub quiet: u32,
        pub limit: u32,
        pub progress: u32,
    }
    pub struct FileChatProgress {
        pub progress: f64,
        pub waiting: Option<String>,
        pub retryable: bool,
    }
    pub struct FileChatUpdate {
        pub value: FileChatProgress,
        pub notify: bool,
    }
    pub struct FileDriveSeen<'a> {
        pub seed: &'a str,
        pub drive: bool,
    }
    pub struct FileDriveExit {
        pub seeds: Vec<String>,
        pub stop: Vec<u32>,
    }
    pub struct FileQueueItem {
        pub up: bool,
        pub cancelled: bool,
        pub state: UploadState,
        pub registered: bool,
    }
    pub struct FileQueueWork {
        pub register: Vec<u32>,
        pub waiting: bool,
    }
    pub struct FileSpaceStart {
        pub group: Option<String>,
        pub defer: bool,
        pub window: u32,
    }
    pub struct FileUpdate {
        pub notify: bool,
        pub moved: bool,
        pub renamed: bool,
        pub error: Option<String>,
        pub clear_status: bool,
        pub failure: Option<i64>,
    }
    pub struct FileThumbnailSize {
        pub width: Option<u32>,
        pub height: Option<u32>,
    }
}

calls! {
    now {
        /// Only a held list reports a count. A background refresh keeps its previous count.
        pub fn files_count(ready: bool, loading: bool, count: u32) -> FilesCount {
            FilesCount { count: ready.then_some(count), loading: loading && !ready }
        }
        /// Reconnect just the spaces that needed a circle. Only a pending read needs a new request.
        pub fn files_circles_ready(spaces: Vec<DeferredFiles>) -> Vec<FileWake> {
            spaces.into_iter().enumerate().filter_map(|(i, s)| {
                (s.deferred && s.circle).then_some(FileWake { index: i as u32, refresh: s.waiting })
            }).collect()
        }
        /// Unlike uploads, folder and file edits always require a known, permitted author.
        pub fn files_edit(me: Option<&str>, allowed: Option<bool>) -> bool {
            me.is_some() && allowed == Some(true)
        }
        /// Supply an explanation when the relay or log only supplied a status.
        pub fn files_failure(status: i64, message: &str) -> FileFailure {
            let message = match (message, status) {
                ("", 0) => return files_issue(FileIssue::Missing, ""),
                ("", _) => format!("The files server said {status}."),
                (text, _) => text.to_owned(),
            };
            FileFailure { status, message }
        }
        /// Missing a relay is not an error when a previously saved list is available.
        pub fn files_offline(kept: bool) -> Option<FileFailure> {
            (!kept).then(|| files_failure(0, ""))
        }
        /// Exclude a partial upload only in the space where its transfer is held.
        pub fn files_space_parts(seed: &str, parts: Vec<&str>, rows: Vec<FileTransferSeen>) -> Vec<u32> {
            let going = rows.into_iter().filter(|r| r.seed == seed).filter_map(|r| r.blob).collect();
            super::store::files_other_parts(parts, going)
        }
        /// Waiting is temporary. A failed transfer keeps its explanation across restarts.
        pub fn files_saved_error(state: UploadState, error: Option<&str>) -> Option<String> {
            error.filter(|_| state == UploadState::Failed).map(String::from)
        }
        /// A lookup can open a chat and attach listeners. Request only one room
        /// at a time. No next room and no match means use the profile.
        pub fn files_author_search(count: u32, last: Option<u32>, name: Option<&str>) -> FileAuthorSearch {
            let name = name.filter(|s| !s.is_empty()).map(str::to_owned);
            let i = last.map_or(0, |index| index.saturating_add(1));
            FileAuthorSearch {next: (name.is_none() && i < count).then_some(i),name}
        }
        /// Separate attempts at the same path have distinct keys. Downloads use
        /// only the file id, so reopening them joins the original transfer.
        pub fn files_transfer_key(seed: &str, item: &str, at: Option<i64>) -> String {
            match at {
                Some(at) => format!("{seed}:{at}:{item}"),
                None => format!("{seed}:{item}"),
            }
        }
        /// Existing transfers win. Restore just the first occurrence of every
        /// remaining id, in queue order, in a single pass.
        pub fn files_restore_order(existing: Vec<String>, incoming: Vec<String>) -> Vec<u32> {
            let mut seen: HashSet<_> = existing.into_iter().collect();
            incoming.into_iter().enumerate().filter_map(|(i,key)|seen.insert(key).then_some(i as u32)).collect()
        }
        /// Prefer the exact cached name. Otherwise use the first file, preserving
        /// the directory's order even if more than one old copy is present.
        pub fn files_stored_copy(exact: bool, files: Vec<bool>) -> FileStoredCopy {
            let rename = if exact {None} else {files.into_iter().position(|file|file).map(|i|i as u32)};
            FileStoredCopy {keep:exact,rename}
        }

        pub fn files_writer_delays() -> FileWriterDelays {
            FileWriterDelays { quiet: 300, limit: 2000, progress: 120 }
        }
        /// The first write after a failed line must replace the whole log.
        /// A failed whole alone waits for another change rather than looping.
        pub fn files_journal(previous: Option<FileJournal>, event: FileJournalEvent, batch: Option<FileBatch>) -> FileJournal {
            use FileJournalEvent::*;
            let mut state = FileJournal {
                mark: previous.as_ref().map_or(0, |p| p.mark),
                damaged: previous.is_some_and(|p| p.damaged),
                reset: false, rebuild: false, retry: false,
            };
            match (event, batch) {
                (Add, Some(write)) => {
                    state.mark = write.mark;
                    state.reset = write.whole;
                    state.damaged &= !write.whole;
                }
                (Failed, Some(write)) if write.mark == state.mark => {
                    state.damaged = true;
                    state.retry = !write.whole || write.tail;
                }
                (Flush, _) => {
                    state.rebuild = state.damaged;
                    state.damaged = false;
                }
                _ => {}
            }
            state
        }
        /// A replacement becomes visible only when its last contiguous part arrives.
        /// A zero-length splice can still truncate the old list.
        pub fn files_delta(part: Option<u32>, staged: u32, more: bool, entries: u32, after: i64, seq: i64) -> Option<FilePatch> {
            let apply = match part {
                Some(from) if from != 0 && from != staged => return None,
                Some(_) if more => FileDelta::Stage,
                Some(_) => FileDelta::Finish,
                None if entries > 0 || after != seq => FileDelta::Splice,
                None => FileDelta::Same,
            };
            Some(FilePatch { reset: part == Some(0), apply })
        }
        /// An unopened queue may still carry drive credentials. Only an unopened
        /// native queue should be rewritten outside the live upload engine.
        pub fn files_exit_queue(active: bool, transfers: bool, browser: bool) -> FileExitQueue {
            match (active, transfers, browser) {
                (true, true, _) => FileExitQueue::Leave,
                (false, _, false) => FileExitQueue::Scrub,
                _ => FileExitQueue::Skip,
            }
        }
        /// Upload notifications cover the whole store. Only changes visible to this
        /// attachment are forwarded, except a failure must always wake its sender.
        pub fn files_chat_update(previous: Option<FileChatProgress>, row: UploadView, size: i64, failed: bool) -> FileChatUpdate {
            let waiting = (row.state == UploadState::Waiting).then(|| row.error.unwrap_or_else(|| "Waiting for the relay".into()));
            let value = FileChatProgress { progress: files_progress(row.done,size,row.state), waiting, retryable: row.retryable };
            FileChatUpdate { notify: failed || previous.as_ref() != Some(&value), value }
        }

        /// One drive may occur in the list and in several transfers, including a transfer with an old channel.
        pub fn files_exit(spaces: Vec<FileDriveSeen>, transfers: Vec<FileDriveSeen>) -> FileDriveExit {
            let mut seen = HashSet::new();
            let seeds = spaces.iter().chain(&transfers).filter(|c| c.drive && seen.insert(c.seed)).map(|c| c.seed.to_owned()).collect();
            let stop = transfers.iter().enumerate().filter_map(|(i, t)| seen.contains(t.seed).then_some(i as u32)).collect();
            FileDriveExit { seeds, stop }
        }
        /// A reconnect wakes waiting uploads. On a restart every outstanding upload is registered again.
        pub fn files_queue_work(rows: Vec<FileQueueItem>) -> FileQueueWork {
            let mut work = FileQueueWork { register: vec![], waiting: false };
            for (i, row) in rows.into_iter().enumerate().filter(|(_, r)| r.up) {
                work.waiting |= row.state == UploadState::Waiting;
                if !row.cancelled && row.state != UploadState::Done && !row.registered {
                    work.register.push(i as u32);
                }
            }
            work
        }
        /// A completed chat attachment is reused. A transfer still in the queue keeps its slot.
        pub fn files_chat_action(finished: bool, present: bool) -> FileChatAction {
            if finished { FileChatAction::Reuse } else if present { FileChatAction::Retry } else { FileChatAction::Queue }
        }
        pub fn files_begin_space(blend: bool, circle: Option<&str>, signer: bool, circles: bool, kept: bool, count: u32) -> FileSpaceStart {
            let group = circle.filter(|_| !blend).map(String::from);
            let defer = !signer || group.is_some() && !circles;
            let window = if kept && count as usize > RESTORE { RESTORE as u32 } else { 0 };
            FileSpaceStart { group, defer, window }
        }
        /// Admit the entry crossing the size threshold. Even a single large operation must make progress.
        pub fn files_restore_count(lengths: Vec<u32>) -> u32 {
            page_count(lengths, RESTORE, PAGE)
        }
        /// The app owns the role callbacks. Anonymous uploads are permitted only where the circle allows them.
        pub fn files_upload_allowed(circle: bool, role: Option<bool>) -> bool {
            circle && role.unwrap_or(true)
        }
        pub fn files_upload_current(left: bool, owner: Option<&str>, me: Option<&str>) -> bool {
            !left && owner == me
        }
        /// The relay's Done does not reach the view until the local copy has also landed.
        pub fn files_upload_change(previous: UploadView, row: UploadView, keys: Option<&str>) -> Option<FileUpdate> {
            use UploadState::*;
            if row.state == Done { return None; }
            let error = keys.filter(|_| row.state == Waiting).map(String::from).or(row.error);
            Some(FileUpdate {
                notify: row.state != previous.state || previous.error != error || previous.retryable != row.retryable,
                moved: previous.done != row.done,
                renamed: previous.blob != row.blob,
                error,
                clear_status: row.state != Running,
                failure: (row.state == Failed).then_some(if row.retryable { 0 } else { 413 }),
            })
        }
        pub fn files_progress(done: i64, size: i64, state: UploadState) -> f64 {
            if size <= 0 { f64::from(u8::from(state == UploadState::Done)) } else { (done as f64 / size as f64).clamp(0.0, 1.0) }
        }
        pub fn files_hash_percent(read: i64, size: i64) -> u32 {
            ((i128::from(read) * 100) / i128::from(size.max(1))).clamp(0, 99) as u32
        }
        /// The same image bound applies to the picker, upload and the local preview queue.
        pub fn files_thumb_source(kind: u32, size: i64, path: bool, enabled: bool) -> FileThumbSource {
            let image = kind == Kind::Image as u32;
            if !enabled || image && size > IMAGE { FileThumbSource::Skip }
            else if path { FileThumbSource::Disk }
            else if image { FileThumbSource::Bytes }
            else { FileThumbSource::Skip }
        }
        pub fn files_thumb_local(kind: u32, size: i64) -> bool {
            kind == Kind::Video as u32 || kind == Kind::Image as u32 && size <= IMAGE
        }
        /// A path can be decoded without first reading it into Dart. A video needs an OS frame.
        pub fn files_thumb_route(kind: u32, bytes: Option<i64>, most: i64) -> FileThumbRoute {
            use FileThumbRoute::*;
            match bytes {
                _ if most <= 0 => Skip,
                Some(size) if files_thumb_local(kind, size) => Memory,
                Some(_) => Skip,
                None if kind == Kind::Video as u32 => Frame,
                None => Disk,
            }
        }
        pub fn files_thumb_slots(running: u32, waiting: u32) -> u32 {
            2_u32.saturating_sub(running).min(waiting)
        }
        pub fn files_thumb_sizes(width: u32, height: u32, most: u32) -> Vec<FileThumbnailSize> {
            super::send::upload_sides(most).into_iter().map(|side| FileThumbnailSize {
                width: (width >= height).then_some(side), height: (height > width).then_some(side),
            }).collect()
        }
    }
}
