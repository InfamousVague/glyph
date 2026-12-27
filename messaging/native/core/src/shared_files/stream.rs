//! Byte ranges for the player, on-disk slots for plain chunks and the relay reads that supply them.
use super::screen::cache::FileCachePaths;
use super::{TAG, chunks};
use crate::calls::Refusal;
use crate::text::units;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};

/// The first range only. Both ends are inclusive, as in Content-Range.
fn range(header: &str, size: i64) -> Option<(i64, i64)> {
    if size <= 0 {
        return None;
    }
    let after = units::trim_start(header).strip_prefix("bytes")?;
    let rest = units::trim_start(after).strip_prefix('=')?;
    let (requested, more) = rest.split_once(',').unwrap_or((rest, ""));
    if more.contains(['\r', '\n', '\u{2028}', '\u{2029}']) {
        return None;
    }
    let (first, last) = requested.split_once('-')?;
    let (first, last) = (units::trim(first), units::trim(last));
    let number = |s: &str| if s.bytes().all(|b| b.is_ascii_digit()) { s.parse::<i64>().ok() } else { None };
    if first.is_empty() {
        let n = number(last)?;
        return (n > 0).then_some(((size - n).max(0), size - 1));
    }
    let start = number(first)?;
    let end = if last.is_empty() { size - 1 } else { number(last)?.min(size - 1) };
    (start <= end).then_some((start, end))
}

struct Partial {
    size: i64,
    chunk: i64,
    count: i64,
    slots: BTreeMap<i64, i32>,
    next: i64,
    bytes: i64,
}

impl Partial {
    fn new(size: i64, chunk: i64) -> Option<Self> {
        if size < 0 || chunk <= 0 {
            return None;
        }
        let count = chunks(size, chunk);
        if count > i64::from(i32::MAX) {
            return None;
        }
        size.checked_add(count * TAG)?;
        Some(Self { size, chunk, count, slots: BTreeMap::new(), next: 0, bytes: 0 })
    }

    fn length(&self, i: i64) -> i64 {
        self.chunk.min(self.size - self.chunk * i)
    }

    /// The index has one little-endian signed word per logical chunk. A short last chunk can occupy any slot.
    fn resume(&mut self, index: &[u8], data: i64) -> bool {
        self.slots.clear();
        self.next = 0;
        self.bytes = 0;
        if index.len() as i64 != self.count * 4 || data < 0 {
            return false;
        }
        for (i, word) in index.chunks_exact(4).enumerate() {
            let slot = i32::from_le_bytes(word.try_into().unwrap());
            let i = i as i64;
            let length = self.length(i);
            if slot >= 0 && i64::from(slot).checked_mul(self.chunk).is_some_and(|start| start <= data - length) {
                self.slots.insert(i, slot);
                self.next = self.next.max(i64::from(slot) + 1);
                self.bytes += length;
            }
        }
        true
    }

    /// Byte intervals, ending just past the last byte, for the player's scrubber.
    fn held(&self) -> Vec<(i64, i64)> {
        let mut spans: Vec<(i64, i64)> = vec![];
        if self.size == 0 {
            return spans;
        }
        for &i in self.slots.keys() {
            let start = i * self.chunk;
            let end = start + self.length(i);
            if let Some(last) = spans.last_mut()
                && last.1 == start
            {
                last.1 = end;
            } else {
                spans.push((start, end));
            }
        }
        spans
    }

    /// One contiguous write. The caller writes the data and then the index words under the file lock.
    fn write(&self, first: i64, last: i64) -> Option<Write> {
        if first < 0 || first > last || last >= self.count {
            return None;
        }
        let start = (first..=last).find(|i| !self.slots.contains_key(i))?;
        let end = self.slots.range(start..=last).next().map_or(last, |(&next, _)| next - 1);
        let slot = i32::try_from(self.next).ok()?;
        i32::try_from(self.next + end - start).ok()?;
        let offset = self.next.checked_mul(self.chunk)?;
        let length = (end - start) * self.chunk + self.length(end);
        offset.checked_add(length)?;
        Some(Write { first: start, last: end, slot, offset, length })
    }

    fn written(&mut self, plan: &Write) -> bool {
        if self.next != i64::from(plan.slot) || self.slots.range(plan.first..=plan.last).next().is_some() {
            return false;
        }
        for i in plan.first..=plan.last {
            self.slots.insert(i, self.next as i32);
            self.next += 1;
        }
        self.bytes += plan.length;
        true
    }

    fn sealed(&self, first: i64, last: i64) -> (i64, i64) {
        let start = first * self.chunk + first * TAG;
        let end = last * self.chunk + self.length(last) + (last + 1) * TAG;
        (start, end - 1)
    }
}

struct Write {
    first: i64,
    last: i64,
    slot: i32,
    offset: i64,
    length: i64,
}

impl Write {
    fn words(&self) -> Vec<u8> {
        (0..=self.last - self.first).flat_map(|n| (self.slot + n as i32).to_le_bytes()).collect()
    }
}

struct Run {
    first: i64,
    last: i64,
    waiters: usize,
    retries: u32,
}

struct Reads {
    next: u64,
    runs: BTreeMap<u64, Run>,
    lot: i64,
    window: i64,
}

#[derive(Debug, Eq, PartialEq)]
enum Need {
    Here,
    Waiting(u64),
    Fetch(u64, i64, i64),
}

impl Reads {
    fn new(lot: i64, ahead: i64, file: &Partial) -> Self {
        Self { next: 0, runs: BTreeMap::new(), lot: lot.clamp(1, file.count), window: (ahead / file.chunk).clamp(1, file.count) }
    }

    fn need(&mut self, file: &Partial, first: i64, through: i64, foreground: bool) -> Option<Need> {
        if !(0..file.count).contains(&first) {
            return None;
        }
        if file.slots.contains_key(&first) {
            return Some(Need::Here);
        }
        let mut last = through.max(first).min(file.count - 1).min(first + self.lot - 1);
        for (&id, run) in &mut self.runs {
            if (run.first..=run.last).contains(&first) {
                run.waiters += usize::from(foreground);
                return Some(Need::Waiting(id));
            }
            if run.first > first {
                last = last.min(run.first - 1);
            }
        }
        if let Some((&here, _)) = file.slots.range(first..=last).next() {
            last = here - 1;
        }
        let (a, b) = file.sealed(first, last);
        self.next = self.next.wrapping_add(1);
        self.runs.insert(self.next, Run { first, last, waiters: usize::from(foreground), retries: 0 });
        Some(Need::Fetch(self.next, a, b))
    }

    fn ahead(&mut self, file: &Partial, from: i64, probe: Option<i64>) -> Vec<Need> {
        if !(0..file.count).contains(&from) {
            return Vec::new();
        }
        let cap = match probe {
            Some(0) => self.lot,
            Some(_) => self.lot.min(4),
            None => self.window,
        };
        let until = (from + cap.min(self.window) - 1).min(file.count - 1);
        let mut reads = vec![];
        let mut i = from;
        while i <= until {
            match self.need(file, i, until, false) {
                Some(Need::Fetch(id, start, end)) => {
                    reads.push(Need::Fetch(id, start, end));
                    i = self.runs[&id].last + 1;
                }
                Some(Need::Waiting(id)) => i = self.runs[&id].last + 1,
                Some(Need::Here) => i += 1,
                None => break,
            }
        }
        reads
    }

    fn seek(&mut self, target: i64, saving_whole: bool) -> Vec<u64> {
        let mut cancel = vec![];
        if saving_whole {
            return cancel;
        }
        let low = target.saturating_sub(2).max(0);
        let high = target.saturating_add(self.window.max(self.lot));
        self.runs.retain(|&id, run| {
            if run.waiters == 0 && (run.last < low || run.first > high) {
                cancel.push(id);
                return false;
            }
            true
        });
        cancel
    }

    /// A cancelled request may finish after a replacement request for the same chunk.
    fn finished(&mut self, id: u64) -> Option<Run> {
        self.runs.remove(&id)
    }
}

use crate::running::Core;
use crate::{calls, names, wire};

pub(super) struct Player {
    part: Partial,
    reads: Reads,
    writing: Option<Write>,
    ordered: bool,
}

names! {
    pub enum StreamCleanup { Invalid, Staged, Published, Failed }
    pub enum StreamUse { Hold, Close, Save, Saved }
    pub enum StreamAssembly { Ready, Short, Different }
}

wire! {
    /// File dimensions and read-ahead settings, unchanged when the player resumes.
    pub struct StreamConfig {
        pub size: i64,
        pub chunk: i64,
        pub lot: i64,
        pub ahead: i64,
    }
    pub struct StreamDefaults {
        pub lot: i64,
        pub ahead: i64,
        pub idle: u32,
    }
    pub struct StreamLife {
        pub users: u32,
        pub saves: u32,
        pub closed: bool,
        pub stopped: bool,
        pub retire: bool,
        pub shutdown: bool,
    }
    pub struct StreamSlice {
        pub index: i64,
        pub through: i64,
        pub probe: Option<i64>,
        pub ahead: i64,
        pub from: i64,
        pub until: i64,
        pub last: bool,
    }
    pub struct StreamFraction {
        pub start: f64,
        pub end: f64,
    }
    pub struct StreamIndexFill {
        pub block: Vec<u8>,
        pub repeat: i64,
        pub extra: i64,
    }
    pub struct StreamShape {
        pub chunks: i64,
        pub index_size: i64,
    }
    pub struct StreamSpan {
        pub first: i64,
        pub last: i64,
    }
    pub struct StreamBody {
        pub start: i64,
        pub first: i64,
        pub last: i64,
        pub from: i64,
        pub until: i64,
    }
    pub struct StreamReply {
        pub status: u32,
        pub allow: Option<String>,
        pub mime: Option<String>,
        pub length: Option<i64>,
        pub range: Option<String>,
        pub body: Option<StreamBody>,
    }
    pub struct StreamCache {
        pub discard: Vec<i64>,
        pub insert: Vec<StreamBlock>,
        pub order: Vec<i64>,
    }
    pub struct StreamAccess {
        pub hit: bool,
        pub order: Vec<i64>,
    }
    pub struct StreamFailure {
        pub status: u32,
        pub length: i64,
        pub message: String,
    }
    pub struct StreamBlock {
        pub index: i64,
        pub from: i64,
        pub until: i64,
        pub direct: bool,
    }
    pub struct StreamReadAt {
        pub offset: i64,
        pub length: i64,
    }
    pub struct StreamStored {
        pub view: StreamProgress,
        pub slots: Vec<StreamSlot>,
    }
    pub struct StreamProgress {
        pub bytes: i64,
        pub complete: bool,
        pub ordered: bool,
        pub missing: Option<i64>,
        pub held: Vec<StreamFraction>,
    }
    pub struct StreamSlot {
        pub chunk: u32,
        pub slot: i32,
    }
    pub struct StreamOpened {
        pub valid: bool,
        pub slots: Vec<StreamSlot>,
        pub view: StreamProgress,
    }
    pub struct StreamFetch {
        pub number: i64,
        pub first: i64,
        pub last: i64,
        pub start: i64,
        pub end: i64,
        pub length: i64,
    }
    pub struct StreamRequest {
        pub wait: Option<i64>,
        pub fetch: Option<StreamFetch>,
    }
    pub struct StreamWrite {
        pub first: i64,
        pub slot: i32,
        pub offset: i64,
        pub from: i64,
        pub length: i64,
        pub words: Vec<u8>,
        pub index_offset: i64,
        pub count: i64,
    }
}

impl Player {
    fn progress(&self) -> StreamProgress {
        let complete = self.part.slots.len() as i64 == self.part.count;
        let held = self.part.held();
        let missing = (!complete).then(|| match held.first() {
            Some((0, end)) => *end / self.part.chunk,
            _ => 0,
        });
        let size = self.part.size as f64;
        let held = held.into_iter().map(|(first, end)| StreamFraction { start: first as f64 / size, end: end as f64 / size }).collect();
        StreamProgress { bytes: self.part.bytes, complete, ordered: self.ordered, missing, held }
    }

    fn fetch(&self, number: u64, start: i64, end: i64) -> StreamFetch {
        let run = &self.reads.runs[&number];
        StreamFetch { number: number as i64, first: run.first, last: run.last, start, end, length: end - start + 1 }
    }
}

/// The device sends its in-memory Int32List in native byte order. The last
/// logical chunk may be short even when it comes from slot zero.
fn ordered_chunks(part: &Partial, slots: &[u8], mut source: impl Read + Seek, mut out: impl io::Write) -> io::Result<bool> {
    if slots.len() as i64 != part.count * 4 {
        return Ok(false);
    }
    let mut buffer = vec![0; part.chunk.min(1 << 20) as usize];
    for (i, word) in slots.chunks_exact(4).enumerate() {
        let slot = i32::from_ne_bytes(word.try_into().unwrap());
        let Some(offset) = i64::from(slot).checked_mul(part.chunk).filter(|n| *n >= 0) else {
            return Ok(false);
        };
        source.seek(SeekFrom::Start(offset as u64))?;
        let mut left = part.length(i as i64);
        while left > 0 {
            let n = left.min(buffer.len() as i64) as usize;
            match source.read_exact(&mut buffer[..n]) {
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(false),
                read => read?,
            }
            out.write_all(&buffer[..n])?;
            left -= n as i64;
        }
    }
    out.flush()?;
    Ok(true)
}

calls! {
    now {
        pub fn stream_staging(assembled: &str) -> String {
            format!("{assembled}.assembling")
        }
        /// The staging file must survive until publication, and the index
        /// until its rename succeeds. After a failed digest, keep nothing.
        pub fn stream_cleanup(paths: FileCachePaths, phase: StreamCleanup, assembled: &str) -> Vec<String> {
            match phase {
                StreamCleanup::Invalid => vec![paths.index, paths.data],
                StreamCleanup::Staged => vec![paths.data],
                StreamCleanup::Published => vec![paths.index],
                StreamCleanup::Failed => vec![stream_staging(assembled), paths.data, paths.index],
            }
        }
        /// A completed download has no slot table. Its physical and logical
        /// chunks coincide, including a short final chunk.
        pub fn stream_location(size: i64, chunk: i64, index: i64, slot: Option<i32>) -> Option<StreamReadAt> {
            let slot = match slot { Some(slot) => slot, None => index.try_into().ok()? };
            stream_read_at(size, chunk, index, slot)
        }
        pub fn stream_address(port: u32, token: &str, encoded: &str) -> String {
            format!("http://127.0.0.1:{port}/{token}/{encoded}")
        }
        pub fn stream_defaults() -> StreamDefaults {
            StreamDefaults { lot: 16, ahead: 8 << 20, idle: 30 }
        }
        pub fn stream_token() -> String {
            crate::files::hex(&crate::crypto::random::<16>())
        }
        /// The last player releases the HTTP listener. A save already in progress may still need the data file.
        pub fn stream_life(previous: Option<StreamLife>, event: StreamUse) -> StreamLife {
            let mut state = previous.unwrap_or(StreamLife { users: 0, saves: 0, closed: false, stopped: false, retire: false, shutdown: false });
            state.retire = false;
            state.shutdown = false;
            match event {
                StreamUse::Hold => state.users = state.users.saturating_add(1),
                StreamUse::Save => state.saves = state.saves.saturating_add(1),
                StreamUse::Close if state.users > 0 => {
                    state.users -= 1;
                    state.retire = state.users == 0;
                    state.closed |= state.retire;
                }
                StreamUse::Saved if state.saves > 0 => state.saves -= 1,
                _ => return state,
            }
            state.stopped = state.closed && state.saves == 0;
            state.shutdown = state.stopped && state.users == 0 && (state.retire || event == StreamUse::Saved);
            state
        }
        /// The first probe reads only the first chunk. Later reads can request runs up to the final chunk.
        pub fn stream_slice(body: StreamBody, index: i64, chunk: i64) -> StreamSlice {
            let first = index == body.first;
            let last = index == body.last;
            StreamSlice {
                index, through: if first { index } else { body.last },
                probe: first.then_some(body.start), ahead: index.saturating_add(1),
                from: if first { body.from } else { 0 }, until: if last { body.until } else { chunk }, last,
            }
        }
        /// Once a download is assembled, the entire file belongs to the player immediately.
        pub fn stream_whole(size: i64) -> StreamProgress {
            let held = if size > 0 { vec![StreamFraction { start: 0.0, end: 1.0 }] } else { vec![] };
            StreamProgress { bytes: size, complete: true, ordered: true, missing: None, held }
        }
        pub fn stream_shape(size: i64, chunk: i64) -> Option<StreamShape> {
            let file = Partial::new(size, chunk)?;
            Some(StreamShape { chunks: file.count, index_size: file.count * 4 })
        }
        /// The index contains one signed little-endian slot per chunk. New
        /// entries start at -1. Keep the bridge allocation bounded even for
        /// an unusually large file with very small chunks.
        pub fn stream_index_fill(shape: StreamShape, length: Option<i64>) -> Option<StreamIndexFill> {
            if shape.index_size <= 0 || length == Some(shape.index_size) {return None}
            let size = shape.index_size.min(64 << 10);
            Some(StreamIndexFill {
                block: vec![0xff; size as usize],
                repeat: shape.index_size / size,
                extra: shape.index_size % size,
            })
        }
        /// Both sidecars must be present before a partial stream can be resumed.
        pub fn stream_restore(shape: StreamShape, index: Option<i64>, data: bool, whole: bool) -> bool {
            !whole && data && index == Some(shape.index_size)
        }
        /// The short final chunk can occupy any physical slot.
        pub fn stream_read_at(size: i64, chunk: i64, index: i64, slot: i32) -> Option<StreamReadAt> {
            if slot < 0 {return None}
            let length = stream_bytes(size,chunk,index)?;
            let offset = i64::from(slot).checked_mul(chunk)?;
            offset.checked_add(length)?;
            Some(StreamReadAt {offset,length})
        }
        pub fn stream_bytes(size: i64, chunk: i64, index: i64) -> Option<i64> {
            let file = Partial::new(size, chunk)?;
            (0..file.count).contains(&index).then(|| file.length(index))
        }

        /// A playlist may ask the player to visit addresses chosen by the sender.
        /// Use the same restricted types for a browser Blob and the loopback server.
        pub fn stream_type(mime: &str) -> String {
            let mime = mime.to_lowercase();
            let suffix = mime.strip_prefix("audio/").or_else(|| mime.strip_prefix("video/"));
            let simple = suffix.is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b)));
            let lists = ["url", "scpls", "x-ms-asx", "x-ms-wax", "x-ms-wmx", "x-ms-wvx", "realaudio", "smil"];
            if simple && !lists.iter().any(|part| mime.contains(part)) { mime } else { "application/octet-stream".into() }
        }

        pub fn stream_name(name: &str) -> String {
            if name.is_empty() { "file".into() } else { name.replace(['/', '\\'], "_") }
        }

        /// Authorize before answering anything about the file. A body is supplied
        /// only for GET, with offsets into its first and last authenticated chunks.
        pub fn stream_reply(token: Option<&str>, supplied: Option<&str>, method: &str, header: Option<&str>, mime: &str, size: i64, chunk: i64) -> StreamReply {
            let mut reply = StreamReply { status: 404, allow: None, mime: None, length: None, range: None, body: None };
            if !token.zip(supplied).is_some_and(|(a,b)| !a.is_empty() && crate::crypto::same(a.as_bytes(), b.as_bytes())) {
                return reply;
            }
            if !matches!(method, "GET" | "HEAD") {
                reply.status = 405;
                reply.allow = Some("GET, HEAD".into());
                return reply;
            }
            reply.mime = Some(stream_type(mime));
            let (start, end) = if let Some(header) = header {
                let Some((start, end)) = range(header, size) else {
                    reply.status = 416;
                    reply.length = Some(0);
                    reply.range = Some(format!("bytes */{size}"));
                    return reply;
                };
                reply.status = 206;
                reply.range = Some(format!("bytes {start}-{end}/{size}"));
                (start, end)
            } else {
                reply.status = 200;
                (0, size.max(0) - 1)
            };
            reply.length = Some(end - start + 1);
            if method == "GET" && end >= start && chunk > 0 {
                reply.body = Some(StreamBody { start, first: start / chunk, last: end / chunk, from: start % chunk, until: end % chunk + 1 });
            }
            reply
        }

        /// A started body must end short so the player retries. No text can
        /// be appended to the authenticated media once its headers were sent.
        pub fn stream_failure(started: bool, message: Option<&str>) -> Option<StreamFailure> {
            (!started).then(|| StreamFailure {
                status: 502, length: -1, message: message.unwrap_or("unavailable").to_owned(),
            })
        }

        /// RAM order is oldest first. A miss leaves every slot untouched.
        pub fn stream_access(held: Vec<i64>, index: i64) -> StreamAccess {
            let mut order = held;
            let position = order.iter().position(|&i| i == index);
            if let Some(i) = position {
                order.remove(i);
                order.push(index);
            }
            StreamAccess { hit: position.is_some(), order }
        }

        /// Prefer chunks at and immediately ahead of the reader. A speculative
        /// fetch further out can fill empty slots but never displaces those bytes.
        pub fn stream_cache(held: Vec<i64>, cursor: Option<i64>, first: i64, last: i64, size: i64, chunk: i64) -> StreamCache {
            const MOST: usize = 8;
            let Some(file) = Partial::new(size,chunk).filter(|f| first >= 0 && first <= last && last < f.count) else {
                return StreamCache { discard: vec![], insert: vec![], order: held }
            };
            let far = cursor.is_some_and(|i| first > i.saturating_add(MOST as i64));
            let budget = if far { MOST.saturating_sub(held.len()) } else { MOST };
            let start = cursor.filter(|&i| first < i && i <= last).unwrap_or(first);
            let insert: Vec<_> = (start..=last).take(budget).collect();
            let older: Vec<_> = held.into_iter().filter(|n| !insert.contains(n)).collect();
            let count = (older.len() + insert.len()).saturating_sub(MOST);
            let mut order = older[count..].to_vec();
            order.extend(insert.iter().rev().copied());
            let insert = insert.into_iter().rev().map(|index| {
                let from = (index - first) * chunk;
                StreamBlock { index, from, until: from + file.length(index), direct: first == last }
            }).collect();
            StreamCache { discard: older.into_iter().take(count).collect(), insert, order }
        }

        /// First satisfiable interval requested by the local player. Both ends are inclusive.
        pub fn stream_range(header: &str, size: i64) -> Option<StreamSpan> {
            range(header, size).map(|(first, last)| StreamSpan { first, last })
        }
    }
    aside {
        /// Stage a finished download next to its destination. Only the host can
        /// publish it, after this call confirms the digest of the staged bytes.
        pub fn stream_assemble(path: &str, destination: &str, slots: Option<&[u8]>, size: i64, chunk: i64, sha: &str) -> Result<StreamAssembly, Refusal> {
            use StreamAssembly::*;
            let Some(part) = Partial::new(size, chunk) else { return Ok(Short) };
            if path == destination { return Ok(Short) }
            if let Some(slots) = slots {
                if !ordered_chunks(&part, slots, File::open(path)?, File::create(destination)?)? {
                    return Ok(Short);
                }
            } else {
                // Straight-through playback already wrote the right order.
                {
                    let file = File::options().write(true).open(path)?;
                    if file.metadata()?.len() < size as u64 { return Ok(Short) }
                    file.set_len(size as u64)?;
                }
                fs::rename(path, destination)?;
            }
            if !sha.is_empty() && crate::files::checksum(destination, None, i64::MAX)?.sha.as_deref() != Some(sha) {
                return Ok(Different);
            }
            Ok(Ready)
        }
    }
    turn {
        /// A dropped connection or short response may be tried again twice. All readers
        /// waiting on the same request share one budget. A seek can discard its budget.
        pub fn stream_retry(core: &mut Core, handle: u32, number: i64, status: i64) -> Option<u32> {
            let run = core.files.streams.get_mut(&handle)?.reads.runs.get_mut(&(number as u64))?;
            if status != 0 || run.retries == 2 {
                return None;
            }
            run.retries += 1;
            Some(run.retries * 400)
        }

        /// The host reads the index and the length of its data file under the same file lock.
        pub fn stream_begin(core: &mut Core, handle: u32, config: StreamConfig, index: &[u8], data: i64) -> Option<StreamOpened> {
            let StreamConfig { size, chunk, lot, ahead } = config;
            let mut part = Partial::new(size, chunk)?;
            let valid = part.resume(index, data);
            let reads = Reads::new(lot, ahead, &part);
            let ordered = part.slots.iter().all(|(&n, &slot)| n == i64::from(slot));
            let slots = part.slots.iter().map(|(&i, &slot)| StreamSlot { chunk: i as u32, slot }).collect();
            let player = Player { part, reads, writing: None, ordered };
            let view = player.progress();
            core.files.streams.insert(handle, player);
            Some(StreamOpened { valid, slots, view })
        }

        /// An existing request gains a foreground reader before a seek can cancel it.
        pub fn stream_need(core: &mut Core, handle: u32, first: i64, through: i64) -> Option<StreamRequest> {
            let p = core.files.streams.get_mut(&handle)?;
            let (wait, fetch) = match p.reads.need(&p.part, first, through, true)? {
                Need::Here => (None, None),
                Need::Waiting(id) => (Some(id as i64), None),
                Need::Fetch(id, start, end) => (None, Some(p.fetch(id, start, end))),
            };
            Some(StreamRequest { wait, fetch })
        }

        /// The first read after a seek speculates less than sustained playback.
        pub fn stream_ahead(core: &mut Core, handle: u32, from: i64, probe: Option<i64>) -> Vec<StreamFetch> {
            let Some(p) = core.files.streams.get_mut(&handle) else { return Vec::new() };
            p.reads.ahead(&p.part, from, probe).into_iter().filter_map(|need| match need {
                Need::Fetch(id, start, end) => Some(p.fetch(id, start, end)),
                _ => None,
            }).collect()
        }

        pub fn stream_seek(core: &mut Core, handle: u32, target: i64, saving: bool) -> Vec<i64> {
            core.files.streams.get_mut(&handle).map(|p| p.reads.seek(target, saving).into_iter().map(|id| id as i64).collect()).unwrap_or_default()
        }

        /// The host serializes writes, writes the data before the index, then acknowledges both.
        pub fn stream_write(core: &mut Core, handle: u32, number: i64) -> Option<StreamWrite> {
            let p = core.files.streams.get_mut(&handle)?;
            let run = p.reads.runs.get(&(number as u64))?;
            let write = p.part.write(run.first, run.last)?;
            let plan = StreamWrite {
                first: write.first, slot: write.slot, offset: write.offset, from: (write.first - run.first) * p.part.chunk,
                length: write.length, words: write.words(), index_offset: write.first * 4, count: write.last - write.first + 1,
            };
            p.writing = Some(write);
            Some(plan)
        }

        pub fn stream_stored(core: &mut Core, handle: u32, slot: i32) -> Option<StreamStored> {
            let p = core.files.streams.get_mut(&handle)?;
            let write = p.writing.take()?;
            if write.slot != slot || !p.part.written(&write) { return None; }
            p.ordered &= write.first == i64::from(write.slot);
            let slots = p.part.slots.range(write.first..=write.last).map(|(&i,&slot)| StreamSlot {chunk:i as u32,slot}).collect();
            Some(StreamStored {view:p.progress(),slots})
        }

        pub fn stream_finished(core: &mut Core, handle: u32, number: i64) {
            if let Some(p) = core.files.streams.get_mut(&handle) {
                p.reads.finished(number as u64);
            }
        }

        pub fn stream_end(core: &mut Core, handle: u32) {
            core.files.streams.remove(&handle);
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod storage_tests {
    use super::*;
    use crate::shared_files::screen::cache::files_cache_paths;

    #[test]
    fn complete_files_have_no_slot_table_and_keep_their_short_final_chunk() {
        assert_eq!(stream_location(10, 4, 2, None), Some(StreamReadAt { offset: 8, length: 2 }));
        assert_eq!(stream_location(10, 4, 2, Some(0)), Some(StreamReadAt { offset: 0, length: 2 }));
        assert!(stream_location(10, 4, 2, Some(-1)).is_none());
        assert_eq!(stream_address(8080, "token", "some%20name.mp4"), "http://127.0.0.1:8080/token/some%20name.mp4");
    }

    #[test]
    fn cleanup_order_keeps_the_index_until_the_download_is_published() {
        let clean = |phase| stream_cleanup(files_cache_paths("cache", "id", "movie.mp4"), phase, "full.mp4");
        assert_eq!(clean(StreamCleanup::Invalid), ["cache/id.chunks", "cache/id.stream"]);
        assert_eq!(clean(StreamCleanup::Staged), ["cache/id.stream"]);
        assert_eq!(clean(StreamCleanup::Published), ["cache/id.chunks"]);
        assert_eq!(clean(StreamCleanup::Failed), ["full.mp4.assembling", "cache/id.stream", "cache/id.chunks"]);
    }
}
