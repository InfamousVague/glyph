//! Files on their way down. A file is read in lots of a few chunks, some at a time, each opened as soon as it is here and
//! written in its turn, so what is on the disk is always the file from its beginning. One that was cut short goes on from
//! there. Whole, it is checked against its hash before anyone has it.
//!
//! What is to be done stands in [`Downloads::todo`]. Whoever runs this reads, opens and holds each lot under its number until
//! it is to be written.
use super::client::{Refusal, Request, Why};
use super::{Pace, TAG, chunks};
use crate::files::SealedFile;
use crate::spaces::file::File;

/// How many chunks are read at once.
const LOT: i64 = 16;
/// How often a lot is asked for, and how much longer each time is waited before it is again.
const TRIES: u32 = 3;
const REST: i64 = 400;
/// How far a file has got is told once in so long at most.
const MOVE: i64 = 125;

/// How many lots are read at once: fewer in a call, which goes over the same line.
pub fn ways(in_call: bool, cores: usize) -> usize {
    cores.saturating_sub(1).min(if in_call { 2 } else { 4 }).max(2)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fault {
    Relay(Refusal),
    /// A lot didn't open: it was changed on its way, or isn't whole.
    Shut,
    /// All of it opened, and it is not what was added.
    Different,
    /// It can't be written here.
    Disk,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Open the file that it is written to as it comes, for [`Downloads::begun`].
    Begin(u64),
    /// Leave only so much of that file.
    Cut {
        download: u64,
        length: i64,
    },
    /// Read this, saying now and then how much is here ([`Downloads::reading`]), and open it as the chunks of
    /// [`Download::sealed`] from `first` on, for [`Downloads::came`].
    Read {
        number: u64,
        download: u64,
        request: Request,
        first: i64,
    },
    /// A lot, opened, goes at the end of the file, for [`Downloads::written`].
    Write {
        number: u64,
        download: u64,
    },
    /// Let go of a lot that is still coming, or was not written.
    Forget(u64),
    /// Hash all that was written, for [`Downloads::hashed`].
    Hash(u64),
    /// Put it where the file is kept, marked as come from the internet, for [`Downloads::placed`].
    Place(u64),
    /// Delete what there is of it.
    Drop(u64),
    Here(u64),
    Failed(u64, Fault),
    Changed,
    /// Only how far something has got.
    Moved,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    Coming,
    /// Asked for again then.
    Resting(i64),
    /// Opened.
    Ready,
    Writing,
}

struct Lot {
    number: u64,
    first: i64,
    count: i64,
    at: At,
    tries: u32,
    /// How many of its sealed bytes are here.
    got: i64,
}

pub struct Download {
    pub id: u64,
    /// The seed of the space it is in.
    pub space: String,
    pub file: File,
    /// How many of its bytes are here.
    pub done: i64,
    begun: bool,
    /// How many chunks are written, and how many are written or asked for.
    written: i64,
    next: i64,
    lots: Vec<Lot>,
}

pub struct Downloads {
    pub all: Vec<Download>,
    /// How many lots of one file are read at once ([`ways`]).
    pub ways: usize,
    numbers: u64,
    moving: Pace,
    out: Vec<Do>,
}

impl Download {
    pub fn sealed(&self) -> SealedFile<'_> {
        let it = &self.file;
        SealedFile { key: &it.key, prefix: &it.prefix, id: &it.id, size: it.size, chunk: it.chunk as u32 }
    }

    fn chunks(&self) -> i64 {
        chunks(self.file.size, self.file.chunk)
    }

    /// The sealed bytes of some chunks: the first, and the last.
    fn range(&self, first: i64, count: i64) -> (i64, i64) {
        let step = self.file.chunk + TAG;
        let end = (self.file.size + TAG * self.chunks()).min((first + count) * step);
        (first * step, end - 1)
    }
}

impl Downloads {
    pub fn new(ways: usize) -> Self {
        Self { all: Vec::new(), ways, numbers: 0, moving: Pace::new(MOVE), out: Vec::new() }
    }

    pub fn todo(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.out)
    }

    pub fn get(&self, id: u64) -> Option<&Download> {
        self.all.iter().find(|it| it.id == id)
    }

    /// Brings a file down. Asked for twice, it comes once.
    pub fn fetch(&mut self, space: &str, file: &File) -> u64 {
        if let Some(it) = self.all.iter().find(|it| it.file.id == file.id) {
            return it.id;
        }
        self.numbers += 1;
        let new =
            Download { id: self.numbers, space: space.into(), file: file.clone(), done: 0, begun: false, written: 0, next: 0, lots: Vec::new() };
        self.all.push(new);
        self.out.extend([Do::Begin(self.numbers), Do::Changed]);
        self.numbers
    }

    /// The person stops one.
    pub fn cancel(&mut self, id: u64) {
        if self.end(id).is_some() {
            self.out.push(Do::Drop(id));
        }
    }

    /// This device has nothing more to do with a space.
    pub fn leave(&mut self, space: &str) {
        let ids: Vec<_> = self.all.iter().filter(|it| it.space == space).map(|it| it.id).collect();
        ids.into_iter().for_each(|id| self.cancel(id));
    }

    fn end(&mut self, id: u64) -> Option<Download> {
        let it = self.all.remove(self.all.iter().position(|it| it.id == id)?);
        self.out.extend(it.lots.iter().map(|it| Do::Forget(it.number)));
        self.out.push(Do::Changed);
        Some(it)
    }

    fn fail(&mut self, id: u64, why: Fault) {
        self.end(id);
        // What came before the fault stays, to go on from.
        if why == Fault::Different {
            self.out.push(Do::Drop(id));
        }
        self.out.push(Do::Failed(id, why));
    }

    pub fn wake(&self) -> Option<i64> {
        let rests = self.all.iter().flat_map(|it| &it.lots).filter_map(|it| if let At::Resting(until) = it.at { Some(until) } else { None });
        rests.chain(self.moving.wake()).min()
    }

    pub fn pass(&mut self, now: i64) {
        for i in 0..self.all.len() {
            self.go(i, now);
        }
        if self.moving.due(now) {
            self.out.push(Do::Moved);
        }
    }

    /// Writes the lot whose turn it is, and asks for as many more as may be on their way.
    fn go(&mut self, i: usize, now: i64) {
        let it = &mut self.all[i];
        if !it.begun {
            return;
        }
        let (id, written) = (it.id, it.written);
        let is_writing = it.lots.iter().any(|it| it.at == At::Writing);
        if let Some(lot) = it.lots.iter_mut().find(|it| !is_writing && it.at == At::Ready && it.first == written) {
            lot.at = At::Writing;
            self.out.push(Do::Write { number: lot.number, download: id });
        }
        let is_coming = |it: &Lot| matches!(it.at, At::Coming | At::Resting(_));
        while it.next < it.chunks() && it.lots.len() < self.ways * 2 && it.lots.iter().filter(|it| is_coming(it)).count() < self.ways {
            let count = LOT.min(it.chunks() - it.next);
            it.lots.push(Lot { number: 0, first: it.next, count, at: At::Resting(now), tries: 0, got: 0 });
            it.next += count;
        }
        for at in 0..it.lots.len() {
            let (lot, id) = (&it.lots[at], it.id);
            if matches!(lot.at, At::Resting(until) if until <= now) {
                let (first, (start, end)) = (lot.first, it.range(lot.first, lot.count));
                self.numbers += 1;
                (it.lots[at].number, it.lots[at].at) = (self.numbers, At::Coming);
                let request = Request::read(&it.file.id, start, Some(end));
                self.out.push(Do::Read { number: self.numbers, download: id, request, first });
            }
        }
    }

    /// Its file is open and has so many bytes in it from before; none where it can't be opened.
    pub fn begun(&mut self, id: u64, length: Option<i64>, now: i64) {
        let Some(i) = self.all.iter().position(|it| it.id == id && !it.begun) else { return };
        let Some(length) = length else { return self.fail(id, Fault::Disk) };
        let it = &mut self.all[i];
        // Whole chunks only, and always one at least that is still to come.
        let whole = (length.max(0) / it.file.chunk).min(it.chunks() - 1);
        (it.begun, it.written, it.next, it.done) = (true, whole, whole, whole * it.file.chunk);
        self.out.push(Do::Cut { download: id, length: whole * it.file.chunk });
        self.moving.asked = true;
        self.pass(now);
    }

    fn lot(&mut self, number: u64, at: At) -> Option<(usize, usize)> {
        let of = |it: &Download| it.lots.iter().position(|it| it.number == number && it.at == at);
        self.all.iter().enumerate().find_map(|(i, it)| Some((i, of(it)?)))
    }

    /// How many bytes of a lot are here.
    pub fn reading(&mut self, number: u64, got: i64, now: i64) {
        if let Some((i, at)) = self.lot(number, At::Coming) {
            let it = &mut self.all[i];
            let (start, end) = it.range(it.lots[at].first, it.lots[at].count);
            it.lots[at].got = got.clamp(0, end + 1 - start);
            let coming: i64 = it.lots.iter().map(|it| it.got).sum();
            // It never goes back, and is never full before all is done.
            let now = it.written * it.file.chunk + coming * it.file.chunk / (it.file.chunk + TAG);
            it.done = now.max(it.done).min(it.file.size - 1).max(0);
            self.moving.asked = true;
        }
        self.pass(now);
    }

    /// A lot is all here and opened, or why it is not. What was cut short is asked for again, twice.
    pub fn came(&mut self, number: u64, lot: Result<(), Fault>, now: i64) {
        if let Some((i, at)) = self.lot(number, At::Coming) {
            let id = self.all[i].id;
            let it = &mut self.all[i].lots[at];
            match lot {
                Ok(()) => it.at = At::Ready,
                Err(Fault::Relay(no)) if no.passes() && it.tries + 1 < TRIES => {
                    it.tries += 1;
                    it.got = 0;
                    it.at = At::Resting(now + (REST * i64::from(it.tries)).max(no.pause.unwrap_or_default().clamp(0, 60) * 1000));
                }
                Err(why) => self.fail(id, why),
            }
        }
        self.pass(now);
    }

    pub fn written(&mut self, number: u64, done: bool, now: i64) {
        if let Some((i, at)) = self.lot(number, At::Writing) {
            let it = &mut self.all[i];
            let (id, lot) = (it.id, it.lots.remove(at));
            it.written += lot.count;
            let is_whole = it.written == it.chunks();
            match () {
                () if !done => self.fail(id, Fault::Disk),
                () if is_whole && it.file.sha.is_empty() => self.out.push(Do::Place(id)),
                () if is_whole => self.out.push(Do::Hash(id)),
                () => {}
            }
        }
        self.pass(now);
    }

    /// The hash of all of it, in hex; none where it can't be read back.
    pub fn hashed(&mut self, id: u64, sha: Option<&str>) {
        match (self.get(id).map(|it| &*it.file.sha), sha) {
            (None, _) => {}
            (_, None) => self.fail(id, Fault::Disk),
            (Some(said), Some(sha)) if said != sha => self.fail(id, Fault::Different),
            _ => self.out.push(Do::Place(id)),
        }
    }

    pub fn placed(&mut self, id: u64, done: bool) {
        if !done {
            self.fail(id, Fault::Disk);
        } else if self.end(id).is_some() {
            self.out.push(Do::Here(id));
        }
    }
}

impl From<Why> for Fault {
    fn from(why: Why) -> Self {
        Self::Relay(why.into())
    }
}
