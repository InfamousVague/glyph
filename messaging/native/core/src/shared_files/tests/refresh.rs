use super::{at, list, number, text, yes};
use crate::json::Json;
use crate::shared_files::store::*;
use std::sync::LazyLock;
static DATA: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/file_refresh_v1.json")).unwrap());

#[test]
fn the_last_reader_releases_the_subscription_and_only_visible_spaces_are_woken() {
    let mut previous = None;
    for row in list(at(&DATA, "cycles")) {
        let [event, holds, waiting, tried, stop] = list(row) else { panic!() };
        let action = match text(event) {
            "close" => FileWatchEvent::Close,
            "open" => FileWatchEvent::Open,
            "missing" => FileWatchEvent::Missing,
            "reading" => FileWatchEvent::Reading,
            "keys" => FileWatchEvent::Keys,
            _ => panic!(),
        };
        let seen = files_watch(previous, action, if action == FileWatchEvent::Missing { 100 } else { 120 });
        assert_eq!((i64::from(seen.holds), seen.waiting, seen.tried, seen.release), (number(holds), yes(waiting), number(tried), yes(stop)));
        previous = Some(seen);
    }
    let watch = previous.unwrap();
    let spaces = vec![
        FileWatchSeen { watch: Some(files_watch(Some(watch.clone()), FileWatchEvent::Close, 130)), offline: true },
        FileWatchSeen { watch: Some(watch), offline: true },
    ];
    assert_eq!(files_wakeups(spaces.clone(), 10_000_120), vec![FileWake { index: 1, refresh: false }]);
    assert_eq!(files_wakeups(spaces, 10_000_121), vec![FileWake { index: 1, refresh: true }]);
    for row in list(at(&DATA, "due")) {
        let [target, want] = list(row) else { panic!() };
        assert_eq!(files_notice(target.int(), 5), yes(want));
    }
}

#[test]
fn unfinished_authors_and_deletion_proofs() {
    for row in list(at(&DATA, "parts")) {
        let [me, by, owner, proof] = list(row) else { panic!() };
        assert_eq!(files_needs_proof(me.str(), text(by), owner.str()), yes(proof));
    }
    let authors = [("a", ""), ("c", "Jo"), ("a", "Sam"), ("c", "Lee")].map(|(id, name)| FileContributor { id, name });
    for row in list(at(&DATA, "by")) {
        let [by, name] = list(row) else { panic!() };
        let found = files_uploader(text(by), Some("b"), authors.to_vec());
        assert_eq!(if found.mine { Some("you") } else { found.name.as_deref() }, name.str());
    }
    for row in list(at(&DATA, "status")) {
        let [status, want] = list(row) else { panic!() };
        assert_eq!(files_part_gone(number(status)), yes(want));
    }
}
