//! Uploads use the same file room and signed log as the list on screen.
use super::book::{self, FileAnswer, FileRequest};
use super::client::{Answer, Body, Refusal, Why};
use super::list::{Listed, Op};
use super::uploads::{Do, State, Step, Upload, Uploads};
use crate::circles::SpaceKind;
use crate::files::hex;
use crate::json::Json;
use crate::running::{self, Core};
use crate::talk::Channel;
use crate::{calls, names, wire};
use std::collections::HashMap;

names! {
    pub enum UploadState {Queued,Running,Waiting,Failed,Done}
    pub enum UploadDestination { Chat, Announce, Complete }
}

wire! {
    pub struct UploadCompletion {
        pub file: super::store::FileDescriptor,
        pub destination: UploadDestination,
    }
    pub struct UploadKept {
        pub text: String,
        pub left: Vec<String>,
    }
    pub struct UploadRecord {
        pub channel: String,
        pub path: Option<String>,
        pub name: String,
        pub size: i64,
        pub mime: String,
        pub folder: Option<String>,
        pub owned: bool,
        pub sha: Option<String>,
        pub key: Option<Vec<u8>>,
        pub prefix: Option<Vec<u8>>,
        pub blob: Option<String>,
        pub modified: Option<i64>,
        pub thumb: Option<Vec<u8>>,
        pub width: i64,
        pub height: i64,
        pub error: Option<String>,
        pub retryable: bool,
        pub other: Option<String>,
    }
    pub struct UploadInput {
        pub handle: u32,
        pub space: u32,
        pub record: UploadRecord,
        pub chat: bool,
        pub author: String,
    }
    pub struct UploadView {
        pub handle: u32,
        pub state: UploadState,
        pub retryable: bool,
        pub error: Option<String>,
        pub done: i64,
        pub blob: Option<String>,
        pub tries: u32,
    }
    pub struct UploadPiece {
        pub number: i64,
        pub handle: u32,
        pub first: i64,
        pub count: i64,
        pub offset: i64,
        pub length: i64,
        pub skip: i64,
        pub blob: String,
        pub key: Vec<u8>,
        pub prefix: Vec<u8>,
        pub size: i64,
    }
}

struct Input {
    space: u32,
    author: String,
    shown: Option<UploadView>,
}

pub(super) struct Queue {
    uploads: Uploads,
    input: HashMap<u64, Input>,
    rooms: HashMap<String, u32>,
}

impl Queue {
    fn add(&mut self, input: UploadInput) {
        let id = u64::from(input.handle);
        let Some(mut item) = Upload::restore(id, input.record) else { return };
        if self.input.contains_key(&id) {
            return;
        }
        item.chat = input.chat;
        self.rooms.insert(item.seed().into(), input.space);
        self.input.insert(id, Input { space: input.space, author: input.author, shown: None });
        self.uploads.all.push(item);
    }
}

fn view(it: &Upload) -> UploadView {
    let (state, error, retryable) = match &it.state {
        State::Queued => (UploadState::Queued, None, true),
        State::Going => (UploadState::Running, None, true),
        State::Waiting { why, .. } => (
            UploadState::Waiting,
            Some(
                match why {
                    Why::Slow => "The files server is busy. Trying again soon.",
                    _ => "Can't reach the files server. Trying again soon.",
                }
                .into(),
            ),
            true,
        ),
        State::Failed { why, again } => (UploadState::Failed, Some(why.words()), *again),
        State::Done { .. } => (UploadState::Done, None, true),
    };
    UploadView { handle: it.id as u32, state, error, retryable, done: it.done, blob: it.blob().map(Into::into), tries: it.tries }
}

fn piece_range(first: i64, count: i64, size: i64) -> (i64, i64) {
    let offset = first * super::CHUNK;
    (offset, (size - offset).min(count * super::CHUNK))
}

fn own_key(seed: &str, owner: &str) -> Option<Vec<u8>> {
    let key = super::key_of_own(seed)?;
    (hex(&crate::crypto::public_key(&key)?) == owner).then_some(key)
}

calls! {
    now {
        /// A circle or a group can never sign with a personal drive's key.
        pub fn files_drive_key(channel: Channel) -> Option<Vec<u8>> {
            if channel.kind != SpaceKind::Files || channel.circle.is_some() || channel.group.is_some() || channel.owner.is_empty() {
                return None;
            }
            own_key(&channel.seed, &channel.owner)
        }

        /// A queued upload carries the circle alongside the old channel object.
        pub fn upload_channel(channel: Channel) -> String {
            let mut out = channel.json();
            if let Json::Map(to) = &mut out {
                to.set("k", channel.kind.word());
                if let Some(circle) = channel.circle {
                    to.set("ci", circle);
                }
            }
            out.to_string()
        }

        /// The queue restores a Files space even for uploads from another sort of space.
        pub fn upload_room(text: &str) -> Option<Channel> {
            let json = Json::read(text)?;
            let channel = Channel::read(&json)?;
            let circle = match json.get("ci") {
                None | Some(Json::Null) => None,
                Some(c) => Some(c.str()?.to_owned()),
            };
            Some(Channel { kind: SpaceKind::Files, mine: false, circle, ..channel })
        }

        /// Before the queue has been opened, drop personal uploads from every account.
        /// Keep unknown fields and the original order, and skip the write unless the queue changed.
        pub fn uploads_without_drives(text: &str) -> Option<UploadKept> {
            let mut records = uploads_read(text);
            let was = records.len();
            let mut left = Vec::new();
            let mut known = HashMap::new();
            records.retain(|record| {
                let Some(room) = upload_room(&record.channel) else { return false };
                if room.circle.is_some() || room.owner.is_empty() {
                    return true;
                }
                let seed = room.seed.clone();
                let drive = known.entry((seed.clone(), room.owner.clone())).or_insert_with(|| files_drive_key(room).is_some());
                if *drive {
                    left.push(seed);
                }
                !*drive
            });
            (was != records.len()).then(|| UploadKept { text: uploads_keep(records), left })
        }

        pub fn upload_completed(file: &str, author: &str, at: i64, chat: bool, drive: bool) -> Option<UploadCompletion> {
            let Json::Map(mut fields) = Json::read(file)? else { return None };
            fields.set("u", author);
            let file = super::store::descriptor(&Json::Map(fields), at)?;
            Some(UploadCompletion { file, destination: destination(chat, drive) })
        }
        /// Chunks read from a browser file end exactly at its stated size.
        pub fn upload_read_size(size: i64, at: i64, piece: Option<i64>) -> Option<i64> {
            (at < size).then(|| size.saturating_sub(at).min(piece.unwrap_or(4 << 20).max(1)))
        }
        pub fn upload_hash_progress(read: i64, size: i64, previous: Option<u32>) -> Option<u32> {
            let pct = super::device::files_hash_percent(read, size);
            (previous != Some(pct)).then_some(pct)
        }
        pub fn upload_show_progress(size: i64, browser: bool) -> bool {
            size >= if browser { 8 << 20 } else { 64 << 20 }
        }

        pub fn upload_sides(most: u32) -> Vec<u32> {
            crate::pictures::thumbnail::sides(most as usize).to_vec()
        }


        pub fn uploads_read(text: &str) -> Vec<UploadRecord> {
            Uploads::read(text).all.into_iter().filter(|it| it.path.is_some()).map(Upload::record).collect()
        }
        /// Rewrite a queue after signing out before the first upload starts.
        pub fn uploads_keep(records: Vec<UploadRecord>) -> String {
            let entries = records.into_iter().filter_map(|it| Upload::restore(0, it)).map(|it| it.write()).collect::<Vec<_>>();
            Json::from(entries).to_string()
        }
    }
    turn {
        /// Adds local files, including any recovered from the kept queue, before the first one starts.
        pub fn upload_add(core: &mut Core, queue: u32, files: Vec<UploadInput>, chunks: u32) {
            let uploads =
                core.files.queues.entry(queue).or_insert_with(|| Queue { uploads: Uploads::read(""), input: HashMap::new(), rooms: HashMap::new() });
            uploads.uploads.chunks = i64::from(chunks).clamp(1, super::uploads::PIECE);
            for file in files {
                uploads.add(file);
            }
            uploads.uploads.keep(core.now);
            uploads.uploads.pass(core.now);
            drive(core, queue);
        }
        /// Stops this device's queue without removing its files.
        pub fn upload_end(core: &mut Core, queue: u32) {
            core.files.queues.remove(&queue);
            wake(core);
        }
        /// Cancels the file, including any pieces the host prepared for it.
        pub fn upload_cancel(core: &mut Core, queue: u32, handle: u32) {
            change(core, queue, |it, now| {
                it.cancel(u64::from(handle), now);
                it.keep(now);
            });
        }
        /// Tries again at the person's request.
        pub fn upload_retry(core: &mut Core, queue: u32, handle: u32) {
            change(core, queue, |it, now| it.retry(u64::from(handle), now));
        }
        /// The relay is reachable again.
        pub fn upload_back(core: &mut Core, queue: u32) {
            change(core, queue, Uploads::back);
        }
        /// The device has signed out.
        pub fn upload_leave(core: &mut Core, queue: u32, seed: &str) {
            change(core, queue, |it, now| it.leave(seed, now));
        }
        /// The file's size and stamp, if it is still there.
        pub fn upload_looked(core: &mut Core, queue: u32, handle: u32, size: Option<i64>, modified: Option<i64>) {
            change(core, queue, |it, now| it.looked(u64::from(handle), size.zip(modified), now));
        }
        /// Its checksum. A resumed transfer is checked before its next piece.
        pub fn upload_hashed(core: &mut Core, queue: u32, handle: u32, sha: Option<String>) {
            change(core, queue, |it, now| it.hashed(u64::from(handle), sha, now));
        }
        /// Its small picture, where there is one.
        pub fn upload_drawn(core: &mut Core, queue: u32, handle: u32, png: Option<Vec<u8>>, width: i64, height: i64) {
            change(core, queue, |it, now| it.drawn(u64::from(handle), png.map(|p| (p, width, height)), now));
        }
        /// What the sealed piece consists of. The bytes stay with the host until the request.
        pub fn upload_sealed(core: &mut Core, queue: u32, number: i64, sha: Option<String>, length: i64) {
            change(core, queue, |it, now| it.sealed(number as u64, sha.map(|s| (s, length)), now));
        }
        /// An answer to a request, which can take longer than a minute on a slow connection.
        pub fn upload_answered(core: &mut Core, queue: u32, number: i64, answer: FileAnswer) {
            let answer = Answer { body: answer.body, status: answer.status, pause: answer.pause };
            change(core, queue, |it, now| it.answered(number as u64, &answer, now));
        }
        /// The write has finished. A file waits for its key to be on disk before anything goes out.
        pub fn upload_kept(core: &mut Core, queue: u32, number: i64, written: bool) {
            change(core, queue, |it, now| if written { it.kept(number as u64, now) } else { it.not_kept(number as u64, now) });
        }
    }
}

fn change(core: &mut Core, queue: u32, turn: impl FnOnce(&mut Uploads, i64)) {
    let Some(q) = core.files.queues.get_mut(&queue) else { return };
    turn(&mut q.uploads, core.now);
    drive(core, queue);
}

pub(super) fn opened(core: &mut Core, space: u32, queue: u32, seed: &str, done: Result<(), Refusal>) {
    let Some(info) = core.files.books.get(&space).and_then(|it| it.space.info()).cloned() else {
        return change(core, queue, |it, now| it.opened(seed, Err(&done.err().unwrap_or_else(|| Why::Unreached.into())), now));
    };
    change(core, queue, |it, now| it.opened(seed, done.as_ref().map(|_| &info), now));
}

pub(super) fn listed(core: &mut Core, queue: u32, upload: u64, done: Result<(), Refusal>) {
    change(core, queue, |it, now| it.listed(upload, done, now));
}

fn drive(core: &mut Core, queue: u32) {
    let Some(q) = core.files.queues.get_mut(&queue) else { return };
    let mut actions = q.uploads.todo();
    let mut views = Vec::new();
    for item in &q.uploads.all {
        if let Some(input) = q.input.get_mut(&item.id) {
            let now = view(item);
            if input.shown.as_ref() != Some(&now) {
                input.shown = Some(now.clone());
                views.push(now);
            }
        }
    }
    if views.iter().any(|it| matches!(it.state, UploadState::Failed | UploadState::Done)) {
        q.uploads.keep(core.now);
        actions.extend(q.uploads.todo());
    }
    let mut gone = Vec::new();
    q.input.retain(|&id, _| {
        if q.uploads.get(id).is_some() {
            true
        } else {
            gone.push(id as u32);
            false
        }
    });
    if !views.is_empty() || !gone.is_empty() {
        running::upload_show(core, queue, views, gone);
    }
    for action in actions {
        let q = &core.files.queues[&queue];
        match action {
            Do::Look(id) => running::upload_look(core, queue, id as u32),
            Do::Open { space, again } => {
                if let Some(&handle) = q.rooms.get(&space) {
                    book::open_upload(core, handle, queue, space, again);
                }
            }
            Do::Hash(id) => {
                let check = q.uploads.get(id).is_some_and(|it| it.step == Step::Checking);
                running::upload_hash(core, queue, id as u32, check);
            }
            Do::Draw(id) => running::upload_draw(core, queue, id as u32),
            Do::Keep { number, queue: text } => running::upload_keep(core, queue, number as i64, &text),
            Do::Ask { number, space, request } => {
                let piece = match &request.body {
                    Body::Piece { number, .. } => Some(*number as i64),
                    _ => None,
                };
                if let Some(&handle) = q.rooms.get(&space) {
                    running::upload_send(core, queue, handle, number as i64, FileRequest::from(request), piece);
                }
            }
            Do::Seal { number, upload, first, count, skip } => {
                if let Some(file) = q.uploads.get(upload).and_then(Upload::sealed) {
                    let (offset, length) = piece_range(first, count, file.size);
                    let piece = UploadPiece {
                        number: number as i64,
                        handle: upload as u32,
                        first,
                        count,
                        offset,
                        length,
                        skip,
                        blob: file.id.into(),
                        key: file.key.to_vec(),
                        prefix: file.prefix.to_vec(),
                        size: file.size,
                    };
                    running::upload_seal(core, queue, piece);
                }
            }
            Do::Forget(number) => running::upload_forget(core, queue, number as i64),
            Do::List { upload, file } => {
                if let Some(input) = q.input.get(&upload) {
                    let space = input.space;
                    let by = core.files.books.get(&space).map(|it| it.space.me.clone()).unwrap_or_default();
                    let entry = Listed { file, by, by_name: input.author.clone(), at: core.now, verified: true };
                    book::list_upload(core, space, queue, upload, Op::Add(entry.into()));
                }
            }
            Do::Up { upload, file } => {
                let author = q.input.get(&upload).map(|it| it.author.clone()).unwrap_or_default();
                running::upload_up(core, queue, upload as u32, &file.write().to_string(), &author, core.now);
            }
            Do::LetGo(path) => running::upload_release(core, queue, &path),
            Do::Changed | Do::Moved => {}
        }
    }
    wake(core);
}

fn wake(core: &mut Core) {
    let soon = core.files.queues.values().filter_map(|it| it.uploads.wake()).min();
    match soon {
        None => core.not_later("files.send"),
        Some(at) => core.later("files.send", (at - core.now).max(1), |core| {
            let due =
                core.files.queues.iter().filter(|(_, it)| it.uploads.wake().is_some_and(|at| at <= core.now)).map(|(&id, _)| id).collect::<Vec<_>>();
            for id in due {
                change(core, id, Uploads::pass);
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::running::tests::Device;

    #[test]
    fn pieces_and_picture_sizes_follow_the_old_adapter() {
        let rows = Json::read(include_str!("../../vectors/file_wakes_v1.json")).unwrap();
        for row in rows.get("pieces").unwrap().list().unwrap() {
            let n = |key| row.get(key).unwrap().int().unwrap();
            assert_eq!(piece_range(n("first"), n("n"), n("size")), (n("offset"), n("length")));
        }
        for row in rows.get("sides").unwrap().list().unwrap() {
            let sides = upload_sides(row.get("most").unwrap().int().unwrap() as u32);
            assert_eq!(sides, row.get("sides").unwrap().list().unwrap().iter().map(|j| j.int().unwrap() as u32).collect::<Vec<_>>());
        }
        for row in rows.get("progress").unwrap().list().unwrap() {
            let shown = upload_show_progress(row.get("size").unwrap().int().unwrap(), row.get("browser") == Some(&Json::Bool(true)));
            assert_eq!(Some(&Json::Bool(shown)), row.get("shown"));
        }
    }

    #[test]
    fn removing_personal_uploads_keeps_circle_uploads_and_unknown_fields() {
        let seed = super::super::seed_of_own(&[3; 32]);
        let owner = hex(&crate::crypto::public_key(&super::super::key_of_own(&seed).unwrap()).unwrap());
        let mut channel = Channel::new("Mine", &owner, SpaceKind::Files);
        channel.seed = seed.clone();
        let own = upload_channel(channel.clone());
        assert!(files_drive_key(upload_room(&own).unwrap()).is_some());
        channel.circle = Some("friends".into());
        let shared = upload_channel(channel);
        let room = upload_room(&shared).unwrap();
        assert_eq!(room.circle.as_deref(), Some("friends"));
        assert!(!room.mine);
        assert!(files_drive_key(room).is_none());
        let entry = |c| format!(r#"{{"c":{c},"p":"a.txt","n":"a","z":2,"m":"text/plain","later":2}}"#);
        let text = format!("[{},{},{}]", entry(&own), entry(&shared), entry(&own));
        let kept = uploads_without_drives(&text).unwrap();
        assert_eq!(kept.left, [seed.clone(), seed]);
        assert_eq!(kept.text, format!("[{}]", entry(&shared)));
        assert!(uploads_without_drives(&kept.text).is_none());
    }

    // v0.16.6 Transfer._toJson after hashing, before the space answers.
    const WAITING: &str = include_str!("../../vectors/upload_waiting_0166.json");

    #[test]
    fn released_waiting_upload_survives_the_first_save() {
        let records = uploads_read(WAITING);
        assert_eq!(records.len(), 1);
        assert_eq!(uploads_keep(records), WAITING.trim());
        let mut queue = Uploads::read(WAITING);
        queue.keep(0);
        assert!(matches!(&queue.todo()[..], [Do::Keep { queue, .. }] if queue == WAITING.trim()));
        assert!(queue.all[0].sealed().is_none());
    }

    #[test]
    fn released_waiting_upload_still_checks_the_selected_file() {
        use super::super::uploads::Stop;
        for found in [(4, 1001), (5, 1000)] {
            let mut queue = Uploads::read(WAITING);
            queue.pass(0);
            queue.looked(1, Some(found), 0);
            assert!(matches!(queue.all[0].state, State::Failed { why: Stop::Changed, .. }));
            assert!(!queue.todo().iter().any(|it| matches!(it, Do::Open { .. })));
        }
    }

    #[test]
    fn released_waiting_upload_needs_space_before_it_can_resume() {
        use super::super::{client::Info, uploads::Stop};
        let mut queue = Uploads::read(WAITING);
        queue.pass(0);
        queue.looked(1, Some((4, 1000)), 0);
        let seed = queue.all[0].seed().to_owned();
        queue.opened(&seed, Ok(&Info { quota: 1, ..Info::default() }), 0);
        assert!(matches!(queue.all[0].state, State::Failed { why: Stop::Full, again: false }));
        assert!(!queue.todo().iter().any(|it| matches!(it, Do::Ask { .. })));
    }

    #[test]
    fn a_restored_upload_waits_for_its_space_and_can_be_cancelled() {
        let mut it = Device::new([]);
        let text =
            r#"[{"c":{"s":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},"p":"a.txt","n":"a.txt","z":4,"m":"text/plain"}]"#;
        let record = uploads_read(text).pop().unwrap();
        let file = UploadInput { handle: 3, space: 2, record, chat: false, author: "Maya".into() };
        it.turn(|core| upload_add(core, 1, vec![file], 1));
        it.turn(|core| upload_looked(core, 1, 3, Some(4), Some(1000)));
        let uploads = &it.core.files.queues[&1].uploads;
        assert!(matches!(uploads.get(3).unwrap().state, State::Waiting { .. }));
        assert!(uploads.wake().is_some());
        it.turn(|core| upload_cancel(core, 1, 3));
        assert!(it.core.files.queues[&1].uploads.all.is_empty());
    }
}

fn destination(chat: bool, drive: bool) -> UploadDestination {
    if chat {
        UploadDestination::Chat
    } else if drive {
        UploadDestination::Complete
    } else {
        UploadDestination::Announce
    }
}

#[cfg(test)]
mod host_tests {
    use super::*;
    #[test]
    fn only_room_uploads_announce_and_a_hash_reports_each_percentage_once() {
        let v: serde_json::Value = serde_json::from_str(include_str!("../../vectors/nearby_host_v1.json")).unwrap();
        for r in v["uploads"].as_array().unwrap() {
            let chat = r[1].as_bool().unwrap();
            let drive = r[2].as_bool().unwrap();
            if r[0] == false {
                assert!(upload_completed("{}", "", 0, chat, drive).is_none());
            } else {
                assert_eq!(format!("{:?}", destination(chat, drive)).to_lowercase(), r[3]);
            }
        }
        for r in v["chunks"].as_array().unwrap() {
            assert_eq!(upload_read_size(r[0].as_i64().unwrap(), r[1].as_i64().unwrap(), Some(10)), r[2].as_i64());
        }
        for r in v["hash"].as_array().unwrap() {
            assert_eq!(upload_hash_progress(r[0].as_i64().unwrap(), 100, r[1].as_u64().map(|n| n as u32)), r[2].as_u64().map(|n| n as u32));
        }
        assert_eq!(upload_read_size(9 << 20, 0, None), Some(4 << 20));
    }
}
