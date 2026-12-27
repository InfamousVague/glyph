use super::{at, list, number, text, yes};
use crate::json::Json;
use crate::shared_files::model::*;
use std::sync::LazyLock;

static DATA: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/files_model_v1.json")).unwrap());

#[test]
fn stored_entries_and_snapshot_match_the_legacy_dart_bytes() {
    let mut entries = Vec::new();
    for row in list(at(&DATA, "rows")) {
        let [input, expected] = list(row) else { panic!() };
        if let Some(entry) = file_read_log(&input.to_string()) {
            assert_eq!(files_log_lines(vec![entry.clone()]).unwrap(), [text(expected)]);
            entries.push(entry);
        } else {
            assert_eq!(text(expected), "null");
        }
    }
    assert_eq!(files_snapshot(entries, Some(4), Some(r#"{"z":1}"#)).unwrap(), text(at(&DATA, "saved")));
    assert_eq!(files_snapshot(vec![], None, None).unwrap(), r#"{"log":[]}"#);
}

#[test]
fn checking_preserves_the_two_caps_including_the_crossing_row() {
    for row in list(at(&DATA, "pages")) {
        let [size, count] = list(row) else { panic!() };
        assert_eq!(i64::from(file_check_count(vec![number(size) as u32; 290])), number(count));
    }
    assert_eq!(file_check_window(), 256);
}

#[test]
fn paths_preserve_exact_segments_and_ancestor_order() {
    assert_eq!(file_folder_names(None).len(), 0);
    for row in list(at(&DATA, "folders")) {
        let [path, name, parent, names, line, inside] = list(row) else { panic!() };
        let path = text(path);
        assert_eq!(file_folder_name(path), text(name));
        assert_eq!(file_folder_parent(path).as_deref(), parent.str());
        assert_eq!(file_folder_names(Some(path)), list(names).iter().map(text).collect::<Vec<_>>());
        assert_eq!(file_folder_line(path), list(line).iter().map(text).collect::<Vec<_>>());
        assert_eq!(file_in_folder(Some(path), "a"), yes(inside));
    }
    let paths = vec![None, Some("a"), Some("a/b"), Some("aa"), Some("a/b/c")];
    assert_eq!(files_under(paths.clone(), "a", false), [1, 2, 4]);
    assert_eq!(files_under(paths, "a", true), [2, 4]);
    assert_eq!(file_join_folder(Some("a"), "../b").as_deref(), Some("a/b"));
    assert_eq!(file_sort_index(Some("type")), 4);
    assert_eq!(file_sort_index(Some("other")), 0);
}
