use super::*;
use crate::json;
use crate::json::Json;
use std::sync::LazyLock;

static CASES: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/stream_v1.json")).unwrap());

#[test]
fn player_ranges() {
    for row in CASES.get("ranges").unwrap().list().unwrap() {
        let r = row.list().unwrap();
        let got = range(r[0].str().unwrap(), r[1].int().unwrap());
        assert_eq!(Json::from(got.map(|(a, b)| json!([a, b]))), r[2], "{}", r[0]);
    }
}

#[test]
fn short_last_chunk_and_incomplete_write() {
    let case = CASES.get("resume").unwrap();
    let n = |key| case.get(key).unwrap().int().unwrap();
    let index = case.get("index").unwrap().list().unwrap().iter().map(|v| v.int().unwrap() as u8).collect::<Vec<_>>();
    let mut file = Partial::new(n("size"), n("chunk")).unwrap();
    assert!(file.resume(&index, n("length")));
    assert_eq!(file.bytes, n("bytes"));
    assert_eq!(file.next, 3);
    let held = file.held().iter().map(|&(a, b)| json!([a, b])).collect::<Vec<_>>();
    assert_eq!(Some(&Json::List(held)), case.get("held"));
    let plan = file.write(0, 5).unwrap();
    assert_eq!((plan.first, plan.last, plan.offset, plan.length), (1, 1, 786432, 262144));
    assert_eq!(plan.words(), [3, 0, 0, 0]);
    assert!(file.written(&plan));
    assert!(!file.written(&plan));
    let plan = file.write(0, 5).unwrap();
    assert_eq!((plan.first, plan.last), (3, 4));
    assert_eq!(plan.words(), [4, 0, 0, 0, 5, 0, 0, 0]);
    assert!(file.written(&plan));
    assert_eq!(file.bytes, file.size);
    assert_eq!(file.held(), [(0, file.size)]);
    assert!(file.write(0, 5).is_none());
    assert!(!file.resume(&index[1..], n("length")));
    assert!(file.held().is_empty());
}

#[test]
fn a_seek_protects_waiters_and_a_whole_download() {
    let mut file = Partial::new(1003, 10).unwrap();
    let mut reads = Reads::new(8, 160, &file);
    assert_eq!(reads.need(&file, 0, 0, true), Some(Need::Fetch(1, 0, 25)));
    assert_eq!(reads.ahead(&file, 1, Some(0)), [Need::Fetch(2, 26, 233)]);
    assert_eq!(reads.ahead(&file, 9, None), [Need::Fetch(3, 234, 441), Need::Fetch(4, 442, 649)]);
    assert_eq!(reads.need(&file, 3, 30, true), Some(Need::Waiting(2)));
    assert!(reads.seek(97, true).is_empty());
    assert_eq!(reads.seek(97, false), [3, 4]);
    assert_eq!(reads.need(&file, 97, 97, true), Some(Need::Fetch(5, 2522, 2547)));
    assert_eq!(reads.ahead(&file, 98, Some(970)), [Need::Fetch(6, 2548, 2618)]);
    assert_eq!(reads.need(&file, 9, 16, false), Some(Need::Fetch(7, 234, 441)));
    assert!(reads.finished(3).is_none());
    assert_eq!(reads.need(&file, 9, 16, true), Some(Need::Waiting(7)));
    let run = reads.finished(7).unwrap();
    let plan = file.write(run.first, run.last).unwrap();
    assert!(file.written(&plan));
    assert_eq!(reads.need(&file, 9, 10, true), Some(Need::Here));
    assert_eq!(reads.need(&file, 101, 101, true), None);
}

#[test]
fn empty_files_still_have_one_sealed_chunk() {
    let mut empty = Partial::new(0, 8).unwrap();
    assert_eq!(empty.sealed(0, 0), (0, TAG - 1));
    assert!(empty.resume(&[0; 4], 0));
    assert!(empty.held().is_empty());
    assert!(Partial::new(10, 0).is_none());
    assert!(Partial::new(i64::MAX, 10).is_none());
}

#[test]
fn loopback_checks_the_token_before_disclosing_headers_and_never_serves_a_head_body() {
    let ask = |supplied, method, header| stream_reply(Some("secret"), supplied, method, header, "video/mp4", 23, 10);
    for supplied in [None, Some("Secret"), Some("secreT"), Some("short")] {
        let reply = ask(supplied, "POST", Some("bytes=1-"));
        assert_eq!(reply.status, 404);
        assert!(reply.mime.is_none() && reply.length.is_none() && reply.allow.is_none() && reply.body.is_none());
    }
    let reply = ask(Some("secret"), "POST", None);
    assert_eq!((reply.status, reply.allow.as_deref()), (405, Some("GET, HEAD")));
    let reply = ask(Some("secret"), "HEAD", Some("bytes=8-24"));
    assert_eq!((reply.status, reply.length, reply.range.as_deref()), (206, Some(15), Some("bytes 8-22/23")));
    assert!(reply.body.is_none());
    let reply = ask(Some("secret"), "GET", Some("bytes=23-"));
    assert_eq!((reply.status, reply.length, reply.range.as_deref()), (416, Some(0), Some("bytes */23")));
    assert!(reply.body.is_none());
    let empty = stream_reply(Some("secret"), Some("secret"), "GET", None, "video/mp4", 0, 10);
    assert_eq!((empty.status, empty.length), (200, Some(0)));
    assert!(empty.body.is_none());
    for first in 0..23 {
        for last in first..23 {
            let range = format!("bytes={first}-{last}");
            let reply = stream_reply(Some("s"), Some("s"), "GET", Some(&range), "audio/mpeg", 23, 10);
            assert_eq!((reply.status, reply.length), (206, Some(last - first + 1)));
            let b = reply.body.unwrap();
            assert_eq!((b.start, b.first * 10 + b.from, b.last * 10 + b.until), (first, first, last + 1));
        }
    }
}

#[test]
fn player_types_and_ram_placement_match_the_device() {
    let rows = Json::read(include_str!("../../../vectors/file_adapters_v1.json")).unwrap();
    for row in rows.get("mime").unwrap().list().unwrap() {
        assert_eq!(stream_type(row.get_str("input").unwrap()), row.get_str("held").unwrap());
    }
    for row in rows.get("cache").unwrap().list().unwrap() {
        let nums = |key| row.get(key).unwrap().list().unwrap().iter().map(|j| j.int().unwrap()).collect::<Vec<_>>();
        let int = |key| row.get(key).unwrap().int();
        let mut held = nums("held");
        let plan = stream_cache(held.clone(), int("at"), int("first").unwrap(), int("last").unwrap(), 250, 10);
        held.retain(|i| !plan.discard.contains(i) && !plan.insert.iter().any(|b| b.index == *i));
        held.extend(plan.insert.iter().map(|b| b.index));
        assert_eq!(held, nums("result"));
        assert_eq!(plan.order, held);
    }
}

#[test]
fn retries_belong_to_the_fetch_and_a_seek_drops_them() {
    let mut device = crate::running::tests::Device::new([]);
    device.turn(|core| {
        stream_begin(core, 1, StreamConfig { size: 1003, chunk: 10, lot: 8, ahead: 160 }, &[], 0).unwrap();
        let f = stream_need(core, 1, 0, 0).unwrap().fetch.unwrap();
        assert_eq!(f.length, 26);
        assert_eq!(stream_retry(core, 1, f.number, 0), Some(400));
        assert_eq!(stream_need(core, 1, 0, 0).unwrap().wait, Some(f.number));
        assert_eq!(stream_retry(core, 1, f.number, 0), Some(800));
        assert_eq!(stream_retry(core, 1, f.number, 0), None);
        let next = stream_ahead(core, 1, 1, Some(0)).pop().unwrap();
        assert_eq!(stream_retry(core, 1, next.number, 0), Some(400));
        assert_eq!(stream_seek(core, 1, 97, false), [next.number]);
        assert_eq!(stream_retry(core, 1, next.number, 0), None);
        let again = stream_need(core, 1, 1, 8).unwrap().fetch.unwrap();
        assert_eq!(stream_retry(core, 1, again.number, 0), Some(400));
        assert_eq!(stream_retry(core, 1, again.number, 403), None);
        stream_finished(core, 1, again.number);
        assert_eq!(stream_retry(core, 1, again.number, 0), None);
        stream_end(core, 1);
    });
}

#[test]
fn assembly_uses_the_same_slots_and_lengths_as_playback() {
    let cases = Json::read(include_str!("../../../vectors/file_disk_v1.json")).unwrap();
    for row in cases.get("order").unwrap().list().unwrap() {
        let numbers = |key| row.get(key).unwrap().list().unwrap().iter().map(|n| n.int().unwrap()).collect::<Vec<_>>();
        let bytes = |key| numbers(key).into_iter().map(|n| n as u8).collect::<Vec<_>>();
        let slots = numbers("slots").into_iter().flat_map(|n| (n as i32).to_ne_bytes()).collect::<Vec<_>>();
        let size = row.get("size").unwrap().int().unwrap();
        let chunk = row.get("chunk").unwrap().int().unwrap();
        let shape = stream_shape(size, chunk).unwrap();
        assert_eq!(shape.index_size, slots.len() as i64);
        assert_eq!((0..shape.chunks).map(|i| stream_bytes(size, chunk, i).unwrap()).sum::<i64>(), size);
        let part = Partial::new(size, chunk).unwrap();
        let mut got = Vec::new();
        let yes = ordered_chunks(&part, &slots, io::Cursor::new(bytes("source")), &mut got).unwrap();
        if row.get("ordered").unwrap().is_null() {
            assert!(!yes);
        } else {
            assert!(yes);
            assert_eq!(got, bytes("ordered"));
        }
    }
}

#[test]
fn the_first_missing_chunk_follows_the_contiguous_prefix() {
    let mut core = Core::default();
    let index = [0i32, 3, -1, 1, -1].into_iter().flat_map(i32::to_le_bytes).collect::<Vec<_>>();
    let opened = stream_begin(&mut core, 1, StreamConfig { size: 41, chunk: 10, lot: 16, ahead: 10 }, &index, 40).unwrap();
    assert_eq!(opened.view.missing, Some(2));
    for (first, missing) in [(2, Some(4)), (4, None)] {
        let fetch = stream_need(&mut core, 1, first, 4).unwrap().fetch.unwrap();
        let write = stream_write(&mut core, 1, fetch.number).unwrap();
        assert_eq!((write.index_offset, write.count), (first * 4, 1));
        let stored = stream_stored(&mut core, 1, write.slot).unwrap();
        assert_eq!(stored.slots, [StreamSlot { chunk: first as u32, slot: write.slot }]);
        assert_eq!(stored.view.missing, missing);
        stream_finished(&mut core, 1, fetch.number);
    }
}

#[test]
fn the_host_only_publishes_a_complete_verified_download() {
    use StreamAssembly::*;
    let unique = crate::files::hex(&crate::crypto::random::<12>());
    let dir = std::env::temp_dir().join(format!("uplink-stream-{unique}"));
    fs::create_dir(&dir).unwrap();
    let source = dir.join("a.stream");
    let target = dir.join("output.assembling");
    let (path, destination) = (source.to_str().unwrap(), target.to_str().unwrap());
    let digest = crate::files::hex(&crate::crypto::sha256(b"abcde"));
    fs::write(path, b"abcd").unwrap();
    assert_eq!(stream_assemble(path, destination, None, 5, 2, "").unwrap(), Short);
    assert!(!target.exists());
    fs::write(path, b"abcde-extra").unwrap();
    assert_eq!(stream_assemble(path, destination, None, 5, 2, &digest).unwrap(), Ready);
    assert!(!source.exists());
    assert_eq!(fs::read(destination).unwrap(), b"abcde");
    fs::write(path, b"e_abcd").unwrap();
    let slots = [1i32, 2, 0].into_iter().flat_map(i32::to_ne_bytes).collect::<Vec<_>>();
    assert_eq!(stream_assemble(path, destination, Some(&slots), 5, 2, &digest).unwrap(), Ready);
    assert_eq!(fs::read(destination).unwrap(), b"abcde");
    fs::write(path, b"x_abcd").unwrap();
    assert_eq!(stream_assemble(path, destination, Some(&slots), 5, 2, &digest).unwrap(), Different);
    assert_eq!(stream_assemble(path, destination, Some(&slots[..8]), 5, 2, "").unwrap(), Short);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn player_and_save_lifetimes_match_the_device() {
    let rows = Json::read(include_str!("../../../vectors/stream_playback_v1.json")).unwrap();
    for run in rows.get("rounds").unwrap().list().unwrap() {
        let mut life = stream_life(None, StreamUse::Hold);
        for movement in run.list().unwrap() {
            let [action, users, saves, closed, stopped, retire, shutdown] = movement.list().unwrap() else { panic!() };
            life = stream_life(Some(life), StreamUse::named(action.str().unwrap()).unwrap());
            assert_eq!((i64::from(life.users), i64::from(life.saves)), (users.int().unwrap(), saves.int().unwrap()));
            assert_eq!((life.closed, life.stopped), (closed.bool().unwrap(), stopped.bool().unwrap()));
            assert_eq!((life.retire, life.shutdown), (retire.bool().unwrap(), shutdown.bool().unwrap()));
        }
    }
}

#[test]
fn the_first_probe_and_last_slice_match_the_device() {
    let rows = Json::read(include_str!("../../../vectors/stream_playback_v1.json")).unwrap();
    for run in rows.get("slices").unwrap().list().unwrap() {
        let [start, end, steps] = run.list().unwrap() else { panic!() };
        let range = format!("bytes={start}-{end}");
        let body = stream_reply(Some("token"), Some("token"), "GET", Some(&range), "audio/mp4", 31, 10).body.unwrap();
        let mut i = body.first;
        for step in steps.list().unwrap() {
            let [index, from, until, through, probe, ahead, last] = step.list().unwrap() else { panic!() };
            let got = stream_slice(body.clone(), i, 10);
            assert_eq!((got.index, got.from, got.until), (index.int().unwrap(), from.int().unwrap(), until.int().unwrap()));
            assert_eq!(
                (got.through, got.probe, got.ahead, got.last),
                (through.int().unwrap(), probe.int(), ahead.int().unwrap(), last.bool().unwrap())
            );
            i = got.ahead;
        }
    }
    assert_eq!(stream_whole(5).held, [StreamFraction { start: 0.0, end: 1.0 }]);
    assert!(stream_whole(0).held.is_empty());
    let mut part = Partial::new(25, 10).unwrap();
    let index = [0_i32, -1, 1].into_iter().flat_map(i32::to_le_bytes).collect::<Vec<_>>();
    assert!(part.resume(&index, 20));
    let reads = Reads::new(4, 10, &part);
    let player = Player { part, reads, writing: None, ordered: false };
    assert_eq!(player.progress().held, [StreamFraction { start: 0.0, end: 0.4 }, StreamFraction { start: 0.8, end: 1.0 }]);
}

#[test]
fn cache_slices_and_slot_offsets_match_short_and_full_chunks() {
    let data = Json::read(include_str!("../../../vectors/stream_cache_ranges_v1.json")).unwrap();
    for row in data.get("plans").unwrap().list().unwrap() {
        let [size, chunk, first, last, rows] = row.list().unwrap() else { panic!() };
        let plan = stream_cache(vec![], None, first.int().unwrap(), last.int().unwrap(), size.int().unwrap(), chunk.int().unwrap());
        let got = plan.insert.into_iter().map(|b| json!([b.index, b.from, b.until, b.direct])).collect::<Vec<_>>();
        assert_eq!(Json::List(got), *rows);
    }
    for row in data.get("reads").unwrap().list().unwrap() {
        let [chunk, slot, expected] = row.list().unwrap() else { panic!() };
        let read = stream_read_at(41, 10, chunk.int().unwrap(), slot.int().unwrap() as i32);
        assert_eq!(Json::from(read.map(|r| json!([r.offset, r.length]))), *expected);
    }
}

#[test]
fn reads_promote_hits_and_failures_never_append_to_media() {
    let data = Json::read(include_str!("../../../vectors/file_transfer_v1.json")).unwrap();
    let keys = |j: &Json| j.list().unwrap().iter().map(|k| k.int().unwrap()).collect::<Vec<_>>();
    for row in data.get("ram").unwrap().list().unwrap() {
        let [held, index, hit, order] = row.list().unwrap() else { panic!() };
        let result = stream_access(keys(held), index.int().unwrap());
        assert_eq!(result.hit, hit.bool().unwrap());
        assert_eq!(result.order, keys(order));
    }
    let read = stream_access((0..8).collect(), 0);
    let add = stream_cache(read.order, None, 8, 8, 250, 10);
    assert_eq!(add.discard, [1]);
    assert_eq!(add.order, [2, 3, 4, 5, 6, 7, 0, 8]);
    let invalid = stream_cache(add.order.clone(), None, 9, 8, 250, 10);
    assert_eq!(invalid.order, add.order);
    for row in data.get("errors").unwrap().list().unwrap() {
        let [started, message, expected] = row.list().unwrap() else { panic!() };
        let reply = stream_failure(started.bool().unwrap(), message.str());
        assert_eq!(Json::from(reply.map(|r| json!([i64::from(r.status), r.length, r.message]))), *expected);
    }
}
