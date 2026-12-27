//! The list of a space's files. The relay keeps a log to which each device adds what it did, sealed and signed, and every
//! device reads the same log under the same rosters and comes to the same list. What an entry may not do is passed over
//! everywhere alike.
use super::kinds::Kind;
use super::lower;
use crate::crypto::{name_of, sha256, verify};
use crate::files::hex;
use crate::files::is_hex;
use crate::json;
use crate::json::{Json, Map};
use crate::spaces::file::{File, clean_folder, clean_name};
use crate::spaces::roster::{Perm, Roster};
use crate::spaces::{put, unhex};
use crate::text::{base64, units};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Not;
use std::sync::{Arc, OnceLock};

/// How deep folders go.
pub const DEEPEST: usize = 8;
/// The largest roster that is put in a log, in bytes of its JSON: the relay takes no larger entry.
const ROSTER_MOST: usize = 24 * 1024;

/// A file in the list, as whoever added it described it.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub file: File,
    /// Who added it, by their key's name, and what they called themselves.
    pub by: String,
    pub by_name: String,
    pub at: i64,
    /// Whether that is known from their own signature, and not by the relay's word alone.
    pub verified: bool,
}

impl Listed {
    /// None where anything in it can't hold.
    pub(super) fn read(j: &Json, by: &str, at: i64, verified: bool) -> Option<Self> {
        let file = File::read(j)?;
        let at = j.get("at").and_then(Json::whole).unwrap_or(at);
        Some(Self { file, by: by.into(), by_name: j.get_text("u").unwrap_or_default(), at, verified })
    }

    pub fn write(&self) -> Json {
        let mut out = self.file.write();
        if let Json::Map(out) = &mut out {
            out.set("u", &*self.by_name);
            out.set("at", self.at);
        }
        out
    }

    pub fn kind(&self) -> Kind {
        Kind::of(&self.file.name, &self.file.mime)
    }

    fn in_folder(&self, path: &str) -> bool {
        self.file.folder.as_deref().is_some_and(|it| is_in(it, path))
    }
}

/// The names in a folder's path, from the top down; none for the top.
pub fn names(path: Option<&str>) -> impl Iterator<Item = &str> {
    path.into_iter().flat_map(|it| it.split('/')).filter(|it| !it.is_empty())
}

/// The folder a folder is in; none for one at the top.
pub fn parent(path: &str) -> Option<&str> {
    path.rsplit_once('/').map(|(it, _)| it)
}

pub fn own_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Whether `folder` is `path` or anywhere inside it.
pub fn is_in(folder: &str, path: &str) -> bool {
    folder.strip_prefix(path).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The folder `name`, which may be a path itself, in another; cleaned.
pub(super) fn join(parent: Option<&str>, name: &str) -> Option<String> {
    clean_folder(&parent.map_or_else(|| name.into(), |it| format!("{it}/{name}")))
}

/// What an entry does.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Add(Arc<Listed>),
    Rename {
        id: String,
        name: String,
    },
    /// Into a folder, or to the top.
    Move {
        id: String,
        folder: Option<String>,
    },
    Delete(String),
    Folder(String),
    /// Lets a folder with no file in it go, and the empty ones inside it.
    Unfolder(String),
    /// A folder with all it holds, renamed or moved in one entry; with no place to go, what it holds goes up into the one it
    /// is in.
    MoveFolder {
        from: String,
        to: Option<String>,
    },
}

impl Op {
    pub fn write(&self) -> Json {
        let or_null = |it: &Option<String>| it.as_deref().map_or(Json::Null, Into::into);
        match self {
            Self::Add(file) => json!({"t": "add", "f": file.write()}),
            Self::Rename { id, name } => json!({"t": "ren", "id": &**id, "n": &**name}),
            Self::Move { id, folder } => json!({"t": "mv", "id": &**id, "d": or_null(folder)}),
            Self::Delete(id) => json!({"t": "del", "id": &**id}),
            Self::Folder(path) => json!({"t": "dir", "d": &**path}),
            Self::Unfolder(path) => json!({"t": "rmdir", "d": &**path}),
            Self::MoveFolder { from, to } => json!({"t": "mvdir", "d": &**from, "to": or_null(to)}),
        }
    }

    /// What `by` wrote, with its names cleaned. None for what does nothing here, such as a kind from a later version.
    pub(super) fn read(j: &Json, by: &str, at: i64, verified: bool) -> Option<Self> {
        let folder = |key| j.get_text(key).and_then(|it| clean_folder(&it));
        let id = || j.get_text("id");
        Some(match j.get("t")?.str()? {
            "add" => Self::Add(Listed::read(j.get("f")?, by, at, verified)?.into()),
            "ren" => Self::Rename { id: id()?, name: clean_name(&j.get_text("n")?) },
            "mv" => Self::Move { id: id()?, folder: folder("d") },
            "del" => Self::Delete(id()?),
            "dir" => Self::Folder(folder("d")?),
            "rmdir" => Self::Unfolder(folder("d")?),
            "mvdir" => {
                let to = folder("to");
                // A place whose name comes to nothing is none.
                if to.is_none() && j.get("to").is_some_and(|it| !it.is_null()) {
                    return None;
                }
                Self::MoveFolder { from: folder("d")?, to }
            }
            _ => return None,
        })
    }
}

/// The entry that puts a roster in the log; none for one too large to go in.
pub fn roster_entry(roster: &Roster) -> Option<Json> {
    let roster = Json::from(roster.write());
    (roster.to_string().len() <= ROSTER_MOST).then(|| json!({"t": "roster", "r": roster}))
}

/// `op` with where it is to stand, as it is signed: in the log of `room`, right after entry `after`, whose sealed bytes go
/// by `hash` (empty where that isn't known), under the roster with this revision. The words are what `key` signs.
pub fn to_sign(op: Json, room: &str, after: i64, hash: &str, revision: i64, key: &[u8]) -> (Json, Vec<u8>) {
    let mut op = op;
    if let Json::Map(op) = &mut op {
        op.set("g", json!({"sp": room, "pr": after, "rv": revision, "k": hex(key), "ph": hash}));
    }
    let words = words(&op);
    (op, words)
}

pub fn signed(mut op: Json, signature: &[u8]) -> Json {
    if let Json::Map(op) = &mut op {
        op.set("gs", base64::encode(signature));
    }
    op
}

/// With every map's keys in order, so that it is one text however it was read back.
fn words(op: &Json) -> Vec<u8> {
    format!("ghost-files op v2|{}", op.sorted()).into_bytes()
}

/// What names a sealed entry for the one after it.
pub fn sealed_name(sealed: &[u8]) -> String {
    hex(&sha256(sealed)[..16])
}

/// How far an entry is believed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trust {
    /// By an old version: who wrote it is the relay's word.
    Unsigned,
    /// Its author signed it for this very place.
    Signed,
    /// Signed, but later in the log than its author put it: believed as an unsigned one is.
    Moved,
    /// It says it is signed and is not, or for another space, by someone else, or for a later place.
    Bad,
    /// Kept by a version that did not check.
    Unchecked,
}

const LETTERS: [(Trust, &str); 5] = [(Trust::Unsigned, "u"), (Trust::Signed, "s"), (Trust::Moved, "m"), (Trust::Bad, "x"), (Trust::Unchecked, "?")];

pub(super) fn trust_of(code: Option<&str>) -> Trust {
    LETTERS.iter().find(|(_, letter)| code == Some(letter)).map_or(Trust::Unchecked, |it| it.0)
}

pub(super) fn trust_letter(index: u32) -> &'static str {
    LETTERS.get(index as usize).map_or("?", |it| it.1)
}

/// How far `op` is believed as entry `seq` of `room`, which the relay says `by` wrote; and the revision of the roster its
/// author says they held.
pub fn check(op: &Json, room: &str, seq: i64, by: &str) -> (Trust, Option<i64>) {
    if [op.get("g"), op.get("gs")].iter().all(|it| it.is_none_or(Json::is_null)) {
        return (Trust::Unsigned, None);
    }
    signed_place(op, room, by).map_or((Trust::Bad, None), |(after, revision)| {
        let trust = match seq.cmp(&after.saturating_add(1)) {
            std::cmp::Ordering::Equal => Trust::Signed,
            std::cmp::Ordering::Greater => Trust::Moved,
            std::cmp::Ordering::Less => Trust::Bad,
        };
        (trust, Some(revision))
    })
}

/// The entry an author wrote after and their roster's revision, where they truly signed it for `room`.
fn signed_place(op: &Json, room: &str, by: &str) -> Option<(i64, i64)> {
    let place = op.get("g")?;
    let number = |key| place.get(key)?.int().filter(|it| *it >= 0);
    let key = place.get("k")?.str().filter(|it| is_hex(it, 66) && (it.starts_with("02") || it.starts_with("03")))?;
    let hash = place.get("ph").filter(|it| !it.is_null()).map_or(Some(""), Json::str)?;
    let (after, revision, key) = (number("pr")?, number("rv")?, unhex(key)?);
    let signature = op.get("gs")?.str()?;
    let bytes = base64::exactly::<64>(signature)?;
    // One way of writing it alone: another would look like another entry to whoever watches for one played again.
    let fits = place.get("sp")?.str()? == room
        && (hash.is_empty() || is_hex(hash, 32))
        && name_of(&key).as_deref() == Some(by)
        && base64::encode(&bytes) == signature;
    let mut unsigned = op.clone();
    if let Json::Map(unsigned) = &mut unsigned {
        unsigned.remove("gs");
    }
    (fits && verify(&key, &words(&unsigned), &bytes)).then_some((after, revision))
}

/// What a signed entry says of its place, and what its signature is known by: the key and its first half, which no two have
/// alike however it is written.
#[derive(Clone, Debug)]
struct Seal {
    after: i64,
    hash: String,
    signature: String,
}

/// One entry of a log.
#[derive(Clone, Debug)]
pub struct Entry {
    pub seq: i64,
    /// Who wrote it, by the relay's word. For one that is signed, by their own.
    pub by: String,
    pub at: i64,
    /// What it says, as it was opened; none where it didn't open.
    pub body: Option<Json>,
    pub trust: Trust,
    /// The revision of the roster its author says they held, and of the newest that the relay had believed by then.
    pub revision: Option<i64>,
    pub relay_revision: Option<i64>,
    /// What the next one names it by.
    pub hash: Option<String>,
    /// Whether the relay that took it puts an entry only where its author says: one out of its place was then moved by the
    /// relay, and not by two who wrote at once.
    pub exact: bool,
    op: Option<Op>,
    seal: Option<Seal>,
    /// The roster in it, where its signatures hold: found out once.
    roster: OnceLock<Option<Arc<Roster>>>,
}

impl Entry {
    /// One of the relay's lines, with what it opened as, checked.
    pub fn of(line: &Json, sealed: &[u8], body: Option<Json>, room: &str) -> Option<Self> {
        let (seq, by) = (line.get("s")?.whole()?, line.get("by").map(crate::spaces::said).unwrap_or_default());
        let (trust, revision) = body.as_ref().map_or((Trust::Unsigned, None), |it| check(it, room, seq, &by));
        let new = Self {
            seq,
            at: line.get("at").and_then(Json::whole).unwrap_or_default(),
            relay_revision: line.get("rv").and_then(Json::whole),
            hash: Some(sealed_name(sealed)),
            exact: line.get("c").is_some_and(Json::is_one),
            by,
            body,
            trust,
            revision,
            op: None,
            seal: None,
            roster: OnceLock::new(),
        };
        Some(new.understood())
    }

    /// One kept on this device, with how far it was believed as it came.
    pub fn read(kept: &Json, room: &str) -> Option<Self> {
        Self::from_json(kept, Some(room))
    }

    /// Replaying a list already in memory leaves its trust decisions alone.
    pub(super) fn from_json(kept: &Json, room: Option<&str>) -> Option<Self> {
        let mut entry = Self::stored(kept)?;
        if let Some(room) = room.filter(|_| entry.trust == Trust::Unchecked) {
            (entry.trust, entry.revision) = entry.body.as_ref().map_or((Trust::Unsigned, None), |it| check(it, room, entry.seq, &entry.by));
        }
        Some(entry.understood())
    }

    /// Read only the kept envelope. The UI does not need to open thumbnails or verify signatures.
    pub(super) fn stored(kept: &Json) -> Option<Self> {
        let body = kept.get("op").filter(|it| it.map().is_some()).cloned();
        let (seq, by) = (kept.get("s")?.int()?, kept.get_text("by")?);
        let has = |key| body.as_ref().is_some_and(|it| it.get(key).is_some());
        let trust = match kept.get("tr").filter(|it| !it.is_null()) {
            Some(it) => trust_of(it.str()),
            None if has("gs") || has("g") => Trust::Unchecked,
            None => Trust::Unsigned,
        };
        let number = |key| kept.get(key).and_then(Json::whole);
        Some(Self {
            seq,
            at: number("at").unwrap_or_default(),
            trust,
            revision: number("rv"),
            relay_revision: number("rr"),
            hash: kept.get_text("sh"),
            exact: kept.get("c").is_some_and(Json::is_one),
            by,
            body,
            op: None,
            seal: None,
            roster: OnceLock::new(),
        })
    }

    pub(super) fn from_row(row: &super::model::FileLogEntry) -> Option<Self> {
        let body = match &row.op {
            None => None,
            Some(text) => Some(Json::read(text)?),
        };
        Some(Self {
            seq: row.seq,
            by: row.by.clone(),
            at: row.at,
            body,
            trust: LETTERS.get(row.trust as usize)?.0,
            revision: row.revision,
            relay_revision: row.relay_revision,
            hash: row.hash.clone(),
            exact: row.exact,
            op: None,
            seal: None,
            roster: OnceLock::new(),
        })
    }

    pub(super) fn replay_row(row: &super::model::FileLogEntry) -> Option<Self> {
        Some(Self::from_row(row)?.understood())
    }

    pub fn write(&self) -> Json {
        let letter = trust_letter(self.trust as u32);
        let mut out = Map::default();
        out.set("s", self.seq);
        out.set("by", &*self.by);
        out.set("at", self.at);
        out.set("op", self.body.clone().unwrap_or(Json::Null));
        out.set("tr", letter);
        put(&mut out, "rv", self.revision);
        put(&mut out, "rr", self.relay_revision);
        put(&mut out, "sh", self.hash.as_deref());
        put(&mut out, "c", self.exact.then_some(1_i64));
        out.into()
    }

    /// With what it says read, once for all the times the list is made.
    fn understood(mut self) -> Self {
        let Some(body) = &self.body else { return self };
        let signed = matches!(self.trust, Trust::Signed | Trust::Moved);
        self.op = Op::read(body, &self.by, self.at, self.trust == Trust::Signed);
        self.seal = signed.then(|| body.get("g")).flatten().and_then(|place| {
            let signature = base64::decode(body.get("gs")?.str()?)?;
            Some(Seal {
                after: place.get("pr")?.int()?,
                hash: place.get_text("ph").unwrap_or_default(),
                signature: format!("{}:{}", place.get_text("k")?, hex(signature.get(..32)?)),
            })
        });
        self
    }

    /// The roster in it, where it is one of `owner`'s and newer than `floor`.
    fn roster(&self, owner: &str, floor: i64) -> Option<&Arc<Roster>> {
        let body = self.body.as_ref().filter(|it| it.get("t").and_then(Json::str) == Some("roster"))?;
        let said = body.get("r").filter(|it| it.get("v").and_then(Json::int).is_some_and(|it| it > floor))?;
        self.roster.get_or_init(|| Roster::read(said).filter(|it| is_trusted(it, owner)).map(Arc::new)).as_ref()
    }
}

/// Only a signature written the one way the app writes it: written in many ways, each would be a roster to check again.
pub fn is_trusted(roster: &Roster, owner: &str) -> bool {
    roster.signature.as_deref().is_some_and(|it| is_hex(it, 128)) && !owner.is_empty() && roster.trusted(owner)
}

/// Whether a signed roster may follow `last`, the newest believed from the log, where this device holds `held`.
///
/// An admin whom the owner put down can still sign one that checks out, naming themselves again. So the owner's word stands
/// at any revision, and an admin's only where the roster before it, one revision back at most, has them as one. For a
/// revision that this device has or is past, it goes by its own.
pub(super) fn follows(roster: &Roster, last: Option<&Roster>, held: Option<&Roster>) -> bool {
    let Some(by) = &roster.by else { return false };
    if roster.is_owner(by) {
        return true;
    }
    match held.filter(|it| roster.version <= it.version) {
        Some(held) if roster.version == held.version => roster.signature == held.signature || roster.words_to_sign() == held.words_to_sign(),
        Some(held) => held.can_manage(by),
        None => [last, held].into_iter().flatten().any(|it| roster.version <= it.version.saturating_add(1) && it.can_manage(by)),
    }
}

/// Who may do what to a space's files.
#[derive(Clone, Debug)]
pub enum Rules {
    /// Before a space has a roster, and in an account's own files: everyone may add and change their own, and the owner, by
    /// their key's name, everything.
    Own(Option<String>),
    Roster(Arc<Roster>),
}

impl Rules {
    /// Whether `by` may add files, and make and remove folders.
    pub fn may_add(&self, by: &str) -> bool {
        match self {
            Self::Own(_) => true,
            Self::Roster(it) if it.owner.is_empty() => !it.banned.contains(by),
            Self::Roster(it) => it.can(by, Perm::UploadFiles),
        }
    }

    /// Whether `by` may rename, move and remove a file that `adder` added.
    pub fn may_change(&self, by: &str, adder: &str) -> bool {
        match self {
            Self::Own(owner) => by == adder || owner.as_deref() == Some(by),
            Self::Roster(it) if it.banned.contains(by) => false,
            Self::Roster(it) => by == adder || it.is_owner(by) || (!it.owner.is_empty() && it.can(by, Perm::ManageFiles) && it.outranks(by, adder)),
        }
    }

    /// The roster they are, where it is signed and to be believed in a space of `owner`'s.
    pub fn held(&self, owner: &str) -> Option<&Arc<Roster>> {
        if let Self::Roster(it) = self { Some(it).filter(|it| is_trusted(it, owner)) } else { None }
    }
}

/// A space's files and folders.
#[derive(Clone, Debug, Default)]
pub struct List {
    /// In the order they were added.
    files: BTreeMap<usize, Arc<Listed>>,
    /// The place of every file that was ever added. One that was removed can't be put there again, by anyone.
    places: HashMap<String, usize>,
    /// Those that were made, those that files are in, and all that they are in.
    pub folders: BTreeSet<String>,
    /// The revision of the newest roster in the log, 0 for none.
    pub revision: i64,
    /// How many files and folders there are anywhere inside each folder.
    counts: HashMap<String, (usize, usize)>,
}

/// The same checks for a whole log and for a first reading taken a piece at a time.
/// The first signature of each author is found across the entire log before applying any entry.
pub(super) struct Replay {
    by_revision: BTreeMap<i64, Rules>,
    last: Option<Arc<Roster>>,
    read_to: HashMap<String, i64>,
    hashes: HashMap<i64, String>,
    signatures: HashSet<String>,
    list: List,
}

impl Replay {
    pub(super) fn new(log: &[Entry], owner: &str, today: &Rules) -> Self {
        let version = today.held(owner).map_or(0, |it| it.version);
        let mut read_to = HashMap::<String, i64>::new();
        for (entry, seal) in log.iter().filter_map(|it| Some((it, it.seal.as_ref()?))) {
            let first = read_to.entry(entry.by.clone()).or_insert(seal.after);
            *first = seal.after.min(*first);
        }
        Self {
            by_revision: BTreeMap::from([(version, today.clone())]),
            last: None,
            read_to,
            hashes: HashMap::new(),
            signatures: HashSet::new(),
            list: List::default(),
        }
    }

    pub(super) fn add(&mut self, log: &[Entry], owner: &str, today: &Rules, strict_after: Option<i64>, from: usize) {
        let held = today.held(owner);
        let Self { by_revision, last, read_to, hashes, signatures, list } = self;
        for (place, entry) in (from..).zip(log) {
            hashes.extend(entry.hash.as_ref().map(|it| (entry.seq, it.clone())));
            let moved = entry.trust == Trust::Moved && (entry.exact || strict_after.is_some_and(|it| entry.seq > it));
            let judges = match (entry.trust, &entry.seal) {
                (Trust::Bad, _) => continue,
                (Trust::Unsigned | Trust::Unchecked, _) if read_to.get(&*entry.by).is_some_and(|it| entry.seq > *it) => continue,
                (Trust::Unsigned | Trust::Unchecked, _) => [today.clone(), today.clone()],
                (_, None) => continue,
                (_, Some(seal)) => {
                    let forked = !seal.hash.is_empty() && hashes.get(&seal.after).is_some_and(|it| *it != seal.hash);
                    // The second time one is seen it is played again.
                    if moved || forked || !signatures.insert(seal.signature.clone()) {
                        continue;
                    }
                    let shown = list.revision.max(entry.relay_revision.unwrap_or_default());
                    let then = by_revision.get(&shown).unwrap_or(today).clone();
                    match entry.trust {
                        Trust::Moved => [today.clone(), today.clone()],
                        _ if entry.revision.unwrap_or_default() > shown => [then, today.clone()],
                        _ => [then.clone(), then],
                    }
                }
            };
            if let Some(op) = &entry.op {
                list.apply(place, op, &entry.by, &judges);
            } else if let Some(roster) = entry.roster(owner, list.revision).filter(|it| follows(it, last.as_deref(), held.map(|it| &**it))) {
                list.revision = roster.version;
                // The first one believed at a revision stands: this device's own, where it holds that one.
                by_revision.entry(roster.version).or_insert_with(|| Rules::Roster(roster.clone()));
                *last = Some(roster.clone());
            }
        }
    }

    pub(super) fn finish(mut self) -> List {
        self.list.count();
        self.list
    }
}

impl List {
    /// Reads a log in its order, in a space of `owner`'s, where `today` is who may do what now. From `strict_after` on the
    /// relay puts each entry where its author says.
    ///
    /// A signed entry is judged by the newest roster shown before it: the last one in the log, or the one the relay had by
    /// then. So what someone could do then stands, and one who was put down can't go on under the roster from before. Which
    /// revision an author held is only their claim: one that nobody had shown yet lets them do what both the newest shown and
    /// today's allow. An unsigned one is judged by today's.
    pub fn read(log: &[Entry], owner: &str, today: &Rules, strict_after: Option<i64>) -> Self {
        let mut replay = Replay::new(log, owner, today);
        replay.add(log, owner, today, strict_after, 0);
        replay.finish()
    }

    /// Does what `by` asks, where all of `judges` let them.
    fn apply(&mut self, place: usize, op: &Op, by: &str, judges: &[Rules; 2]) {
        let may_add = || judges.iter().all(|it| it.may_add(by));
        let may_change = |file: &Listed| judges.iter().all(|it| it.may_change(by, &file.by));
        match op {
            Op::Add(file) => {
                if !self.places.contains_key(&file.file.id) {
                    self.places.insert(file.file.id.clone(), place);
                    if may_add() {
                        self.keep(file.file.folder.as_deref());
                        self.files.insert(place, file.clone());
                    }
                }
            }
            Op::Rename { id, name } => {
                if let Some(file) = self.changing(id).filter(|it| may_change(it)) {
                    Arc::make_mut(file).file.name.clone_from(name);
                }
            }
            Op::Move { id, folder } => {
                if let Some(file) = self.changing(id).filter(|it| may_change(it)) {
                    Arc::make_mut(file).file.folder.clone_from(folder);
                    self.keep(folder.as_deref());
                }
            }
            Op::Delete(id) => {
                if self.get(id).is_some_and(|it| may_change(it)) {
                    self.files.remove(&self.places[id]);
                }
            }
            Op::Folder(path) if may_add() => self.keep(Some(path)),
            // A file never leaves the list because its folder went.
            Op::Unfolder(path) if self.folders.contains(path) && may_add() && !self.files.values().any(|it| it.in_folder(path)) => {
                self.folders.retain(|it| !is_in(it, path));
            }
            Op::MoveFolder { from, to } if may_add() => self.move_folder(from, to.as_deref(), &may_change),
            Op::Folder(_) | Op::Unfolder(_) | Op::MoveFolder { .. } => {}
        }
    }

    /// All of it or nothing: not where one file in it may not be moved, or where anything would lie too deep.
    fn move_folder(&mut self, from: &str, to: Option<&str>, may_change: &dyn Fn(&Listed) -> bool) {
        let fits = self.folders.contains(from) && to.is_none_or(|it| !is_in(it, from));
        if !fits || self.files.values().any(|it| it.in_folder(from) && !may_change(it)) {
            return;
        }
        let base = to.or(parent(from));
        let moved = |path: &str| {
            let rest = path[from.len()..].trim_start_matches('/');
            let names: Vec<_> = base.into_iter().chain((!rest.is_empty()).then_some(rest)).collect();
            names.is_empty().not().then(|| names.join("/"))
        };
        let inside: Vec<_> = self.folders.iter().filter(|it| is_in(it, from)).cloned().collect();
        if inside.iter().any(|it| names(moved(it).as_deref()).count() > DEEPEST) {
            return;
        }
        for file in self.files.values_mut().filter(|it| it.in_folder(from)) {
            let folder = file.file.folder.as_deref().and_then(moved);
            Arc::make_mut(file).file.folder = folder;
        }
        self.folders.retain(|it| !is_in(it, from));
        inside.iter().for_each(|it| self.keep(moved(it).as_deref()));
    }

    /// A folder, and every one it is in.
    fn keep(&mut self, folder: Option<&str>) {
        for path in std::iter::successors(folder, |it| parent(it)) {
            self.folders.insert(path.into());
        }
    }

    fn count(&mut self) {
        self.counts = counts(self.files.values().filter_map(|it| it.file.folder.as_deref()), self.folders.iter().map(String::as_str));
    }

    fn changing(&mut self, id: &str) -> Option<&mut Arc<Listed>> {
        self.files.get_mut(self.places.get(id)?)
    }

    pub fn get(&self, id: &str) -> Option<&Arc<Listed>> {
        self.files.get(self.places.get(id)?)
    }

    /// The log entry each visible file came from, in the order they were added.
    pub(super) fn indexed(&self) -> impl Iterator<Item = (&usize, &Arc<Listed>)> {
        self.files.iter()
    }

    /// In the order they were added.
    pub fn files(&self) -> impl Iterator<Item = &Arc<Listed>> {
        self.files.values()
    }

    /// How many bytes they are, unsealed.
    pub fn bytes(&self) -> i64 {
        self.files().fold(0, |all, it| all.saturating_add(it.file.size))
    }

    /// How many files and how many folders there are anywhere inside `path`.
    pub fn count_in(&self, path: &str) -> (usize, usize) {
        self.counts.get(path).copied().unwrap_or_default()
    }

    /// The folders right inside another, or at the top, by name.
    pub fn folders_in(&self, folder: Option<&str>) -> Vec<&str> {
        by_letters(self.folders.iter().filter(|it| parent(it) == folder).map(|it| &**it), own_name)
    }
}

pub(super) fn counts<'a>(files: impl Iterator<Item = &'a str>, folders: impl Iterator<Item = &'a str>) -> HashMap<String, (usize, usize)> {
    let mut counts = HashMap::<String, (usize, usize)>::new();
    let mut add = |folder: Option<&str>, files, folders| {
        for path in std::iter::successors(folder, |it| parent(it)) {
            let count = counts.entry(path.into()).or_default();
            *count = (count.0 + files, count.1 + folders);
        }
    };
    files.for_each(|it| add(Some(it), 1, 0));
    folders.for_each(|it| add(parent(it), 0, 1));
    counts
}

pub(super) fn by_letters<'a>(all: impl Iterator<Item = &'a str>, what: impl Fn(&str) -> &str) -> Vec<&'a str> {
    let mut all: Vec<_> = all.collect();
    all.sort_by_cached_key(|it| lower(what(it)).encode_utf16().collect::<Vec<_>>());
    all
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Sort {
    #[default]
    Newest,
    Oldest,
    Name,
    /// The largest first.
    Size,
    /// By kind, in the order of [`Kind`].
    Type,
}

/// What a page of files is to show.
#[derive(Clone, Debug, Default)]
pub struct Look<'a> {
    /// The folder it is in; none for the top.
    pub folder: Option<&'a str>,
    /// Only files of this kind.
    pub kind: Option<Kind>,
    /// What was typed to search by: a part of a name, or of who added it.
    pub words: &'a str,
    /// What is in the folders inside it too, as a search always has.
    pub deep: bool,
    pub sort: Sort,
}

impl List {
    /// The files and the folders that a page shows, each in its order.
    pub fn look(&self, at: &Look) -> (Vec<&Arc<Listed>>, Vec<&str>) {
        // Someone else may have moved the folder meanwhile, or let it go: then the nearest it was in that is still there.
        let here = std::iter::successors(at.folder, |it| parent(it)).find(|it| self.folders.contains(*it));
        let words = lower(units::trim(at.words));
        let has = |name: &str| lower(name).contains(&words);
        let deep = at.deep || at.kind.is_some() || !words.is_empty();
        let is_here = |file: &Listed| if deep { here.is_none_or(|it| file.in_folder(it)) } else { file.file.folder.as_deref() == here };
        let is_shown = |file: &Listed| at.kind.is_none_or(|it| file.kind() == it) && (has(&file.file.name) || has(&file.by_name));
        let mut files: Vec<_> = self.files().filter(|it| is_here(it) && is_shown(it)).collect();
        at.sort.sort(&mut files);
        let folders = match at.kind {
            Some(_) => Vec::new(),
            None if words.is_empty() => self.folders_in(here),
            None => {
                let inside = self.folders.iter().filter(|path| here.is_none_or(|it| is_in(path, it) && *path != it) && has(own_name(path)));
                by_letters(inside.map(|it| &**it), |it| it)
            }
        };
        (files, folders)
    }
}

impl Sort {
    pub(super) fn named(value: &str) -> Self {
        match value {
            "oldest" => Self::Oldest,
            "name" => Self::Name,
            "type" => Self::Type,
            "size" => Self::Size,
            _ => Self::Newest,
        }
    }

    fn sort(self, files: &mut [&Arc<Listed>]) {
        self.order(files, |&it| (&it.file.name, &it.file.mime, it.file.size, it.at))
    }

    pub(super) fn order<'a, T>(self, files: &mut [T], fields: impl Fn(&T) -> (&'a str, &'a str, i64, i64)) {
        let name = |s: &str| lower(s).encode_utf16().collect::<Vec<_>>();
        match self {
            Self::Newest => files.sort_by_key(|it| std::cmp::Reverse(fields(it).3)),
            Self::Oldest => files.sort_by_key(|it| fields(it).3),
            Self::Name => files.sort_by_cached_key(|it| name(fields(it).0)),
            Self::Size => files.sort_by_cached_key(|it| {
                let (n, _, size, _) = fields(it);
                (std::cmp::Reverse(size), name(n))
            }),
            Self::Type => files.sort_by_cached_key(|it| {
                let (n, mime, _, _) = fields(it);
                (Kind::of(n, mime), name(n))
            }),
        }
    }
}

crate::names! {
/// Why something is not done to the list.
pub enum FileDenial {
    /// It would change nothing, or has no name.
    Nothing,
    /// This person's role doesn't let them.
    Role,
    /// It isn't there any more.
    Gone,
    /// A folder can't go inside itself.
    Inside,
    /// There is one of that name already.
    Taken,
    Deep,
    /// Someone else's files are in it, which this person may not move.
    Others,
}
}
pub use FileDenial as No;

/// What a person does to the list, as the entries to write. What every other device would pass over is refused here.
impl List {
    pub fn rename(&self, rules: &Rules, me: &str, id: &str, name: &str) -> Result<Op, No> {
        let file = self.own(rules, me, id)?;
        let name = clean_name(name);
        if name == file.file.name { Err(No::Nothing) } else { Ok(Op::Rename { id: id.into(), name }) }
    }

    /// Into a folder; to the top with none.
    pub fn put_in(&self, rules: &Rules, me: &str, id: &str, folder: Option<&str>) -> Result<Op, No> {
        let file = self.own(rules, me, id)?;
        let folder = folder.and_then(clean_folder);
        if folder == file.file.folder { Err(No::Nothing) } else { Ok(Op::Move { id: id.into(), folder }) }
    }

    pub fn remove(&self, rules: &Rules, me: &str, id: &str) -> Result<Op, No> {
        self.own(rules, me, id).map(|_| Op::Delete(id.into()))
    }

    fn own(&self, rules: &Rules, me: &str, id: &str) -> Result<&Listed, No> {
        let file = self.get(id).ok_or(No::Gone)?;
        if rules.may_change(me, &file.by) { Ok(file) } else { Err(No::Role) }
    }

    pub fn new_folder(&self, rules: &Rules, me: &str, folder: Option<&str>, name: &str) -> Result<Op, No> {
        let folder = folder.and_then(clean_folder);
        let path = join(folder.as_deref(), name).ok_or(No::Nothing)?;
        match () {
            () if !rules.may_add(me) => Err(No::Role),
            () if self.folders.contains(&path) => Err(No::Taken),
            () if names(folder.as_deref()).count() + names(clean_folder(name).as_deref()).count() > DEEPEST => Err(No::Deep),
            () => Ok(Op::Folder(path)),
        }
    }

    /// With all it holds; with no place to go, that goes up into the folder it is in.
    pub fn put_folder(&self, rules: &Rules, me: &str, from: &str, to: Option<&str>) -> Result<Op, No> {
        let files = self.files().filter_map(|it| Some((it.file.folder.as_deref()?, it.by.as_str())));
        Self::folder_move(&self.folders, files, rules, me, from, to)
    }

    /// Also used for the explanation before a move, when the space is offline.
    pub(super) fn folder_move<'a>(
        folders: &BTreeSet<String>,
        mut files: impl Iterator<Item = (&'a str, &'a str)>,
        rules: &Rules,
        me: &str,
        from: &str,
        to: Option<&str>,
    ) -> Result<Op, No> {
        let to = to.map(|it| clean_folder(it).ok_or(No::Nothing)).transpose()?;
        let depth = |path: &str| names(Some(path)).count();
        let inside = folders.iter().filter(|it| is_in(it, from)).map(|it| depth(it) - depth(from)).max();
        let base = names(to.as_deref().or(parent(from))).count();
        match (&to, inside) {
            (Some(to), _) if to == from => Err(No::Nothing),
            _ if !rules.may_add(me) => Err(No::Role),
            (_, None) => Err(No::Gone),
            (Some(to), _) if is_in(to, from) => Err(No::Inside),
            (Some(to), _) if folders.contains(to) => Err(No::Taken),
            (_, Some(inside)) if base + inside > DEEPEST => Err(No::Deep),
            _ if files.any(|(folder, by)| is_in(folder, from) && !rules.may_change(me, by)) => Err(No::Others),
            _ => Ok(Op::MoveFolder { from: from.into(), to }),
        }
    }

    pub fn rename_folder(&self, rules: &Rules, me: &str, path: &str, name: &str) -> Result<Op, No> {
        let name = clean_folder(name).filter(|it| !it.contains('/')).ok_or(No::Nothing)?;
        self.put_folder(rules, me, path, join(parent(path), &name).as_deref())
    }

    /// Lets a folder go. What it holds goes up a level, or `with_files` is deleted for everyone first, file by file.
    pub fn remove_folder(&self, rules: &Rules, me: &str, path: &str, with_files: bool) -> Result<Vec<Op>, No> {
        let holds = self.count_in(path);
        if holds != (0, 0) && !with_files {
            return Ok(vec![self.put_folder(rules, me, path, None)?]);
        }
        if !rules.may_add(me) {
            return Err(No::Role);
        }
        let mut all = Vec::new();
        for file in self.files().filter(|it| it.in_folder(path)) {
            all.push(self.remove(rules, me, &file.file.id).map_err(|_| No::Others)?);
        }
        all.push(Op::Unfolder(path.into()));
        Ok(all)
    }
}
