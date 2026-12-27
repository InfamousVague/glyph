//! The files that a page shows, what can be done with them, and the choices that last across folder passes.
use super::drop::{Arrived, Pin};
use super::kinds::{self, Kind};
use super::list::{self, List, Look, Rules, Sort};
use super::model::FileLogEntry;
use super::send::UploadState;
use super::sync::{self, Folder, Report, Said};
use crate::crypto::sha256;
use crate::files::hex;
use crate::json::Json;
use crate::running::Core;
use crate::spaces::file;
use crate::text::units;
use crate::time::{Ahead, Calendar, DAY, HOUR, MINUTE};
use crate::{calls, wire};
use std::collections::{HashMap, HashSet};

pub(super) const TILE_AGE: i64 = 7 * DAY;

pub(crate) mod cache;
mod ui;
use ui::*;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod ui_tests;

#[derive(Default)]
pub(super) struct Screen {
    folders: HashMap<u32, Review>,
    arrived: Arrived,
    armed: Option<(u32, i64)>,
    token: u32,
}

#[derive(Default)]
struct Review {
    folder: Folder,
    running: Option<Said>,
}

crate::names! {
    pub enum DropPayload { Remote, Pin, Files, Text }
    pub enum DropPaste { Picture, Overflow, Text }
    pub enum DropStage { Discard, Many, Review }
    pub enum FilePickResult { Denied, Changed, Send }
    pub enum FileSyncOption { Ignore, Inspect, Offer }
    pub enum FilesOpenRoute { Page, Play, Inspect, Mixer }
    pub enum FilesViewSource { Device, Blocked, Audio, Fetch, Words, Picture }
}

wire! {
    pub struct DropBuddy<'a> {
        pub id: &'a str,
        pub state: &'a str,
    }
    pub struct DropRecipients {
        pub mine: bool,
        pub buddies: Vec<u32>,
    }
    pub struct DropPicker {
        pub photos: u32,
        pub files: u32,
        pub content: bool,
        pub owned: bool,
    }
    pub struct StreetView {
        pub allowed: bool,
        pub zoom: f64,
        pub refocus: bool,
    }
    pub struct FilePaneState<'a> {
        pub preference: Option<&'a str>,
        pub local: &'a str,
        pub sort: &'a str,
        pub query: &'a str,
        pub ready: bool,
        pub empty: bool,
        pub loading: bool,
        pub offline: bool,
    }
    pub struct FilesPane {
        pub view: String,
        pub sort: u32,
        pub words: String,
        pub unread: bool,
    }
    pub struct FilePaneUpload<'a> {
        pub seed: &'a str,
        pub up: bool,
        pub chat: bool,
    }
    pub struct FilePickGroup {
        pub owned: bool,
        pub indices: Vec<u32>,
    }
    pub struct FilesViewText {
        pub text: String,
        pub more: bool,
    }
    pub struct FilesChatItem {
        pub name: String,
        pub mime: String,
        pub thumb: bool,
    }
    /// Paths, counts and the folder actions the person may take.
    pub struct FilesFolder {
        pub path:String,
        pub files:u32,
        pub folders:u32,
        pub create:bool,
        pub change:bool,
        pub contents:bool,
    }
    /// Consecutive uploads share a heading, two files at most.
    pub struct FilesEvent {
        pub first:String,
        pub second:Option<String>,
        pub day:bool,
    }
    /// The existing list owns every file. Only their ids cross when someone sorts or searches.
    pub struct FilesPage {
        pub here:Option<String>,
        pub view:String,
        pub order:Vec<String>,
        pub folders:Vec<FilesFolder>,
        pub neighbors:Vec<String>,
        pub activity:Vec<FilesEvent>,
        pub add:bool,
        pub create:bool,
        pub empty:bool,
    }
    /// A read-only page is available before the relay and device signer are.
    pub struct FilesHeld {
        pub entries:Vec<FileLogEntry>,
        pub owner:String,
        pub id:Option<String>,
        pub roster:Option<String>,
        pub strict:Option<i64>,
        pub me:String,
        pub own:bool,
    }
    pub struct FilesLook {
        pub folder:Option<String>,
        pub kind:Option<u32>,
        pub words:String,
        pub view:String,
        pub sort:String,
        pub calendar:Vec<Ahead>,
        pub allowed:bool,
        pub transfers:bool,
    }
    pub struct FilesMenu {
        pub actions:Vec<String>,
        pub top:bool,
        pub destinations:Vec<String>,
        pub share:Vec<String>,
        pub contents:bool,
    }
    pub struct FilesDevice {
        pub browser:bool,
        pub open:bool,
        pub watch:bool,
        pub reveal:bool,
        pub save:bool,
        pub share:bool,
    }
    /// A pick may still be a content URI, in which case the host supplies its name and size.
    pub struct FilesPick {
        pub path:String,
        pub copy:bool,
        pub name:String,
        pub mime:String,
    }
    pub struct FilesPicks {
        pub picks:Vec<FilesPick>,
        pub thumb:u32,
        pub problem:Option<String>,
    }
    pub struct FilesDestination {
        pub id:String,
        pub circle:Option<String>,
        pub name:String,
        pub allowed:bool,
        pub remote:bool,
    }
    /// What the person decided about the preceding folder pass.
    pub struct FolderDecision {
        pub allow:Vec<String>,
        pub keep:Vec<String>,
    }
    pub struct FolderReview {
        pub here:Vec<String>,
        pub there:Vec<String>,
        pub wake:Option<i64>,
    }
    pub struct FileTextPage {
        pub text: String,
        pub next: Option<i64>,
    }
    pub struct FileTextLimits {
        pub most: u32,
        pub preview: u32,
        pub page: u32,
        pub pictures: i64,
    }
    pub struct StreetTile {
        pub read: bool,
        pub remove: bool,
        pub sweep: bool,
    }
    pub struct DropPoint {
        pub lat: f64,
        pub lon: f64,
        pub area: bool,
    }
    pub struct DropTransport {
        pub kind: String,
        pub hub_only: bool,
        pub ack: bool,
    }
    pub struct DropAccess<'a> {
        pub peer: &'a str,
        pub location: bool,
        pub allowed: bool,
    }
    pub struct DropReview {
        pub peers: Vec<String>,
        pub pins: Vec<String>,
        pub remove: Vec<u32>,
    }
    pub struct DropExisting {
        pub location: bool,
        pub token: Option<u32>,
    }
    pub struct DropRow {
        pub previous: Option<u32>,
        pub incoming: Option<u32>,
    }
    pub struct DropItem {
        pub until:i64,
        pub peer:String,
        pub body:String,
    }
}

/// Compute the restricted ancestors once per list, not once per visible folder.
impl From<Pin> for DropPoint {
    fn from(pin: Pin) -> Self {
        Self { lat: pin.lat, lon: pin.lon, area: pin.area }
    }
}

fn restricted<'a>(list: &'a List, rules: &Rules, me: &str) -> HashSet<&'a str> {
    let mut denied = HashSet::new();
    for f in list.files().filter(|f| !rules.may_change(me, &f.by)) {
        for path in std::iter::successors(f.file.folder.as_deref(), |p| list::parent(p)) {
            if !denied.insert(path) {
                break;
            }
        }
    }
    denied
}

fn folder(list: &List, path: &str, rules: &Rules, me: &str, denied: &HashSet<&str>) -> FilesFolder {
    let (files, folders) = list.count_in(path);
    let change = !me.is_empty() && rules.may_add(me);
    let contents = change && !denied.contains(path);
    FilesFolder {
        path: path.into(),
        files: files as u32,
        folders: folders as u32,
        change,
        contents,
        create: change && list::names(Some(path)).count() < list::DEEPEST,
    }
}

fn browser_view(name: &str) -> &'static str {
    match name {
        "grid" => "grid",
        "activity" => "activity",
        _ => "columns",
    }
}

fn browser_sort(view: &str, sort: &str) -> Sort {
    if view == "activity" { Sort::Newest } else { Sort::named(sort) }
}

fn page(list: &List, rules: &Rules, me: &str, own: bool, look: FilesLook) -> FilesPage {
    let view = browser_view(&look.view);
    let here = std::iter::successors(look.folder.as_deref(), |p| list::parent(p)).find(|p| list.folders.contains(*p));
    let sort = browser_sort(view, &look.sort);
    let kind = look.kind.and_then(|n| Kind::ALL.get(n as usize).copied());
    let deep = view == "activity" || (here.is_none() && (own || view == "grid"));
    let (files, folders) = list.look(&Look { folder: here, kind, words: &look.words, deep, sort });
    let neighbors = match here {
        Some(d) if units::trim(&look.words).is_empty() => list.folders_in(list::parent(d)),
        _ => folders.clone(),
    };
    let calendar = Calendar(look.calendar);
    let mut activity = vec![];
    if view == "activity" {
        let mut at = 0;
        while let Some(first) = files.get(at) {
            let day = calendar.day(first.at);
            let second =
                files.get(at + 1).filter(|next| first.by == next.by && first.file.folder == next.file.folder && day == calendar.day(next.at));
            activity.push(FilesEvent {
                first: first.file.id.clone(),
                second: second.map(|f| f.file.id.clone()),
                day: at == 0 || calendar.day(files[at - 1].at) != day,
            });
            at += 1 + usize::from(second.is_some());
        }
    }
    let can = rules.may_add(me);
    let denied = if can && !folders.is_empty() { restricted(list, rules, me) } else { HashSet::new() };
    FilesPage {
        here: here.map(str::to_owned),
        view: view.into(),
        order: files.iter().map(|it| it.file.id.clone()).collect(),
        folders: folders.iter().map(|d| folder(list, d, rules, me, &denied)).collect(),
        neighbors: neighbors.into_iter().map(str::to_owned).collect(),
        activity,
        add: look.allowed && (me.is_empty() || can),
        create: !me.is_empty() && can && list::names(here).count() < list::DEEPEST,
        empty: kind.is_none() && list.folders.is_empty() && list.files().next().is_none() && !look.transfers,
    }
}

fn offline(held: &FilesHeld) -> Option<(List, Rules)> {
    let rules = super::book::opening(held.id.as_deref(), held.roster.as_deref());
    let log = held.entries.iter().map(list::Entry::replay_row).collect::<Option<Vec<_>>>()?;
    Some((List::read(&log, &held.owner, &rules, held.strict), rules))
}

fn menu(list: &List, rules: &Rules, me: &str, own: bool, target: &str, is_folder: bool, device: FilesDevice) -> Option<FilesMenu> {
    let mut actions = vec![];
    let mut share = vec![];
    if device.open {
        actions.push("open")
    }
    let (parent, change, contents) = if is_folder {
        if !list.folders.contains(target) {
            return None;
        }
        let f = folder(list, target, rules, me, &restricted(list, rules, me));
        actions.push("link");
        if f.create {
            actions.push("create")
        }
        share.extend(list.files().filter(|f| f.file.folder.as_deref().is_some_and(|d| list::is_in(d, target))).map(|v| v.file.id.clone()));
        (list::parent(target), f.change, f.contents)
    } else {
        let item = list.get(target)?;
        if own && !device.browser {
            actions.push("send")
        }
        if matches!(item.kind(), Kind::Audio | Kind::Video) && device.watch {
            actions.push("watch")
        }
        actions.push("link");
        share.push(target.into());
        if device.reveal {
            actions.push("reveal")
        }
        if device.save {
            actions.push("save")
        }
        if device.share {
            actions.push("share")
        }
        let change = !me.is_empty() && rules.may_change(me, &item.by);
        (item.file.folder.as_deref(), change, change)
    };
    let mut destinations = vec![];
    if change {
        actions.extend(["rename", "move", "delete"]);
        destinations.extend(list.folders.iter().filter(|d| Some(d.as_str()) != parent && (!is_folder || !list::is_in(d, target))).cloned());
        destinations.sort_by_cached_key(|s| super::lower(s).encode_utf16().collect::<Vec<_>>());
    }
    Some(FilesMenu { actions: actions.into_iter().map(str::to_owned).collect(), top: change && parent.is_some(), destinations, share, contents })
}

const CARD_FILES: usize = crate::signed::FileCard::LIMIT;

fn picks(paths: Vec<String>, sizes: Vec<i64>, windows: bool, assistant: bool, drop: bool) -> FilesPicks {
    let problem = |why: &str| FilesPicks { picks: vec![], thumb: 0, problem: Some(why.into()) };
    if paths.is_empty() {
        return problem("empty");
    }
    if paths.len() > CARD_FILES && (!assistant || drop) {
        return problem("many");
    }
    if drop && paths.len() != sizes.len() {
        return problem("size");
    }
    let mut picks = vec![];
    for (i, path) in paths.into_iter().take(CARD_FILES).enumerate() {
        let copy = !drop && path.starts_with("content:");
        let name = path.rsplit(|c| c == '/' || windows && c == '\\').next().unwrap_or_default();
        let mut name = file::clean_name(name);
        if drop && (name.is_empty() || !(0..=super::drop::FILE_MOST).contains(&sizes[i])) {
            return problem("size");
        }
        if name.is_empty() {
            name = "File".into()
        }
        let mime = file::mime_of(&name).into();
        picks.push(FilesPick { path, copy, name, mime });
    }
    FilesPicks { thumb: if drop { 1024 } else { crate::signed::files_sent_picture_room(picks.len() as u32) }, picks, problem: None }
}

fn tile(url: &str) -> Option<String> {
    let path = url.strip_prefix("https://tile.openstreetmap.org/")?.strip_suffix(".png")?;
    let mut segments = path.split('/');
    for i in 0..3 {
        let number = segments.next()?;
        if number.is_empty() || i == 0 && number.len() > 2 || !number.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }
    segments.next().is_none().then(|| hex(&sha256(url.as_bytes())))
}

calls! {
    now {
        /// Supply the last process result to get a folder or the next command to try.
        pub fn files_choose_folder(system: &str, prompt: &str, home: Option<&str>, powershell: &str, reply: Option<FileFolderReply<'_>>) -> FileFolderChoice {
            ui::chooser(system, prompt, home, powershell, reply)
        }
        pub fn files_drive_index(folders: Vec<String>, kinds: Vec<u32>) -> FileDriveIndex {
            ui::index(folders, kinds)
        }
        pub fn files_drive_rows(
            branches: Vec<FileFolderBranch>,
            open: Vec<String>,
            show: Option<&str>,
            toggle: Option<&str>,
            refresh: bool,
        ) -> FileDriveRows {
            ui::sidebar(branches, open, show, toggle, refresh)
        }
        pub fn files_folder_removal(files: u32, folders: u32, contents: bool) -> FileFolderRemoval {
            if files == 0 && folders == 0 {
                FileFolderRemoval::Empty
            } else if contents {
                FileFolderRemoval::Contents
            } else {
                FileFolderRemoval::Protected
            }
        }
        pub fn files_name_selection(name: &str) -> u32 {
            let before = name.rsplit_once('.').filter(|(a, _)| !a.is_empty()).map_or(name, |(a, _)| a);
            units::length(before) as u32
        }
        pub fn files_name_submission(raw: &str) -> Option<String> {
            let text = units::trim(raw);
            (!text.is_empty()).then(|| text.to_owned())
        }
        pub fn files_cache_issue(inspect: bool, limits: bool, errors: i64) -> FileCacheIssue {
            match (inspect, limits) {
                (true, true) => FileCacheIssue::Both,
                (true, false) => FileCacheIssue::Usage,
                (false, true) => FileCacheIssue::Limits,
                _ if errors > 0 => FileCacheIssue::Incomplete,
                _ => FileCacheIssue::None,
            }
        }
        pub fn files_cache_choice(current: cache::FilesLimits, next: cache::FilesLimits) -> FileCacheChoice {
            if current == next {
                FileCacheChoice::Stay
            } else if cache::files_cache_tighter(current, next) {
                FileCacheChoice::Confirm
            } else {
                FileCacheChoice::Apply
            }
        }
        /// None for saving a policy. A manual clear only considers the selected group.
        pub fn files_cache_report(errors: i64, removed: i64, downloads: i64, streams: i64, stream: Option<bool>) -> FileCacheReport {
            if errors > 0 {
                return if removed > 0 { FileCacheReport::Partial } else { FileCacheReport::Failed };
            }
            if removed > 0 {
                return FileCacheReport::Cleared;
            }
            match stream {
                None => FileCacheReport::Saved,
                Some(true) if streams > 0 => FileCacheReport::Busy,
                Some(false) if downloads > 0 => FileCacheReport::Busy,
                _ => FileCacheReport::Empty,
            }
        }
        pub fn files_tile_missing(status: i64) -> bool {
            matches!(status, -2 | 404 | 410)
        }
        /// The inspector is an explicit request. Browser limits apply even there.
        pub fn files_picture_wait(name: &str, mime: &str, size: i64, browser: bool, ask: bool, missing: bool, inspector: bool) -> Option<u32> {
            if browser && !files_preview(name, mime, size) {
                return None;
            }
            if inspector {
                return Some(180);
            }
            (ask && size <= files_text_limits().pictures && !missing).then_some(0)
        }
        pub fn files_preview_tools(input: FilePreviewInfo<'_>) -> FilePreviewTools {
            let visible = match Kind::of(input.name, input.mime) {
                Kind::Image => kinds::is_drawn(input.name, input.mime, input.heic),
                Kind::Audio | Kind::Text | Kind::Code => true,
                _ => false,
            };
            let beside = visible && (input.wide || input.chat);
            FilePreviewTools {
                gone: !input.chat && input.ready && !input.listed,
                save: beside && input.save,
                share: beside && input.share,
                menu: !input.chat,
            }
        }
        pub fn files_link_title(raw: &str, fallback: &str) -> String {
            files_name_submission(raw).unwrap_or_else(|| fallback.to_owned())
        }
        pub fn files_link_tools(gone: Option<&str>, expires: bool) -> FileLinkTools {
            let state = match gone {
                Some("revoked") => FileDealState::Revoked,
                Some("expired") => FileDealState::Expired,
                _ if expires => FileDealState::Until,
                _ => FileDealState::Open,
            };
            let action = match gone {
                None => FileDealAction::Revoke,
                Some("revoked") => FileDealAction::Enable,
                _ => FileDealAction::Renew,
            };
            FileLinkTools { state, action, views: 200 }
        }
        pub fn files_link_defaults() -> FileLinkDefaults {
            FileLinkDefaults { vault: "deal_links".into(), life: "week".into(), watermark: true, downloads: false }
        }
        pub fn files_page_tools(view: &str, empty: bool, unread: bool, add: bool, allowed: bool, picker: bool) -> FilePageTools {
            let add = add && allowed;
            let empty = empty && !unread;
            FilePageTools { add, pick: add && picker, empty, sort: !empty && view != "activity" }
        }
        pub fn files_upload_tools(state: UploadState, retryable: bool, status: bool) -> FileUploadTools {
            FileUploadTools {
                retry: state == UploadState::Failed && retryable,
                cancel: state != UploadState::Done,
                progress: state == UploadState::Running && !status,
            }
        }
        pub fn files_move_current(previous: Option<&str>, current: Option<&str>, present: bool) -> bool {
            present && current == previous
        }
        /// A filter may exclude the old selection even when it is still in the same folder.
        pub fn files_inspector_keep(folder: Option<&str>, here: Option<&str>, own: bool, searching: bool, kind: bool, listed: bool) -> bool {
            if searching || kind { listed } else { (own && here.is_none()) || folder == here }
        }
        pub fn files_drive_types(counts: Vec<u32>, selected: Option<u32>) -> Vec<u32> {
            counts.iter().enumerate().filter_map(|(i, &count)| (count > 0 || Some(i as u32) == selected).then_some(i as u32)).collect()
        }

        /// The app can have the paired phone's account without its own credentials.
        pub fn files_drive_here(files: bool, account: bool, phone: bool) -> bool {
            files && (account || phone)
        }
        pub fn files_drive_sync(custom: bool, here: bool) -> bool {
            !custom && here
        }
        /// A room may not be held yet. Invites are rechecked once its permissions arrive.
        pub fn files_header_tools(own: bool, chat: bool, sidebar: bool, invite: Option<bool>, folder: bool, kind: bool) -> FileHeaderTools {
            FileHeaderTools {
                links: !chat && !sidebar,
                chat: !own,
                invite: !own && invite.unwrap_or(true),
                settings: !own && invite.is_some(),
                up: !chat && (folder || kind),
            }
        }
        pub fn files_external_tools(play: bool, recording: bool, open: bool, ending: bool, program: bool) -> FileExternalTools {
            let warn = !play && (ending || program);
            FileExternalTools { warn, open: open && !play && !warn, mixer: play && recording, play }
        }
        pub fn files_cache_here(browser: bool, web: bool) -> bool {
            !browser && !web
        }
        pub fn files_cache_tools(busy: bool, loading: bool, limits: bool, downloads: Option<i64>, streams: Option<i64>) -> FileCacheTools {
            let active = !busy && !loading;
            let clear = |bytes: Option<i64>| active && bytes.is_some_and(|n| n != 0);
            FileCacheTools { limits: active && limits, downloads: clear(downloads), streams: clear(streams) }
        }

        /// The old list preference becomes columns. An empty first read must not claim an empty space.
        pub fn files_pane(input: FilePaneState) -> FilesPane {
            let view = browser_view(input.preference.unwrap_or(input.local));
            FilesPane {
                view: view.into(), sort: browser_sort(view,input.sort) as u32,
                words: super::lower(units::trim(input.query)),
                unread: !input.ready && input.empty && (input.loading || input.offline),
            }
        }
        pub fn files_visible_uploads(seed: &str, rows: Vec<FilePaneUpload>) -> Vec<u32> {
            rows.iter().enumerate().filter_map(|(i,row)| (row.seed == seed && row.up && !row.chat).then_some(i as u32)).collect()
        }
        /// A selection taken before a permission or folder change cannot follow it.
        pub fn files_pick_result(chosen: Option<&str>, current: Option<&str>, allowed: bool, present: bool) -> FilePickResult {
            if !allowed {FilePickResult::Denied}
            else if chosen == current && (chosen.is_none() || present) {FilePickResult::Send}
            else {FilePickResult::Changed}
        }
        /// Temporary copies are first, and are the only ones the caller may discard.
        pub fn files_pick_groups(copies: Vec<bool>, discard: bool) -> Vec<FilePickGroup> {
            [true,false].into_iter().filter(|&owned| owned || !discard).filter_map(|owned| {
                let indices = copies.iter().enumerate().filter_map(|(i,&copy)| (copy == owned).then_some(i as u32)).collect::<Vec<_>>();
                (!indices.is_empty()).then_some(FilePickGroup {owned,indices})
            }).collect()
        }
        /// Never load a folder choice for an unrelated space. A previous choice stays stoppable after demotion.
        pub fn files_sync_option(mine: bool, custom: bool, supported: bool, kind: &str, allowed: bool, chosen: Option<bool>) -> FileSyncOption {
            if mine || custom || !supported || kind != "files" {FileSyncOption::Ignore}
            else if chosen.is_none() {FileSyncOption::Inspect}
            else if allowed || chosen == Some(true) {FileSyncOption::Offer}
            else {FileSyncOption::Ignore}
        }
        pub fn files_can_nest(folder: Option<&str>) -> bool {
            super::model::file_folder_names(folder).len() < list::DEEPEST
        }

        /// Which text renderer to use, in the order Markdown, plain, source.
        /// Contact and calendar attachments keep their structured actions.
        pub fn files_text_kind(name: &str, mime: &str) -> Option<u32> {
            let ending = kinds::ending(name);
            let mime = units::trim(mime.split(';').next().unwrap_or_default()).to_lowercase();
            if matches!(&*ending, "md" | "markdown" | "mdown" | "mkd") || matches!(&*mime, "text/markdown" | "text/x-markdown") {
                return Some(0);
            }
            if matches!(&*ending, "csv" | "tsv") || mime == "application/json" {
                return Some(2);
            }
            if matches!(&*ending, "vcf" | "ics") || mime.contains("vcard") || mime.contains("calendar") || mime == "text/directory" {
                return None;
            }
            match Kind::of(name, &mime) {
                Kind::Text => Some(1),
                Kind::Code => Some(2),
                _ => None,
            }
        }
        pub fn files_text_limits() -> FileTextLimits {
            FileTextLimits { most: 64, preview: 4096, page: 64 << 10, pictures: 12 << 20 }
        }
        pub fn files_text_auto(local: bool, on_device: bool, size: i64) -> bool {
            local || on_device || (1..=256 << 10).contains(&size)
        }
        /// Read one extra byte so a page never cuts through a UTF-8 character.
        /// Prefer a paragraph or line break in the latter half of the page.
        pub fn files_text_page(bytes: &[u8], start: i64, limit: u32, preview: bool) -> Option<FileTextPage> {
            if bytes.contains(&0) { return None }
            let limit = limit as usize;
            let mut end = bytes.len().min(limit);
            let next = if bytes.len() > limit {
                while end > 0 && bytes[end] & 0xc0 == 0x80 {
                    end -= 1;
                }
                if end == 0 { return None }
                if let Some(line) = bytes[..end].iter().rposition(|&b| b == b'\n').filter(|&i| i > limit / 2) {
                    let paragraph = (limit / 2 + 1..=line).rev().find(|&i| bytes[i - 1..=i] == *b"\n\n");
                    end = paragraph.unwrap_or(line) + 1;
                }
                Some(start.checked_add(end as i64)?)
            } else { None };
            let text = std::str::from_utf8(&bytes[..end]).ok()?;
            let text = text.strip_prefix('\u{feff}').unwrap_or(text);
            let text = if preview {
                let end = text.match_indices('\n').nth(15).map_or(text.len(), |(i,_)| i);
                text[..end].trim_end_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
            } else { text };
            Some(FileTextPage { text: text.into(), next })
        }
        pub fn files_sticker(name: &str) -> Option<String> {
            let (kind, id) = name.strip_prefix("ghost-sticker-mcp-")?.strip_suffix(".png")?.split_once('-')?;
            (matches!(kind, "reaction" | "sticker") && crate::files::is_hex(id,24)).then(|| kind.to_owned())
        }
        /// A recording name is only a hint when there is no local file to inspect.
        pub fn files_open_route(name: &str, mime: &str, browser: bool, player: bool, mixer: bool, named: bool, cached: bool) -> FilesOpenRoute {
            use FilesOpenRoute::*;
            if browser || !player || Kind::of(name, mime) != Kind::Video { return Page }
            if mixer && super::lower(name).ends_with(".mp4") {
                if cached { return Inspect }
                if named { return Mixer }
            }
            Play
        }

        /// A cached tab URL can still be read even if this file is now over
        /// the automatic preview limit. The stream player requires a device.
        pub fn files_view_source(name: &str, mime: &str, size: i64, browser: bool, cached: bool, player: bool) -> FilesViewSource {
            use FilesViewSource::*;
            if !browser && cached { return Device }
            if browser && !cached && !files_preview(name, mime, size) { return Blocked }
            match Kind::of(name, mime) {
                Kind::Audio if player && !browser => Audio,
                Kind::Image if browser => Picture,
                Kind::Text | Kind::Code if browser => Words,
                _ => Fetch,
            }
        }

        pub fn files_view_limit() -> u32 { 256 << 10 }

        /// The standalone viewer accepts malformed text and shows replacement
        /// characters, including when its byte limit splits a character.
        pub fn files_view_text(bytes: &[u8], length: i64) -> FilesViewText {
            let limit = files_view_limit() as usize;
            let bytes = &bytes[..bytes.len().min(limit)];
            let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
            FilesViewText { text: String::from_utf8_lossy(bytes).into_owned(), more: length > limit as i64 }
        }

        /// The browser shows the embedded thumbnails above the complete
        /// attachment list. It never fetches the originals for this stack.
        pub fn files_browser_pictures(items: Vec<FilesChatItem>, heic: bool) -> Vec<u32> {
            items.iter().enumerate()
                .filter(|(_, item)| item.thumb && kinds::is_drawn(&item.name, &item.mime, heic))
                .map(|(i, _)| i as u32)
                .collect()
        }
        /// What the browser can read whole into the tab for a preview.
        pub fn files_preview(name: &str, mime: &str, size: i64) -> bool {
            if size < 0 {
                return false;
            }
            match Kind::of(name, mime) {
                Kind::Image => size <= 8 << 20,
                Kind::Text | Kind::Code => size <= 16 << 20,
                Kind::Audio | Kind::Video => size <= 512 << 20,
                _ => false,
            }
        }
        /// What must stay in the app instead of being handed to a system opener.
        pub fn files_runs(path: &str, name: Option<&str>, real: Option<&str>, head: &[u8]) -> bool {
            [Some(path), name, real].into_iter().flatten().any(|n| kinds::program_ending(n).is_some())
                || kinds::starts_as_program(head, kinds::is_known(real.unwrap_or(path).rsplit(['/', '\\']).next().unwrap_or_default()))
        }
        /// The files that can be drawn before their download mark has been written.
        pub fn files_drawn(path: &str) -> bool {
            matches!(
                path.rsplit('.').next().unwrap_or_default().to_ascii_lowercase().as_str(),
                "jpg"
                    | "jpeg"
                    | "png"
                    | "webp"
                    | "gif"
                    | "heic"
                    | "heif"
                    | "bmp"
                    | "mp4"
                    | "m4v"
                    | "mov"
                    | "webm"
                    | "mkv"
                    | "3gp"
                    | "ogg"
                    | "oga"
                    | "opus"
                    | "mp3"
                    | "m4a"
                    | "aac"
                    | "wav"
            )
        }
        /// Follow the open folder when an ancestor moves.
        pub fn files_follow(here: Option<&str>, from: &str, to: Option<&str>) -> Option<String> {
            let here = here?;
            if !list::is_in(here, from) {
                return Some(here.into());
            }
            let rest = here[from.len()..].trim_start_matches('/');
            if rest.is_empty() {
                return to.map(str::to_owned);
            }
            Some(to.map_or_else(|| rest.into(), |p| format!("{p}/{rest}")))
        }
        /// One attachment plan before the first local copy or upload.
        pub fn files_picks(paths: Vec<String>, sizes: Vec<i64>, windows: bool, assistant: bool, drop: bool) -> FilesPicks {
            picks(paths, sizes, windows, assistant, drop)
        }
        /// Recheck the account and destination after a picker or a transfer returns.
        pub fn files_same_target(sender: Option<&str>, recipient: Option<&str>, now_sender: Option<&str>, now_recipient: Option<&str>) -> bool {
            sender == now_sender && recipient == now_recipient
        }
        /// A selected folder after the device has resolved links and dots.
        pub fn files_folder_problem(path: &str, home: Option<&str>, own: Vec<&str>, others: Vec<&str>, folds: bool) -> Option<String> {
            sync::why_not(path, home, &own, &others, folds).map(|why| format!("{why:?}"))
        }
        /// A pin must have an explicit recipient. Text and files default to this account.
        pub fn drop_target(fixed: Option<&str>, location: bool, account: Option<&str>) -> Option<String> {
            fixed.or(if location { None } else { account }).map(str::to_owned)
        }
        /// Keep the original order and identity of every visible friend, including duplicate rows.
        pub fn drop_recipients(fixed: Option<&str>, location: bool, signed_in: bool, friends: Vec<DropBuddy>) -> DropRecipients {
            let buddies = friends.iter().enumerate().filter_map(|(i,b)| {
                (b.state == "yes" && fixed.is_none_or(|id| id == b.id)).then_some(i as u32)
            }).collect();
            DropRecipients { mine: !location && fixed.is_none() && signed_in, buddies }
        }
        /// The inbox is already newest first and filtered by live grants.
        pub fn drop_recent(peer: Option<&str>, from: Vec<&str>) -> Vec<u32> {
            from.iter().enumerate().filter_map(|(i,id)| peer.is_none_or(|p| p == *id).then_some(i as u32)).collect()
        }
        pub fn drop_minutes(until: i64, now: i64) -> i64 {
            (until.saturating_sub(now).saturating_add(MINUTE - 1) / MINUTE).clamp(1, Arrived::LASTS / MINUTE)
        }
        /// Ask the file picker for an extra result so a truncated selection cannot slip through.
        pub fn drop_picker(platform: &str) -> DropPicker {
            DropPicker { photos: CARD_FILES as u32, files: CARD_FILES as u32 + 1, content: platform == "android", owned: platform == "ios" }
        }
        pub fn drop_stage(active: bool, count: u32) -> DropStage {
            if !active || count == 0 { DropStage::Discard }
            else if count as usize > CARD_FILES { DropStage::Many }
            else { DropStage::Review }
        }
        /// Look for an image only if the clipboard does not contain any text.
        pub fn drop_paste(value: Option<&str>) -> DropPaste {
            match value {
                None | Some("") => DropPaste::Picture,
                Some(s) if s.len() > super::drop::TEXT_MOST => DropPaste::Overflow,
                _ => DropPaste::Text,
            }
        }
        pub fn drop_input_limit(location: bool) -> u32 {
            if location {64} else {super::drop::TEXT_MOST as u32}
        }
        /// An edited coordinate must be accepted again before sending its pin.
        pub fn drop_submit(chosen: bool, location: bool, point: Option<&str>, entry: &str, words: bool, files: bool) -> bool {
            chosen && if location { point == Some(entry) } else { words || files }
        }
        pub fn drop_payload(location: bool, files: bool, remote: bool) -> DropPayload {
            if files && remote { DropPayload::Remote }
            else if location { DropPayload::Pin }
            else if files { DropPayload::Files }
            else { DropPayload::Text }
        }
        /// A small adjustment within the same precision should preserve the selected zoom.
        pub fn drop_street_view(point: Option<DropPoint>, previous: Option<DropPoint>) -> StreetView {
            let Some(p) = point else { return StreetView { allowed: true, zoom: 2.0, refocus: false } };
            StreetView {
                allowed: p.lat.abs() <= 85.0,
                zoom: if p.area {13.0} else {16.0},
                refocus: previous.is_none_or(|old| old.area != p.area || (old.lat - p.lat).abs() > 0.2 || (old.lon - p.lon).abs() > 0.2),
            }
        }
        pub fn drop_longitude(lon: f64) -> f64 {
            (lon + 180.0).rem_euclid(360.0) - 180.0
        }
        /// Use the packet reader for the panel too, including the precision
        /// allowed on a shared area and the rejection of extra fields.
        pub fn drop_read_point(text: &str) -> Option<DropPoint> {
            Pin::read(&Json::read(text)?).map(Into::into)
        }
        pub fn drop_point(lat: f64, lon: f64, area: bool) -> Option<DropPoint> {
            Pin::new(lat, lon, area).map(Into::into)
        }
        pub fn drop_entered(text: &str) -> Option<DropPoint> {
            let (lat, lon) = text.split_once(',')?;
            drop_point(units::trim(lat).parse().ok()?, units::trim(lon).parse().ok()?, false)
        }
        pub fn drop_lifetime(clipboard: bool) -> i64 {
            if clipboard { 2 * MINUTE } else { Arrived::LASTS }
        }
        /// A place the recipient can read. An area is rounded before a packet can be made.
        pub fn drop_place(lat: f64, lon: f64, area: bool) -> Option<String> {
            Some(Pin::new(lat, lon, area)?.write().to_string())
        }
        /// The map can fetch only tiles at this address, with a fresh permission.
        pub fn drop_tile(url: &str, method: &str, allowed: bool) -> Option<String> {
            if !allowed || method != "GET" {
                return None;
            }
            tile(url)
        }
        /// A map tile stays a week. Old tiles are looked for twice a day.
        pub fn drop_tile_due(now: i64, modified: Option<i64>, last_sweep: Option<i64>) -> StreetTile {
            let age = modified.map(|at| now.saturating_sub(at));
            StreetTile {
                read: age.is_some_and(|n| n < TILE_AGE),
                remove: age.is_some_and(|n| n > TILE_AGE),
                sweep: last_sweep.is_none_or(|at| now.saturating_sub(at) > 12 * HOUR),
            }
        }
        /// None refuses a response. Otherwise the bytes may be displayed, and
        /// may be cached only if the server permits it.
        pub fn drop_tile_response(status: i64, mime: Option<&str>, cache: Option<&str>) -> Option<bool> {
            (status == 200 && mime.is_some_and(|s| s.starts_with("image/png")))
                .then(|| !cache.is_some_and(|s| s.to_ascii_lowercase().contains("no-store")))
        }
        /// Both ends check again when a device call comes back.
        pub fn drop_allowed(own: bool, location: bool, signed_in: bool, verified: bool, has_key: bool) -> bool {
            if own { !location && signed_in } else { verified && has_key }
        }
        /// The account route may travel only through a hub. The exchange supplies
        /// its own authenticated receipt, never a transport acknowledgement.
        pub fn drop_transport(own: bool, location: bool, signed_in: bool, verified: bool, has_key: bool) -> Option<DropTransport> {
            drop_allowed(own, location, signed_in, verified, has_key).then(|| DropTransport {
                kind: super::engine::drop_kind(location), hub_only: own, ack:false,
            })
        }
        pub fn drop_sweep_millis() -> u32 { 5_000 }
        /// A friend may still be permitted on one feature after losing the other.
        pub fn drop_review(grants: Vec<DropAccess>) -> DropReview {
            let mut review = DropReview { peers:vec![], pins:vec![], remove:vec![] };
            for (i, grant) in grants.into_iter().enumerate() {
                if !grant.allowed { review.remove.push(i as u32); }
                else if grant.location { review.pins.push(grant.peer.to_owned()); }
                else { review.peers.push(grant.peer.to_owned()); }
            }
            review
        }
        /// Reconcile only one feature's feed. Equal values are distinct deliveries.
        /// Consume each previous callback once, in order. The host assigns tokens
        /// for equal records so no clipboard contents need to cross again.
        pub fn drop_merge(location: bool, previous: Vec<DropExisting>, incoming: Vec<Option<u32>>) -> Vec<DropRow> {
            let mut available = HashMap::<u32, std::collections::VecDeque<u32>>::new();
            let mut rows = Vec::new();
            for (i, item) in previous.into_iter().enumerate() {
                if location != item.location {
                    rows.push(DropRow { previous: Some(i as u32), incoming: None });
                } else if let Some(token) = item.token {
                    available.entry(token).or_default().push_back(i as u32);
                }
            }
            for (i, token) in incoming.into_iter().enumerate() {
                let Some(token) = token else { continue };
                let previous = available.get_mut(&token).and_then(|queue| queue.pop_front());
                rows.push(DropRow { previous, incoming: previous.is_none().then_some(i as u32) });
            }
            rows
        }
        /// Friends by name, or spaces in circle order. Equal names remain in their original order.
        pub fn files_targets(targets: Vec<FilesDestination>, friends: bool) -> Vec<String> {
            let mut targets = targets;
            targets.retain(|t| t.allowed && (!friends || !t.remote));
            targets.sort_by_cached_key(|t| {
                let key = if friends {
                    super::lower(&t.name)
                } else if let Some(circle) = &t.circle {
                    format!("1{}\0{circle}", super::lower(&t.name))
                } else {
                    String::new()
                };
                key.encode_utf16().collect::<Vec<_>>()
            });
            targets.into_iter().map(|t| t.id).collect()
        }
    }
    aside {
        /// A folder before a connection is available. Apply the same roster and strict boundary as live files.
        pub fn files_offline_page(held: FilesHeld, look: FilesLook) -> Option<FilesPage> {
            let (list, rules) = offline(&held)?;
            Some(page(&list, &rules, &held.me, held.own, look))
        }
        /// The same choices for the log kept on disk.
        pub fn files_offline_menu(held: FilesHeld, target: &str, is_folder: bool, device: FilesDevice) -> Option<FilesMenu> {
            let (list, rules) = offline(&held)?;
            menu(&list, &rules, &held.me, held.own, target, is_folder, device)
        }
    }
    turn {
        /// Which ids appear on a page, in order, from the book the core already holds.
        pub fn files_page(core: &mut Core, space: u32, look: FilesLook) -> Option<FilesPage> {
            let book = core.files.books.get(&space)?;
            let log = &book.space;
            Some(page(&log.list, &log.rules, &log.me, book.own, look))
        }
        /// The actions for this file or folder, and the files a link to it would contain.
        pub fn files_menu(core: &mut Core, space: u32, target: &str, is_folder: bool, device: FilesDevice) -> Option<FilesMenu> {
            let book = core.files.books.get(&space)?;
            let log = &book.space;
            menu(&log.list, &log.rules, &log.me, book.own, target, is_folder, device)
        }
        /// A single pass may begin. As long as removals are held nothing is sent for removal.
        pub fn files_sync_start(core: &mut Core, handle: u32) -> Option<FolderDecision> {
            let state = core.files.page.folders.entry(handle).or_default();
            if !state.folder.held_here.is_empty() || !state.folder.held_there.is_empty() {
                return None;
            }
            let said = state.folder.begin(core.now)?;
            let mut allow = said.allow.iter().cloned().collect::<Vec<_>>();
            let mut keep = said.keep.iter().cloned().collect::<Vec<_>>();
            allow.sort();
            keep.sort();
            state.running = Some(said);
            Some(FolderDecision { allow, keep })
        }
        /// A completed scan or a stopped one. Pending choices apply to this pass alone.
        pub fn files_sync_over(core: &mut Core, handle: u32, here: Vec<String>, there: Vec<String>, stopped: bool) -> Option<FolderReview> {
            let state = core.files.page.folders.get_mut(&handle)?;
            let said = state.running.take()?;
            let report = Report { held_here: here, held_there: there, stopped, ..Report::default() };
            state.folder.over(&said, Some(&report), core.now);
            if stopped || (state.folder.held_here.is_empty() && state.folder.held_there.is_empty()) {
                return None;
            }
            files_sync_review(core,handle)
        }
        /// A folder changed on this device or elsewhere.
        pub fn files_sync_changed(core: &mut Core, handle: u32) {
            if let Some(state) = core.files.page.folders.get_mut(&handle) {
                state.folder.changed(core.now)
            }
        }
        /// A response to the exact list on screen. Old confirmations cannot release new removals.
        pub fn files_sync_decide(core: &mut Core, handle: u32, here: Vec<String>, there: Vec<String>, remove: bool) -> bool {
            let Some(state) = core.files.page.folders.get_mut(&handle) else { return false };
            if state.running.is_some() || (here.is_empty() && there.is_empty()) || state.folder.held_here != here || state.folder.held_there != there {
                return false;
            }
            state.folder.answer(remove, core.now);
            true
        }
        /// The chosen folder or account is no longer in use.
        pub fn files_sync_leave(core: &mut Core, handle: u32) {
            core.files.page.folders.remove(&handle);
        }
        /// A delivery still permitted after its last device check.
        pub fn drop_arrived(core: &mut Core, peer: &str, body: &str, location: bool) {
            if let Some(m) = Json::read(body).filter(|v| super::drop::fits(v, location)) {
                core.files.page.arrived.add(peer, m, location, core.now)
            }
        }
        /// Forget expired and revoked deliveries. An empty set revokes them all.
        pub fn drop_clean(core: &mut Core, peers: Vec<String>, pins: Vec<String>, locked: bool) {
            let (peers, pins) = (peers.into_iter().collect::<HashSet<_>>(), pins.into_iter().collect::<HashSet<_>>());
            let page = &mut core.files.page;
            page.arrived.pass(core.now, |m| !locked && if m.location { pins.contains(&m.peer) } else { peers.contains(&m.peer) });
            if locked || page.armed.is_some_and(|(_, at)| at <= core.now) {
                page.armed = None
            }
        }
        /// Removes a single parcel from the in-memory inbox.
        pub fn drop_forget(core: &mut Core, location: bool, item: DropItem) {
            let items = &mut core.files.page.arrived;
            let found = items.all(location).find(|p| p.peer == item.peer && p.until == item.until && p.body.to_string() == item.body).cloned();
            if let Some(p) = found {
                items.forget(&p)
            }
        }
        /// Allows one visible foreground clipboard request for two minutes, or disarms it.
        pub fn drop_arm(core: &mut Core, visible: bool) -> Option<u32> {
            let page = &mut core.files.page;
            page.token = page.token.wrapping_add(1);
            page.armed = visible.then_some((page.token, core.now.saturating_add(drop_lifetime(true))));
            page.armed.map(|it| it.0)
        }
        /// Call before and after the clipboard read. A stale answer never disarms a later grant.
        pub fn drop_armed(core: &mut Core, token: u32, visible: bool, resumed: bool, done: bool) -> bool {
            let page = &mut core.files.page;
            let Some((active, until)) = page.armed else { return false };
            if active != token {
                return false;
            }
            let allowed = visible && resumed && core.now < until;
            if done || !allowed {
                page.armed = None
            }
            allowed
        }
    }
    watch {
        /// The removals still awaiting a confirmation, and the time of the next pass.
        pub fn files_sync_review(core: &Core, handle: u32) -> Option<FolderReview> {
            let state = &core.files.page.folders.get(&handle)?.folder;
            let wake = if state.held_here.is_empty() && state.held_there.is_empty() { state.wake() } else { None };
            Some(FolderReview { here: state.held_here.clone(), there: state.held_there.clone(), wake })
        }
        /// The newest 32 deliveries, for as long as access remains granted.
        pub fn drop_inbox(core: &Core, location: bool) -> Vec<DropItem> {
            core.files.page.arrived.all(location).map(|it| DropItem { peer: it.peer.clone(), body: it.body.to_string(), until: it.until }).collect()
        }
    }
}
