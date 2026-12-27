use super::{at, list, number, text, yes};
use crate::json::Json;
use crate::shared_files::screen::cache::*;

#[test]
fn cache_paths_and_replacements_match_the_device() {
    let data = Json::read(include_str!("../../../vectors/file_cache_snapshot_v1.json")).unwrap();
    for row in list(at(&data, "roots")) {
        let [path, windows, want, error] = list(row) else { panic!() };
        let plan = files_cache_root(text(path), yes(windows), None, None, None);
        assert_eq!(plan.path, text(want));
        assert_eq!(plan.errors > 0, yes(error));
        assert!(!plan.sweep);
    }
    assert!(files_cache_root("path", false, Some(false), None, None).sweep);
    let rows = list(at(&data, "rows"));
    let parts = |row: &Json| {
        list(&list(row)[0])
            .iter()
            .map(|entry| {
                let [path, bytes, modified] = list(entry) else { panic!() };
                FileCachePart { path: text(path).into(), bytes: number(bytes), modified: number(modified) }
            })
            .collect::<Vec<_>>()
    };
    for row in rows {
        let before = parts(row);
        let [_, bytes, modified, checks] = list(row) else { panic!() };
        let found = files_cache_size(before.clone());
        assert_eq!((found.bytes, found.modified), (number(bytes), number(modified)));
        assert_eq!(list(checks).len(), rows.len() + 1);
        for (i, check) in list(checks).iter().enumerate() {
            let [same, delta] = list(check) else { panic!() };
            let result = files_cache_check(before.clone(), rows.get(i).map(parts));
            assert_eq!((result.unchanged, result.delta), (yes(same), number(delta)));
        }
    }
}
