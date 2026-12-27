//! What someone wrote to do harm, or a disk to lose: nothing of it may stop the app, take its memory or keep it for ever.
use super::super::client::{Info, Page};
use super::super::drop::{Do as Hand, Drop, Pin};
use super::super::inside::inside;
use super::super::list::{Entry, List, Op};
use super::super::sync::{self, Left, Not, Pass, Record, Said, Seen, Stamp, There};
use super::super::uploads::{State, Uploads};
use super::super::{deals, kept};
use super::relay::{Device, SEED, own};
use super::{FILE, all, at, film, list};
use crate::json;
use crate::json::{Json, Map};
use std::collections::HashMap;

/// Made from the number before, the same each time.
pub struct Dice(pub u64);

impl Dice {
    pub fn below(&mut self, most: usize) -> usize {
        self.0 = self.0.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
        (self.0 >> 33) as usize % most
    }

    fn one<T: Clone>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())].clone()
    }

    /// The text cut short, or with a letter of it lost or another in its place, now and then.
    pub fn spoil(&mut self, text: &str) -> String {
        let mut all: Vec<_> = text.chars().collect();
        let at = self.below(all.len().max(1));
        match self.below(8) {
            0 => all.truncate(at),
            1 if !all.is_empty() => drop(all.remove(at)),
            2 if !all.is_empty() => all[at] = self.one(&['"', '}', '-', '9', 'é', '\u{1f375}']),
            _ => {}
        }
        all.into_iter().collect()
    }

    /// Puts something else for one of the things in it, however deep.
    pub fn swap(&mut self, it: &mut Json) {
        match it {
            Json::List(all) if !all.is_empty() && self.below(5) > 0 => {
                let at = self.below(all.len());
                self.swap(&mut all[at]);
            }
            Json::Map(all) if !all.0.is_empty() && self.below(8) > 0 => {
                let at = self.below(all.0.len());
                self.swap(&mut all.0[at].1);
            }
            _ => {
                const ODD: [&str; 14] = [
                    "null",
                    "0",
                    "-1",
                    "1.5e300",
                    "9223372036854775807",
                    "-9223372036854775808",
                    "\"\"",
                    "\"../é/\"",
                    "\"\\ud800\"",
                    "[]",
                    "{}",
                    "[null]",
                    "true",
                    "{\"s\":1}",
                ];
                *it = Json::read(ODD[self.below(ODD.len())]).unwrap();
            }
        }
    }

    /// One of these with a few things in it swapped.
    fn odd(&mut self, from: &Json) -> Json {
        let mut it = from.clone();
        for _ in 0..1 + self.below(3) {
            self.swap(&mut it);
        }
        it
    }
}

#[test]
fn odd_words_are_read_or_refused() {
    let mut dice = Dice(1);
    for case in ["requests", "answers", "deals", "parcels", "kept", "logs", "pins"] {
        let Some(cases) = FILE.get(case).and_then(Json::list) else { continue };
        for from in cases {
            for _ in 0..200 / cases.len().max(1) + 2 {
                let it = dice.odd(from);
                let _ =
                    (Info::read(&it).write(), Page::read(&it), Pin::read(&it), Entry::read(&it, "r"), Entry::of(&it, &[1], Some(it.clone()), "r"));
                let _ = (deals::links(&it, it.map().unwrap_or(&Map::default())), deals::views(&it, &[1; 32]));
            }
        }
    }
    let entry = json!({"s": 1, "by": "aa", "at": 5, "op": json!({"t": "add", "f": json!({"id": "a".repeat(32), "n": "a", "z": 5})})});
    let info = json!({"seq": 1, "used": 5, "quota": 9, "maxFile": 5, "files": 1, "parts": json!([json!({"id": "a", "by": "b", "z": 1})])});
    let whole = json!({"seq": 1, "log": json!([entry.clone(), entry]), "sa": 0, "info": info, "n": 5});
    let line = json!({"n": 5, "log": at(&whole, "log").clone(), "info": Json::Null});
    for _ in 0..5000 {
        let (whole, line) = (dice.odd(&whole).to_string(), dice.odd(&line).to_string());
        if let Some((kept, mut files)) = kept::read(&dice.spoil(&whole), Some(&dice.spoil(&line)), "r") {
            assert!((1..).zip(&kept.log).all(|(n, it)| it.seq == n));
            List::read(&kept.log, "", &own(), kept.strict_after);
            files.next(&kept, 7);
        }
    }
}

#[test]
fn an_odd_queue_and_an_odd_record_are_read_or_refused() {
    let mut dice = Dice(2);
    let queue = json!([json!({
        "c": json!({"s": SEED}), "p": "/a", "n": "a.png", "z": 600_000, "m": "image/png", "d": "a/b", "own": 1, "h": "0".repeat(64),
        "k": "A".repeat(43) + "=", "x": "AAAAAAAAAAA=", "b": "1".repeat(32), "mt": 5, "th": "AAAA", "w": 5, "ht": 5, "err": "no", "nr": 1,
    })]);
    let step = json!({"z": 1, "m": 2, "id": "i", "h": "aa", "k": "j", "a": 5});
    let record = json!({"v": 1, "root": "r", "n": "m", "files": json!({"a": step.clone(), "b/c": step.clone()})});
    let line = json!({"a": Json::Null, "../d": step});
    for _ in 0..1000 {
        let queue = dice.odd(&queue).to_string();
        let mut device = Device::new(own());
        device.uploads = Uploads::read(&dice.spoil(&queue));
        let ids: Vec<_> = device.uploads.all.iter().map(|it| it.id).collect();
        ids.into_iter().for_each(|it| device.uploads.retry(it, device.now));
        device.files.insert("/a".into(), (vec![1; 10], 5));
        device.settle();
        device.uploads.keep(5);

        let (record, line) = (dice.odd(&record).to_string(), dice.odd(&line).to_string());
        let journal = format!("m\n{line}\n{}", dice.spoil(&line));
        let record = Record::read("r", Some(&dice.spoil(&record)), Some(journal.as_bytes()));
        let mut pass = Pass::new("é", Seen::default(), record, &Said::default());
        assert_eq!(pass.todo().last(), Some(&sync::Do::Over));
    }
}

/// Whatever a relay answers, each file is up in the end, or the person is told; and once it answers as it should again,
/// everything goes on.
#[test]
fn a_relay_that_answers_anything_only_holds_things_up() {
    let mut done = 0;
    for n in 0..24 {
        let mut device = Device::new(own());
        device.relay.others(n % 7);
        device.relay.odd = Some(Dice(n as u64));
        let ids = [device.add("a.bin", 270_000, false), device.add("b.png", 10, n % 2 == 0), device.add("c.bin", 0, true)];
        device.space.show(true, device.with());
        for step in 0..12 {
            if step == 5 {
                let blob = device.up.first().map_or_else(|| "none".into(), |it| it.id.clone());
                device.space.write(Op::Delete(blob), device.with());
                device.space.heard(i64::from(n as u8), device.with());
            }
            device.settle();
            device.now += 4_000;
            device.space.pass(device.with());
            device.uploads.pass(device.now);
        }
        device.relay.odd = None;
        for _ in 0..2 {
            for id in ids {
                device.uploads.retry(id, device.now);
            }
            for _ in 0..90 {
                device.settle();
                device.now += 5_000;
                device.space.pass(device.with());
                device.uploads.pass(device.now);
            }
        }
        assert!(device.uploads.all.iter().all(|it| matches!(it.state, State::Failed { again: false, .. })), "{n}");
        assert!(device.space.trouble.is_none() && device.space.seq() == device.relay.log.len() as i64, "{n}");
        done += device.up.len();
    }
    assert!(done > 65, "{done}");
}

#[test]
fn a_folder_that_changes_all_the_time_is_never_written_over() {
    let mut dice = Dice(4);
    let paths = ["a", "A", "b/c", "b", "../x", "/", "", ".h/x", "con", "é", "a/b/c/d/e/f/g/h/i/j", ".ghost-deleted/a"];
    for _ in 0..3000 {
        let stamp = |dice: &mut Dice| Stamp { size: dice.one(&[0, 1, 5, i64::MAX, -1]), modified: dice.one(&[0, 1, i64::MIN]) };
        let mut here = HashMap::new();
        for path in paths {
            if dice.below(3) == 0 {
                here.insert(path.to_owned(), stamp(&mut dice));
            }
        }
        let there: Vec<_> = (0..dice.below(9))
            .map(|_| There {
                id: dice.one(&["", "i", "j", "k"]).into(),
                path: dice.one(&paths).into(),
                size: dice.one(&[0, 1, i64::MAX]),
                sha: dice.one(&["", "aa", "bb"]).into(),
                at: dice.one(&[0, 5, i64::MIN, i64::MAX]),
            })
            .collect();
        let step = |dice: &mut Dice| {
            let (size, modified, id, sha) = (dice.one(&[0, 1]), dice.one(&[0, 1]), dice.one(&["", "i", "j"]), dice.one(&["", "aa"]));
            json!({"z": size, "m": modified, "id": id, "h": sha, "a": 5})
        };
        let mut files = Map::default();
        for path in paths {
            if dice.below(2) == 0 {
                files.set(path, step(&mut dice));
            }
        }
        let record = Record::read("r", Some(&json!({"files": files}).to_string()), None);
        let seen = Seen {
            here: here.clone(),
            there,
            largest: dice.one(&[None, Some(1)]),
            free: dice.one(&[None, Some(2), Some(i64::MIN)]),
            ..Seen::default()
        };
        let mut pass = Pass::new(dice.one(&["a", "../", ""]), seen, record, &Said::default());
        let mut is_over = false;
        for _ in 0..500 {
            for it in pass.todo() {
                let not = dice.one(&[Not::Stop, Not::Taken, Not::Left(Left::InUse)]);
                let made = sync::Made { stamp: stamp(&mut dice), sha: dice.one(&["aa", "bb"]).into() };
                match it {
                    sync::Do::Keep(_) if dice.below(9) == 0 => pass.not_kept(),
                    sync::Do::Keep(_) => {}
                    sync::Do::Hash(path) => {
                        assert!(here.contains_key(&path));
                        pass.hashed(dice.one(&[None, Some("aa"), Some("bb"), Some("")]));
                    }
                    sync::Do::Send(path) => {
                        assert!(here.contains_key(&path));
                        let it = There { id: "n".into(), path, size: 1, sha: "aa".into(), at: 9 };
                        let done = [Err(not), Ok((None, None)), Ok((None, Some(made.clone()))), Ok((Some(it), Some(made)))];
                        pass.sent(dice.one(&done));
                    }
                    sync::Do::Bring { to, over, .. } => {
                        // Nothing goes out of the folder, into a hidden one, or over anything but what was seen there.
                        assert!(to.iter().all(|it| !it.is_empty() && it.split('/').all(|it| !it.is_empty() && !it.starts_with('.') && it != "con")));
                        assert!(over.is_none_or(|it| to.len() == 1 && here.get(&to[0]) == Some(&it)));
                        pass.brought(dice.one(&[Ok(made), Err(not)]));
                    }
                    sync::Do::Remove(_) => pass.removed(dice.one(&[Ok(true), Ok(false), Err(not)])),
                    sync::Do::Aside { path, stamp, to } => {
                        assert!(here.get(&path) == Some(&stamp) && to.iter().all(|it| it.starts_with(".ghost-deleted/")));
                        pass.moved(dice.one(&[Ok(()), Err(not)]));
                    }
                    sync::Do::Over => is_over = true,
                }
            }
            if is_over {
                break;
            }
        }
        assert!(is_over && pass.left() == 0);
    }
}

#[test]
fn an_odd_packet_from_nearby_does_nothing() {
    const NOW: i64 = 1_000_000;
    let mut dice = Dice(5);
    let (maya, sam) = ("1".repeat(32), "2".repeat(32));
    let (mut here, mut theirs) = (Drop::new(&maya, &"3".repeat(32), false), Drop::new(&sam, &"4".repeat(32), false));
    let (mut arrived, mut packets) = (0, Vec::new());
    for n in 0..500 {
        let now = NOW + n * 1_000;
        here.offer(&sam, Some(json!({"text": "a"})), now);
        theirs.offer(&maya, Some(json!({"text": "b"})), now);
        for _ in 0..4 {
            for (from, to, name) in [(0, &mut here, &maya), (1, &mut theirs, &sam)] {
                for it in to.todo() {
                    match it {
                        Hand::Send { packet, .. } => packets.push((from, name.clone(), packet)),
                        Hand::Arrived { .. } => arrived += 1,
                        _ => {}
                    }
                }
            }
            for (from, name, packet) in std::mem::take(&mut packets) {
                let to = if from == 0 { &mut theirs } else { &mut here };
                to.receive(&name, &dice.odd(&packet), now);
                to.receive(&dice.spoil(&name), &packet, now);
            }
        }
    }
    assert!(arrived > 200);
    here.close();
    assert!(here.wake().is_none());
}

#[test]
fn an_odd_film_is_looked_into_and_left() {
    let mut dice = Dice(6);
    for case in all("inside") {
        let whole = film(&list(case)[0]);
        for _ in 0..40 {
            let mut file = whole.clone();
            for _ in 0..1 + dice.below(4) {
                if !file.is_empty() {
                    let at = dice.below(file.len());
                    file[at] = dice.one(&[0, 1, 8, 0x7f, 0xff]);
                }
            }
            let mut reads = 0;
            inside(|from, len| {
                reads += 1;
                assert!(reads < 5000 && len <= 1 << 20);
                let from = usize::try_from(from).unwrap().min(file.len());
                Some(file[from..(from + len).min(file.len())].to_vec())
            });
        }
    }
}
