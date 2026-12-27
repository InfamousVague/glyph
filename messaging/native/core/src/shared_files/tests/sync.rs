//! A made-up folder and a made-up space, as the recording had them, that do whatever a pass asks for.
use super::super::sync::*;
use super::{at, list, number, text, yes};
use crate::crypto::sha256;
use crate::files::hex;
use crate::json;
use crate::json::{Json, Map};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

static FILE: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/shared_files_sync_v1.json")).unwrap());

/// Later than any time in the recording.
const LATER: i64 = 1_800_000_000_000;

fn sha(words: &str) -> String {
    hex(&sha256(words.as_bytes()))
}

/// The hashes that the recording says by the words they are of.
fn hashes(said: &str) -> String {
    said.strip_prefix('#').map_or_else(|| said.into(), sha)
}

struct World {
    here: BTreeMap<String, (String, i64)>,
    blocked: HashSet<String>,
    /// What each file there says.
    there: HashMap<String, String>,
    faults: Map,
    asked: Vec<Json>,
    sent: i64,
    clock: i64,
    record: Option<String>,
    journal: Option<String>,
}

impl World {
    fn fault(&self, what: &str, of: &str) -> &str {
        self.faults.get(&format!("{what} {of}")).and_then(Json::str).unwrap_or_default()
    }

    fn is_free(&self, path: &str) -> bool {
        !self.here.keys().chain(&self.blocked).any(|it| it.to_lowercase() == path.to_lowercase())
    }

    fn stamp(&self, path: &str) -> Option<Stamp> {
        self.here.get(path).map(|it| Stamp { size: it.0.len() as i64, modified: it.1 })
    }

    fn put(&mut self, path: &str, words: String) -> Made {
        self.clock += 1;
        let made = Made { stamp: Stamp { size: words.len() as i64, modified: self.clock }, sha: sha(&words) };
        self.here.insert(path.into(), (words, self.clock));
        made
    }

    fn keep(&mut self, write: Write) {
        match write {
            Write::Record(it) => (self.record, self.journal) = (Some(it), None),
            Write::Journal(it) => self.journal = Some(it),
            Write::More(it) => self.journal.as_mut().expect("a journal to go on with").push_str(&it),
        }
    }

    fn run(&mut self, pass: &mut Pass) {
        for _ in 0..100_000 {
            for it in pass.todo() {
                if !self.step(pass, it) {
                    return;
                }
            }
        }
        panic!("it goes on for ever");
    }

    fn step(&mut self, pass: &mut Pass, what: Do) -> bool {
        let halt = |how: &str, why| if how == "stop" { Not::Stop } else { Not::Left(why) };
        match what {
            Do::Keep(it) => self.keep(it),
            Do::Hash(path) => pass.hashed(self.here.get(&path).map(|it| sha(&it.0)).as_deref()),
            Do::Send(path) => {
                self.asked.push(json!(["up", &*path]));
                let how = self.fault("up", &path).to_owned();
                if matches!(&*how, "stop" | "skip") {
                    pass.sent(Err(halt(&how, Left::NotSent)));
                    return true;
                }
                let words = self.here[&path].0.clone();
                let made = Made { stamp: self.stamp(&path).unwrap(), sha: sha(&words) };
                let id = format!("n{}", self.sent);
                self.sent += 1;
                self.there.insert(id.clone(), words.clone());
                if how == "change" {
                    self.put(&path, format!("{words}+"));
                }
                let there = There { id, path, size: words.len() as i64, sha: made.sha.clone(), at: 1000 + self.sent };
                pass.sent(Ok(((how != "untold").then_some(there), (how != "change").then_some(made))));
            }
            Do::Bring { id, to, over } => {
                self.asked.push(json!(["fetch", &*id]));
                match (self.fault("fetch", &id), over) {
                    ("cut", _) => pass.brought(Err(Not::Left(Left::NotWhole))),
                    (how @ ("stop" | "skip"), _) => pass.brought(Err(halt(how, Left::NotBrought))),
                    (_, Some(over)) if self.stamp(&to[0]) != Some(over) => pass.brought(Err(Not::Left(Left::Changed))),
                    (_, over) => match to.iter().find(|it| over.is_some() || self.is_free(it)).cloned() {
                        Some(to) => {
                            let made = self.put(&to, self.there[&id].clone());
                            pass.brought(Ok(made));
                        }
                        None => pass.brought(Err(Not::Taken)),
                    },
                }
            }
            Do::Remove(id) => {
                self.asked.push(json!(["remove", &*id]));
                match self.fault("remove", &id) {
                    how @ ("stop" | "skip") => pass.removed(Err(halt(how, Left::NotRemoved))),
                    how => pass.removed(Ok(how != "no")),
                }
            }
            Do::Aside { path, stamp, to } => {
                assert_eq!(self.stamp(&path), Some(stamp));
                let to = to.iter().find(|it| self.is_free(it)).unwrap().clone();
                let file = self.here.remove(&path).unwrap();
                self.here.insert(to, file);
                pass.moved(Ok(()));
            }
            Do::Over => return false,
        }
        true
    }
}

/// What the recorded Dart said of each that was left out.
fn left(why: &str) -> Left {
    match why {
        "a link" => Left::Link,
        "with a name this computer can't hold" => Left::NameThere,
        "with a name that differs only by capitals" => Left::Capitals,
        "changed while syncing" => Left::Changed,
        "didn't come down whole" => Left::NotWhole,
        // The recording's own word for any of the three.
        "failed" => Left::NotSent,
        _ if why.starts_with("too big") => Left::TooBig,
        _ if why.starts_with("with no room") => Left::NoRoom,
        _ if why.starts_with("that aren't yours") => Left::NotYours,
        _ if why.starts_with("whose older copy") && why.ends_with("remove") => Left::OlderNotYours,
        _ if why.starts_with("whose older copy") => Left::OlderNotRemoved,
        _ => panic!("{why}"),
    }
}

fn strings(from: &Json) -> HashSet<String> {
    list(from).iter().map(|it| text(it).into()).collect()
}

fn entries(from: &Json) -> &[(String, Json)] {
    &from.map().unwrap().0
}

#[test]
fn a_pass_does_what_it_did() {
    for (n, case) in list(at(&FILE, "passes")).iter().enumerate() {
        let here = entries(at(case, "here")).iter().map(|(path, it)| (path.clone(), (text(&list(it)[0]).to_owned(), number(&list(it)[1]))));
        let there: Vec<_> = list(at(case, "there")).iter().map(list).collect();
        let mut world = World {
            here: here.collect(),
            blocked: strings(at(case, "odd")),
            there: there.iter().map(|it| (text(&it[0]).to_owned(), text(&it[2]).to_owned())).collect(),
            faults: at(case, "faults").map().unwrap().clone(),
            asked: Vec::new(),
            sent: 0,
            clock: LATER,
            record: None,
            journal: None,
        };
        let mut record = at(case, "record").clone();
        if let Json::Map(record) = &mut record {
            for (_, it) in &mut record.0 {
                let Json::Map(it) = it else { panic!() };
                it.set("h", hashes(it.get("h").and_then(Json::str).unwrap()));
            }
        }
        let record = json!({"v": 1, "root": "r", "n": "mark", "files": record}).to_string();
        let there = there.iter().map(|it| There {
            id: text(&it[0]).into(),
            path: text(&it[1]).into(),
            size: text(&it[2]).len() as i64,
            sha: if yes(&it[4]) { sha(text(&it[2])) } else { String::new() },
            at: number(&it[3]),
        });
        let seen = Seen {
            here: world.here.keys().map(|it| (it.clone(), world.stamp(it).unwrap())).collect(),
            there: there.collect(),
            blocked: world.blocked.clone(),
            left: vec![Left::Link; world.blocked.len()],
            capped: false,
            largest: Some(number(at(case, "largest"))).filter(|it| *it > 0),
            free: at(case, "free").int(),
        };
        let said = Said { allow: strings(at(case, "allow")), keep: strings(at(case, "keep")) };
        let kept = Record::read("r", Some(&record), None);
        world.record = Some(record);
        let mut pass = Pass::new(text(at(case, "name")), seen, kept, &said);
        world.run(&mut pass);

        assert_eq!(Json::from(world.asked.clone()).to_string(), at(case, "ops").to_string(), "{n}");
        let it = &pass.report;
        let counts = [it.up, it.down, it.both, it.removed_there, it.removed_here].map(|it| Json::from(it as i64));
        let rest = [it.capped.into(), it.stopped.into(), it.held_here.clone().into(), it.held_there.clone().into()];
        assert_eq!(Json::from([&counts[..], &rest[..]].concat()).to_string(), at(case, "report").to_string(), "{n}");
        let plain = |it: Left| if matches!(it, Left::NotBrought | Left::NotRemoved) { Left::NotSent } else { it };
        let mut now = BTreeMap::<String, i64>::new();
        it.left.iter().for_each(|(why, count)| *now.entry(format!("{:?}", plain(*why))).or_default() += *count as i64);
        let then = entries(at(case, "left")).iter().map(|(why, count)| (format!("{:?}", left(why)), number(count)));
        assert_eq!(now, then.collect(), "{n}");
        // The recording's own disk takes a folder's name for the same in capitals.
        let files = entries(at(case, "files")).iter().map(|(path, words)| (path.to_lowercase(), text(words)));
        assert_eq!(world.here.iter().map(|(path, it)| (path.to_lowercase(), &*it.0)).collect::<BTreeMap<_, _>>(), files.collect(), "{n}");

        // What is on the disk says all that the pass came to.
        let after = Record::read("r", world.record.as_deref(), world.journal.as_deref().map(str::as_bytes));
        let mut count = 0;
        for (path, then) in entries(at(case, "after")) {
            let [size, modified, id, sha, beside, when] = list(then) else { panic!() };
            // One that was stopped had not kept yet what was learned before it began, and what the person said.
            if it.stopped && said.keep.contains(path) {
                continue;
            }
            count += 1;
            let now = after.get(path).unwrap_or_else(|| panic!("{n} {path}"));
            let modified = if now.here.modified >= LATER { (0, number(modified)) } else { (now.here.modified, number(modified)) };
            assert_eq!((now.here.size, modified.0, &*now.id), (number(size), modified.1, text(id)), "{n} {path}");
            assert_eq!((&now.sha, now.beside.as_deref()), (&hashes(text(sha)), beside.str()), "{n} {path}");
            assert!(now.at == number(when) || (it.stopped && number(when) == -1), "{n} {path}");
        }
        assert!(after.paths().count() == count || it.stopped, "{n}");
    }
}

#[test]
fn a_record_is_read_as_it_was() {
    for case in list(at(&FILE, "records")) {
        let [record, journal, steps, marked, due] = list(case) else { panic!() };
        let kept = Record::read("r", record.str(), journal.str().map(str::as_bytes));
        assert_eq!(kept.shown().sorted().to_string(), steps.sorted().to_string(), "{case}");
        assert_eq!(kept.goes_on(), (yes(marked), yes(due)), "{case}");
    }
}

#[test]
fn a_folder_is_refused_as_it_was() {
    let (home, own) = (Some("/Users/zz"), ["/Users/zz/Library/Uplink"]);
    for case in list(at(&FILE, "folders")) {
        let [path, why] = list(case) else { panic!() };
        let then = why.str().map(|it| match it {
            "A whole disk" => Never::WholeDisk,
            "Your home folder" => Never::Home,
            "That is where" => Never::Own,
            _ => Never::Hidden,
        });
        assert_eq!(why_not(text(path), home, &own, &[], true), then, "{path}");
    }
    for case in list(at(&FILE, "names")) {
        let [name, hidden, holdable] = list(case) else { panic!() };
        let found = counts(text(name), Found::File(Stamp { size: 1, modified: 0 }), 0, LATER);
        let then = if yes(hidden) {
            Err(None)
        } else if yes(holdable) {
            Ok(())
        } else {
            Err(Some(Left::NameHere))
        };
        assert_eq!(found, then, "{name}");
    }
}
