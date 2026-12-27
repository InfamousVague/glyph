use super::{at, list, number, text, yes};
use crate::json::Json;
use crate::shared_files::screen::cache::*;
use crate::shared_files::stream::*;
use std::sync::LazyLock;

static DATA: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/stream_limits_v1.json")).unwrap());

#[test]
fn optional_limits_and_mandatory_partial_retention() {
    for row in list(at(&DATA, "maintenance")) {
        let [mib, days, streams, running, bytes, age, quiet, every] = list(row) else { panic!() };
        let plan = files_cache_schedule(FilesLimits { mib: mib.int(), days: days.int() }, yes(running), yes(streams));
        assert_eq!((plan.bytes, plan.age, plan.quiet, plan.every), (bytes.int(), age.int(), quiet.int(), every.int()));
    }
}

#[test]
fn all_surfaces_address_the_same_download_and_partial_files() {
    for row in list(at(&DATA, "backing")) {
        let [root, name, directory, whole, part, data, index] = list(row) else { panic!() };
        let paths = files_cache_paths(text(root), "file", text(name));
        assert_eq!(paths.directory, text(directory));
        assert_eq!(paths.whole, text(whole));
        assert_eq!(paths.part, text(part));
        assert_eq!(paths.data, text(data));
        assert_eq!(paths.index, text(index));
    }
}

#[test]
fn index_resets_only_when_needed_with_bounded_blocks() {
    for row in list(at(&DATA, "index")) {
        let [chunks, len, written, total] = list(row) else { panic!() };
        let shape = stream_shape(number(chunks), 1).unwrap();
        let valid = written.is_null();
        assert_eq!(stream_restore(shape.clone(), len.int(), true, false), valid);
        assert!(!stream_restore(shape.clone(), len.int(), true, true));
        assert!(!stream_restore(shape.clone(), len.int(), false, false));
        let fill = stream_index_fill(shape, len.int());
        assert_eq!(fill.is_none(), valid);
        if let Some(fill) = fill {
            assert!(fill.block.len() <= 64 << 10);
            let mut out = fill.block.repeat(fill.repeat as usize);
            out.extend_from_slice(&fill.block[..fill.extra as usize]);
            assert_eq!(out.len() as i64, number(written));
            assert_eq!(out.into_iter().map(i64::from).sum::<i64>(), number(total));
        }
    }
}
