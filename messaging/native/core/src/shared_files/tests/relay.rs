//! A space's list and its uploads against a made-up relay that has the faults the recording's had.
use super::super::client::{Answer, Body, Request};
use super::super::kept::{Files, Kept};
use super::super::list::{Listed, Op, Rules};
use super::super::uploads::{New, State, Uploads};
use super::super::{Place, kept, log, uploads};
use super::odd::Dice;
use super::{at, list, number, text, yes};
use crate::crypto::{BOUND, name_of, public_key, seal, sha256, sign, unseal};
use crate::files::{hex, open_chunks, seal_chunks};
use crate::json;
use crate::json::{Json, Map};
use crate::spaces::file::File;
use crate::spaces::roster::Roster;
use crate::spaces::unhex;
use crate::text::base64;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock};

pub static FILE: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/shared_files_relay_v1.json")).unwrap());
pub const SEED: &str = "abababababababababababababababababababababababababababababababab";
const CHANGED: i64 = 1_700_000_000_000;

pub struct Relay {
    pub me: String,
    pub key: Vec<u8>,
    pub faults: Vec<Json>,
    counts: HashMap<String, i64>,
    /// Who wrote each entry, and the entry.
    pub log: Vec<(String, Vec<u8>)>,
    /// How large each file is to be, what there is of it, and whether it is done.
    pub blobs: BTreeMap<String, (i64, Vec<u8>, bool)>,
    made: usize,
    others: usize,
    pub asked: Vec<String>,
    /// Where it is there, one answer in three is no relay's.
    pub odd: Option<Dice>,
}

impl Relay {
    pub fn new(me: &str, key: &[u8]) -> Self {
        let none = (HashMap::new(), Vec::new(), BTreeMap::new());
        Self {
            me: me.into(),
            key: key.into(),
            faults: Vec::new(),
            counts: none.0,
            log: none.1,
            blobs: none.2,
            made: 0,
            others: 0,
            asked: Vec::new(),
            odd: None,
        }
    }

    /// Someone else writes so many entries.
    pub fn others(&mut self, count: i64) {
        for _ in 0..count {
            let entry = json!({"t": "dir", "d": format!("o{}", self.others)}).to_string();
            self.log.push(("other".into(), seal(&self.key, BOUND, entry.as_bytes())));
            self.others += 1;
        }
    }

    fn info(&self) -> Json {
        let used: i64 = self.blobs.values().map(|it| it.0).sum();
        json!({"seq": self.log.len() as i64, "used": used, "quota": 2_000_000, "maxFile": 1_500_000, "files": self.blobs.len() as i64, "cas": 1})
    }

    /// What it answers. `piece` is what the body holds a number for.
    pub fn answer(&mut self, request: &Request, piece: Option<&[u8]>) -> Answer {
        let (path, query) = request.path.split_once('?').unwrap_or((&request.path, ""));
        let parts: Vec<_> = path.split('/').skip(1).collect();
        let what = match parts[..] {
            [] => "space",
            [_, _, what] | [what] => what,
            _ => "blob",
        };
        let after = query.split('&').find_map(|it| it.split_once('=')?.1.parse::<usize>().ok()).unwrap_or_default();
        let (name, blob) = (format!("{} {what}", request.method), parts.get(1).copied().unwrap_or_default().to_owned());
        let nth = *self.counts.entry(name.clone()).and_modify(|it| *it += 1).or_insert(1);
        self.asked.push(name.clone());
        let faults: Vec<_> = self.faults.iter().filter(|it| text(at(it, "on")) == name && number(at(it, "nth")) == nth).cloned().collect();
        for fault in faults {
            self.others(fault.get("others").map_or(0, number));
            if let Some(kept) = fault.get("lose") {
                self.blobs.get_mut(&blob).unwrap().1.truncate(number(kept) as usize);
            }
            if fault.get("forget").is_some() {
                self.log.clear();
                self.blobs.clear();
            }
            if fault.get("drop").is_some() {
                self.blobs.remove(&blob);
            }
            if let Some(status) = fault.get("status") {
                let body = fault.get("body").cloned().unwrap_or(Map::default().into());
                return Answer { status: number(status), body: body.to_string().into(), pause: fault.get("pause").and_then(Json::int) };
            }
        }
        let body = match (&request.body, piece) {
            (Body::Bytes(it), _) => it.clone(),
            (Body::Piece { sha, length, .. }, Some(piece)) => {
                assert_eq!((sha, *length), (&hex(&sha256(piece)), piece.len() as i64));
                piece.into()
            }
            _ => Vec::new(),
        };
        let (status, mut said) = self.does(&name, &blob, after, body);
        if let Some(dice) = &mut self.odd
            && dice.below(3) == 0
        {
            dice.swap(&mut said);
            let status = [status, 200, 0, 404, 409, 413, 429, 500, 507][dice.below(9)];
            return Answer { status, body: dice.spoil(&said.to_string()).into(), pause: [None, Some(-1), Some(3), Some(i64::MAX)][dice.below(4)] };
        }
        Answer { status, body: said.to_string().into(), pause: None }
    }

    fn does(&mut self, name: &str, blob: &str, after: usize, body: Vec<u8>) -> (i64, Json) {
        let nothing = || Json::from(Map::default());
        match name {
            "PUT space" | "GET space" => return (200, self.info()),
            "GET log" => {
                let to = self.log.len().min(after + 3);
                let line = |n: usize| json!({"s": n as i64 + 1, "by": &*self.log[n].0, "at": n as i64, "c": 1, "o": base64::encode(&self.log[n].1)});
                let lines: Vec<_> = (after..to).map(line).collect();
                return (200, json!({"ops": lines, "seq": self.log.len() as i64, "more": to < self.log.len(), "info": self.info()}));
            }
            "POST log" if after != self.log.len() => return (409, json!({"err": "Moved.", "seq": self.log.len() as i64})),
            "POST log" => {
                self.log.push((self.me.clone(), body));
                return (200, json!({"seq": self.log.len() as i64}));
            }
            "POST blobs" => {
                let id = format!("{:032}", self.made);
                self.made += 1;
                let size = Json::read(std::str::from_utf8(&body).unwrap()).unwrap();
                self.blobs.insert(id.clone(), (number(at(&size, "size")), Vec::new(), false));
                return (200, json!({"id": id}));
            }
            _ => {}
        }
        let Some(it) = self.blobs.get_mut(blob) else { return (404, json!({"err": "No such file."})) };
        match name {
            "GET state" => (200, json!({"have": it.1.len() as i64, "size": it.0, "done": it.2})),
            "PUT blob" if after != it.1.len() => (409, json!({"err": "Not there.", "have": it.1.len() as i64})),
            "PUT blob" => {
                it.1.extend(body);
                (200, json!({"have": it.1.len() as i64}))
            }
            "POST done" => {
                it.2 = true;
                (200, nothing())
            }
            _ => {
                self.blobs.remove(blob);
                (200, nothing())
            }
        }
    }
}

/// A device: what it has, and the two engines, with everything they ask for done at once.
pub struct Device {
    private: Vec<u8>,
    pub relay: Relay,
    pub space: log::Space,
    pub uploads: Uploads,
    pub files: HashMap<String, (Vec<u8>, i64)>,
    pieces: HashMap<u64, Vec<u8>>,
    pub queue: String,
    /// The two files of the kept list.
    whole: Option<String>,
    tail: String,
    pub now: i64,
    /// What came of each entry, by its number; and of those that an upload waits for.
    pub written: HashMap<u64, bool>,
    listing: HashMap<u64, u64>,
    pub up: Vec<File>,
    pub told: Vec<i64>,
}

pub fn owner() -> (Vec<u8>, String) {
    let private = unhex(text(at(&FILE, "key"))).unwrap();
    let public = hex(&public_key(&private).unwrap());
    (private, public)
}

fn space(rules: Rules, kept: Option<(Kept, Files)>) -> log::Space {
    let (private, owner) = owner();
    log::Space::new(Place::of(SEED).unwrap(), &owner, public_key(&private).unwrap(), None, rules, kept)
}

/// Before the space has a roster.
pub fn own() -> Rules {
    Rules::Own(name_of(&unhex(&owner().1).unwrap()))
}

pub fn roster() -> Rules {
    Rules::Roster(Arc::new(Roster::read(at(&FILE, "roster")).unwrap()))
}

impl Device {
    pub fn new(rules: Rules) -> Self {
        let (private, _) = owner();
        let space = space(rules, None);
        let relay = Relay::new(&name_of(&public_key(&private).unwrap()).unwrap(), &Place::of(SEED).unwrap().key);
        Self {
            private,
            relay,
            space,
            uploads: Uploads::read(""),
            files: HashMap::new(),
            pieces: HashMap::new(),
            queue: String::new(),
            whole: None,
            tail: String::new(),
            now: 1_000_000,
            written: HashMap::new(),
            listing: HashMap::new(),
            up: Vec::new(),
            told: Vec::new(),
        }
    }

    pub fn with(&self) -> log::With<'static> {
        log::With { now: self.now, circle: None }
    }

    /// Does all that is asked for, and lets a little time go by for what waits only so long.
    pub fn settle(&mut self) {
        let end = self.now + 2_500;
        for _ in 0..10_000 {
            let (mine, theirs) = (self.space.todo(), self.uploads.todo());
            if mine.is_empty() && theirs.is_empty() {
                let next = self.space.wake().into_iter().chain(self.uploads.wake()).min();
                let Some(next) = next.filter(|it| *it <= end) else { return };
                self.now = self.now.max(next);
                self.space.pass(self.with());
                self.uploads.pass(self.now);
            }
            mine.into_iter().for_each(|it| self.does(it));
            theirs.into_iter().for_each(|it| self.uploads_do(it));
        }
        panic!("it goes on for ever");
    }

    fn does(&mut self, what: log::Do) {
        let with = self.with();
        match what {
            log::Do::Ask { number, request } => {
                let answer = self.relay.answer(&request, None);
                self.space.answered(number, &answer, with);
            }
            log::Do::Sign { number, words } => self.space.signed(number, Some(&sign(&self.private, &words).unwrap()), with),
            log::Do::Opened(done) => {
                let info = self.space.info().cloned().unwrap_or_default();
                self.uploads.opened(SEED, done.as_ref().map(|()| &info), self.now);
            }
            log::Do::Written(number) => self.came(number, Ok(())),
            log::Do::NotWritten(number, why) => self.came(number, Err(why)),
            log::Do::Tell(seq) => self.told.push(seq),
            log::Do::Keep(kept::Write::Whole(it)) => (self.whole, self.tail) = (Some(it), String::new()),
            log::Do::Keep(kept::Write::Line(it)) => self.tail.push_str(&it),
            log::Do::Changed | log::Do::NeedsKey => {}
        }
    }

    fn came(&mut self, number: u64, done: Result<(), super::super::client::Refusal>) {
        self.written.insert(number, done.is_ok());
        if let Some(upload) = self.listing.remove(&number) {
            self.uploads.listed(upload, done, self.now);
        }
    }

    fn uploads_do(&mut self, what: uploads::Do) {
        let now = self.now;
        let file = |it: &Self, id: u64| it.uploads.get(id).and_then(|up| it.files.get(up.path.as_ref()?)).cloned();
        match what {
            uploads::Do::Look(id) => {
                let found = file(self, id).map(|it| (it.0.len() as i64, it.1));
                self.uploads.looked(id, found, now);
            }
            uploads::Do::Open { again, .. } => self.space.open(again, self.with()),
            uploads::Do::Hash(id) => {
                let sha = file(self, id).map(|it| hex(&sha256(&it.0)));
                self.uploads.hashed(id, sha, now);
            }
            uploads::Do::Draw(id) => self.uploads.drawn(id, Some((vec![1, 2, 3], 40, 30)), now),
            uploads::Do::Keep { number, queue } => {
                self.queue = queue;
                self.uploads.kept(number, now);
            }
            uploads::Do::Ask { number, request, .. } => {
                let piece = if let Body::Piece { number, .. } = &request.body { self.pieces.get(number) } else { None };
                // Whatever is sent of a file that goes in the list has its key kept already.
                let of = self.uploads.all.iter().find(|it| !it.chat && it.blob().is_some_and(|it| request.path.contains(it)));
                if let Some(sealed) = of.and_then(uploads::Upload::sealed).filter(|_| piece.is_some()) {
                    assert!(self.queue.contains(&base64::encode(sealed.key)));
                }
                let answer = self.relay.answer(&request, piece.map(|it| &**it));
                self.uploads.answered(number, &answer, now);
            }
            uploads::Do::Seal { number, upload, first, count, skip } => {
                let words = file(self, upload).map(|it| it.0).unwrap_or_default();
                let sealed = self.uploads.get(upload).and_then(uploads::Upload::sealed).unwrap();
                let step = sealed.chunk as usize;
                let plain = &words[(first as usize * step).min(words.len())..((first + count) as usize * step).min(words.len())];
                let piece = seal_chunks(sealed, first as u32, plain).split_off(skip as usize);
                let said = (hex(&sha256(&piece)), piece.len() as i64);
                self.pieces.insert(number, piece);
                self.uploads.sealed(number, Some(said), now);
            }
            uploads::Do::Forget(number) => assert!(self.pieces.remove(&number).is_some()),
            uploads::Do::List { upload, file } => {
                let number = self
                    .space
                    .write(Op::Add(Arc::new(Listed { file, by: self.space.me.clone(), by_name: "Me".into(), at: now, verified: true })), self.with());
                self.listing.insert(number, upload);
            }
            uploads::Do::Up { file, .. } => self.up.push(file),
            uploads::Do::LetGo(path) => drop(self.files.remove(&path)),
            uploads::Do::Changed | uploads::Do::Moved => {}
        }
    }

    /// The app is closed and opened again.
    pub fn restart(&mut self) {
        self.uploads = Uploads::read(&self.queue);
        let kept = self.whole.as_ref().and_then(|it| kept::read(it, Some(&self.tail), &Place::of(SEED).unwrap().room));
        self.space = space(self.space.rules.clone(), kept);
        self.pieces.clear();
        self.uploads.pass(self.now);
    }

    pub fn add(&mut self, name: &str, size: i64, chat: bool) -> u64 {
        let path = format!("/tmp/x/{name}");
        self.files.insert(path.clone(), ((0..size).map(|i| (i * 7 + i / 251) as u8).collect(), CHANGED));
        let (_, owner) = owner();
        let space = json!({"s": SEED, "n": "F", "o": owner, "k": "files"});
        let folder = (!chat).then_some("up");
        self.uploads.add(New { space, path: Some(path), name, size, folder, owned: false, chat }, self.now)
    }

    /// The kept queue, without what is made at random.
    pub fn plain_queue(&self) -> String {
        plain(&self.queue)
    }
}

fn plain(queue: &str) -> String {
    let mut queue = Json::read(queue).unwrap_or(Json::List(Vec::new()));
    if let Json::List(all) = &mut queue {
        for it in all {
            let Json::Map(it) = it else { panic!() };
            it.remove("k");
            it.remove("x");
        }
    }
    queue.to_string()
}

#[test]
fn what_comes_of_a_relay_with_faults_is_what_it_was() {
    let key = Place::of(SEED).unwrap().key;
    for (n, case) in list(at(&FILE, "cases")).iter().enumerate() {
        let mut device = Device::new(if case.get("roster").is_some() { roster() } else { own() });
        device.relay.others(case.get("before").map_or(0, number));
        device.relay.faults = case.get("faults").map_or_else(Vec::new, |it| list(it).to_vec());
        if case.get("before").is_some() {
            // The Dart found out that there was a log to read by writing to it. This reads first, and so writes once less.
            for fault in device.relay.faults.iter_mut().filter(|it| text(at(it, "on")) == "POST log") {
                let nth = number(at(fault, "nth")) - 1;
                let Json::Map(fault) = fault else { panic!() };
                fault.set("nth", nth);
            }
        }
        let (mut id, mut files) = (0, 0);
        let mut came = list(at(case, "came")).iter();
        for step in list(at(case, "steps")).iter().map(list) {
            if step[0].str() == Some("change") {
                // In place, so that nothing but what is in it tells.
                device.files.values_mut().for_each(|it| it.0[599_999] ^= 1);
                continue;
            }
            let then = came.next().unwrap();
            match text(&step[0]) {
                "folder" => {
                    let number = device.space.write(Op::Folder(text(&step[1]).into()), device.with());
                    device.settle();
                    // After an answer that no relay gives, nothing is written before the person asks again.
                    let is_odd = case.to_string().contains(r#""by":"x""#);
                    assert_eq!(device.written[&number], yes(then) && !is_odd, "{n}");
                    if is_odd {
                        device.space.write(Op::Folder(text(&step[1]).into()), device.with());
                        device.settle();
                    }
                    continue;
                }
                kind @ ("upload" | "chat") => {
                    let name = if kind == "chat" { "c.bin".into() } else { format!("f{files}.bin") };
                    id = device.add(&name, number(&step[1]), kind == "chat");
                    files += 1;
                }
                "retry" => device.uploads.retry(id, device.now),
                _ => {
                    device.restart();
                    id = device.uploads.all[0].id;
                }
            }
            device.settle();
            let (now, again) = match &device.uploads.get(id).unwrap().state {
                State::Waiting { .. } => ("waiting", false),
                State::Failed { again, .. } => ("failed", *again),
                State::Done { .. } => ("done", false),
                it => panic!("{n} {it:?}"),
            };
            let then = list(then);
            // A file that was changed fails for good at once; everything else is as it was.
            assert_eq!((now, again), (text(&then[0]), yes(&then[1])), "{n}");
            assert_eq!(device.plain_queue(), plain(text(&then[3])), "{n}");
        }
        device.space.read(device.with());
        device.settle();

        let entries = device.relay.log.iter().map(|(by, sealed)| {
            let op = Json::read(std::str::from_utf8(&unseal(&key, BOUND, sealed).unwrap()).unwrap()).unwrap();
            let sign = op.get("g");
            let of = |from: Option<&Json>, key: &str| from.and_then(|it| it.get(key)).cloned().unwrap_or(Json::Null);
            let file = op.get("f").map(|it| Json::from(["id", "n", "z", "h", "d"].map(|key| of(Some(it), key)).to_vec()));
            let by = if *by == device.relay.me { "me" } else { by };
            let hash = sign.map(|it| Json::from(at(it, "ph").str().is_some_and(|it| !it.is_empty())));
            json!([
                by,
                of(Some(&op), "t"),
                of(Some(&op), "d"),
                of(sign, "pr"),
                of(sign, "rv"),
                hash.unwrap_or(Json::Null),
                file.unwrap_or(Json::Null)
            ])
        });
        assert_eq!(Json::from(entries.collect::<Vec<_>>()).to_string(), at(case, "log").to_string(), "{n}");
        let blobs = device.relay.blobs.iter().map(|(id, it)| json!([&**id, it.0, it.1.len() as i64, it.2]));
        assert_eq!(Json::from(blobs.collect::<Vec<_>>()).to_string(), at(case, "blobs").to_string(), "{n}");
        let folders: Vec<_> = device.space.list.folders.iter().map(|it| Json::from(&**it)).collect();
        assert_eq!(json!([device.space.list.files().count() as i64, folders]).to_string(), at(case, "list").to_string(), "{n}");
        for file in &device.up {
            let sealed = crate::files::SealedFile { key: &file.key, prefix: &file.prefix, id: &file.id, size: file.size, chunk: file.chunk as u32 };
            let opened = open_chunks(sealed, 0, &device.relay.blobs[&file.id].1).unwrap();
            assert_eq!(hex(&sha256(&opened)), file.sha, "{n}");
        }
        assert!(device.pieces.is_empty(), "{n}");
    }
}
