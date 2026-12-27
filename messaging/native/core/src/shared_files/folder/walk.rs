//! A metadata-only pass over a selected folder. Never descend through a link or probe an unsafe remote name.
//! Publication and content access are separate steps and must recheck the path just before use.
use super::{FolderScan, FolderTarget, LocalEntry, LocalStamp, folder_order};
use crate::shared_files::sync::{self, Found, Left, Stamp};
use std::collections::HashSet;
use std::fs::{self, Metadata};
use std::io;
use std::path::Path;
use std::time::UNIX_EPOCH;

fn link(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Includes junctions and mount points.
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.is_symlink()
    }
}

fn directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| !link(&m) && m.is_dir())
}

fn stamp(meta: &Metadata) -> Option<Stamp> {
    let modified = match meta.modified().ok()?.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_millis()).ok()?,
        Err(e) => -i64::try_from(e.duration().as_nanos().div_ceil(1_000_000)).ok()?,
    };
    Some(Stamp { size: meta.len().try_into().ok()?, modified })
}

struct Walk {
    latest: i64,
    limit: usize,
    scan: FolderScan,
}

impl Walk {
    fn skip(&mut self, reason: Left) {
        self.scan.unreadable |= reason == Left::Unreadable;
        self.scan.skipped.push(format!("{reason:?}"));
    }

    fn visit(&mut self, dir: &Path, prefix: &str, depth: usize) {
        if !directory(dir) {
            self.skip(Left::Unreadable);
            return;
        }
        let names = fs::read_dir(dir).and_then(|entries| {
            entries.map(|e| e?.file_name().into_string().map_err(|_| io::ErrorKind::InvalidData.into())).collect::<io::Result<Vec<_>>>()
        });
        let Ok(names) = names else {
            self.skip(Left::Unreadable);
            return;
        };
        for item in folder_order(names.iter().map(String::as_str).collect()) {
            if self.scan.here.len() >= self.limit {
                self.scan.capped = true;
                return;
            }
            if item.hidden {
                continue;
            }
            let name = &names[item.index as usize];
            let path = dir.join(name);
            let Ok(meta) = fs::symlink_metadata(&path) else {
                self.skip(Left::Unreadable);
                continue;
            };
            let found = if link(&meta) {
                Found::Link
            } else if meta.is_dir() {
                Found::Folder
            } else if meta.is_file() {
                let Some(it) = stamp(&meta) else {
                    self.skip(Left::Unreadable);
                    continue;
                };
                Found::File(it)
            } else {
                continue;
            };
            match sync::counts_before(name, found, depth, self.latest) {
                Err(Some(why)) => self.skip(why),
                Err(None) => {}
                Ok(()) => match found {
                    Found::File(Stamp { size, modified }) => {
                        self.scan.here.push(LocalEntry { path: format!("{prefix}{name}"), stamp: LocalStamp { size, modified } })
                    }
                    Found::Folder => self.visit(&path, &format!("{prefix}{name}/"), depth + 1),
                    Found::Link => self.skip(Left::Link),
                },
            }
            if self.scan.capped {
                return;
            }
        }
    }
}

/// Check each existing ancestor without following a symlink or junction. The returned
/// directories do not exist yet. Their creation stays with the device.
pub(super) fn parents(root: &str, relative: &str) -> Option<Vec<String>> {
    let mut path = Path::new(root).to_path_buf();
    if !directory(&path) {
        return None;
    }
    let mut missing = Vec::new();
    let mut pieces = relative.split('/').peekable();
    while let Some(name) = pieces.next() {
        if matches!(name, "" | "." | "..") || name.contains(['\\', ':', '\0']) {
            return None;
        }
        if pieces.peek().is_none() {
            break;
        }
        path.push(name);
        if missing.is_empty() {
            match fs::symlink_metadata(&path) {
                Ok(meta) if !link(&meta) && meta.is_dir() => continue,
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                _ => return None,
            }
        }
        missing.push(path.to_str()?.into());
    }
    Some(missing)
}

/// A link at the destination occupies one name. A link above it ends the search.
pub(super) fn target(root: &str, paths: Vec<&str>) -> FolderTarget {
    for (i, path) in paths.into_iter().enumerate() {
        let Some(missing) = parents(root, path) else { return FolderTarget { index: None, blocked: true } };
        if !missing.is_empty() || fs::symlink_metadata(Path::new(root).join(path)).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
            return FolderTarget { index: Some(i as u32), blocked: false };
        }
    }
    FolderTarget { index: None, blocked: false }
}

/// Stop on the first missing parent. An inaccessible path or a link at any level is already occupied.
fn occupied(root: &Path, relative: &str) -> bool {
    let mut path = root.to_path_buf();
    for name in relative.split('/') {
        path.push(name);
        match fs::symlink_metadata(&path) {
            Ok(m) if !link(&m) && m.is_dir() => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return false,
            _ => return true,
        }
    }
    true
}

pub(super) fn scan(root: &str, listed: Vec<String>, latest: i64, limit: u32) -> Option<FolderScan> {
    let root = Path::new(root);
    if !directory(root) {
        return None;
    }
    let mut walk =
        Walk { latest, limit: limit as usize, scan: FolderScan { here: vec![], blocked: vec![], unreadable: false, capped: false, skipped: vec![] } };
    walk.visit(root, "", 0);
    if !directory(root) {
        return None;
    }
    let mut known: HashSet<_> = walk.scan.here.iter().map(|it| it.path.clone()).collect();
    for name in super::folder_probe(listed) {
        if known.insert(name.clone()) && occupied(root, &name) {
            walk.scan.blocked.push(name);
        }
    }
    Some(walk.scan)
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::time::Duration;

    fn root() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("uplink-folder-{}", crate::files::hex(&crate::crypto::random::<12>())));
        fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn invalid_and_missing_names_are_never_overwrite_candidates() {
        let dir = root();
        let root = dir.to_str().unwrap();
        let denied = ["../escape", "/root", "folder/../file", "new/f", "new/f", "held", "held/f"];
        let listed = || denied.iter().copied().map(String::from).collect();
        fs::write(dir.join("held"), "held").unwrap();
        let got = scan(root, listed(), 0, 0).unwrap();
        assert_eq!(got.blocked, ["held", "held/f"]);
        assert!(got.capped);
        fs::remove_dir_all(&dir).unwrap();
        assert!(scan(root, listed(), 0, 0).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn use_the_first_free_name_unless_a_parent_blocks_it() {
        use crate::json::Json;
        let dir = root();
        let base = dir.to_str().unwrap();
        fs::write(dir.join("saved"), "stay").unwrap();
        fs::create_dir(dir.join("a")).unwrap();
        std::os::unix::fs::symlink(dir.join("a"), dir.join("shortcut")).unwrap();
        let data = Json::read(include_str!("../../../vectors/folder_target_v1.json")).unwrap();
        for row in data.get("targets").unwrap().list().unwrap() {
            let [names, expected, blocked] = row.list().unwrap() else { panic!() };
            let names = names.list().unwrap().iter().map(|value| value.str().unwrap()).collect::<Vec<_>>();
            let plan = target(base, names.clone());
            assert_eq!(plan.index.map(|i| names[i as usize]), expected.str());
            assert_eq!(plan.blocked, blocked.bool().unwrap());
        }
        assert_eq!(parents(base, "new/f/g").unwrap(), [format!("{base}/new"), format!("{base}/new/f")]);
        assert!(!dir.join("new").exists());
        assert!(parents(base, "new/../escape").is_none());
        assert!(parents(base, "shortcut/file").is_none());
        assert!(parents(base, "saved/f").is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn ordered_walk_with_links_matches_the_device() {
        use crate::json::Json;
        use std::os::unix::fs::symlink;
        let dir = root();
        let time = 1_700_000_000_000;
        for (i, name) in [".hidden", "A/first", "A/second", "B", "C/hot", "Z"].iter().enumerate() {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, vec![b'x'; i + 1]).unwrap();
            let delta = if *name == "C/hot" { 10000 } else { 0 };
            fs::File::open(path).unwrap().set_modified(UNIX_EPOCH + Duration::from_millis(time + delta)).unwrap();
        }
        symlink(dir.join("A"), dir.join("E")).unwrap();
        assert!(scan(dir.join("E").to_str().unwrap(), vec![], 0, 5).is_none());
        let data = Json::read(include_str!("../../../vectors/folder_scan_v1.json")).unwrap();
        for page in data.get("pages").unwrap().list().unwrap() {
            let [limit, files, skipped, capped, taken] = page.list().unwrap() else { panic!() };
            let listed = data.get("listed").unwrap().list().unwrap().iter().map(|n| n.str().unwrap().to_owned()).collect();
            let got = scan(dir.to_str().unwrap(), listed, time as i64, limit.int().unwrap() as u32).unwrap();
            assert_eq!(got.capped, capped.bool().unwrap());
            assert_eq!(got.blocked, taken.list().unwrap().iter().map(|n| n.str().unwrap()).collect::<Vec<_>>());
            assert_eq!(got.here.len(), files.list().unwrap().len());
            for (entry, expected) in got.here.iter().zip(files.list().unwrap()) {
                let [name, size, stamp] = expected.list().unwrap() else { panic!() };
                assert_eq!(entry.path, name.str().unwrap());
                assert_eq!(entry.stamp.size, size.int().unwrap());
                assert_eq!(entry.stamp.modified, stamp.int().unwrap());
            }
            for (why, words) in [("Link", "a link"), ("StillWritten", "still being written")] {
                assert_eq!(got.skipped.iter().filter(|it| *it == why).count() as i64, skipped.get(words).and_then(Json::int).unwrap_or(0));
            }
            assert!(!got.unreadable);
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
