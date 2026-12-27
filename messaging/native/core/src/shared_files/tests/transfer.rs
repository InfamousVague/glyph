use super::{at, list, number, text, yes};
use crate::json::Json;
use crate::shared_files::device::*;
use std::sync::LazyLock;

static DATA: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/file_transfer_v1.json")).unwrap());

#[test]
fn keys_distinguish_upload_attempts_and_restore_first_unseen_transfer() {
    for row in list(at(&DATA, "keys")) {
        let [at, item, key] = list(row) else { panic!() };
        assert_eq!(files_transfer_key("channel", text(item), at.int()), text(key));
    }
    for row in list(at(&DATA, "dedup")) {
        let [prior, reads, expected] = list(row) else { panic!() };
        let keys = |items: &Json| list(items).iter().map(|key| text(key).to_owned()).collect();
        assert_eq!(files_restore_order(keys(prior), keys(reads)), list(expected).iter().map(|v| number(v) as u32).collect::<Vec<_>>());
    }
}

#[test]
fn author_search_opens_only_the_rooms_it_needs() {
    for row in list(at(&DATA, "names")) {
        let [rooms, calls, expected] = list(row) else { panic!() };
        let rooms = list(rooms);
        let n = rooms.len() as u32;
        let mut result = files_author_search(n, None, None);
        let mut count = 0;
        while let Some(i) = result.next {
            count += 1;
            assert!(count <= i64::from(n));
            result = files_author_search(n, Some(i), rooms[i as usize].str());
        }
        assert_eq!(count, number(calls));
        assert_eq!(result.name.as_deref().unwrap_or("profile"), text(expected));
    }
}

#[test]
fn renamed_files_keep_listing_order_and_an_exact_copy_takes_precedence() {
    for row in list(at(&DATA, "renamed")) {
        let [exact, files, outcome, index] = list(row) else { panic!() };
        let plan = files_stored_copy(yes(exact), list(files).iter().map(yes).collect());
        assert_eq!(plan.keep, text(outcome) == "keep");
        assert_eq!(plan.rename.map(i64::from), index.int());
    }
}
