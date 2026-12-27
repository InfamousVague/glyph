//! The disk limits stay in cache-limits.json. Only the host may open the directory, inspect without
//! following links, recheck busy entries and subtract bytes actually removed.
use crate::json::Json;
use crate::time::{DAY, MINUTE};
use crate::{calls, json, wire};
use std::collections::HashSet;

const CACHE_MIB: [Option<i64>; 5] = [None, Some(256), Some(1024), Some(2048), Some(5120)];
const CACHE_DAYS: [Option<i64>; 5] = [None, Some(7), Some(14), Some(30), Some(90)];

fn stream_paths(base: &str) -> [String; 2] {
    [format!("{base}.chunks"), format!("{base}.stream")]
}

wire! {
    pub struct FileCacheChoices { pub sizes: Vec<Option<i64>>, pub expiry: Vec<Option<i64>>, }
    pub struct FileCacheTally { pub downloads: i64, pub streams: i64, pub removed: i64, }
    pub struct FileCacheObservation { pub tally: FileCacheTally, pub modified: i64, }
    pub struct FileCachePaths {
        pub directory: String,
        pub whole: String,
        pub part: String,
        pub data: String,
        pub index: String,
    }
    pub struct FileCacheSchedule {
        pub bytes: Option<i64>,
        pub age: Option<i64>,
        pub quiet: Option<i64>,
        pub every: Option<i64>,
    }
    pub struct FilesLimits {
        pub mib:Option<i64>,
        pub days:Option<i64>,
    }
    pub struct FileCacheRoot {
        pub path: String,
        pub errors: u32,
        pub sweep: bool,
        pub batch: u32,
    }
    pub struct FileCacheSlot {
        pub id: String,
        pub stream: bool,
    }
    pub struct FileCachePart {
        pub path: String,
        pub bytes: i64,
        pub modified: i64,
    }
    pub struct FileCacheSize {
        pub bytes: i64,
        pub modified: i64,
    }
    pub struct FileCacheCheck {
        pub delta: i64,
        pub unchanged: bool,
    }
    pub struct FilesCacheEntry {
        pub id:String,
        pub stream:bool,
        pub parts:u32,
        pub modified:i64,
        pub busy:bool,
    }
}

impl FilesLimits {
    fn valid(&self) -> bool {
        CACHE_MIB.contains(&self.mib) && CACHE_DAYS.contains(&self.days)
    }
    fn read(j: &Json) -> Option<Self> {
        if !j.get("version")?.is_one() {
            return None;
        }
        let number = |key: &str| match j.get(key)? {
            Json::Null => Some(None),
            v => Some(Some(v.int()?)),
        };
        let limits = Self { mib: number("limitMiB")?, days: number("days")? };
        limits.valid().then_some(limits)
    }
}

fn size(parts: &[FileCachePart]) -> FileCacheSize {
    FileCacheSize {
        bytes: parts.iter().fold(0i64, |sum, part| sum.wrapping_add(part.bytes)),
        modified: parts.iter().map(|part| part.modified).max().unwrap_or_default(),
    }
}

fn proper(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f'))
}

impl FilesCacheEntry {
    fn orphan(&self) -> bool {
        self.parts < if self.stream { 2 } else { 1 }
    }
}

calls! {
    now {
        /// A playback, a fetch and an explicit removal must agree on every sibling.
        pub fn files_cache_paths(root: &str, id: &str, name: &str) -> FileCachePaths {
            let directory = format!("{root}/{id}");
            let whole = format!("{directory}/{}", super::super::store::files_cached_name(name));
            let [index, data] = stream_paths(&directory);
            FileCachePaths { part: format!("{directory}.part"), data, index, directory, whole }
        }
        /// User limits apply only after opting in. Partial streams have their own
        /// bounds, even when no automatic maintenance timer is running.
        pub fn files_cache_schedule(limits: FilesLimits, running: bool, streams: bool) -> FileCacheSchedule {
            let active = running && (limits.mib.is_some() || limits.days.is_some());
            FileCacheSchedule {
                bytes: if streams {Some(1 << 30)} else {limits.mib.map(|n|n << 20)},
                age: if streams {Some(14 * DAY)} else {limits.days.map(|n|n.saturating_mul(DAY))},
                quiet: active.then_some(MINUTE),
                every: active.then_some(DAY),
            }
        }

        pub fn files_cache_choices() -> FileCacheChoices {
            FileCacheChoices { sizes: CACHE_MIB.to_vec(), expiry: CACHE_DAYS.to_vec() }
        }
        /// A download folder with a second child belongs to somebody else.
        /// Remove index before data so interrupted streams remain recoverable.
        pub fn files_cache_inspect(base: &str, stream: bool, children: u32, first: Option<&str>) -> Option<Vec<String>> {
            if stream { return Some(stream_paths(base).into()); }
            match children {
                0 => Some(vec![]),
                1 => Some(vec![first?.to_owned()]),
                _ => None,
            }
        }
        /// Only successful deletions count as reclaimed space. A replacement
        /// can increase or decrease the live total without reclaiming bytes.
        pub fn files_cache_adjust(tally: FileCacheTally, stream: bool, delta: i64, removed: i64) -> FileCacheTally {
            let mut counts = tally;
            let group = if stream { &mut counts.streams } else { &mut counts.downloads };
            *group = group.wrapping_add(delta).wrapping_sub(removed);
            counts.removed = counts.removed.wrapping_add(removed);
            counts
        }
        pub fn files_cache_observe(tally: FileCacheTally, stream: bool, parts: Vec<FileCachePart>) -> FileCacheObservation {
            let entry = size(&parts);
            FileCacheObservation { tally: files_cache_adjust(tally, stream, entry.bytes, 0), modified: entry.modified }
        }
        pub fn files_cache_cutoff(now: i64, age: Option<i64>) -> Option<i64> {
            age.map(|age| now.saturating_sub(age))
        }
        /// A trailing separator can make an lstat follow a link. An initially empty root means no cache.
        pub fn files_cache_root(path: &str, windows: bool, clear: Option<bool>, limit: Option<i64>, age: Option<i64>) -> FileCacheRoot {
            let clean = path.trim_end_matches(|c| c == '/' || windows && c == '\\');
            FileCacheRoot {
                path: clean.into(), errors: u32::from(clean.is_empty() && !path.is_empty()),
                sweep: clear.is_some() || limit.is_some() || age.is_some(), batch: 16,
            }
        }
        /// A stream is as fresh as its most recently touched sibling.
        pub fn files_cache_size(parts: Vec<FileCachePart>) -> FileCacheSize {
            size(&parts)
        }
        /// Account for a replacement, even though it must not be removed on this pass.
        pub fn files_cache_check(before: Vec<FileCachePart>, fresh: Option<Vec<FileCachePart>>) -> FileCacheCheck {
            let delta = fresh.as_deref().map_or(0, |parts| size(parts).bytes).wrapping_sub(size(&before).bytes);
            FileCacheCheck { delta, unchanged: fresh.as_ref() == Some(&before) }
        }
        /// The paths eligible for inspection, once per entry. Inspect both stream siblings together.
        pub fn files_cache_slots(names: Vec<&str>, streams_only: bool) -> Vec<FileCacheSlot> {
            let mut seen = HashSet::new();
            names
                .into_iter()
                .filter_map(|name| {
                    let id = name.strip_suffix(".stream").or_else(|| name.strip_suffix(".chunks"));
                    match id {
                        Some(id) if proper(id) && seen.insert(id) => Some(FileCacheSlot { id: id.into(), stream: true }),
                        None if !streams_only && proper(name) => Some(FileCacheSlot { id: name.into(), stream: false }),
                        _ => None,
                    }
                })
                .collect()
        }
        /// A broken policy must be reported, never replaced with a smaller one.
        pub fn files_cache_read(text: &str) -> Option<FilesLimits> {
            FilesLimits::read(&Json::read(text)?)
        }
        /// Encode the two choices in the order kept since version one.
        pub fn files_cache_write(limits: FilesLimits) -> Option<String> {
            limits.valid().then(|| json!({"version":1,"limitMiB":limits.mib,"days":limits.days}).to_string())
        }
        /// Tightening either bound calls for a sweep immediately after the new policy is durable.
        pub fn files_cache_tighter(current: FilesLimits, next: FilesLimits) -> bool {
            let lower = |a: Option<i64>, b: Option<i64>| b.is_some_and(|b| a.is_none_or(|a| b < a));
            next.valid() && (lower(current.mib, next.mib) || lower(current.days, next.days))
        }
        /// A candidate's turn. The host passes live byte counts, including failed removals and replacements.
        pub fn files_cache_remove(stream: bool, parts: u32, modified: i64, clear: Option<bool>, cutoff: Option<i64>, limit: Option<i64>, total: i64) -> bool {
            if let Some(group) = clear {
                return group == stream;
            }
            if cutoff.is_none() && limit.is_none() {
                return false;
            }
            parts < (if stream { 2 } else { 1 }) || cutoff.is_some_and(|at| modified < at) || limit.is_some_and(|max| total > max)
        }
    }
    aside {
        /// Indices in deletion order. A stream's modified time is the later of its parts' times.
        pub fn files_cache_order(entries: Vec<FilesCacheEntry>, clear: Option<bool>) -> Vec<u32> {
            let mut order: Vec<_> = entries
                .iter()
                .enumerate()
                .filter(|(_, e)| {
                    !e.busy && proper(&e.id) && clear.is_none_or(|v| v == e.stream) && if e.stream { (1..=2).contains(&e.parts) } else { e.parts <= 1 }
                })
                .collect();
            order.sort_by_key(|(_, e)| (!e.orphan(), if e.orphan() { 0 } else { e.modified }, e.id.as_str(), e.stream));
            order.into_iter().map(|(i, _)| i as u32).collect()
        }
    }
}

#[cfg(test)]
mod maintenance_tests {
    use super::*;

    #[test]
    fn supported_choices_match_the_stored_policy() {
        let choices = files_cache_choices();
        assert_eq!(choices.sizes, [None, Some(256), Some(1024), Some(2048), Some(5120)]);
        assert_eq!(choices.expiry, [None, Some(7), Some(14), Some(30), Some(90)]);
        assert_eq!(files_cache_cutoff(1000, Some(10)), Some(990));
    }

    #[test]
    fn cache_paths_and_accounting_match_the_pre_delete_inspection() {
        assert!(files_cache_inspect("a", false, 0, None).unwrap().is_empty());
        assert_eq!(files_cache_inspect("a", false, 1, Some("a/one")).unwrap(), ["a/one"]);
        assert!(files_cache_inspect("a", false, 2, Some("a/one")).is_none());
        assert_eq!(files_cache_inspect("a", true, 0, None).unwrap(), ["a.chunks", "a.stream"]);
        let start = FileCacheTally { downloads: 9, streams: 0, removed: 0 };
        let part = |name: &str, bytes, modified| FileCachePart { path: name.into(), bytes, modified };
        let inventory = files_cache_observe(start, true, vec![part("a.chunks", 5, 22), part("a.stream", 4, 19)]);
        assert_eq!(inventory.modified, 22);
        let replacement = files_cache_adjust(inventory.tally, false, 3, 0);
        let one_removed = files_cache_adjust(replacement, true, 0, 5);
        assert_eq!(one_removed, FileCacheTally { downloads: 12, streams: 4, removed: 5 });
    }
}
