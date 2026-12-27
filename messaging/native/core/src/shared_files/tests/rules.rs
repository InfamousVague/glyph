//! What must hold of the engines, one rule at a time.
use super::super::client::{Answer, Body, Refusal, Why};
use super::super::downloads::{self, Downloads, Fault, ways};
use super::super::drop::{Arrived, Do as Hand, Drop};
use super::super::list::{Op, Rules, Trust, check as check_entry, signed, to_sign};
use super::super::log::{Do, Space, With, read_told, told};
use super::super::sync::{self, Folder, Left, Never, Pass, Record, Report, Said, Seen, Stamp, There, Turns};
use super::super::uploads::{self, New, State, Step, Stop, Uploads};
use super::super::{CHUNK, Place, TAG, sealed_size};
use super::relay::{Device, FILE, Relay, SEED, own, owner, roster};
use super::{at, list, text};
use crate::circles::keys::{Circle, CircleKeys, Purpose};
use crate::crypto::{BOUND, name_of, public_key, seal, sha256, sign, unseal};
use crate::files::{SealedFile, hex, open_chunks, seal_chunks};
use crate::json;
use crate::json::{Json, Map};
use crate::spaces::file::File;
use crate::spaces::unhex;
use crate::text::base64;
use std::collections::{HashMap, HashSet};

fn fault(on: &str, nth: i64, how: Json) -> Json {
    let Json::Map(mut how) = how else { panic!() };
    how.set("on", on);
    how.set("nth", nth);
    how.into()
}

fn json(text: &str) -> Json {
    Json::read(text).unwrap()
}

fn answer(status: i64, body: &str) -> Answer {
    Answer { status, body: body.into(), pause: None }
}

// --- the list ---

#[test]
fn an_entry_is_signed_again_sixteen_times_and_no_more() {
    for (clashes, goes_in) in [(16, true), (17, false)] {
        let mut device = Device::new(own());
        // Before each write reaches the relay, someone else's does.
        device.relay.faults = (1..=clashes).map(|nth| fault("POST log", nth, json!({"others": 1}))).collect();
        let number = device.space.write(Op::Folder("a".into()), device.with());
        let begun = device.now;
        for _ in 0..8 {
            device.settle();
        }
        assert_eq!(device.written[&number], goes_in);
        // It waits a little of its own each time, so that two devices don't meet for ever.
        assert!(device.now > begun);
    }
}

#[test]
fn a_new_roster_goes_in_the_log_before_what_is_written_under_it() {
    let mut device = Device::new(own());
    device.space.write(Op::Folder("a".into()), device.with());
    device.settle();
    // At once, with nothing to write: someone put down may not go on by the roster from before.
    device.space.rules(roster(), device.with());
    device.settle();
    device.space.write(Op::Folder("b".into()), device.with());
    device.settle();
    assert_eq!(kinds(&device.relay), ["dir", "roster", "dir"]);
    assert_eq!((device.space.list.revision, device.told.clone()), (1, vec![1, 3]));
    // The one it has already is not said again.
    device.restart();
    device.space.rules(roster(), device.with());
    device.settle();
    assert_eq!(kinds(&device.relay).len(), 3);
}

fn kinds(relay: &Relay) -> Vec<String> {
    let read = |sealed: &[u8]| json(&String::from_utf8(unseal(&relay.key, BOUND, sealed).unwrap()).unwrap());
    relay.log.iter().map(|it| text(at(&read(&it.1), "t")).into()).collect()
}

#[test]
fn a_reset_is_visible_before_the_first_replacement_page_returns() {
    let mut device = Device::new(own());
    device.relay.others(2);
    device.space.read(device.with());
    device.settle();
    assert_eq!(device.space.seq(), 2);

    device.space.read(device.with());
    let request = device.space.todo().into_iter().find_map(|it| match it {
        Do::Ask { number, .. } => Some(number),
        _ => None,
    });
    device.space.answered(request.unwrap(), &answer(200, r#"{"seq":0,"ops":[]}"#), device.with());
    let actions = device.space.todo();
    assert_eq!(device.space.seq(), 0);
    assert!(actions.iter().any(|it| matches!(it, Do::Changed)));
    assert!(actions.iter().any(|it| matches!(it, Do::Ask { .. })));
}

#[test]
fn a_log_with_an_entry_missing_counts_for_nothing() {
    let mut device = Device::new(own());
    device.relay.others(2);
    let mut lines = list(at(&json(&asked(&mut device.relay, 0)), "ops")).to_vec();
    lines.remove(0);
    let gap = json!({"ops": lines, "seq": 2, "info": json!({"seq": 2})});
    device.relay.faults = vec![fault("GET log", 2, json!({"status": 200, "body": gap}))];
    device.space.show(true, device.with());
    device.settle();
    assert_eq!((device.space.seq(), device.space.trouble.clone()), (0, Some(Why::Strange.into())));
    // It is read again later, as any list on a screen is.
    device.now += 45_000;
    device.space.pass(device.with());
    device.settle();
    assert_eq!((device.space.seq(), device.space.trouble.clone()), (2, None));
}

fn asked(relay: &mut Relay, after: i64) -> String {
    String::from_utf8(relay.answer(&super::super::client::Request::log(after), None).body).unwrap()
}

/// Does what a space alone asks for, with these keys of its circle.
fn settle(space: &mut Space, relay: &mut Relay, private: &[u8], with: With) -> Vec<Do> {
    let mut rest = Vec::new();
    for _ in 0..1000 {
        let todo = space.todo();
        if todo.is_empty() {
            return rest;
        }
        for it in todo {
            match it {
                Do::Ask { number, request } => space.answered(number, &relay.answer(&request, None), with),
                Do::Sign { number, words } => space.signed(number, Some(&sign(private, &words).unwrap()), with),
                it => rest.push(it),
            }
        }
    }
    panic!("it goes on for ever");
}

#[test]
fn the_first_file_in_a_new_circle_needs_no_other_device() {
    use crate::shared_files::device::{DeferredFiles, files_begin_space, files_circles_ready};
    use crate::shared_files::list::Listed;
    use crate::shared_files::store::{FileWatchEvent, files_watch};

    // Opening Files can race startup. The pending read needs to run when this
    // device's circles register, even if no peer ever sends a key.
    let seed = "3686fd7567124fdd77e4f14bdf1006429f504c6da535c15960bf0c6baabdcd07";
    let start = |ready| files_begin_space(false, Some(seed), true, ready, false, 0);
    let early = start(false);
    let watch = files_watch(None, FileWatchEvent::Open, 1000);
    let watch = files_watch(Some(watch), FileWatchEvent::Keys, 1000);
    let work = files_circles_ready(vec![DeferredFiles { deferred: early.defer, circle: early.group.is_some(), waiting: watch.waiting }]);
    assert_eq!(work.len(), 1);
    assert!(work[0].refresh);
    let ready = start(true);
    assert!(!ready.defer);
    assert_eq!(ready.group.as_deref(), Some(seed));

    let (private, owner) = owner();
    let by = public_key(&private).unwrap();
    let mut relay = Relay::new(&name_of(&by).unwrap(), &Place::of(SEED).unwrap().key);
    let fresh = |key| Space::new(Place::of(SEED).unwrap(), &owner, key, Some("ab".into()), own(), None);
    let keys = CircleKeys::read("", "aa", 1000).unwrap();
    let with = With { now: 1000, circle: Some((seed, Some(&keys))) };
    let mut space = fresh(by);
    space.read(with);
    assert!(!settle(&mut space, &mut relay, &private, with).contains(&Do::NeedsKey));
    let (file, ..) = sealed(10, 4096);
    let entry = Listed { file: file.clone(), by: space.me.clone(), by_name: "Sam".into(), at: 1000, verified: true };
    space.write(Op::Add(entry.into()), with);
    assert!(!settle(&mut space, &mut relay, &private, with).contains(&Do::NeedsKey));
    assert_eq!((space.seq(), relay.log.len()), (1, 1));

    // At epoch zero a new reader with just the link can open that same log.
    let other = CircleKeys::read("", "bb", 1001).unwrap();
    let member = [2; 32];
    let mut reader = fresh(public_key(&member).unwrap());
    let with = With { now: 1001, circle: Some((seed, Some(&other))) };
    reader.read(with);
    settle(&mut reader, &mut relay, &member, with);
    assert_eq!((reader.seq(), reader.needs_key), (1, false));
    assert_eq!(reader.list.files().next().unwrap().file, file);
}

#[test]
fn reading_stops_before_an_entry_whose_key_is_on_its_way() {
    let (private, owner) = owner();
    let by = public_key(&private).unwrap();
    let place = Place::of(SEED).unwrap();
    let circle_seed = "3686fd7567124fdd77e4f14bdf1006429f504c6da535c15960bf0c6baabdcd07";
    let admins = [name_of(&by).unwrap()];
    let circle = Circle { seed: circle_seed, key: &[7; 32], admins: &admins, generation: 1 };
    let mut keys = CircleKeys::read("", "aa", 1000).unwrap();
    let draft = keys.new_key(&circle, &by, 1000).unwrap();
    let signature = sign(&private, draft.words().as_bytes()).unwrap();
    let made = keys.made(draft, &signature, 1000).unwrap();
    // Another device has heard that there is a new key, and hasn't got it.
    let mut without = CircleKeys::read("", "bb", 1000).unwrap();
    without.take(&circle, &admins[0], &made.epoch.said(), 1000);
    assert!(without.lacking(circle_seed));

    let mut relay = Relay::new(&admins[0], &place.key);
    relay.others(1);
    let entry = |name: &str| json!({"t": "dir", "d": name}).to_string();
    relay.log.push(("x".into(), keys.seal(circle_seed, &place.key, Purpose::Files, entry("late").as_bytes()).unwrap()));
    relay.others(1);
    let mut space = Space::new(place, &owner, by, Some("ab".into()), own(), None);
    let mut with = With { now: 1000, circle: Some((circle_seed, Some(&without))) };
    space.read(with);
    let done = settle(&mut space, &mut relay, &private, with);
    // Nothing after it is taken out of its order, and nothing goes missing without a word.
    assert_eq!((space.seq(), space.needs_key, space.wake()), (1, true, None));
    assert!(done.contains(&Do::NeedsKey));
    // Nor is anything written that others could read with the key from before.
    let number = space.write(Op::Folder("new".into()), with);
    assert!(settle(&mut space, &mut relay, &private, with).contains(&Do::NotWritten(number, Why::Unreached.into())));
    with.circle = Some((circle_seed, Some(&keys)));
    space.read(with);
    settle(&mut space, &mut relay, &private, with);
    assert_eq!((space.seq(), space.needs_key), (3, false));
    assert_eq!(space.list.folders.iter().collect::<Vec<_>>(), ["late", "o0", "o1"]);
    space.write(Op::Folder("new".into()), with);
    settle(&mut space, &mut relay, &private, with);
    assert!(space.list.folders.contains("new") && relay.log[3].1.starts_with(b"GE1"));
}

#[test]
fn an_entry_sealed_with_what_nobody_named_is_passed_over() {
    let (private, owner) = owner();
    let place = Place::of(SEED).unwrap();
    let mut relay = Relay::new("me", &place.key);
    relay.log.push(("x".into(), [b"GE1\0\0\0\x09".to_vec(), vec![3; 60]].concat()));
    relay.others(1);
    let keys = CircleKeys::read("", "aa", 1000).unwrap();
    let mut space = Space::new(place, &owner, public_key(&private).unwrap(), Some("ab".into()), own(), None);
    let with = With { now: 1000, circle: Some((SEED, Some(&keys))) };
    space.read(with);
    settle(&mut space, &mut relay, &private, with);
    assert_eq!((space.seq(), space.list.folders.len(), space.needs_key), (2, 1, false));
}

#[test]
fn a_circle_can_resume_from_the_first_entry_when_its_store_opens() {
    let (private, owner) = owner();
    let by = public_key(&private).unwrap();
    let place = Place::of(SEED).unwrap();
    let seed = "3686fd7567124fdd77e4f14bdf1006429f504c6da535c15960bf0c6baabdcd07";
    let admins = [name_of(&by).unwrap()];
    let circle = Circle { seed, key: &[7; 32], admins: &admins, generation: 1 };
    let mut keys = CircleKeys::read("", "aa", 1000).unwrap();
    let draft = keys.new_key(&circle, &by, 1000).unwrap();
    let signature = sign(&private, draft.words().as_bytes()).unwrap();
    keys.made(draft, &signature, 1000).unwrap();
    let mut relay = Relay::new(&admins[0], &place.key);
    for name in ["one", "two"] {
        let entry = json!({"t": "dir", "d": name}).to_string();
        relay.log.push(("x".into(), keys.seal(seed, &place.key, Purpose::Files, entry.as_bytes()).unwrap()));
    }
    let mut space = Space::new(place, &owner, by, Some("ab".into()), own(), None);
    let mut with = With { now: 1000, circle: Some((seed, None)) };
    space.read(with);
    assert!(settle(&mut space, &mut relay, &private, with).contains(&Do::NeedsKey));
    assert_eq!((space.seq(), space.needs_key), (0, true));
    let number = space.write(Op::Folder("later".into()), with);
    assert!(settle(&mut space, &mut relay, &private, with).contains(&Do::NotWritten(number, Why::Unreached.into())));
    assert_eq!((space.seq(), relay.log.len()), (0, 2));
    with.circle = Some((seed, Some(&keys)));
    space.read(with);
    settle(&mut space, &mut relay, &private, with);
    assert_eq!((space.seq(), space.needs_key), (2, false));
    assert_eq!(space.list.folders.iter().collect::<Vec<_>>(), ["one", "two"]);
}

#[test]
fn a_relay_is_left_alone_as_long_as_it_asks_and_no_longer_than_five_minutes() {
    for (pause, waits) in [(20, 20_000), (1_000_000, 300_000), (-5, 0)] {
        let mut device = Device::new(own());
        device.relay.faults = vec![fault("PUT space", 1, json!({"status": 429, "pause": pause})), fault("PUT space", 2, json!({"status": 429}))];
        device.space.show(true, device.with());
        device.settle();
        assert_eq!(device.space.trouble.as_ref().map(|it| it.why.clone()), Some(Why::Slow));
        let wake = device.space.wake().unwrap() - device.now;
        assert_eq!(wake, waits.max(10_000));
        device.space.read(device.with());
        assert_eq!(device.space.todo().len(), usize::from(waits == 0), "nothing is asked meanwhile");
    }
}

#[test]
fn what_others_say_is_read_once_and_what_they_make_up_too() {
    let mut device = Device::new(own());
    device.relay.others(1);
    device.space.heard(1, device.with());
    device.settle();
    assert_eq!(device.space.seq(), 1);
    for seq in [1, 0, -7, i64::MIN] {
        device.space.heard(seq, device.with());
        assert!(device.space.todo().is_empty());
    }
    // Said while a page is on its way, it is read again after; and what no log has got to makes one reading, not many.
    let before = device.relay.asked.len();
    device.space.read(device.with());
    device.space.heard(i64::MAX, device.with());
    device.settle();
    assert_eq!(device.relay.asked.len(), before + 2);
    assert_eq!((read_told(&told(7)), read_told(&json!({"t": "files"})), read_told(&json!({"t": "x"}))), (Some(7), Some(i64::MAX), None));
}

#[test]
fn a_file_goes_from_the_relay_once_it_is_off_the_list() {
    let mut device = Device::new(own());
    let id = device.add("a.bin", 10, false);
    device.settle();
    assert!(matches!(device.uploads.get(id).unwrap().state, State::Done { .. }));
    let blob = device.up[0].id.clone();
    // Where the entry isn't taken, the file stays.
    device.relay.faults = vec![fault("POST log", 2, json!({"status": 403}))];
    device.space.write(Op::Delete(blob.clone()), device.with());
    device.settle();
    assert!(device.relay.blobs.contains_key(&blob) && device.space.list.get(&blob).is_some());
    device.space.write(Op::Delete(blob.clone()), device.with());
    device.settle();
    assert!(device.relay.blobs.is_empty() && device.space.list.get(&blob).is_none());
}

#[test]
fn a_part_that_nothing_sends_can_be_let_go_by_who_may() {
    let part = |id: char, by: &str| json!({"id": id.to_string().repeat(32), "by": by, "z": 100, "h": 5, "at": 1});
    let mut device = Device::new(Rules::Own(None));
    let me = device.space.me.clone();
    let parts = json!([part('a', &me), part('b', "other"), part('c', &me)]);
    device.relay.faults = vec![fault("PUT space", 1, json!({"status": 200, "body": json!({"seq": 0, "parts": parts.clone()})}))];
    device.relay.faults.push(fault(
        "GET log",
        1,
        json!({"status": 200, "body": json!({"ops": Vec::<Json>::new(), "seq": 0, "info": json!({"seq": 0, "parts": parts})})}),
    ));
    device.space.read(device.with());
    device.settle();
    let going = "c".repeat(32);
    let left: Vec<_> = device.space.unfinished(&HashSet::from([&*going])).iter().map(|it| it.id.clone()).collect();
    assert_eq!(left, ["a".repeat(32), "b".repeat(32)]);
    left.iter().for_each(|it| device.space.let_go(it));
    let asked: Vec<_> = device.space.todo();
    assert!(matches!(&asked[..], [Do::Ask { request, .. }] if request.path.ends_with(&left[0])), "someone else's is not this person's to let go");
}

#[test]
fn a_list_is_kept_and_goes_on_from_there() {
    let mut device = Device::new(own());
    device.relay.others(5);
    device.space.read(device.with());
    device.settle();
    device.restart();
    assert_eq!((device.space.seq(), device.space.list.folders.len()), (5, 5));
    device.relay.others(1);
    let before = device.relay.asked.len();
    device.space.read(device.with());
    device.settle();
    assert_eq!((device.space.seq(), device.relay.asked.len()), (6, before + 2));
}

#[test]
fn an_answer_nobody_waits_for_does_nothing() {
    let mut device = Device::new(own());
    device.space.read(device.with());
    let Do::Ask { number, .. } = device.space.todo().remove(0) else { panic!() };
    for other in [0, number + 1, u64::MAX] {
        device.space.answered(other, &answer(200, r#"{"seq": 9}"#), device.with());
        device.space.signed(other, Some(&[1; 64]), device.with());
    }
    assert!(device.space.todo().is_empty() && device.space.info().is_none());
}

// --- going up ---

#[test]
fn a_photo_in_a_chat_never_waits_behind_a_film() {
    let mut device = Device::new(own());
    let ids = [device.add("a.bin", 600_000, false), device.add("b.bin", 10, false), device.add("c.bin", 10, true), device.add("d.bin", 10, true)];
    let going = |device: &Device| ids.map(|id| device.uploads.get(id).unwrap().state == State::Going);
    assert_eq!(going(&device), [true, false, true, false]);
    device.settle();
    assert_eq!(device.up.len(), 4);
    // A chat's file is in no list, and not kept: its message asks for it again.
    assert_eq!(device.space.list.files().count(), 2);
}

#[test]
fn an_upload_goes_on_from_a_queue_that_the_dart_kept() {
    // One that had been sent whole, but for the relay's last word: here the relay has lost the most of it since.
    let case = list(at(&FILE, "cases")).iter().find(|it| it.to_string().contains(r#"["restart"]"#)).unwrap();
    let queue = text(&list(&list(at(case, "came"))[0])[3]);
    let mut device = Device::new(own());
    device.add("f0.bin", 600_000, false);
    let words = device.files["/tmp/x/f0.bin"].0.clone();
    device.queue = queue.into();
    let kept = list(&json(queue))[0].clone();
    let [key, prefix] = ["k", "x"].map(|it| base64::decode(text(at(&kept, it))).unwrap());
    let blob = text(at(&kept, "b"));
    let sealed = SealedFile { key: &key, prefix: &prefix, id: blob, size: 600_000, chunk: CHUNK as u32 };
    let mut all = seal_chunks(sealed.clone(), 0, &words);
    // It stops in the middle of a chunk.
    all.truncate(300_000);
    device.relay.blobs.insert(blob.into(), (sealed_size(600_000, CHUNK), all, false));
    device.restart();
    let id = device.uploads.all[0].id;
    device.settle();
    assert!(matches!(device.uploads.get(id).unwrap().state, State::Done { .. }));
    assert_eq!(open_chunks(sealed, 0, &device.relay.blobs[blob].1).unwrap(), words);
    assert!(!device.relay.asked.contains(&"POST blobs".to_owned()) && device.queue == "[]");
}

#[test]
fn a_queue_keeps_what_a_newer_version_put_there() {
    let kept = json!([json!({"c": json!({"s": SEED, "q": 1}), "p": "/a", "n": "a", "z": 5, "m": "x/y", "new": json!([1, 2])})]).to_string();
    let mut uploads = Uploads::read(&kept);
    uploads.keep(5);
    assert!(matches!(&uploads.todo()[..], [uploads::Do::Keep { queue, .. }] if *queue == kept));
}

/// One upload, taken as far as its first piece on its way.
fn sending(device: &mut Device, size: i64) -> u64 {
    device.relay.faults = vec![fault("PUT blob", 1, json!({"status": 503}))];
    let id = device.add("a.bin", size, false);
    device.settle();
    id
}

#[test]
fn an_upload_waits_longer_each_time_and_a_minute_at_most() {
    let mut device = Device::new(own());
    let id = sending(&mut device, 10);
    device.relay.faults = (1..9).map(|nth| fault("GET state", nth, json!({"status": 503}))).collect();
    let mut waits = Vec::new();
    for _ in 0..7 {
        let State::Waiting { until, .. } = device.uploads.get(id).unwrap().state else { panic!() };
        waits.push((until - device.now + 500) / 1000);
        device.now = until;
        device.uploads.pass(until);
        device.settle();
    }
    assert_eq!(waits.iter().map(|it| it + 2).map(|it| it / 5 * 5).collect::<Vec<_>>(), [5, 10, 20, 40, 60, 60, 60]);
    // The person needn't wait for it.
    device.relay.faults.clear();
    device.uploads.retry(id, device.now);
    device.settle();
    assert_eq!(device.up.len(), 1);
}

#[test]
fn a_relay_that_says_to_slow_down_is_waited_for() {
    let mut device = Device::new(own());
    device.relay.faults = vec![fault("PUT blob", 1, json!({"status": 429, "pause": 30}))];
    let id = device.add("a.bin", 10, false);
    device.settle();
    let State::Waiting { why: Why::Slow, until } = device.uploads.get(id).unwrap().state else { panic!() };
    assert!((27_000..=30_000).contains(&(until - device.now)));
    // Being there again is not being done with what it is slow for.
    device.uploads.back(device.now);
    assert!(matches!(device.uploads.get(id).unwrap().state, State::Waiting { .. }));
    device.now = until;
    device.uploads.pass(until);
    device.settle();
    assert_eq!(device.up.len(), 1);
}

#[test]
fn a_relay_that_is_there_again_is_asked_at_once() {
    let mut device = Device::new(own());
    let id = sending(&mut device, 10);
    device.uploads.back(device.now);
    device.settle();
    assert!(matches!(device.uploads.get(id).unwrap().state, State::Done { .. }));
}

#[test]
fn a_place_on_the_relay_has_a_key_of_its_own() {
    let mut device = Device::new(own());
    let id = sending(&mut device, 10);
    let key = |device: &Device| device.uploads.get(id).unwrap().sealed().unwrap().key.to_vec();
    let before = key(&device);
    device.uploads.retry(id, device.now);
    device.relay.blobs.clear();
    device.settle();
    assert!(key(&device) != before && device.up.len() == 1);
}

#[test]
fn an_upload_told_to_go_back_looks_at_its_file_again() {
    let mut device = Device::new(own());
    let id = sending(&mut device, 600_000);
    // In place, with the same size and time; and the relay says it has nothing of it, whatever it had.
    device.files.values_mut().for_each(|it| it.0[3] ^= 1);
    device.uploads.retry(id, device.now);
    device.settle();
    assert_eq!(device.uploads.get(id).unwrap().state, State::Failed { why: Stop::Changed, again: false });
    assert!(device.relay.blobs.values().all(|it| it.1.is_empty()));
}

#[test]
fn a_relay_that_never_has_what_it_was_sent_is_given_up() {
    let mut device = Device::new(own());
    device.relay.faults = (1..100).map(|nth| fault("PUT blob", nth, json!({"status": 409, "body": json!({"have": 0})}))).collect();
    let id = device.add("a.bin", 10, false);
    device.settle();
    assert!(matches!(&device.uploads.get(id).unwrap().state, State::Failed { why: Stop::Relay(Refusal { why: Why::Moved, .. }), again: true }));
    assert_eq!(device.relay.asked.iter().filter(|it| *it == "PUT blob").count(), 17);
    // Nor does one get anywhere that takes it and says that it has no more than before, or more than there is.
    for have in [0, -1, 27] {
        let mut device = Device::new(own());
        device.relay.faults = vec![fault("PUT blob", 1, json!({"status": 200, "body": json!({"have": have})}))];
        let id = device.add("a.bin", 10, false);
        device.settle();
        assert_eq!(device.uploads.get(id).unwrap().state, State::Failed { why: Stop::Relay(Why::Strange.into()), again: true });
    }
}

#[test]
fn a_file_that_has_no_room_is_not_begun() {
    let info =
        |used: i64, quota: i64, largest: i64| json!({"status": 200, "body": json!({"seq": 0, "used": used, "quota": quota, "maxFile": largest})});
    // Twenty-six sealed bytes.
    for (info, why) in
        [(info(0, 0, 25), Some(Stop::TooBig(25))), (info(75, 100, 26), Some(Stop::Full)), (info(74, 100, 26), None), (info(9, 0, 0), None)]
    {
        let mut device = Device::new(own());
        device.relay.faults = vec![fault("PUT space", 1, info)];
        let id = device.add("a.bin", 10, false);
        device.settle();
        match why {
            Some(why) => assert_eq!(device.uploads.get(id).unwrap().state, State::Failed { why, again: false }),
            None => assert_eq!(device.up.len(), 1),
        }
        assert_eq!(device.relay.asked.contains(&"POST blobs".to_owned()), !device.up.is_empty());
    }
}

#[test]
fn an_upload_that_is_stopped_leaves_nothing_behind() {
    let mut device = Device::new(own());
    let id = sending(&mut device, 10);
    assert_eq!(device.relay.blobs.len(), 1);
    device.uploads.cancel(id, device.now);
    device.settle();
    assert!(device.relay.blobs.is_empty() && device.uploads.all.is_empty() && device.queue == "[]");
    // One that went with its space says nothing more to a relay.
    let mut device = Device::new(own());
    sending(&mut device, 10);
    device.uploads.leave(SEED, device.now);
    device.settle();
    assert!(device.relay.blobs.len() == 1 && device.uploads.all.is_empty() && device.queue == "[]");
}

#[test]
fn a_copy_the_app_made_is_let_go_and_a_persons_file_never() {
    for owned in [true, false] {
        let mut uploads = Uploads::read("");
        let new = New { space: json!({"s": SEED}), path: Some("/a".into()), name: "a", size: 1, folder: None, owned, chat: false };
        let id = uploads.add(new, 0);
        uploads.cancel(id, 0);
        assert_eq!(uploads.todo().contains(&uploads::Do::LetGo("/a".into())), owned);
    }
}

#[test]
fn a_file_waits_for_its_small_picture() {
    let mut uploads = Uploads::read("");
    let new = New { space: json!({"s": SEED}), path: Some("/a.png".into()), name: "a.png", size: 1, folder: None, owned: false, chat: true };
    let id = uploads.add(new, 0);
    uploads.looked(id, Some((1, 1)), 0);
    uploads.opened(SEED, Ok(&Default::default()), 0);
    uploads.hashed(id, Some("0".repeat(64)), 0);
    let last = |uploads: &mut Uploads| {
        uploads.todo().iter().rev().find_map(|it| if let uploads::Do::Ask { number, .. } = it { Some(*number) } else { None })
    };
    let number = last(&mut uploads).unwrap();
    uploads.answered(number, &answer(200, &json!({"id": "0".repeat(32)}).to_string()), 0);
    let numbers: Vec<_> =
        uploads.todo().iter().filter_map(|it| if let uploads::Do::Seal { number, .. } = it { Some(*number) } else { None }).collect();
    uploads.sealed(numbers[0], Some(("0".repeat(64), 17)), 0);
    let number = last(&mut uploads).unwrap();
    uploads.answered(number, &answer(200, r#"{"have": 17}"#), 0);
    let number = last(&mut uploads).unwrap();
    uploads.answered(number, &answer(200, "{}"), 0);
    assert_eq!(uploads.get(id).unwrap().step, Step::Picture);
    // One that is too large for an entry is left out.
    uploads.drawn(id, Some((vec![0; 18 * 1024 + 1], 4, 3)), 0);
    assert!(uploads.todo().iter().any(|it| matches!(it, uploads::Do::Up { file, .. } if file.thumb.is_none() && file.width == 0)));
}

#[test]
fn how_far_it_has_got_is_told_eight_times_a_second_at_most() {
    let mut uploads = Uploads::read("");
    let new = New { space: json!({"s": SEED}), path: None, name: "a", size: 1000, folder: None, owned: false, chat: false };
    let id = uploads.add(new, 0);
    uploads.looked(id, Some((1000, 1)), 0);
    uploads.opened(SEED, Ok(&Default::default()), 0);
    uploads.todo();
    let mut told = 0;
    for now in 10_000..11_000 {
        uploads.reading(id, now - 10_000, now);
        told += uploads.todo().iter().filter(|it| **it == uploads::Do::Moved).count();
        assert!(!uploads.todo().contains(&uploads::Do::Changed));
    }
    assert_eq!(told, 8);
}

// --- coming down ---

/// A file with its sealed bytes.
fn sealed(size: i64, chunk: i64) -> (File, Vec<u8>, Vec<u8>) {
    let words: Vec<u8> = (0..size).map(|i| (i * 7 + i / 251) as u8).collect();
    let said = json!({
        "id": "ab".repeat(16), "n": "a.bin", "z": size, "h": hex(&sha256(&words)), "c": chunk,
        "k": base64::encode(&[5; 32]), "p": base64::encode(&[6; 8]),
    });
    let file = File::read(&said).unwrap();
    let all = seal_chunks(SealedFile { key: &file.key, prefix: &file.prefix, id: &file.id, size, chunk: chunk as u32 }, 0, &words);
    (file, all, words)
}

/// What a download has written, and what it asked for.
struct Disk {
    downloads: Downloads,
    file: Vec<u8>,
    held: HashMap<u64, Vec<u8>>,
    asked: Vec<(i64, i64)>,
    here: usize,
    failed: Vec<Fault>,
    dropped: usize,
}

impl Disk {
    fn new(ways: usize) -> Self {
        let none = (HashMap::new(), Vec::new(), Vec::new());
        Self { downloads: Downloads::new(ways), file: Vec::new(), held: none.0, asked: none.1, here: 0, failed: none.2, dropped: 0 }
    }

    /// Does what is asked for; what is read is answered by `fault`, by how often there was a reading, or as it should be.
    /// The newest is answered first, so that lots come out of their order.
    fn run(&mut self, sealed: &[u8], now: i64, fault: impl Fn(usize) -> Option<Fault>) {
        let mut readings = Vec::new();
        loop {
            let todo = self.downloads.todo();
            if todo.is_empty() && readings.is_empty() {
                return;
            }
            for it in todo {
                match it {
                    downloads::Do::Begin(id) => self.downloads.begun(id, Some(self.file.len() as i64), now),
                    downloads::Do::Cut { length, .. } => self.file.truncate(length as usize),
                    downloads::Do::Read { number, download, request, first } => {
                        let (from, last) = request.range.map(|it| (it.0, it.1.unwrap())).unwrap();
                        assert_eq!(request.most(), last - from + 1);
                        self.asked.push((from, last));
                        let done = match fault(self.asked.len()) {
                            Some(why) => Err(why),
                            None => {
                                let file = self.downloads.get(download).unwrap().sealed();
                                open_chunks(file, first as u32, &sealed[from as usize..=last as usize]).ok_or(Fault::Shut)
                            }
                        };
                        readings.push((number, done));
                    }
                    downloads::Do::Write { number, .. } => {
                        self.file.extend(self.held.remove(&number).unwrap());
                        self.downloads.written(number, true, now);
                    }
                    downloads::Do::Forget(number) => {
                        self.held.remove(&number);
                        readings.retain(|it| it.0 != number);
                    }
                    downloads::Do::Hash(id) => self.downloads.hashed(id, Some(&hex(&sha256(&self.file)))),
                    downloads::Do::Place(id) => self.downloads.placed(id, true),
                    downloads::Do::Drop(_) => self.dropped += 1,
                    downloads::Do::Here(_) => self.here += 1,
                    downloads::Do::Failed(_, why) => self.failed.push(why),
                    downloads::Do::Changed | downloads::Do::Moved => {}
                }
            }
            assert!(self.downloads.all.iter().all(|it| it.done <= it.file.size));
            if let Some((number, done)) = readings.pop() {
                self.downloads.came(number, done.map(|it| drop(self.held.insert(number, it))), now);
            }
        }
    }
}

#[test]
fn a_file_comes_down_whole_whatever_its_chunks_are() {
    for (size, chunk) in [(0, CHUNK), (1, 4096), (4096, 4096), (4097, 4096), (700_000, 4096), ((1 << 20) + 5, CHUNK), ((4 << 20) + 5, 4 << 20)] {
        let (file, all, words) = sealed(size, chunk);
        let mut disk = Disk::new(4);
        let id = disk.downloads.fetch(SEED, &file);
        assert_eq!(id, disk.downloads.fetch(SEED, &file), "asked for twice, it comes once");
        disk.run(&all, 0, |_| None);
        assert!(disk.file == words && disk.here == 1 && disk.downloads.all.is_empty() && disk.held.is_empty(), "{size} {chunk}");
        // Every sealed byte once.
        disk.asked.sort_unstable();
        assert_eq!(disk.asked.iter().map(|it| it.1 - it.0 + 1).sum::<i64>(), all.len() as i64);
    }
}

#[test]
fn four_lots_come_at_once_and_two_in_a_call() {
    assert_eq!([(false, 16), (false, 4), (false, 1), (true, 16), (true, 1), (true, 0)].map(|(call, cores)| ways(call, cores)), [4, 3, 2, 2, 2, 2]);
    let (file, all, _) = sealed(3 << 20, 4096);
    let mut disk = Disk::new(4);
    let id = disk.downloads.fetch(SEED, &file);
    disk.downloads.todo();
    disk.downloads.begun(id, Some(0), 0);
    let numbers = |todo: Vec<downloads::Do>| -> Vec<u64> {
        todo.iter().filter_map(|it| if let downloads::Do::Read { number, .. } = it { Some(*number) } else { None }).collect()
    };
    let first = numbers(disk.downloads.todo());
    assert_eq!(first.len(), 4);
    // Where the first is slow, no more than twice as many are held as may come at once.
    let mut coming = first[1..].to_vec();
    let mut came = 0;
    while let Some(number) = coming.pop() {
        disk.downloads.came(number, Ok(()), 0);
        came += 1;
        coming.extend(numbers(disk.downloads.todo()));
    }
    assert_eq!(came, 7);
    assert!(all.len() as i64 > 8 * 16 * (4096 + TAG));
}

#[test]
fn a_resumed_download_moves_even_before_the_first_chunk_is_whole() {
    let (file, _, _) = sealed(80_000, 4096);
    let mut downloads = Downloads::new(2);
    let id = downloads.fetch(SEED, &file);
    downloads.begun(id, Some(4096 + 7), 0);
    let first = downloads
        .todo()
        .into_iter()
        .find_map(|it| match it {
            downloads::Do::Read { number, .. } => Some(number),
            _ => None,
        })
        .unwrap();
    downloads.reading(first, 2, 200);
    assert_eq!(downloads.all[0].done, 4097);
    assert!(downloads.todo().contains(&downloads::Do::Moved));
    downloads.reading(first, 0, 400);
    assert_eq!(downloads.all[0].done, 4097);
}

#[test]
fn a_download_goes_on_from_the_last_whole_chunk() {
    let (file, all, words) = sealed(700_000, 4096);
    for (had, from) in [(4096 * 3 + 5, 3), (4095, 0), (700_000, 170), (9_000_000, 170)] {
        let mut disk = Disk::new(2);
        disk.file = words.iter().copied().chain([0; 100]).cycle().take(had).collect();
        disk.downloads.fetch(SEED, &file);
        disk.run(&all, 0, |_| None);
        assert!(disk.file == words && disk.asked[0].0 == from * (4096 + TAG), "{had}");
    }
}

#[test]
fn a_lot_cut_short_is_asked_for_again_twice() {
    let (file, all, words) = sealed(10, 4096);
    for (fails, tries) in [(2, true), (3, false)] {
        let mut disk = Disk::new(2);
        disk.downloads.fetch(SEED, &file);
        let fault = |nth: usize| (nth <= fails).then(|| Fault::from(Why::Unreached));
        disk.run(&all, 1000, fault);
        let mut waits = Vec::new();
        while let Some(now) = disk.downloads.wake() {
            waits.push(now);
            disk.downloads.pass(now);
            disk.run(&all, now, fault);
        }
        assert_eq!((disk.file == words, waits), (tries, vec![1400, 2200]));
        // What came stays, for the next try to go on from.
        assert_eq!((disk.failed.len(), disk.dropped), (usize::from(!tries), 0));
    }
}

#[test]
fn what_is_not_what_was_added_reaches_nobody() {
    // One bit turned, and nothing is written.
    let (mut file, mut all, _) = sealed(5000, 4096);
    all[4096 + TAG as usize + 3] ^= 1;
    let mut disk = Disk::new(2);
    disk.downloads.fetch(SEED, &file);
    disk.run(&all, 0, |_| None);
    assert!(disk.file.is_empty() && disk.failed == [Fault::Shut] && disk.here == 0);
    // All of it opens, and it is another file than the list says: then nothing of it stays either.
    all[4096 + TAG as usize + 3] ^= 1;
    file.sha = "0".repeat(64);
    disk.downloads.fetch(SEED, &file);
    disk.run(&all, 0, |_| None);
    assert!(disk.failed.last() == Some(&Fault::Different) && disk.dropped == 1 && disk.here == 0);
}

#[test]
fn a_download_that_is_stopped_is_let_go() {
    let (file, ..) = sealed(700_000, 4096);
    let mut downloads = Downloads::new(4);
    let id = downloads.fetch(SEED, &file);
    downloads.begun(id, Some(0), 1000);
    downloads.todo();
    downloads.leave("another");
    assert!(downloads.todo().is_empty());
    downloads.leave(SEED);
    let done = downloads.todo();
    assert_eq!(done.iter().filter(|it| matches!(it, downloads::Do::Forget(_))).count(), 4);
    assert!(done.contains(&downloads::Do::Drop(id)) && downloads.wake().is_none());
}

// --- a folder on a computer ---

const HERE: Stamp = Stamp { size: 1, modified: 5 };

fn there(n: usize) -> There {
    There { id: format!("i{n}"), path: format!("f{n:02}"), size: 1, sha: "aa".into(), at: 9 }
}

/// A record of so many files that are in step.
fn in_step(count: usize) -> Record {
    let files = (0..count).map(|n| (there(n).path, json!({"z": 1, "m": 5, "id": format!("i{n}"), "h": "aa", "a": 9}))).collect();
    Record::read("r", Some(&json!({"files": Map(files), "n": "m"}).to_string()), None)
}

/// So many of the first files are gone from one side.
fn gone(count: usize, all: usize, from_here: bool) -> Seen {
    let left = |is_side: bool| (if is_side { count } else { 0 })..all;
    let here = left(from_here).map(|n| (there(n).path, HERE)).collect();
    Seen { here, there: left(!from_here).map(there).collect(), ..Seen::default() }
}

#[test]
fn many_gone_at_once_wait_for_the_person() {
    for from_here in [true, false] {
        for (count, all, waits) in [(20, 100, false), (21, 100, true), (3, 3, false), (3, 4, false), (4, 7, true), (4, 8, false), (1, 1, false)] {
            let mut pass = Pass::new("My files", gone(count, all, from_here), in_step(all), &Said::default());
            let held = if from_here { &pass.report.held_here } else { &pass.report.held_there };
            assert_eq!(held.len(), if waits { count } else { 0 }, "{count} of {all}");
            let begins = pass.todo().iter().any(|it| matches!(it, sync::Do::Remove(_) | sync::Do::Hash(_)));
            assert_eq!(begins, !waits);
        }
    }
}

#[test]
fn what_the_person_says_of_them_is_done_once() {
    let mut folder = Folder::default();
    let said = folder.begin(0).unwrap();
    assert!(folder.begin(0).is_none(), "one pass at a time");
    let pass = Pass::new("My files", gone(5, 5, true), in_step(5), &said);
    folder.over(&said, Some(&pass.report), 1000);
    assert_eq!((folder.held_here.len(), folder.wake()), (5, Some(241_000)));
    let mut kept = in_step(5);
    for may_go in [true, false] {
        folder.held_here = pass.report.held_here.clone();
        folder.answer(may_go, 2000);
        let said = folder.begin(2000).unwrap();
        let mut next = Pass::new("My files", gone(5, 5, true), std::mem::replace(&mut kept, in_step(5)), &said);
        assert!(next.report.held_here.is_empty());
        let first = next.todo().into_iter().find(|it| !matches!(it, sync::Do::Keep(_))).unwrap();
        // They go from there; or they are as if they had never been here, and come down again.
        assert_eq!(matches!(first, sync::Do::Remove(_)), may_go);
        assert_eq!(matches!(first, sync::Do::Bring { .. }), !may_go);
        folder.over(&said, Some(&next.report), 3000);
        assert!(folder.begin(1_000_000).unwrap().allow.is_empty());
        folder.over(&Said::default(), None, 1000);
    }
}

#[test]
fn a_folder_is_gone_through_soon_after_a_change_and_now_and_then_without() {
    let mut folder = Folder::default();
    let said = folder.begin(0).unwrap();
    folder.over(&said, Some(&Report::default()), 0);
    assert_eq!(folder.wake(), Some(240_000));
    folder.changed(500);
    folder.changed(900);
    assert!(folder.begin(1499).is_none());
    let said = folder.begin(1500).unwrap();
    // It may have looked before this.
    folder.changed(1600);
    assert_eq!(folder.wake(), None);
    folder.over(&said, Some(&Report::default()), 5000);
    assert_eq!(folder.wake(), Some(6000));
    let said = folder.begin(6000).unwrap();
    folder.held_there = vec!["a".into()];
    // One that didn't get to its end says nothing of what waits.
    folder.over(&said, Some(&Report { stopped: true, ..Report::default() }), 7000);
    assert_eq!((folder.wake(), folder.held_there.len()), (Some(247_000), 1));
}

#[test]
fn nothing_is_removed_there_where_a_folder_could_not_be_read() {
    let mut seen = gone(1, 5, true);
    seen.left = vec![Left::Unreadable];
    let mut pass = Pass::new("My files", seen, in_step(5), &Said::default());
    assert_eq!(pass.todo().last(), Some(&sync::Do::Over));
    assert_eq!(pass.report.left, [(Left::Unreadable, 1)]);
}

#[test]
fn what_is_removed_goes_into_the_hidden_folder_and_only_as_it_was_recorded() {
    for (sha, goes) in [("aa", true), ("bb", false)] {
        let mut pass = Pass::new("My files", gone(1, 5, false), in_step(5), &Said::default());
        assert_eq!(pass.todo(), [sync::Do::Hash("f00".into())]);
        pass.hashed(Some(sha));
        match &pass.todo()[..] {
            [sync::Do::Aside { path, stamp: HERE, to }] if goes => {
                assert_eq!((&**path, &*to[0], &*to[1]), ("f00", ".ghost-deleted/f00", ".ghost-deleted/f00 (2)"))
            }
            // It is something new by now, and goes up.
            [sync::Do::Send(path)] if !goes => assert_eq!(path, "f00"),
            it => panic!("{it:?}"),
        }
    }
}

#[test]
fn a_pass_moves_two_thousand_files_and_says_that_there_are_more() {
    let seen = Seen { there: (0..2001).map(there).collect(), ..Seen::default() };
    let mut pass = Pass::new("My files", seen, Record::read("r", None, None), &Said::default());
    let (mut record, mut journal) = (None, String::new());
    'pass: loop {
        for it in pass.todo() {
            match it {
                sync::Do::Bring { .. } => {
                    // What is recorded is on the disk before the next step is taken.
                    if pass.report.down % 500 == 1 {
                        let kept = Record::read("r", record.as_deref(), Some(journal.as_bytes()));
                        assert_eq!(kept.paths().count(), pass.report.down);
                    }
                    pass.brought(Ok(sync::Made { stamp: HERE, sha: "aa".into() }));
                }
                sync::Do::Keep(sync::Write::Record(it)) => (record, journal) = (Some(it), String::new()),
                sync::Do::Keep(sync::Write::Journal(it)) => journal = it,
                sync::Do::Keep(sync::Write::More(it)) => journal.push_str(&it),
                sync::Do::Over => break 'pass,
                it => panic!("{it:?}"),
            }
        }
    }
    assert!(pass.report.capped && pass.report.down == 2000 && journal.is_empty());
    assert_eq!(Record::read("r", record.as_deref(), None).paths().count(), 2000);
}

#[test]
fn what_was_done_when_a_pass_is_stopped_is_recorded() {
    let seen = Seen { there: (0..3).map(there).collect(), ..Seen::default() };
    let mut pass = Pass::new("My files", seen, in_step(0), &Said::default());
    pass.todo();
    pass.brought(Ok(sync::Made { stamp: HERE, sha: "aa".into() }));
    pass.stop();
    assert!(matches!(&pass.todo()[..], [sync::Do::Keep(sync::Write::Journal(it)), sync::Do::Over] if it.contains("f00")));
}

#[test]
fn a_space_with_no_room_leaves_everything_out_at_once() {
    let here = (0..sync::LOOKS_MOST).map(|n| (format!("f{n}"), HERE)).collect();
    let mut pass = Pass::new("My files", Seen { here, free: Some(0), ..Seen::default() }, in_step(0), &Said::default());
    assert_eq!(pass.todo(), [sync::Do::Over]);
    assert_eq!(pass.report.left, [(Left::NoRoom, 20_000)]);
}

#[test]
fn a_journal_that_cannot_be_written_gives_way_to_the_whole_record() {
    let seen = Seen { there: (0..3).map(there).collect(), ..Seen::default() };
    let mut pass = Pass::new("My files", seen, in_step(0), &Said::default());
    pass.todo();
    pass.brought(Ok(sync::Made { stamp: HERE, sha: "aa".into() }));
    let todo = pass.todo();
    let [sync::Do::Keep(sync::Write::Journal(line)), sync::Do::Bring { .. }] = &todo[..] else { panic!("{todo:?}") };
    assert!(line.starts_with("m\n{\"f00\":") && line.ends_with("}}\n"));
    pass.not_kept();
    let [sync::Do::Keep(sync::Write::Record(whole))] = &pass.todo()[..] else { panic!() };
    assert!(Record::read("r", Some(whole), None).get("f00").is_some());
}

#[test]
fn a_record_goes_by_the_name_it_had() {
    assert_eq!(Record::name("drive", "/Users/zz/Papers"), "082bbc9a38c8ce954e252002fa3b9e1a");
}

#[test]
fn a_folder_that_meets_another_is_refused() {
    let others = ["/Users/zz/Work"];
    for (path, why) in [("/Users/zz/work", Some(Never::Taken)), ("/Users/zz/Work/in", Some(Never::Taken)), ("/Users/zz/Workshop", None)] {
        assert_eq!(sync::why_not(path, None, &[], &others, true), why, "{path}");
    }
    assert_eq!(sync::why_not("/Users/zz/work", None, &[], &others, false), None);
    assert_eq!(sync::why_not(r"C:\Users\zz", Some(r"c:\users\ZZ"), &[], &[], true), Some(Never::Home));
    assert_eq!(sync::why_not(r"C:\Users\zz\In", None, &["C:/Users/zz/In/App"], &[], true), Some(Never::Own));
}

#[test]
fn what_is_found_in_a_folder_counts_or_is_said() {
    let file = |modified| sync::Found::File(Stamp { size: 1, modified });
    let long = "x".repeat(81);
    for (name, found, deep, says) in [
        ("a", file(0), 0, Ok(())),
        ("a", file(95_001), 0, Err(Some(Left::StillWritten))),
        ("a", file(95_000), 8, Ok(())),
        (".a", sync::Found::Link, 0, Err(None)),
        ("a", sync::Found::Link, 0, Err(Some(Left::Link))),
        ("a", sync::Found::Folder, 7, Ok(())),
        ("a", sync::Found::Folder, 8, Err(Some(Left::TooDeep))),
        (&long, sync::Found::Folder, 0, Err(Some(Left::NameHere))),
        (&long, file(0), 0, Ok(())),
    ] {
        assert_eq!(sync::counts(name, found, deep, 100_000), says, "{name} {found:?} {deep}");
    }
}

#[test]
fn a_folder_writes_no_faster_than_the_relay_takes_it() {
    let mut turns = Turns::default();
    let mut now = 1_000_000;
    let begun = now;
    for _ in 0..2000 {
        now += turns.take(3, now);
    }
    // Six thousand writes, at a little under six hundred a minute.
    assert!((now - begun) >= 6000 * 110 - 4000);
    assert_eq!(Turns::default().take(3, 5), 0);
    assert_eq!((sync::unsealed(1 << 30), sync::unsealed(10)), ((1 << 30) - (1 << 20) - 4096, 0));
}

// --- two devices nearby ---

const NOW: i64 = 1_000_000;

struct Nearby {
    maya: Drop,
    sam: Drop,
    /// The account's name on each side.
    names: [String; 2],
}

fn person(n: u8) -> String {
    hex(&[n; 16])
}

impl Nearby {
    fn new(same: bool, location: bool) -> Self {
        let names = [person(1), person(if same { 1 } else { 2 })];
        Self { maya: Drop::new(&names[0], &person(11), location), sam: Drop::new(&names[1], &person(12), location), names }
    }

    /// Hands on whatever is sent until nothing more is, each packet through `through`.
    fn run(&mut self, now: i64, through: impl Fn(&Json) -> Vec<Json>) -> [Vec<Hand>; 2] {
        let mut rest = [Vec::new(), Vec::new()];
        for _ in 0..20 {
            for (side, rest) in rest.iter_mut().enumerate() {
                let (from, to) = if side == 0 { (&mut self.maya, &mut self.sam) } else { (&mut self.sam, &mut self.maya) };
                for it in from.todo() {
                    match it {
                        Hand::Send { packet, .. } => through(&packet).iter().for_each(|it| to.receive(&self.names[side], it, now)),
                        it => rest.push(it),
                    }
                }
            }
        }
        rest
    }
}

fn as_it_is(packet: &Json) -> Vec<Json> {
    vec![packet.clone()]
}

#[test]
fn what_is_offered_arrives_once_and_the_giver_hears_of_it() {
    // Every packet comes twice.
    let mut two = Nearby::new(false, false);
    let id = two.maya.offer(&person(2), Some(json!({"text": "hello"})), NOW).unwrap();
    let [maya, sam] = two.run(NOW, |it| vec![it.clone(), it.clone()]);
    assert_eq!(maya, [Hand::Over { id, taken: true }]);
    assert!(matches!(&sam[..], [Hand::Arrived { peer, body, pulled: false }] if *peer == person(1) && body.to_string() == r#"{"text":"hello"}"#));
    two.maya.pass(NOW + 15_000);
    assert!(two.maya.todo().is_empty() && two.maya.wake().is_none());
}

#[test]
fn an_offer_ends_after_fifteen_seconds() {
    let mut two = Nearby::new(false, false);
    let id = two.maya.offer(&person(2), Some(json!({"text": "a"})), NOW).unwrap();
    let Hand::Send { packet, .. } = two.maya.todo().remove(0) else { panic!() };
    assert_eq!(two.maya.wake(), Some(NOW + 15_000));
    // Too late there, and from a clock too far ahead.
    for now in [NOW + 15_000, NOW - 5_001] {
        two.sam.receive(&person(1), &packet, now);
        assert!(two.sam.todo().is_empty());
    }
    two.maya.pass(NOW + 15_000);
    assert_eq!(two.maya.todo(), [Hand::Over { id, taken: false }]);
}

#[test]
fn a_packet_that_is_not_for_here_does_nothing() {
    let change = |key: &'static str, to: Json| {
        move |packet: &Json| {
            let Json::Map(mut packet) = packet.clone() else { panic!() };
            if text(packet.get("op").unwrap()) != "offer" {
                packet.set(key, to.clone());
            }
            vec![packet.into()]
        }
    };
    for (key, to) in
        [("to", person(9).into()), ("d", person(9).into()), ("until", (NOW + 14_000).into()), ("id", person(3).into()), ("key", "A".into())]
    {
        let mut two = Nearby::new(false, false);
        two.maya.offer(&person(2), Some(json!({"text": "a"})), NOW).unwrap();
        let [maya, sam] = two.run(NOW, change(key, to));
        assert!(maya.is_empty() && sam.is_empty(), "{key}");
    }
    // A sealed body that was changed, and a proof that is not the one in it.
    for (op, key) in [("data", "box"), ("got", "proof")] {
        let mut two = Nearby::new(false, false);
        two.maya.offer(&person(2), Some(json!({"text": "a"})), NOW).unwrap();
        let [maya, _] = two.run(NOW, |packet| {
            let Json::Map(mut packet) = packet.clone() else { panic!() };
            if text(packet.get("op").unwrap()) == op {
                let turned = text(packet.get(key).unwrap()).chars().rev().collect::<String>();
                packet.set(key, turned);
            }
            vec![packet.into()]
        });
        assert!(maya.is_empty(), "{op}");
    }
}

#[test]
fn only_what_was_offered_may_be_taken_and_only_by_whom_it_was_offered() {
    let mut two = Nearby::new(false, false);
    two.maya.offer(&person(2), Some(json!({"text": "a"})), NOW).unwrap();
    let Hand::Send { packet, .. } = two.maya.todo().remove(0) else { panic!() };
    two.sam.receive(&person(1), &packet, NOW);
    let Hand::Send { packet, .. } = two.sam.todo().remove(0) else { panic!() };
    // Someone else heard of it, and asks for it in their own name.
    two.maya.receive(&person(3), &packet, NOW);
    assert!(two.maya.todo().is_empty());
}

#[test]
fn the_clipboard_is_asked_for_by_the_accounts_own_devices_alone() {
    let mut two = Nearby::new(true, false);
    assert!(two.maya.offer(&person(2), None, NOW).is_none());
    let id = two.maya.offer(&person(1), None, NOW).unwrap();
    let [_, sam] = two.run(NOW, as_it_is);
    let [Hand::Clipboard(ask)] = &sam[..] else { panic!("{sam:?}") };
    two.sam.clipboard(ask, "", NOW);
    two.sam.clipboard(ask, "late", NOW + 15_000);
    assert!(two.sam.todo().is_empty());
    two.sam.clipboard(ask, "copied", NOW + 1);
    let [maya, _] = two.run(NOW + 1, as_it_is);
    let body = json!({"text": "copied"});
    assert_eq!(maya, [Hand::Arrived { peer: person(1), body, pulled: true }, Hand::Over { id, taken: true }]);

    // A friend's device that asks for it hears nothing.
    let mut friend = Drop::new(&person(2), &person(12), false);
    friend.offer(&person(2), None, NOW).unwrap();
    let Hand::Send { packet, .. } = friend.todo().remove(0) else { panic!() };
    two.maya.receive(&person(2), &packet, NOW);
    assert!(two.maya.todo().is_empty());
}

#[test]
fn a_place_goes_to_friends_and_nothing_else_goes_with_places() {
    let pin = json!({"lat": 1.5, "lon": 2.25, "area": false});
    let mut two = Nearby::new(false, true);
    assert!(two.maya.offer(&person(1), Some(pin.clone()), NOW).is_none());
    assert!(two.maya.offer(&person(2), Some(json!({"text": "a"})), NOW).is_none());
    assert!(two.maya.offer(&person(2), Some(pin.clone()), NOW).is_some());
    let [_, sam] = two.run(NOW, as_it_is);
    assert!(matches!(&sam[..], [Hand::Arrived { body, .. }] if *body == pin));
    // One made for places and one that isn't have no key in common.
    two.sam = Drop::new(&person(2), &person(12), false);
    two.maya.offer(&person(2), Some(pin), NOW).unwrap();
    let [maya, sam] = two.run(NOW, as_it_is);
    assert!(maya.is_empty() && sam.is_empty());
}

#[test]
fn nobody_can_make_this_device_hold_more_than_so_much() {
    let mut two = Nearby::new(false, false);
    let mut answers = 0;
    for n in 0..100 {
        let packet = json!({"op": "offer", "d": person(12), "id": hex(&[n; 16]), "until": NOW + 15_000});
        two.maya.receive(&person(2), &packet, NOW);
        answers += two.maya.todo().len();
    }
    assert_eq!(answers, 32);
    let mut arrived = Arrived::default();
    for n in 0..40 {
        arrived.add(&person(2), json!({"text": n.to_string()}), false, NOW + n);
    }
    assert_eq!(arrived.all(false).map(|it| text(at(&it.body, "text")).to_owned()).take(2).collect::<Vec<_>>(), ["39", "38"]);
    assert_eq!((arrived.all(false).count(), arrived.all(true).count()), (32, 0));
    assert!(!arrived.pass(NOW + 900_000 + 7, |_| true));
    assert!(arrived.pass(NOW + 900_000 + 8, |_| true) && arrived.all(false).count() == 31);
    let first = arrived.all(false).next().unwrap().clone();
    arrived.forget(&first);
    assert_eq!(arrived.all(false).count(), 30);
    // Someone who isn't a friend any more leaves nothing behind.
    assert!(arrived.pass(NOW, |it| it.peer != person(2)) && arrived.all(false).count() == 0);
}

// --- what is signed ---

#[test]
fn an_entry_says_where_it_goes_and_is_worth_nothing_elsewhere() {
    let (private, _) = owner();
    let key = public_key(&private).unwrap();
    let by = name_of(&key).unwrap();
    let place = Place::of(SEED).unwrap();
    let (op, words) = to_sign(Op::Folder("a".into()).write(), &place.room, 3, &"f".repeat(32), 0, &key);
    assert!(words.starts_with(b"ghost-files op v2|{"));
    let entry = signed(op, &sign(&private, &words).unwrap());
    let sealed = seal(&place.key, BOUND, entry.to_string().as_bytes());
    let check = |room: &str, by: &str| check_entry(&entry, room, 4, by).0;
    assert_eq!(check(&place.room, &by), Trust::Signed);
    assert_ne!(check("another", &by), Trust::Signed);
    assert_ne!(check(&place.room, "another"), Trust::Signed);
    let body = |it: &Body| matches!(it, Body::Bytes(it) if *it == sealed);
    assert!(body(&super::super::client::Request::write(sealed.clone(), 3).body) && unhex("zz").is_none());
}

#[test]
fn an_unsaved_key_is_never_used_even_after_retry() {
    let mut queue = Uploads::read("");
    let new = New { space: json!({"s": SEED}), path: Some("/doc".into()), name: "doc", size: 1, folder: None, owned: false, chat: false };
    let id = queue.add(new, 0);
    queue.looked(id, Some((1, 1)), 0);
    queue.opened(SEED, Ok(&Default::default()), 0);
    queue.hashed(id, Some("0".repeat(64)), 0);
    let request = queue
        .todo()
        .into_iter()
        .find_map(|it| match it {
            uploads::Do::Ask { number, .. } => Some(number),
            _ => None,
        })
        .unwrap();
    queue.answered(request, &answer(200, &json!({"id": "b".repeat(32)}).to_string()), 0);
    let Step::Keeping(number) = queue.get(id).unwrap().step else { panic!() };
    assert!(!queue.todo().iter().any(|it| matches!(it, uploads::Do::Seal { .. })));
    queue.not_kept(number, 0);
    queue.kept(number, 0);
    assert!(queue.get(id).unwrap().blob().is_none());
    assert!(matches!(queue.get(id).unwrap().state, State::Failed { again: true, .. }));
    queue.retry(id, 1);
    assert!(!queue.todo().iter().any(|it| matches!(it, uploads::Do::Seal { .. })));
}

#[test]
fn a_relay_page_is_not_published_in_pieces() {
    let mut device = Device::new(own());
    device.space.slice = 1;
    device.relay.others(4);
    device.space.read(device.with());
    for _ in 0..2 {
        let (number, request) = device
            .space
            .todo()
            .into_iter()
            .find_map(|it| match it {
                Do::Ask { number, request } => Some((number, request)),
                _ => None,
            })
            .unwrap();
        let said = device.relay.answer(&request, None);
        device.space.answered(number, &said, device.with());
    }
    assert!(device.space.reading());
    assert_eq!(device.space.seq(), 0);
    device.space.pass(device.with());
    assert_eq!(device.space.seq(), 0);
    device.settle();
    assert_eq!(device.space.seq(), 4);
    assert_eq!(device.space.list.folders.len(), 4);
}

#[test]
fn a_bad_open_cannot_roll_the_log_back_to_zero() {
    let mut device = Device::new(own());
    device.relay.others(1);
    device.space.read(device.with());
    device.settle();
    device.space.open(true, device.with());
    let number = device
        .space
        .todo()
        .into_iter()
        .find_map(|it| match it {
            Do::Ask { number, .. } => Some(number),
            _ => None,
        })
        .unwrap();
    device.space.answered(number, &answer(200, r#"{"seq":"0","used":0}"#), device.with());
    assert_eq!(device.space.seq(), 1);
    assert!(device.space.trouble.is_some());
}

#[test]
fn the_host_can_return_a_queue_without_losing_the_seal_or_a_newer_field() {
    let entry = json!({
        "c": json!({"s": SEED, "k": "files", "ci": "group"}), "p": "/old", "n": "plan.txt", "z": 9, "m": "text/plain",
        "h": "b".repeat(64), "k": base64::encode(&[1;32]), "x": base64::encode(&[2;8]), "b": "a".repeat(32),
        "mt": 42, "err": "Waiting for room.", "nr": 1, "extra": json!({"z": 7})
    });
    let queued = uploads::Upload::read(&entry, 1).unwrap().record();
    let reopened = uploads::Upload::restore(2, queued).unwrap();
    assert_eq!(reopened.write(), entry);
}

#[test]
fn a_reopened_log_keeps_its_mark_and_appends_only_new_entries() {
    use super::super::kept::{Files, Write, read};
    let old = json!({"s": 1, "by": "A", "op": json!({"t":"x","stuff":"z".repeat(70_000)})});
    let start = json!({"n": 12, "seq": 1, "log":json!([old]), "sa": 0}).to_string();
    let fresh = json!({"s":2,"by":"A","op":json!({"t":"dir","d":"New"})});
    let (mut log, files) = read(&start, Some(""), "room").unwrap();
    let mut resumed = Files::resume(files.stamp().unwrap(), &log);
    log.log.push(super::super::list::Entry::read(&fresh, "room").unwrap());
    let Write::Line(line) = resumed.next(&log, 23) else { panic!() };
    assert!(line.len() < 250);
    assert_eq!(read(&start, Some(&line), "room").unwrap().0.log.len(), 2);
    let (mut short, _) = read(&start, None, "room").unwrap();
    short.log.clear();
    assert!(matches!(resumed.next(&short, 24), Write::Whole(_)));
}

#[test]
fn a_long_first_list_reaches_disk_and_the_screen_only_when_whole() {
    use super::super::kept::{self, Write};
    let mut device = Device::new(own());
    device.space.slice = 32;
    device.relay.others(521);
    device.space.read(device.with());
    let mut shown = Vec::new();
    let mut batches = Vec::new();
    let mut saved = None;
    for _ in 0..500 {
        let work = device.space.todo();
        if work.is_empty() {
            if !device.space.reading() {
                break;
            }
            device.space.pass(device.with());
            if let Some(batch) = device.space.batch.take() {
                assert_eq!(batch.from, shown.len());
                batches.push(batch.entries.len());
                shown.extend(batch.entries);
                if batch.more {
                    assert_eq!(device.space.seq(), 0);
                    assert!(device.space.list.folders.is_empty());
                    assert!(saved.is_none());
                }
            }
            continue;
        }
        for action in work {
            match action {
                Do::Ask { number, request } => {
                    let reply = device.relay.answer(&request, None);
                    device.space.answered(number, &reply, device.with());
                }
                Do::Keep(Write::Whole(text)) => assert!(saved.replace(text).is_none()),
                Do::Changed => {
                    assert!(shown.is_empty() || shown.len() == 521);
                    assert_eq!(device.space.seq() as usize, shown.len());
                }
                _ => panic!("unexpected file action"),
            }
        }
    }
    assert_eq!(batches, [128, 128, 128, 128, 9]);
    assert_eq!(device.space.list.folders.len(), 521);
    assert_eq!(device.space.seq(), 521);
    let (saved, _) = kept::read(&saved.unwrap(), None, "").unwrap();
    assert_eq!(saved.log.len(), shown.len());
    let lines = super::super::model::files_log_lines(shown).unwrap();
    assert_eq!(saved.log.len(), lines.len());
    for (entry, text) in saved.log.iter().zip(lines) {
        assert_eq!(entry.write().to_string(), text);
    }
}
