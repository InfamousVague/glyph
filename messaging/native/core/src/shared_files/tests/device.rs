use super::{at, list, number, text, yes};
use crate::json::Json;
use crate::shared_files::device::*;
use crate::shared_files::send::{UploadState, UploadView};
use std::sync::LazyLock;

static DATA: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/files_device_v1.json")).unwrap());

fn rows(name: &str) -> impl Iterator<Item = &'static [Json]> {
    list(at(&DATA, name)).iter().map(list)
}
fn state(n: &Json) -> UploadState {
    UploadState::ALL[number(n) as usize]
}

#[test]
fn log_recovery_is_bounded_without_skipping_the_crossing_entry() {
    for row in rows("pages") {
        let [kept, count, expected] = row else { panic!() };
        let length = number(count) as u32;
        let start = files_begin_space(false, None, true, false, yes(kept), length);
        let mut pages = vec![];
        let mut from = 0;
        while from < length && start.window != 0 {
            let lengths = (from..length.min(from + start.window))
                .map(|i| match i {
                    1 => 262144,
                    144 => 270000,
                    _ => 21,
                })
                .collect();
            let count = files_restore_count(lengths);
            assert!(count > 0);
            from += count;
            pages.push(i64::from(from));
        }
        assert_eq!(pages, list(expected).iter().map(number).collect::<Vec<_>>());
    }
    assert!(files_begin_space(false, Some("joined"), true, false, false, 0).defer);
    assert!(!files_begin_space(true, Some("joined"), true, false, false, 0).defer);
}

#[test]
fn exit_stops_every_copy_and_permission_is_rechecked() {
    for row in rows("drives") {
        let [a, b, seeds, stopped] = row else { panic!() };
        let seen = |seed, drive| FileDriveSeen { seed, drive };
        let transfers = vec![seen("b", yes(b)), seen("a", false), seen("b", yes(b))];
        let result = files_exit(vec![seen("a", yes(a))], transfers.clone());
        assert_eq!(result.seeds, list(seeds).iter().map(text).collect::<Vec<_>>());
        assert_eq!(result.stop.iter().map(|i| transfers[*i as usize].seed).collect::<Vec<_>>(), list(stopped).iter().map(text).collect::<Vec<_>>());
    }
    for row in rows("permissions") {
        let [left, same, account, role, circle, allowed, active] = row else { panic!() };
        let add = files_upload_allowed(yes(circle), yes(account).then(|| yes(role)));
        assert_eq!(add, yes(allowed));
        assert_eq!(files_upload_current(yes(left), Some("one"), yes(same).then_some("one")) && add, yes(active));
    }
    assert!(files_upload_current(false, None, None));
}

#[test]
fn retries_progress_and_the_last_local_write() {
    for row in rows("transfers") {
        let [n, up, cancel, held, register, wait] = row else { panic!() };
        let got = files_queue_work(vec![FileQueueItem { up: yes(up), state: state(n), cancelled: yes(cancel), registered: yes(held) }]);
        assert_eq!((!got.register.is_empty(), got.waiting), (yes(register), yes(wait)));
    }
    for row in rows("progress") {
        let [n, done, size, scaled] = row else { panic!() };
        assert_eq!((files_progress(number(done), number(size), state(n)) * 1e6).round() as i64, number(scaled));
    }
    for row in rows("pct") {
        let [read, expected] = row else { panic!() };
        assert_eq!(i64::from(files_hash_percent(number(read), 100)), number(expected));
    }
    for row in rows("changes") {
        let [n, locked, jump, stable, error, notify, moved] = row else { panic!() };
        let next = state(n);
        let old = UploadView {
            handle: 0,
            state: if yes(stable) { next } else { UploadState::Running },
            retryable: true,
            error: None,
            done: 0,
            blob: Some("old".into()),
            tries: 0,
        };
        let show =
            UploadView { state: next, done: if yes(jump) { 10 } else { 0 }, blob: Some(if yes(jump) { "new" } else { "old" }.into()), ..old.clone() };
        let it = files_upload_change(old, show, yes(locked).then_some("Waiting for keys…"));
        if next == UploadState::Done {
            assert_eq!(it, None);
        } else {
            let it = it.unwrap();
            assert_eq!((it.error.as_deref(), it.notify, it.moved, it.renamed), (error.str(), yes(notify), yes(moved), yes(jump)));
        }
    }
}

#[test]
fn thumbnail_sources_limits_and_size_order() {
    for row in rows("pictures") {
        let [kind, size, path, from] = row else { panic!() };
        let answer = files_thumb_source(number(kind) as u32, number(size), yes(path), true);
        assert_eq!(format!("{answer:?}").to_lowercase(), text(from));
    }
    assert!(files_thumb_local(0, 40 << 20));
    assert!(!files_thumb_local(0, (40 << 20) + 1));
    assert!(files_thumb_local(1, 1 << 31));
    assert_eq!(files_thumb_slots(1, 5), 1);
    assert_eq!(files_thumb_slots(2, 5), 0);
    assert_eq!(files_thumb_sizes(100, 100, 1024)[0].width, Some(160));
    assert_eq!(files_thumb_sizes(90, 100, 1024)[0].height, Some(160));
}
