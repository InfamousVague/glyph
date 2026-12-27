//! The signed file log of each open space, with one reading for everyone waiting for it.
use super::Place;
use super::client::{Answer, Body, Refusal, Request, Why};
use super::kept;
use super::list::{Entry, FileDenial, List, Op, Rules};
use super::log::{Do, Space, With};
use super::model::FileLogEntry;
use crate::crypto::name_of;
use crate::json::Json;
use crate::running::{self, Core};
use crate::spaces::{roster::Roster, unhex};
use crate::{calls, wire};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

crate::names! {
    pub enum FileCommand { Rename, Move, Delete, NewFolder, MoveFolder, RenameFolder, RemoveFolder, DeleteFolder }
}
wire! {
    pub struct FileAuthor {
        pub folder: String,
        pub by: String,
    }
    pub struct FileEdit {
        pub entry: String,
        pub removed: Option<String>,
    }
    pub struct FileOpWords {
        pub unsigned: String,
        pub words: Vec<u8>,
    }
    pub struct FileOpCheck {
        pub by: String,
        pub seq: i64,
        pub entry: String,
    }
    pub struct FileBelief {
        pub trust:u32,
        pub revision:Option<i64>,
    }
    pub struct FileRequest {
        pub method: String,
        pub path: String,
        pub body: Option<Vec<u8>>,
        pub wait: i64,
        pub most: i64,
    }
    pub struct FileRange {
        pub path: String,
        pub wait: i64,
        pub header: Option<String>,
        pub skip_if_whole: i64,
        pub length: Option<i64>,
    }
    pub struct FileAnswer {
        pub status: i64,
        pub body: Vec<u8>,
        pub pause: Option<i64>,
    }
    pub struct FileFailure {
        pub status: i64,
        pub message: String,
    }
    /// What a file is called now. Its contents only cross in the entry that added it.
    pub struct FileRow {
        pub id: String,
        pub name: String,
        pub folder: Option<String>,
        pub entry: u32,
    }
    pub struct FileStamp {
        pub mark: i64,
        pub whole: i64,
        pub tail: i64,
    }
    pub struct FileWrite {
        pub mark: i64,
        pub whole: Option<String>,
        pub tail: String,
    }
    pub struct FileRead {
        pub stamp: Option<FileStamp>,
        pub view: FileChanges,
    }
    pub struct FileChanges {
        pub after: i64,
        pub part: Option<u32>,
        pub more: bool,
        pub entries: Vec<FileLogEntry>,
        pub rows: Vec<FileRow>,
        pub removed: Vec<String>,
        pub folders: Vec<String>,
        pub lost: Vec<String>,
        pub revision: i64,
        pub strict: Option<i64>,
        pub info: Option<String>,
        pub locked: bool,
        pub keep: Option<FileWrite>,
    }
    pub struct FileRoom {
        pub seed: String,
        pub owner: String,
        pub key: Vec<u8>,
        pub roster: Option<String>,
        pub circle: Option<String>,
        pub room_hash: Option<String>,
        pub own: bool,
    }
}

pub(super) struct Book {
    seed: String,
    pub(super) space: Space,
    uploading: Vec<(u32, String)>,
    listing: HashMap<u64, (u32, u64)>,
    pub(super) own: bool,
    circle: Option<String>,
    reads: Vec<u32>,
    opens: Vec<u32>,
    writes: HashMap<u64, u32>,
    changed: bool,
    keep: Option<FileWrite>,
    before: Arc<List>,
    count: usize,
    last: Option<String>,
}

/// Memoize the exact roster including its signature, scoped to its owner.
/// A different body or owner must always undergo a fresh signature check.
fn trusted(text: &str, owner: &str) -> bool {
    type Memo = std::collections::VecDeque<(Vec<u8>, Vec<u8>, bool)>;
    thread_local! { static CHECKED: std::cell::RefCell<Memo> = const { std::cell::RefCell::new(Memo::new()) }; }
    let Some(roster) = read_rules(text) else { return false };
    if owner.is_empty() || !roster.signature.as_deref().is_some_and(|s| crate::files::is_hex(s, 128)) {
        return false;
    }
    let by = crate::crypto::sha256(owner.as_bytes());
    let words = crate::crypto::sha256(text.as_bytes());
    CHECKED.with_borrow_mut(|recent| {
        let known = recent.iter().rposition(|(id, hash, _)| *id == by && *hash == words).and_then(|i| recent.remove(i));
        let ok = known.map_or_else(|| super::list::is_trusted(&roster, owner), |(_, _, ok)| ok);
        if recent.len() >= 4096 {
            recent.pop_front();
        }
        recent.push_back((by, words, ok));
        ok
    })
}

fn read_rules(text: &str) -> Option<Roster> {
    Roster::read(&Json::read(text)?)
}

fn rules(owner: &str, roster: Option<&str>) -> Rules {
    match roster.and_then(Json::read).as_ref().and_then(Roster::read) {
        Some(it) => Rules::Roster(it.into()),
        None => Rules::Own(unhex(owner).and_then(|key| name_of(&key))),
    }
}

impl Book {
    pub(super) fn settle(&mut self) {
        self.space.batch = None;
        if self.changed {
            self.before = self.space.list.clone();
            self.count = self.space.kept.log.len();
            self.last = self.space.kept.log.last().and_then(|it| it.hash.clone());
            self.changed = false;
            self.keep = None;
        }
    }

    fn after(&self) -> usize {
        let log = &self.space.kept.log;
        if self.count > 0 && log.get(self.count - 1).is_some_and(|it| it.hash == self.last) { self.count } else { 0 }
    }

    fn changes(&self) -> FileChanges {
        let after = self.after();
        let mut change = view(&self.space.list, &self.before, after, self.space.kept.strict_after);
        if let Some(batch) = &self.space.batch {
            change.part = Some(batch.from as u32);
            change.more = batch.more;
            change.entries.clone_from(&batch.entries);
        } else {
            change.entries = self.space.kept.log[after..].iter().map(FileLogEntry::from).collect();
        }
        change.info = self.space.info().map(|it| it.write().to_string());
        change.locked = self.space.needs_key;
        change.keep.clone_from(&self.keep);
        change
    }
}

fn view(list: &List, before: &List, after: usize, strict: Option<i64>) -> FileChanges {
    let empty = List::default();
    let before = if after == 0 { &empty } else { before };
    let rows = list
        .indexed()
        .filter(|(_, it)| before.get(&it.file.id) != Some(*it))
        .map(|(&entry, it)| FileRow { id: it.file.id.clone(), name: it.file.name.clone(), folder: it.file.folder.clone(), entry: entry as u32 })
        .collect();
    FileChanges {
        after: after as i64,
        part: None,
        more: false,
        entries: Vec::new(),
        rows,
        removed: before.files().filter(|it| list.get(&it.file.id).is_none()).map(|it| it.file.id.clone()).collect(),
        folders: list.folders.difference(&before.folders).cloned().collect(),
        lost: before.folders.difference(&list.folders).cloned().collect(),
        revision: list.revision,
        strict,
        info: None,
        locked: false,
        keep: None,
    }
}

pub(super) fn opening(id: Option<&str>, roster: Option<&str>) -> Rules {
    roster.and_then(read_rules).map_or_else(|| Rules::Own(id.map(String::from)), |it| Rules::Roster(it.into()))
}

fn checked(room: &str, entry: FileOpCheck) -> FileBelief {
    let op = Json::read(&entry.entry).unwrap_or(Json::Null);
    let (trust, revision) = super::list::check(&op, room, entry.seq, &entry.by);
    FileBelief { trust: trust as u32, revision }
}

calls! {
    now {
        /// Explain a folder move from the rows already on screen.
        pub fn folder_denial(folders: Vec<String>, files: Vec<FileAuthor>, id: Option<&str>, roster: Option<&str>, me: Option<&str>, from: &str, to: Option<&str>) -> Option<FileDenial> {
            let Some(me) = me else { return Some(FileDenial::Role) };
            let authors = files.iter().map(|it| (it.folder.as_str(), it.by.as_str()));
            List::folder_move(&folders.into_iter().collect(), authors, &opening(id,roster), me, from, to).err()
        }
        /// The same requests for a single operation as for a transfer or a reading.
        pub fn files_ensure(owner: &str, roster: Option<&str>, circle: Option<&str>) -> FileRequest {
            Request::open(owner, roster.and_then(Json::read), circle).into()
        }
        pub fn files_info() -> FileRequest { Request::info().into() }
        pub fn files_log(after: i64) -> FileRequest { Request::log(after).into() }
        pub fn files_append(sealed: Vec<u8>, after: Option<i64>) -> FileRequest {
            match after {
                Some(n) => Request::write(sealed, n),
                None => Request::new("POST", "/log", Body::Bytes(sealed)),
            }.into()
        }
        pub fn files_reserve(size: i64) -> FileRequest { Request::room_for(size).into() }
        pub fn files_state(blob: &str) -> FileRequest { Request::state(blob).into() }
        pub fn files_piece(blob: &str, offset: i64, length: i64) -> FileRequest {
            Request::piece(blob, offset, Body::Piece { number: 0, sha: String::new(), length }).into()
        }
        pub fn files_finish(blob: &str) -> FileRequest { Request::done(blob).into() }
        pub fn files_remove(blob: &str, roster: Option<&str>) -> FileRequest {
            Request::remove(blob, roster.and_then(Json::read)).into()
        }
        pub fn files_range(blob: &str, start: i64, end: Option<i64>) -> FileRange {
            let request = Request::read(blob, start, end);
            let header = request.headers(None, None).into_iter().find(|it| it.0 == "range").map(|it| it.1);
            FileRange { wait: request.patience(), header, skip_if_whole: request.passed_over(200),
                length: end.map(|_| request.most()), path: request.path }
        }

        pub fn file_tail_from() -> i64 { kept::LONG as i64 }

        /// Read the two files together before there is a signer or a connection.
        pub fn files_load(whole: &str, tail: Option<&str>, room: &str, owner: &str, id: Option<&str>, roster: Option<&str>) -> Option<FileRead> {
            let (kept, files) = kept::read(whole, tail, room)?;
            let list = List::read(&kept.log, owner, &opening(id, roster), kept.strict_after);
            let mut change = view(&list, &List::default(), 0, kept.strict_after);
            change.entries = kept.log.iter().map(FileLogEntry::from).collect();
            change.info = kept.info.map(|it| it.write().to_string());
            Some(FileRead { stamp: files.stamp(), view: change })
        }

        /// Show the same entries under a changed roster, including when offline.
        pub fn files_replay(entries: Vec<FileLogEntry>, owner: &str, id: Option<&str>, roster: Option<&str>, strict: Option<i64>) -> Option<FileChanges> {
            let log = entries.iter().map(Entry::replay_row).collect::<Option<Vec<_>>>()?;
            let list = List::read(&log, owner, &opening(id, roster), strict);
            Some(view(&list, &List::default(), 0, strict))
        }

        /// Replace the whole after a failed append, including any lines still on their way.
        pub fn files_repair(held: &str, mark: i64) -> Option<String> {
            let (log, _) = kept::read(held, None, "")?;
            let kept::Write::Whole(text) = kept::Files::default().next(&log, mark) else {return None};
            Some(text)
        }

        /// Check the device's roster or a roster that came in the log against the room owner.
        pub fn files_trusted(roster: &str, owner: &str) -> bool {
            trusted(roster, owner)
        }
        pub fn files_follows(roster: &str, last: Option<&str>, held: Option<&str>) -> bool {
            read_rules(roster).is_some_and(|it| super::list::follows(&it, last.and_then(read_rules).as_ref(), held.and_then(read_rules).as_ref()))
        }
        pub fn files_permits(roster: Option<&str>, id: Option<&str>, by: Option<&str>, adder: Option<&str>) -> bool {
            let Some(by) = by else { return false };
            let rules = opening(id, roster);
            adder.map_or_else(|| rules.may_add(by), |adder| rules.may_change(by, adder))
        }
        /// Words for the holder of the device key.
        pub fn file_op_words(entry: &str, room: &str, after: i64, hash: &str, revision: i64, key: &[u8]) -> FileOpWords {
            let mut entry = Json::read(entry).unwrap_or(Json::Null);
            if let Json::Map(fields) = &mut entry { fields.remove("gs"); }
            let (op, words) = super::list::to_sign(entry, room, after, hash, revision, key);
            FileOpWords { unsigned: op.to_string(), words }
        }
        pub fn file_belief(room: &str, entry: FileOpCheck) -> FileBelief {
            checked(room, entry)
        }
        pub fn file_clean_name(name: &str) -> String {
            crate::spaces::file::clean_name(name)
        }
        pub fn file_clean_folder(path: &str) -> Option<String> {
            crate::spaces::file::clean_folder(path)
        }
    }
    aside {
        pub fn file_beliefs(room: &str, entries: Vec<FileOpCheck>) -> Vec<FileBelief> {
            entries.into_iter().map(|it| checked(room, it)).collect()
        }
    }
    turn {
        /// Restore a long log in order before the first command for the space.
        pub fn files_restore(core: &mut Core, space: u32, seed: &str, from: u32, entries: Vec<String>) -> bool {
            let Some(place) = Place::of(seed) else { return false };
            if from == 0 {
                core.files.restoring.insert(space, (place.room.clone(), Vec::new()));
            }
            let Some((room, log)) = core.files.restoring.get_mut(&space) else { return false };
            if *room != place.room || from as usize != log.len() || entries.len() > super::device::RESTORE || log.len() + entries.len() > super::log::ENTRIES_MOST {
                return false;
            }
            for text in entries {
                let Some(entry) = Json::read(&text).and_then(|it| Entry::read(&it, room)) else { return false };
                if entry.seq != log.len() as i64 + 1 { return false; }
                log.push(entry);
            }
            true
        }
        /// Begins with the signed log this device has already shown.
        pub fn files_begin(core: &mut Core, space: u32, room: FileRoom, held: &str, restored: u32, stamp: Option<FileStamp>) -> bool {
            let Some(place) = Place::of(&room.seed) else { return false };
            let mut kept = kept::read(held, None, &place.room);
            let staged = core.files.restoring.remove(&space);
            if restored > 0 {
                let Some((name, entries)) = staged else { return false };
                let Some((saved, _)) = kept.as_mut() else { return false };
                if name != place.room || entries.len() != restored as usize || !saved.log.is_empty() { return false; }
                saved.log = entries;
            }
            let kept = kept.map(|(kept, files)| {
                let files = stamp.map_or(files, |it| kept::Files::resume(it, &kept));
                (kept, files)
            });
            let rules = rules(&room.owner, room.roster.as_deref());
            let mut log = Space::new(place, &room.owner, room.key, room.room_hash, rules, kept);
            log.slice = 32;
            let book = Book {
                before: log.list.clone(),
                count: log.kept.log.len(),
                last: log.kept.log.last().and_then(|it| it.hash.clone()),
                seed: room.seed,
                space: log,
                uploading: Vec::new(),
                listing: HashMap::new(),
                own: room.own,
                circle: room.circle,
                reads: Vec::new(),
                opens: Vec::new(),
                writes: HashMap::new(),
                changed: false,
                keep: None,
            };
            core.files.books.insert(space, book);
            true
        }
        /// Leaves this space. Late answers can no longer reach it.
        pub fn files_end(core: &mut Core, space: u32) {
            core.files.restoring.remove(&space);
            core.files.books.remove(&space);
            wake(core);
        }
        /// The room has a different roster now.
        pub fn files_roster(core: &mut Core, space: u32, owner: &str, roster: Option<&str>) {
            run(core, space, |book, _| book.space.revise(rules(owner, roster)));
        }
        /// Finds or creates the room before asking for space for an upload.
        pub fn files_open(core: &mut Core, space: u32, task: u32, again: bool) {
            run(core, space, |book, with| {
                book.opens.push(task);
                book.space.open(again, with);
            });
        }
        /// Brings the list up to date.
        pub fn files_read(core: &mut Core, space: u32, task: u32) {
            run(core, space, |book, with| {
                book.reads.push(task);
                book.space.read(with);
            });
        }
        /// Check the entire change before the first entry is written.
        pub fn files_plan(core: &mut Core, space: u32, command: FileCommand, target: &str, value: Option<&str>) -> Vec<FileEdit> {
            let Some(book) = core.files.books.get(&space) else {return Vec::new()};
            let log = &book.space;
            let (list, rules, me) = (&log.list, &log.rules, log.me.as_str());
            let ops = match command {
                FileCommand::DeleteFolder | FileCommand::RemoveFolder => list.remove_folder(rules, me, target, command == FileCommand::DeleteFolder),
                _ => match command {
                    FileCommand::Rename => list.rename(rules, me, target, value.unwrap_or_default()),
                    FileCommand::Move => list.put_in(rules, me, target, value),
                    FileCommand::Delete => list.remove(rules, me, target),
                    FileCommand::NewFolder => list.new_folder(rules, me, value, target),
                    FileCommand::MoveFolder => list.put_folder(rules, me, target, value),
                    FileCommand::RenameFolder => list.rename_folder(rules, me, target, value.unwrap_or_default()),
                    _ => return Vec::new(),
                }.map(|it| vec![it]),
            };
            ops.unwrap_or_default().into_iter().map(|op| FileEdit { entry: op.write().to_string(), removed: if let Op::Delete(id) = op { Some(id) } else { None } }).collect()
        }

        /// Adds an entry, or just the newest roster.
        pub fn files_write(core: &mut Core, space: u32, task: u32, entry: Option<&str>) -> bool {
            let mut accepted = false;
            run(core, space, |book, with| {
                let log = &mut book.space;
                let number = match entry {
                    None => log.push_roster(with),
                    Some(text) => {
                        let Some(op) = Json::read(text).and_then(|j| Op::read(&j, &log.me, with.now, true)) else { return };
                        log.write(op, with)
                    }
                };
                book.writes.insert(number, task);
                accepted = true;
            });
            accepted
        }
    }
    feed {
        /// The host already has the log it supplied. Send only what changes.
        pub fn files_shown(core: &Core, first: bool, space: u32) -> Option<FileChanges> {
            let book = core.files.books.get(&space)?;
            let _ = first;
            (book.changed || book.space.batch.is_some()).then(|| book.changes())
        }
    }
}

pub(super) fn fail(no: Refusal) -> FileFailure {
    let status = match no.why {
        Why::Unreached | Why::Strange => 0,
        Why::NoRoom | Why::NoFile => 404,
        Why::TooBig => 413,
        Why::Moved => 409,
        Why::Slow => 429,
        Why::Failing => 500,
        Why::SpaceFull | Why::RelayFull => 507,
        Why::Refused(_) => 403,
    };
    let message = match no.why {
        Why::Refused(words) => words,
        Why::Strange => "Incomplete files log.".into(),
        _ => String::new(),
    };
    FileFailure { status, message }
}

impl From<Request> for FileRequest {
    fn from(request: Request) -> Self {
        Self {
            method: request.method.into(),
            wait: request.patience(),
            most: request.most(),
            path: request.path,
            body: match request.body {
                Body::Bytes(bytes) => Some(bytes),
                _ => None,
            },
        }
    }
}

pub(super) fn open_upload(core: &mut Core, space: u32, queue: u32, seed: String, again: bool) {
    // A restored upload can have its handle before the space can be opened.
    if core.files.books.get(&space).is_none_or(|book| book.seed != seed) {
        return super::send::opened(core, space, queue, &seed, Err(Why::Unreached.into()));
    }
    run(core, space, |book, with| {
        book.uploading.push((queue, seed));
        book.space.open(again, with);
    });
}

pub(super) fn list_upload(core: &mut Core, space: u32, queue: u32, upload: u64, entry: Op) {
    if !core.files.books.contains_key(&space) {
        return super::send::listed(core, queue, upload, Err(Why::Unreached.into()));
    }
    run(core, space, |book, with| {
        let number = book.space.write(entry, with);
        book.listing.insert(number, (queue, upload));
    });
}

fn run(core: &mut Core, space: u32, turn: impl FnOnce(&mut Book, With)) {
    let Some(book) = core.files.books.get_mut(&space) else { return };
    let circle = book.circle.clone();
    let with = With { now: core.now, circle: circle.as_deref().map(|seed| (seed, core.circles.keys.as_ref())) };
    turn(book, with);
    drain(core, space)
}

fn drain(core: &mut Core, space: u32) {
    let Some(book) = core.files.books.get_mut(&space) else { return };
    let work = book.space.todo();
    let mut done = Vec::new();
    let mut opened = Vec::new();
    let mut listed = Vec::new();
    let mut outside = Vec::new();
    for action in work {
        match action {
            Do::Keep(write) => {
                let mark = book.space.files.mark();
                match write {
                    kept::Write::Whole(text) => book.keep = Some(FileWrite { mark, whole: Some(text), tail: String::new() }),
                    kept::Write::Line(line) => {
                        book.keep.get_or_insert_with(|| FileWrite { mark, whole: None, tail: String::new() }).tail.push_str(&line)
                    }
                }
            }
            Do::Changed => {
                book.changed = true;
            }
            Do::Opened(result) => {
                opened.extend(book.uploading.drain(..).map(|(queue, seed)| (queue, seed, result.clone())));
                let failure = result.err().map(fail);
                done.extend(book.opens.drain(..).map(|task| (task, failure.clone())));
            }
            Do::Written(number) | Do::NotWritten(number, _) => {
                if let Some((queue, upload)) = book.listing.remove(&number) {
                    let result = if let Do::NotWritten(_, no) = action { Err(no) } else { Ok(()) };
                    listed.push((queue, upload, result));
                } else if let Some(task) = book.writes.remove(&number) {
                    let failure = if let Do::NotWritten(_, no) = action { Some(fail(no)) } else { None };
                    done.push((task, failure));
                }
            }
            _ => outside.push(action),
        }
    }
    if !book.space.reading() && !book.reads.is_empty() {
        let failure = book.space.trouble.clone().map(fail);
        done.extend(book.reads.drain(..).map(|task| (task, failure.clone())));
    }
    for action in outside {
        match action {
            Do::Ask { number, request } => running::file_request(core, space, request.into(), move |core, said| {
                let answer = said.map(|it| Answer { status: it.status, body: it.body, pause: it.pause }).unwrap_or_default();
                run(core, space, |book, with| book.space.answered(number, &answer, with));
            }),
            Do::Sign { number, words } => running::file_sign(core, space, &words, move |core, sig| {
                run(core, space, |book, with| book.space.signed(number, sig.as_deref(), with))
            }),
            Do::Tell(seq) => {
                if !core.files.books[&space].own {
                    running::file_tell(core, space, seq)
                }
            }
            Do::NeedsKey => running::file_locked(core, space),
            _ => {}
        }
    }
    for (queue, seed, done) in opened {
        super::send::opened(core, space, queue, &seed, done);
    }
    for (queue, upload, done) in listed {
        super::send::listed(core, queue, upload, done);
    }
    for (task, failure) in done {
        running::file_done(core, space, task, failure);
    }
    wake(core);
}

fn wake(core: &mut Core) {
    let soon = core.files.books.values().filter_map(|it| it.space.wake()).min();
    match soon {
        None => core.not_later("files.log"),
        Some(at) => core.later("files.log", (at - core.now).max(1), |core| {
            let due =
                core.files.books.iter().filter(|(_, it)| it.space.wake().is_some_and(|at| at <= core.now)).map(|(&id, _)| id).collect::<Vec<_>>();
            for id in due {
                run(core, id, |it, with| it.space.pass(with));
            }
        }),
    }
}

impl super::engine::SharedFiles {
    /// File authors for a circle, once per person. A list being restored is only published when it is complete.
    pub(crate) fn authors(&self, seed: &str, first: bool) -> Option<BTreeMap<String, String>> {
        let book = self.books.values().find(|book| book.seed == seed && !book.own)?;
        if (!first && !book.changed) || book.space.batch.as_ref().is_some_and(|batch| batch.more) {
            return None;
        }
        let mut all = BTreeMap::<String, String>::new();
        for file in book.space.list.files() {
            let name = all.entry(file.by.clone()).or_default();
            if name.is_empty() {
                name.clone_from(&file.by_name);
            }
        }
        Some(all)
    }
}
