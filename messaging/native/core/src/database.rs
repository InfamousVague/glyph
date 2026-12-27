//! The database of a device: one file, in which every engine has tables of its own. All that a turn changes in it, by
//! whichever engine, is kept together or not at all.
use crate::calls::Refusal;
use rusqlite::{Connection, ErrorCode, OptionalExtension, Params, Result, Row, ffi};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Each engine's tables, in the order they came to be. A database has as many of these as its version says, and is given
/// the rest as it is opened. So one is only ever added, at the end, and changes the tables before it where they are to
/// be other than they were.
const TABLES: &[&str] = &[
    crate::chats::TABLES,
    crate::spaces::TABLES,
    crate::linked::TABLES,
    crate::search::TABLES,
    crate::recaps::TABLES,
    crate::assistant::TABLES,
    crate::chats::ON_THE_WAY,
    crate::settings::TABLES,
];

/// What each engine reads as the app starts: a database with damage there is none to go on with.
const FIRST_READ: &[&[&str]] = &[crate::chats::FIRST_READ, crate::search::FIRST_READ];

/// A hold on it, one for each engine that has something in the file.
#[derive(Clone)]
pub struct Database(Arc<Mutex<File>>);

struct File {
    it: Connection,
    /// Whether anything was changed since the last commit.
    begun: bool,
    /// Whether its log is to be emptied once that is kept.
    empties: bool,
}

impl File {
    /// Whether the database can take in what is in its log. Tried without, that takes what room there is and comes to
    /// nothing.
    fn has_room_for_log(&self) -> bool {
        let Some(path) = self.it.path().map(Path::new) else { return true };
        let log = std::fs::metadata(beside(path, "-wal")).map_or(0, |it| it.len());
        log == 0 || room_beside(path).is_none_or(|room| room > log)
    }
}

/// What came of using it. A disk that takes no more, or a file that is not there for it just now, ends the turn
/// ([`Refusal::stop`]): the core is opened again with all but that. Anything else is damage, or a mistake.
#[track_caller]
fn went<T>(it: Result<T>) -> T {
    use ErrorCode::{CannotOpen, DatabaseBusy, DatabaseLocked, DiskFull, PermissionDenied, ReadOnly, SystemIoFailure};
    match it {
        Ok(it) => it,
        Err(error) => match error.sqlite_error_code() {
            Some(DiskFull | SystemIoFailure | CannotOpen | ReadOnly | PermissionDenied | DatabaseBusy | DatabaseLocked) => refusal(&error).stop(),
            _ => panic!("the database can't be used: {error}"),
        },
    }
}

/// What is said of it names no file, and nothing that is in it.
fn refusal(error: &rusqlite::Error) -> Refusal {
    match error {
        _ if error.sqlite_error_code() == Some(ErrorCode::DiskFull) => Refusal::full(),
        rusqlite::Error::SqliteFailure(code, _) => Refusal(code.to_string()),
        _ => Refusal(error.to_string()),
    }
}

impl Database {
    /// The one at `path`, made where there is none; one in memory where no path is given. A damaged one is put aside,
    /// named by when that was, and another made. `again`: a turn failed, so all of it is looked at.
    pub fn open(path: Option<&Path>, now: i64, again: bool) -> std::result::Result<Self, Refusal> {
        let went = match (open(path, again), path) {
            (Err(error), Some(at)) if matches!(error.sqlite_error_code(), Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)) => {
                put_aside(at, now)?;
                open(path, again)
            }
            (went, _) => went,
        };
        let it = went.map_err(|error| refusal(&error))?.ok_or_else(|| Refusal("it was written by a newer version".into()))?;
        Ok(Self(Arc::new(Mutex::new(File { it, begun: false, empties: false }))))
    }

    fn file(&self) -> MutexGuard<'_, File> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn change(&self, sql: &str, with: impl Params) {
        let mut file = self.file();
        let change = || {
            if !file.begun {
                file.it.execute_batch("BEGIN")?;
                file.begun = true;
            }
            file.it.prepare_cached(sql)?.execute(with)
        };
        went(change());
    }

    pub fn find<T>(&self, sql: &str, with: impl Params, read: impl FnMut(&Row) -> Result<T>) -> Vec<T> {
        let find = || self.file().it.prepare_cached(sql)?.query_map(with, read)?.collect::<Result<_>>();
        went(find())
    }

    /// The first that is found.
    pub fn one<T>(&self, sql: &str, with: impl Params, read: impl FnOnce(&Row) -> Result<T>) -> Option<T> {
        let find = || self.file().it.prepare_cached(sql)?.query_row(with, read).optional();
        went(find())
    }

    /// Has everything kept that was changed since the last time, by all that have a hold on it.
    pub fn commit(&self) {
        let mut file = self.file();
        if std::mem::take(&mut file.begun) {
            went(file.it.execute_batch("COMMIT"));
        }
        if std::mem::take(&mut file.empties) && file.has_room_for_log() {
            // Where it can't be done now, the next time does as well.
            let _ = file.it.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        }
    }

    /// Before retiring an import source, require the commit in the main file. NORMAL can leave a
    /// commit only in the WAL. A busy checkpoint returns a row even when it could not finish.
    pub fn flush(&self) -> std::io::Result<()> {
        self.commit();
        let file = self.file();
        if !file.has_room_for_log() {
            return Err(std::io::ErrorKind::StorageFull.into());
        }
        match file.it.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get::<_, i64>(0)) {
            Ok(0) => Ok(()),
            Ok(_) => Err(std::io::ErrorKind::WouldBlock.into()),
            Err(e) if e.sqlite_error_code() == Some(ErrorCode::DiskFull) => Err(std::io::ErrorKind::StorageFull.into()),
            Err(e) => Err(std::io::Error::other(refusal(&e).0)),
        }
    }

    /// Has the log written into the database and emptied at the end of the turn, which leaves no log file behind.
    pub fn empty_log(&self) {
        self.file().empties = true;
    }
}

/// How much room the disk has that the folder of this file is on, in bytes, where the system says so.
pub fn room_beside(path: &Path) -> Option<u64> {
    #[cfg(test)]
    if let Some(room) = tests::ROOM.get() {
        return Some(room);
    }
    room(path.parent()?)
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn room(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut said = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: the path ends in a zero, and what is said is read only where the system says that it did.
    let said = unsafe {
        if libc::statvfs(path.as_ptr(), said.as_mut_ptr()) != 0 {
            return None;
        }
        said.assume_init()
    };
    // Numbers of another size on every system.
    #[allow(clippy::unnecessary_cast)]
    Some((said.f_bavail as u64).saturating_mul(said.f_frsize as u64))
}
#[cfg(not(unix))]
fn room(_: &Path) -> Option<u64> {
    None
}

/// None for one that a newer version wrote, which has tables this one knows nothing of.
fn open(path: Option<&Path>, again: bool) -> Result<Option<Connection>> {
    let file = path.map_or_else(Connection::open_in_memory, Connection::open)?;
    // The app begins again by starting another of itself, which may be here before this one has gone.
    file.busy_timeout(Duration::from_secs(8))?;
    file.set_prepared_statement_cache_capacity(64);
    // One app has it open at a time, and needs no file for others to go by, which a full disk has no room for. What was
    // committed outlives the app being ended. A computer losing its power may take the last moments, and never leaves half
    // of anything.
    file.execute_batch("PRAGMA locking_mode = EXCLUSIVE; PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA secure_delete = ON;")?;
    #[cfg(test)]
    if let Some(pages) = tests::PAGES.get() {
        file.pragma_update(None, "max_page_count", pages)?;
    }
    let version: u32 = file.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let Some(missing) = TABLES.get(version as usize..) else { return Ok(None) };
    if !missing.is_empty() {
        file.execute_batch(&format!("BEGIN; {} PRAGMA user_version = {}; COMMIT;", missing.concat(), TABLES.len()))?;
    }
    if again && file.query_row("PRAGMA quick_check(1)", [], |row| row.get::<_, String>(0))? != "ok" {
        return Err(rusqlite::Error::SqliteFailure(ffi::Error::new(ffi::SQLITE_CORRUPT), None));
    }
    for first in FIRST_READ.concat() {
        file.prepare(first)?.query_map([], |_| Ok(()))?.collect::<Result<()>>()?;
    }
    Ok(Some(file))
}

/// Names the database at `path` and what SQLite keeps beside it otherwise, for someone to look at.
fn put_aside(path: &Path, now: i64) -> std::io::Result<()> {
    for part in ["", "-wal", "-shm"] {
        let file = beside(path, part);
        if file.exists() {
            std::fs::rename(file, beside(path, &format!(".unreadable-{now}{part}")))?;
        }
    }
    Ok(())
}

/// Writes a file beside its place and then puts it there, so that there is always a whole one.
pub fn put_file(path: &Path, what: &[u8]) -> std::io::Result<()> {
    let new = beside(path, ".new");
    // A previous attempt may have ended halfway. Never truncate a file through a leftover link.
    let _ = std::fs::remove_file(&new);
    let mut file = std::fs::File::create_new(&new)?;
    let write = || {
        file.write_all(what)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&new, path)
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&new);
    })
}

/// The file whose name is that one's with `suffix` after it.
pub fn beside(path: &Path, suffix: &str) -> PathBuf {
    [path.as_os_str(), suffix.as_ref()].join("".as_ref()).into()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        /// How large a database that is opened from now on may grow, in pages, as on a full disk; and the room its disk
        /// says that it has.
        pub static PAGES: Cell<Option<u32>> = const { Cell::new(None) };
        pub static ROOM: Cell<Option<u64>> = const { Cell::new(None) };
    }

    #[test]
    fn one_from_before_an_engine_had_tables_is_given_them_and_keeps_the_rest() {
        let path = std::env::temp_dir().join(format!("uplink-core-{}-before.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let before = Connection::open(&path).unwrap();
        before.execute_batch(&format!("{} PRAGMA user_version = 1; INSERT INTO notes VALUES ('next', 7);", TABLES[0])).unwrap();
        drop(before);
        for _ in 0..2 {
            let it = Database::open(Some(&path), 0, false).unwrap();
            assert_eq!(it.one("SELECT value FROM notes", [], |row| row.get(0)), Some(7));
            assert_eq!(it.find("SELECT name FROM spaces", [], |row| row.get::<_, String>(0)), [""; 0]);
            assert_eq!(it.one("PRAGMA user_version", [], |row| row.get(0)), Some(TABLES.len() as i64));
        }
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn durable_copy_a_failed_replacement_releases_its_temporary_file() {
        let path = std::env::temp_dir().join(format!("uplink-destination-{:x}", u128::from_le_bytes(crate::crypto::random())));
        std::fs::create_dir(&path).unwrap();
        // A directory accepts a sibling temporary file but cannot be replaced by it.
        let failed = put_file(&path, b"partial export");
        let temporary = beside(&path, ".new");
        let left = temporary.exists();
        if left {
            std::fs::remove_file(temporary).unwrap();
        }
        std::fs::remove_dir(&path).unwrap();
        assert!(failed.is_err());
        assert!(!left);
    }

    #[test]
    fn the_system_says_how_much_room_there_is() {
        assert_eq!(room_beside(&std::env::temp_dir().join("any")).is_some_and(|room| room > 0), cfg!(unix));
        assert_eq!(room_beside("/there is/no such folder".as_ref()), None);
    }

    #[test]
    fn what_two_engines_change_in_a_turn_is_kept_together() {
        let path = std::env::temp_dir().join(format!("uplink-core-{}-together.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        for ends in [true, false] {
            let one = Database::open(Some(&path), 0, false).unwrap();
            let other = one.clone();
            one.change("REPLACE INTO notes VALUES ('one', ?1)", [ends]);
            other.change("INSERT INTO spaces (name) VALUES (?1)", [ends]);
            if ends {
                one.commit();
                other.commit();
            }
        }
        let it = Database::open(Some(&path), 0, false).unwrap();
        assert_eq!(it.find("SELECT value FROM notes", [], |row| row.get::<_, i64>(0)), [1]);
        assert_eq!(it.find("SELECT name FROM spaces", [], |row| row.get::<_, String>(0)), ["1"]);
        // Windows deletes no open file.
        drop(it);
        std::fs::remove_file(&path).unwrap();
    }
}
