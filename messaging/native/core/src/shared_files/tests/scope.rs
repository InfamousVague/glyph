use super::{at, list, number, text, yes};
use crate::json::Json;
use crate::running::Core;
use crate::shared_files::{Place, folder::*, sync::Pass};
use std::sync::LazyLock;

static DATA: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/folder_scope_v1.json")).unwrap());

#[test]
fn legacy_reservations_still_block_overlaps_without_becoming_drives() {
    for row in list(at(&DATA, "choices")) {
        let [separator, paths, mine, expected] = list(row) else { panic!() };
        let picked = folder_choices(list(paths).iter().map(text).collect(), mine.str(), text(separator));
        assert_eq!(picked.len(), list(expected).len());
        for (item, row) in picked.iter().zip(list(expected)) {
            let [index, space] = list(row) else { panic!() };
            assert_eq!(item.index, number(index) as u32);
            assert_eq!(item.space.as_deref(), space.str());
        }
    }
    let seed = "23".repeat(32);
    let room = Place::of(&seed).unwrap().room;
    let channels = ["chat", "files", "files"].map(|kind| FolderChannel { seed: &seed, kind });
    assert_eq!(folder_selected(&room, channels.to_vec()), Some(1));
    assert_eq!(folder_selected(&room, channels[..1].to_vec()), None);
}

#[test]
fn digest_fallback_and_paths_do_not_depend_on_the_platform() {
    for row in list(at(&DATA, "rows")) {
        let [folder, sha, path, lower, known] = list(row) else { panic!() };
        let input =
            FolderListing { id: "1".into(), folder: folder.str().map(str::to_owned), name: "one.txt".into(), size: 1, sha: text(sha).into(), at: 1 };
        let item = folder_listing(vec![input]).pop().unwrap();
        assert_eq!(item.path, text(path));
        assert_eq!(item.sha, text(lower));
        assert_eq!(folder_digest(sha.str()).as_deref(), known.str());
    }
    assert!(folder_digest(None).is_none());
}

#[test]
fn delete_permission_and_rename_conditions_are_rechecked() {
    for (i, expected) in list(at(&DATA, "remove")).iter().enumerate() {
        assert_eq!(folder_removal(i & 1 != 0, i & 4 != 0), FolderRemoval::named(text(expected)).unwrap());
    }
    let stamp = |value: &Json| value.int().map(|modified| LocalStamp { size: 1, modified });
    for row in list(at(&DATA, "move")) {
        let [now, was, empty, answer] = list(row) else { panic!() };
        assert_eq!(folder_aside(stamp(was), stamp(now), yes(empty)), yes(answer));
    }
}

#[test]
fn a_failed_journal_is_replaced_once_and_a_failed_whole_is_fatal() {
    let mut running = Core::default();
    running.files.folders.insert(8, Pass::new("Files", Default::default(), Default::default(), &Default::default()));
    for (&step, expected) in RecordStep::ALL.iter().zip(list(at(&DATA, "recover"))) {
        let got = folder_recover(&mut running, 8, step);
        assert_eq!(got.is_some(), yes(expected));
        if let Some(write) = got {
            assert_eq!(write.step, RecordStep::Record);
        }
    }
    assert!(folder_recover(&mut running, 9, RecordStep::More).is_none());
}
