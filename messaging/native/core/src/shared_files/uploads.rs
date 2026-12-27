//! Files on their way up. A file is hashed, sealed a piece at a time and sent to the relay from where the relay says it got
//! to, and then put in its space's list; one for a chat is handed back to the message that carries it. A space's files go
//! one after another, and a chat's beside them, so that a photo never waits behind a film. What is going up is kept, and
//! picked up where it was after a restart.
//!
//! What is to be done stands in [`Uploads::todo`]. Whoever runs this reads and seals the files and holds each sealed piece
//! under its number until it is told to forget it.
use super::client::{Answer, Body, Info, Refusal, Request, Why, number};
use super::kinds::Kind;
use super::send::UploadRecord;
use super::{CHUNK, Pace, TAG, chunks, sealed_size};
use crate::crypto::random;
use crate::files::SealedFile;
use crate::files::is_hex;
use crate::json::{Json, Map};
use crate::spaces::file::{File, clean_folder, clean_name, mime_of};
use crate::spaces::put;
use crate::text::base64;

/// How many chunks go in one piece.
pub(super) const PIECE: i64 = 16;
/// How long a finished one stays on the list.
const DONE: i64 = 3_000;
/// The queue is kept once in so long at most, and how far a file has got is told as often.
const KEEP: i64 = 1_000;
const MOVE: i64 = 125;
/// How often a relay may say that it has another part of the file than it was sent, with nothing taken in between.
const CLASHES: u32 = 16;
/// The largest small picture that goes with a file, in bytes.
const PICTURE_MOST: usize = 18 * 1024;

/// Why a file doesn't go up.
#[derive(Clone, Debug, PartialEq)]
pub enum Stop {
    /// It isn't there any more, or can't be read.
    Missing,
    /// It changed on its way. The rest of it would be sealed as other words were before, and give its key away.
    Changed,
    /// The largest that the space takes, where that is known.
    TooBig(i64),
    /// The space has no room left for it.
    Full,
    Relay(Refusal),
    /// In the words that were kept with it.
    Said(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Queued,
    Going,
    /// It goes on by itself, then at the latest.
    Waiting {
        why: Why,
        until: i64,
    },
    /// It stays until the person tries it again, where that may help.
    Failed {
        why: Stop,
        again: bool,
    },
    Done {
        at: i64,
    },
}

/// What a file that is going is at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Still,
    Looking,
    Opening,
    /// Read once through before any of it goes.
    Hashing,
    /// Read again, to see that it is still what the relay has the beginning of.
    Checking,
    Asking(u64, Ask),
    /// Its key must be kept before anything sealed with it is sent.
    Keeping(u64),
    Sending,
    /// Only its small picture isn't here yet.
    Picture,
    Listing,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    State,
    Room,
    /// With the number of the piece that is sent.
    Piece(u64),
    Done,
}

/// What a file is sealed with.
#[derive(Clone, Debug, PartialEq)]
struct Seal {
    key: [u8; 32],
    prefix: [u8; 8],
    /// 0.16.6 saved a prepared upload before the relay named it.
    blob: Option<String>,
}

/// A piece that is being sealed or is ready to go.
#[derive(Clone, Debug)]
struct Piece {
    number: u64,
    first: i64,
    /// Its hash and its length.
    ready: Option<(String, i64)>,
    skip: i64,
}

pub struct Upload {
    pub id: u64,
    /// The space, as the queue has always kept it, with its seed under `s`.
    pub space: Json,
    /// For a message in a chat. It goes in no list, and is not kept: its message asks again.
    pub chat: bool,
    /// Where it lies; none for one that a page has.
    pub path: Option<String>,
    pub name: String,
    pub size: i64,
    pub mime: String,
    pub folder: Option<String>,
    /// Whether that is a copy the app made, which goes once it is up and which nobody else changes.
    pub owned: bool,
    pub state: State,
    pub step: Step,
    /// How many of its bytes are on the relay; and, while it is read through, how many of them are read.
    pub done: i64,
    pub read: i64,
    sha: Option<String>,
    seal: Option<Seal>,
    /// When it was last changed, as its hash was taken.
    modified: Option<i64>,
    picture: Option<Vec<u8>>,
    sides: (i64, i64),
    /// Whether its small picture is being made.
    drawing: bool,
    pub(super) tries: u32,
    clashes: u32,
    have: i64,
    /// The largest that the space takes.
    largest: i64,
    pieces: Vec<Piece>,
    /// What a newer version kept of it.
    other: Map,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// See how large the file is and when it was last changed, for [`Uploads::looked`].
    Look(u64),
    /// Open the space on the relay, for [`Uploads::opened`]; `again` where the relay says that it has none.
    Open {
        space: String,
        again: bool,
    },
    /// Read the file through for its hash, for [`Uploads::hashed`], saying how far now and then ([`Uploads::reading`]).
    Hash(u64),
    /// Make a small picture of it, for [`Uploads::drawn`].
    Draw(u64),
    /// Keep the queue, for [`Uploads::kept`].
    Keep {
        number: u64,
        queue: String,
    },
    Ask {
        number: u64,
        space: String,
        request: Request,
    },
    /// Seal chunks of [`Upload::sealed`], leaving out the first sealed bytes, for [`Uploads::sealed`].
    Seal {
        number: u64,
        upload: u64,
        first: i64,
        count: i64,
        skip: i64,
    },
    /// A piece that isn't needed any more.
    Forget(u64),
    /// Put it in the space's list, for [`Uploads::listed`].
    List {
        upload: u64,
        file: File,
    },
    /// It is up: this device's own file is kept as if it had come down, and whoever waits for it is told.
    Up {
        upload: u64,
        file: File,
    },
    /// Delete the copy the app made.
    LetGo(String),
    Changed,
    /// Only how far something has got.
    Moved,
}

pub struct Uploads {
    pub all: Vec<Upload>,
    pub(super) chunks: i64,
    numbers: u64,
    keeping: Pace,
    moving: Pace,
    out: Vec<Do>,
}

impl Upload {
    pub fn seed(&self) -> &str {
        self.space.get("s").and_then(Json::str).unwrap_or_default()
    }

    /// The file as it is sealed; none before it has a place on the relay.
    pub fn sealed(&self) -> Option<SealedFile<'_>> {
        let seal = self.seal.as_ref()?;
        Some(SealedFile { key: &seal.key, prefix: &seal.prefix, id: seal.blob.as_deref()?, size: self.size, chunk: CHUNK as u32 })
    }

    pub fn blob(&self) -> Option<&str> {
        self.seal.as_ref()?.blob.as_deref()
    }

    /// As it is in the space's list.
    fn file(&self) -> Option<File> {
        let seal = self.seal.clone()?;
        Some(File {
            id: seal.blob?,
            name: self.name.clone(),
            size: self.size,
            mime: self.mime.clone(),
            sha: self.sha.clone()?,
            key: seal.key,
            prefix: seal.prefix,
            chunk: CHUNK,
            folder: self.folder.clone(),
            thumb: self.picture.clone(),
            width: self.sides.0,
            height: self.sides.1,
        })
    }

    /// As the queue has it. Older versions read the same fields.
    pub(super) fn write(&self) -> Json {
        let mut out = Map::default();
        out.set("c", self.space.clone());
        out.set("p", self.path.as_deref().unwrap_or_default());
        out.set("n", &*self.name);
        out.set("z", self.size);
        out.set("m", &*self.mime);
        put(&mut out, "d", self.folder.as_deref());
        put(&mut out, "own", self.owned.then_some(1_i64));
        put(&mut out, "h", self.sha.as_deref());
        put(&mut out, "k", self.seal.as_ref().map(|it| base64::encode(&it.key)));
        put(&mut out, "x", self.seal.as_ref().map(|it| base64::encode(&it.prefix)));
        put(&mut out, "b", self.blob());
        put(&mut out, "mt", self.modified.filter(|_| self.sha.is_some()));
        put(&mut out, "th", self.picture.as_deref().map(base64::encode));
        put(&mut out, "w", (self.sides.0 > 0).then_some(self.sides.0));
        put(&mut out, "ht", (self.sides.1 > 0).then_some(self.sides.1));
        if let State::Failed { why, again } = &self.state {
            out.set("err", why.words());
            put(&mut out, "nr", (!again).then_some(1_i64));
        }
        out.0.extend(self.other.0.iter().cloned());
        out.into()
    }

    pub(super) fn record(self) -> UploadRecord {
        let (error, retryable) = match self.state {
            State::Failed { why, again } => (Some(why.words()), again),
            _ => (None, true),
        };
        let mut record = UploadRecord {
            channel: self.space.to_string(),
            path: self.path,
            name: self.name,
            size: self.size,
            mime: self.mime,
            folder: self.folder,
            owned: self.owned,
            sha: self.sha,
            key: None,
            prefix: None,
            blob: None,
            modified: self.modified,
            thumb: self.picture,
            width: self.sides.0,
            height: self.sides.1,
            error,
            retryable,
            other: (!self.other.0.is_empty()).then(|| Json::from(self.other).to_string()),
        };
        if let Some(seal) = self.seal {
            record.key = Some(seal.key.to_vec());
            record.prefix = Some(seal.prefix.to_vec());
            record.blob = seal.blob;
        }
        record
    }

    pub(super) fn restore(id: u64, record: UploadRecord) -> Option<Self> {
        let space = Json::read(&record.channel)?;
        let mut new = Self::new(id, space, record.path, &record.name, record.size);
        new.mime = record.mime;
        new.folder = record.folder.as_deref().and_then(clean_folder);
        new.owned = record.owned;
        new.sha = record.sha.filter(|it| is_hex(it, 64));
        if let (Some(key), Some(prefix)) = (record.key, record.prefix)
            && new.sha.is_some()
            && record.blob.as_deref().is_none_or(|blob| is_hex(blob, 32))
        {
            new.seal = Some(Seal { key: key.try_into().ok()?, prefix: prefix.try_into().ok()?, blob: record.blob });
        }
        new.modified = record.modified;
        new.picture = record.thumb;
        new.sides = (record.width, record.height);
        if let Some(why) = record.error {
            new.state = State::Failed { why: Stop::Said(why), again: record.retryable };
        }
        if let Some(Json::Map(other)) = record.other.as_deref().and_then(Json::read) {
            new.other = other;
        }
        Some(new)
    }

    pub(super) fn read(j: &Json, id: u64) -> Option<Self> {
        const OWN: [&str; 17] = ["c", "p", "n", "z", "m", "d", "own", "h", "k", "x", "b", "mt", "th", "w", "ht", "err", "nr"];
        let space = j.get("c").filter(|it| it.get("s").and_then(Json::str).is_some_and(|it| is_hex(it, 64)))?;
        let mut new = Self::new(id, space.clone(), j.get_text("p"), &j.get_text("n")?, j.get("z")?.whole()?);
        let said = |key| j.get(key).and_then(Json::str);
        new.mime = j.get_text("m")?;
        new.folder = j.get_text("d").and_then(|it| clean_folder(&it));
        new.owned = j.get("own").is_some_and(Json::is_one);
        new.sha = j.get_text("h").filter(|it| is_hex(it, 64));
        // Until a blob is assigned, keep the released record intact for a rollback.
        // A new allocation still gets its own fresh seal.
        let seal = || {
            let blob = match j.get("b") {
                None => None,
                Some(value) => Some(value.str().filter(|it| is_hex(it, 32))?.to_owned()),
            };
            Some(Seal { key: base64::exactly(said("k")?)?, prefix: base64::exactly(said("x")?)?, blob })
        };
        new.seal = seal().filter(|_| new.sha.is_some());
        new.modified = j.get("mt").and_then(Json::whole);
        new.picture = said("th").and_then(base64::decode);
        new.sides = (j.get("w").and_then(Json::whole).unwrap_or_default(), j.get("ht").and_then(Json::whole).unwrap_or_default());
        if let Some(words) = j.get_text("err") {
            new.state = State::Failed { why: Stop::Said(words), again: !j.get("nr").is_some_and(Json::is_one) };
        }
        new.other.0.extend(j.map()?.0.iter().filter(|it| !OWN.contains(&&*it.0)).cloned());
        Some(new)
    }

    fn new(id: u64, space: Json, path: Option<String>, name: &str, size: i64) -> Self {
        let name = clean_name(name);
        Self {
            id,
            space,
            chat: false,
            path,
            mime: mime_of(&name).into(),
            name,
            size,
            folder: None,
            owned: false,
            state: State::Queued,
            step: Step::Still,
            done: 0,
            read: 0,
            sha: None,
            seal: None,
            modified: None,
            picture: None,
            sides: (0, 0),
            drawing: false,
            tries: 0,
            clashes: 0,
            have: 0,
            largest: 0,
            pieces: Vec::new(),
            other: Map::default(),
        }
    }
}

impl Stop {
    /// As an older version shows it.
    pub fn words(&self) -> String {
        match self {
            Self::Missing => "The file isn't there any more.".into(),
            Self::Changed => "The file changed while it was going up. Add it again.".into(),
            Self::TooBig(most) if *most > 0 => format!("Too big: files can be up to {} each.", super::kinds::size(*most)),
            Self::TooBig(_) => "Too big for this space.".into(),
            Self::Full => "Not enough room left in this space.".into(),
            Self::Relay(Refusal { why: Why::Refused(words), .. }) | Self::Said(words) if !words.is_empty() => words.clone(),
            Self::Relay(Refusal { why: Why::RelayFull, .. }) => "The files server is full.".into(),
            Self::Relay(_) | Self::Said(_) => "It didn't go up. Try again.".into(),
        }
    }
}

/// What is to go up.
pub struct New<'a> {
    pub space: Json,
    pub path: Option<String>,
    pub name: &'a str,
    pub size: i64,
    pub folder: Option<&'a str>,
    pub owned: bool,
    pub chat: bool,
}

impl Uploads {
    /// What was going up when the app last closed.
    pub fn read(queue: &str) -> Self {
        let kept = Json::read(queue);
        let mut new = Self { all: Vec::new(), chunks: PIECE, numbers: 0, keeping: Pace::new(KEEP), moving: Pace::new(MOVE), out: Vec::new() };
        for j in kept.as_ref().and_then(Json::list).unwrap_or_default() {
            new.numbers += 1;
            new.all.extend(Upload::read(j, new.numbers));
        }
        new
    }

    pub fn todo(&mut self) -> Vec<Do> {
        std::mem::take(&mut self.out)
    }

    pub fn get(&self, id: u64) -> Option<&Upload> {
        self.all.iter().find(|it| it.id == id)
    }

    /// The names on the relay of those that are going up from here.
    pub fn going(&self) -> impl Iterator<Item = &str> {
        self.all.iter().filter_map(Upload::blob)
    }

    pub fn add(&mut self, new: New, now: i64) -> u64 {
        let id = self.number();
        let mut upload = Upload::new(id, new.space, new.path, new.name, new.size);
        upload.folder = new.folder.and_then(clean_folder);
        (upload.owned, upload.chat) = (new.owned, new.chat);
        self.all.push(upload);
        self.changed();
        self.pass(now);
        id
    }

    fn number(&mut self) -> u64 {
        self.numbers += 1;
        self.numbers
    }

    fn changed(&mut self) {
        self.keeping.asked = true;
        self.out.push(Do::Changed);
    }

    /// The person tries one again that failed, or won't wait for it.
    pub fn retry(&mut self, id: u64, now: i64) {
        if let Some(it) = self.all.iter_mut().find(|it| it.id == id && matches!(it.state, State::Failed { .. } | State::Waiting { .. })) {
            (it.state, it.tries) = (State::Queued, 0);
            self.changed();
        }
        self.pass(now);
    }

    /// The person stops one: what the relay has of it is let go.
    pub fn cancel(&mut self, id: u64, now: i64) {
        let Some(at) = self.all.iter().position(|it| it.id == id && !matches!(it.state, State::Done { .. })) else { return };
        let upload = self.all.remove(at);
        self.forget(&upload.pieces);
        if let Some(blob) = upload.blob() {
            self.ask(upload.seed(), Request::remove(blob, None));
        }
        if let Some(path) = upload.path.filter(|_| upload.owned) {
            self.out.push(Do::LetGo(path));
        }
        self.changed();
        self.pass(now);
    }

    /// This device has nothing more to do with a space, such as one of an account that was signed out of: what was going
    /// there stops, and nothing more is said of it to the relay.
    pub fn leave(&mut self, seed: &str, now: i64) {
        for upload in self.all.extract_if(.., |it| it.seed() == seed).collect::<Vec<_>>() {
            self.forget(&upload.pieces);
        }
        self.changed();
        self.keep(now);
    }

    /// The relay is there again: what waited for it goes on.
    pub fn back(&mut self, now: i64) {
        for it in &mut self.all {
            if matches!(&it.state, State::Waiting { why, .. } if *why != Why::Slow) {
                it.state = State::Queued;
            }
        }
        self.pass(now);
    }

    pub fn wake(&self) -> Option<i64> {
        let of = |it: &Upload| match it.state {
            State::Waiting { until, .. } => Some(until),
            State::Done { at } => Some(at + DONE),
            _ => None,
        };
        let rest = [self.keeping.wake(), self.moving.wake()];
        self.all.iter().filter_map(of).chain(rest.into_iter().flatten()).min()
    }

    /// Goes on with whatever is due.
    pub fn pass(&mut self, now: i64) {
        for it in &mut self.all {
            if matches!(it.state, State::Waiting { until, .. } if until <= now) {
                it.state = State::Queued;
            }
        }
        let before = self.all.len();
        self.all.retain(|it| !matches!(it.state, State::Done { at } if at + DONE <= now));
        if before != self.all.len() {
            self.out.push(Do::Changed);
        }
        for chat in [false, true] {
            let is_free = !self.all.iter().any(|it| it.chat == chat && it.state == State::Going);
            if let Some(it) = self.all.iter_mut().find(|it| is_free && it.chat == chat && it.state == State::Queued) {
                (it.state, it.step, it.clashes) = (State::Going, Step::Looking, 0);
                self.out.extend([Do::Look(it.id), Do::Changed]);
            }
        }
        if self.keeping.due(now) {
            self.keep(now);
        }
        if self.moving.due(now) {
            self.out.push(Do::Moved);
        }
    }

    /// Keeps the queue now, as when the app is put away.
    pub fn keep(&mut self, now: i64) -> u64 {
        let kept = self.all.iter().filter(|it| !it.chat && it.path.is_some() && !matches!(it.state, State::Done { .. }));
        let queue = Json::from(kept.map(Upload::write).collect::<Vec<_>>()).to_string();
        (self.keeping.asked, self.keeping.last) = (false, now);
        let number = self.number();
        self.out.push(Do::Keep { number, queue });
        number
    }

    fn ask(&mut self, space: &str, request: Request) -> u64 {
        let number = self.number();
        self.out.push(Do::Ask { number, space: space.into(), request });
        number
    }

    fn forget(&mut self, pieces: &[Piece]) {
        self.out.extend(pieces.iter().map(|it| Do::Forget(it.number)));
    }

    /// Does the next thing for the one with this id, while it is at `step`.
    fn at(&mut self, id: u64, step: impl Fn(Step) -> bool) -> Option<usize> {
        self.all.iter().position(|it| it.id == id && it.state == State::Going && step(it.step))
    }

    /// How large the file is, and when it was last changed; none where it isn't there.
    pub fn looked(&mut self, id: u64, found: Option<(i64, i64)>, now: i64) {
        if let Some(i) = self.at(id, |it| it == Step::Looking) {
            let it = &mut self.all[i];
            match found {
                None => self.stop(i, Stop::Missing, true),
                Some(found) if it.sha.is_some() && Some(found) != it.modified.map(|at| (it.size, at)) => {
                    let again = it.blob().is_none();
                    self.stop(i, Stop::Changed, again);
                }
                Some((size, modified)) => {
                    (it.size, it.modified, it.step) = (size, Some(modified), Step::Opening);
                    let space = it.seed().into();
                    self.out.push(Do::Open { space, again: false });
                }
            }
        }
        self.pass(now);
    }

    /// Whether the relay has the space open, and what it says of it.
    pub fn opened(&mut self, space: &str, info: Result<&Info, &Refusal>, now: i64) {
        while let Some(i) = self.all.iter().position(|it| it.state == State::Going && it.step == Step::Opening && it.seed() == space) {
            let it = &mut self.all[i];
            let sealed = sealed_size(it.size, CHUNK);
            it.largest = info.map_or(0, |it| it.largest);
            match info {
                Err(no) => self.refused(i, no.clone(), now),
                Ok(info) if info.largest > 0 && sealed > info.largest => self.stop(i, Stop::TooBig(info.largest), false),
                Ok(info) if it.blob().is_none() && info.quota > 0 && info.used.saturating_add(sealed) > info.quota => self.stop(i, Stop::Full, false),
                Ok(_) if it.sha.is_none() => {
                    (it.step, it.read) = (Step::Hashing, 0);
                    self.out.push(Do::Hash(it.id));
                }
                Ok(_) => self.find_room(i),
            }
        }
        self.pass(now);
    }

    /// How far it is read.
    pub fn reading(&mut self, id: u64, read: i64, now: i64) {
        if let Some(i) = self.at(id, |it| matches!(it, Step::Hashing | Step::Checking)) {
            self.all[i].read = read.clamp(0, self.all[i].size);
            self.moving.asked = true;
            self.pass(now);
        }
    }

    /// Its hash, in hex; none where it can't be read.
    pub fn hashed(&mut self, id: u64, sha: Option<String>, now: i64) {
        if let Some(i) = self.at(id, |it| matches!(it, Step::Hashing | Step::Checking)) {
            let it = &mut self.all[i];
            match sha {
                None => self.stop(i, Stop::Missing, true),
                Some(sha) if it.step == Step::Hashing => {
                    it.sha = Some(sha);
                    self.find_room(i);
                }
                sha if sha == it.sha => self.send(i),
                _ => self.stop(i, Stop::Changed, false),
            }
        }
        self.pass(now);
    }

    fn find_room(&mut self, i: usize) {
        let it = &mut self.all[i];
        if it.picture.is_none() && !it.drawing && matches!(Kind::of(&it.name, &it.mime), Kind::Image | Kind::Video) {
            it.drawing = true;
            self.out.push(Do::Draw(it.id));
        }
        match self.all[i].blob().map(Request::state) {
            Some(request) => self.ask_for(i, Ask::State, request),
            None => self.ask_for(i, Ask::Room, Request::room_for(sealed_size(self.all[i].size, CHUNK))),
        }
    }

    fn ask_for(&mut self, i: usize, what: Ask, request: Request) {
        let space = self.all[i].seed().to_owned();
        self.all[i].step = Step::Asking(self.ask(&space, request), what);
    }

    /// Its small picture, as a PNG or a JPEG, and the sides of what it is of; none where there is none.
    pub fn drawn(&mut self, id: u64, picture: Option<(Vec<u8>, i64, i64)>, now: i64) {
        let Some(it) = self.all.iter_mut().find(|it| it.id == id) else { return };
        it.drawing = false;
        if let Some((picture, width, height)) = picture.filter(|it| it.0.len() <= PICTURE_MOST) {
            (it.picture, it.sides, self.keeping.asked) = (Some(picture), (width, height), true);
        }
        if let Some(i) = self.at(id, |it| it == Step::Picture) {
            self.list(i, now);
        }
        self.pass(now);
    }

    /// Without its saved key the upload must stop. A later retry starts a new blob.
    pub(super) fn not_kept(&mut self, number: u64, now: i64) {
        while let Some(i) = self.at_keep(number) {
            self.all[i].seal = None;
            self.all[i].have = 0;
            self.stop(i, Stop::Relay(Why::Unreached.into()), true);
        }
        self.pass(now);
    }

    fn at_keep(&self, number: u64) -> Option<usize> {
        self.all.iter().position(|it| matches!(it.step, Step::Keeping(waits) if waits <= number))
    }

    pub fn kept(&mut self, number: u64, now: i64) {
        while let Some(i) = self.at_keep(number) {
            self.send(i);
        }
        self.pass(now);
    }

    /// Sends on from where the relay has got to, and has the piece after that sealed meanwhile.
    fn send(&mut self, i: usize) {
        let it = &mut self.all[i];
        let (step, total, all) = (CHUNK + TAG, chunks(it.size, CHUNK), sealed_size(it.size, CHUNK));
        it.done = (i128::from(it.have) * i128::from(it.size) / i128::from(all)) as i64;
        if it.have >= all {
            let pieces = std::mem::take(&mut it.pieces);
            let request = Request::done(it.blob().unwrap_or_default());
            self.forget(&pieces);
            return self.ask_for(i, Ask::Done, request);
        }
        it.step = Step::Sending;
        // Where the relay has a part of a chunk, only the rest of that goes. Sealed again it is the same.
        let (first, skip) = (it.have / step, it.have % step);
        let next = first + self.chunks;
        let of_no_use: Vec<_> = it.pieces.extract_if(.., |it| (it.first, it.skip) != (first, skip) && (it.first, it.skip) != (next, 0)).collect();
        let (id, has) = (it.id, |pieces: &[Piece], first| pieces.iter().any(|it| it.first == first));
        for (first, skip) in [(first, skip), (next, 0)] {
            if first < total && !has(&self.all[i].pieces, first) {
                let number = self.number();
                self.all[i].pieces.push(Piece { number, first, skip, ready: None });
                self.out.push(Do::Seal { number, upload: id, first, count: self.chunks.min(total - first), skip });
            }
        }
        self.forget(&of_no_use);
        let it = &self.all[i];
        let ready = it.pieces.iter().find(|it| it.first == first).and_then(|it| Some((it.number, it.ready.clone()?)));
        if let Some((number, (sha, length))) = ready {
            let request = Request::piece(it.blob().unwrap_or_default(), it.have, Body::Piece { number, sha, length });
            self.ask_for(i, Ask::Piece(number), request);
        }
    }

    /// A sealed piece's hash and length; none where the file couldn't be read, or has become shorter.
    pub fn sealed(&mut self, number: u64, piece: Option<(String, i64)>, now: i64) {
        let found = self.all.iter().position(|it| it.pieces.iter().any(|it| it.number == number));
        match (found, piece) {
            (Some(i), Some(ready)) => {
                self.all[i].pieces.iter_mut().filter(|it| it.number == number).for_each(|it| it.ready = Some(ready.clone()));
                if self.all[i].step == Step::Sending {
                    self.send(i);
                }
            }
            (Some(i), None) => self.stop(i, Stop::Changed, false),
            (None, _) => self.out.push(Do::Forget(number)),
        }
        self.pass(now);
    }

    /// What the relay answered.
    pub fn answered(&mut self, number: u64, answer: &Answer, now: i64) {
        let found = self.all.iter().enumerate().find_map(|(i, it)| match it.step {
            Step::Asking(of, what) if of == number && it.state == State::Going => Some((i, what)),
            _ => None,
        });
        if let Some((i, what)) = found
            && let Err(no) = self.take(i, what, answer.read(), now)
        {
            self.refused(i, no, now);
        }
        self.pass(now);
    }

    fn take(&mut self, i: usize, what: Ask, said: Result<Json, Refusal>, now: i64) -> Result<(), Refusal> {
        let it = &mut self.all[i];
        let all = sealed_size(it.size, CHUNK);
        match what {
            // A day unfinished, and the relay let it go: it is begun again.
            Ask::State if matches!(&said, Err(no) if no.why == Why::NoFile) => {
                it.seal = None;
                self.find_room(i);
            }
            Ask::State => {
                let said = said?;
                let is_whole = said.get("done").and_then(Json::bool) == Some(true);
                it.have = if is_whole { all } else { number(&said, "have")?.min(all) };
                self.send_on(i);
            }
            Ask::Room => {
                let said = said?;
                let blob = said.get_text("id").filter(|it| is_hex(it, 32)).ok_or(Why::Strange)?;
                // What is sealed is bound to this name, so it has a key of its own.
                (it.seal, it.have) = (Some(Seal { key: random(), prefix: random(), blob: Some(blob) }), 0);
                let is_kept = !it.chat && it.path.is_some();
                self.out.push(Do::Changed);
                if is_kept {
                    self.all[i].step = Step::Keeping(self.keep(now));
                } else {
                    self.send(i);
                }
            }
            Ask::Piece(piece) => {
                let before = it.have;
                let have = match &said {
                    Ok(said) => number(said, "have")?,
                    Err(Refusal { why: Why::Moved, have: Some(have), .. }) if it.clashes < CLASHES => *have,
                    Err(no) => return Err(no.clone()),
                };
                if !(0..=all).contains(&have) || (said.is_ok() && have <= before) {
                    return Err(Why::Strange.into());
                }
                it.clashes = if said.is_ok() { 0 } else { it.clashes + 1 };
                it.have = have;
                self.out.extend(it.pieces.extract_if(.., |it| it.number == piece).map(|it| Do::Forget(it.number)));
                // Told to go back, it seals again what it sealed before, so that must still be what it was.
                if have < before {
                    self.send_on(i)
                } else {
                    self.send(i)
                }
                self.moving.asked = true;
            }
            Ask::Done => {
                said?;
                it.done = it.size;
                if it.drawing { it.step = Step::Picture } else { self.list(i, now) }
            }
        }
        Ok(())
    }

    /// Goes on from the middle of a file. The chunks still to go are sealed with the key and under the numbers they were
    /// before, so it must still be the same file: one that was changed in place may look the same, and only its hash tells.
    fn send_on(&mut self, i: usize) {
        let it = &mut self.all[i];
        if it.owned || it.have >= sealed_size(it.size, CHUNK) {
            return self.send(i);
        }
        (it.step, it.read) = (Step::Checking, 0);
        self.out.extend([Do::Hash(it.id), Do::Changed]);
    }

    /// All of it is on the relay.
    fn list(&mut self, i: usize, now: i64) {
        let it = &mut self.all[i];
        let Some(file) = it.file() else { return };
        if it.chat {
            return self.up(i, file, now);
        }
        it.step = Step::Listing;
        self.out.push(Do::List { upload: it.id, file });
    }

    /// Whether its entry is in the list.
    pub fn listed(&mut self, id: u64, done: Result<(), Refusal>, now: i64) {
        if let Some(i) = self.at(id, |it| it == Step::Listing) {
            match (done, self.all[i].file()) {
                (Ok(()), Some(file)) => self.up(i, file, now),
                (done, _) => self.refused(i, done.err().unwrap_or(Why::Strange.into()), now),
            }
        }
        self.pass(now);
    }

    fn up(&mut self, i: usize, file: File, now: i64) {
        let it = &mut self.all[i];
        (it.state, it.step, it.done) = (State::Done { at: now }, Step::Still, it.size);
        self.out.push(Do::Up { upload: it.id, file });
        self.changed();
    }

    /// What the relay wouldn't do. What may go better by itself is tried again, a little later each time.
    fn refused(&mut self, i: usize, no: Refusal, now: i64) {
        let gone = no.why == Why::NoRoom;
        if gone {
            let space = self.all[i].seed().into();
            self.out.push(Do::Open { space, again: true });
        }
        match no.why {
            Why::TooBig => self.stop(i, Stop::TooBig(self.all[i].largest), false),
            Why::SpaceFull => self.stop(i, Stop::Full, false),
            // The relay let what it had of it go: the next try begins it again.
            _ if gone || no.passes() || no.why == Why::NoFile => {
                let it = &mut self.all[i];
                let wait = (5 << it.tries.min(4)).min(60).max(no.pause.unwrap_or_default().min(300)) * 1000;
                it.tries += 1;
                self.halt(i, State::Waiting { why: no.why, until: now + wait });
            }
            _ => self.stop(i, Stop::Relay(no), true),
        }
    }

    fn stop(&mut self, i: usize, why: Stop, again: bool) {
        self.halt(i, State::Failed { why, again });
    }

    fn halt(&mut self, i: usize, state: State) {
        let it = &mut self.all[i];
        (it.state, it.step) = (state, Step::Still);
        let pieces = std::mem::take(&mut it.pieces);
        self.forget(&pieces);
        self.changed();
    }
}
