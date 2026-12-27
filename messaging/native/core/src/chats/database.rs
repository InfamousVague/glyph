//! Conversations in the device's database: a row for each, and one for every message.
use super::carry::{OURS, is_ours};
use super::shelf::{ChatState, Head, Placed, Row, Shelf};
use crate::blocks::Block;
use crate::database::{self, beside};
use rusqlite::{Params, Result, params};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

pub const TABLES: &str = "
    CREATE TABLE threads (
        id INTEGER PRIMARY KEY, address TEXT NOT NULL, made INTEGER NOT NULL, unread INTEGER NOT NULL, read_at INTEGER NOT NULL,
        archived INTEGER NOT NULL, pinned INTEGER NOT NULL, muted INTEGER NOT NULL, draft TEXT, jumbled INTEGER NOT NULL
    );
    CREATE TABLE rows (
        id INTEGER PRIMARY KEY, thread INTEGER NOT NULL, place INTEGER NOT NULL, body TEXT NOT NULL, at INTEGER NOT NULL,
        out INTEGER NOT NULL, state INTEGER NOT NULL, notice TEXT, mid TEXT, kept INTEGER
    );
    CREATE INDEX rows_placed ON rows (thread, place);
    CREATE INDEX rows_written ON rows (thread, out, at, place);
    CREATE INDEX rows_named ON rows (thread, mid, place) WHERE mid IS NOT NULL;
    CREATE TABLE notes (name TEXT PRIMARY KEY, value INTEGER NOT NULL) WITHOUT ROWID;
";

/// What of friends' messages is on its way, and a way to find what was kept lately.
pub const ON_THE_WAY: &str = "
    CREATE TABLE on_the_way (name TEXT PRIMARY KEY, what TEXT NOT NULL) WITHOUT ROWID;
    CREATE INDEX rows_kept ON rows (ifnull(kept, at));
";

const ROW: &str = "SELECT id, thread, place, body, at, out, state, notice, mid, kept FROM rows";

/// What is read of them as the app starts.
pub const FIRST_READ: &[&str] = &[
    "SELECT value FROM notes",
    "SELECT what FROM on_the_way",
    "SELECT length(address), (SELECT length(body) FROM rows WHERE thread = threads.id ORDER BY place DESC LIMIT 1) FROM threads",
];

pub struct Database {
    it: database::Database,
    /// The file that has them in the form of before.
    old_form: Option<PathBuf>,
}

/// The text in the file at `path`, or as much of its beginning as shows whose it is. None where there is none.
fn text_of(path: &Path, whole: bool) -> io::Result<Option<Vec<u8>>> {
    let read = || {
        let mut text = Vec::new();
        File::open(path)?.take(if whole { u64::MAX } else { OURS.len() as u64 }).read_to_end(&mut text)?;
        Ok(Some(text))
    };
    read().or_else(|error: io::Error| if error.kind() == ErrorKind::NotFound { Ok(None) } else { Err(error) })
}

/// Whether another version wrote what is in `old_form`, or there is no database at `file` that has it.
pub fn left_over(file: &Path, old_form: &Path) -> bool {
    matches!(text_of(old_form, false), Ok(Some(text)) if !is_ours(&text) || !file.exists())
}

impl Database {
    pub fn over(it: database::Database, old_form: Option<&Path>) -> Self {
        Self { it, old_form: old_form.map(Into::into) }
    }

    fn change(&self, sql: &str, with: impl Params) {
        self.it.change(sql, with);
    }
    fn find(&self, how: &str, with: impl Params) -> Vec<Placed> {
        self.it.find(&format!("{ROW} {how}"), with, placed)
    }
}

fn placed(row: &rusqlite::Row) -> Result<Placed> {
    Ok(Placed {
        thread: row.get(1)?,
        place: row.get(2)?,
        row: Row {
            id: row.get(0)?,
            body: row.get(3)?,
            at: row.get(4)?,
            out: row.get(5)?,
            state: ChatState::ALL.get(row.get::<_, u8>(6)? as usize).copied().unwrap_or(ChatState::Received),
            notice: row.get(7)?,
            mid: row.get(8)?,
            kept: row.get(9)?,
        },
    })
}

impl Shelf for Database {
    fn heads(&mut self) -> Vec<Head> {
        let of = "SELECT id, address, made, unread, read_at, archived, pinned, muted, draft, jumbled FROM threads ORDER BY made, id";
        self.it.find(of, [], |row| {
            Ok(Head {
                id: row.get(0)?,
                address: row.get(1)?,
                made: row.get(2)?,
                unread: row.get(3)?,
                read_at: row.get(4)?,
                archived: row.get(5)?,
                pinned: row.get(6)?,
                muted: row.get(7)?,
                draft: row.get(8)?,
                jumbled: row.get(9)?,
            })
        })
    }
    fn set_head(&mut self, it: &Head) {
        self.change(
            "REPLACE INTO threads VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![it.id, it.address, it.made, it.unread, it.read_at, it.archived, it.pinned, it.muted, it.draft, it.jumbled],
        );
    }
    fn drop_head(&mut self, thread: i64) {
        self.change("DELETE FROM rows WHERE thread = ?1", [thread]);
        self.change("DELETE FROM threads WHERE id = ?1", [thread]);
    }

    fn put(&mut self, Placed { thread, place, row }: &Placed) {
        self.change(
            "REPLACE INTO rows (id, thread, place, body, at, out, state, notice, mid, kept) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![row.id, thread, place, row.body, row.at, row.out, row.state as u8, row.notice, row.mid, row.kept],
        );
    }
    fn drop_row(&mut self, id: i64) {
        self.change("DELETE FROM rows WHERE id = ?1", [id]);
    }
    fn row(&mut self, id: i64) -> Option<Placed> {
        self.find("WHERE id = ?1", [id]).pop()
    }
    fn named(&mut self, thread: i64, mid: &str) -> Option<Placed> {
        self.find("WHERE thread = ?1 AND mid = ?2 ORDER BY place LIMIT 1", params![thread, mid]).pop()
    }
    fn before(&mut self, thread: i64, place: i64, most: usize) -> Vec<Placed> {
        self.find("WHERE thread = ?1 AND place < ?2 ORDER BY place DESC LIMIT ?3", params![thread, place, most as i64])
    }
    fn written(&mut self, thread: i64, out: bool, from: i64, to: i64, most: usize) -> Vec<Placed> {
        let how = "WHERE thread = ?1 AND out = ?2 AND at BETWEEN ?3 AND ?4 ORDER BY at DESC, place DESC LIMIT ?5";
        self.find(how, params![thread, out, from, to, most as i64])
    }
    fn after(&mut self, thread: i64, at: i64, jumbled: bool) -> Option<i64> {
        let first = |out: bool| {
            let how = if jumbled {
                "SELECT min(place) FROM rows WHERE thread = ?1 AND out = ?2 AND at > ?3"
            } else {
                "SELECT place FROM rows WHERE thread = ?1 AND out = ?2 AND at > ?3 ORDER BY at, place LIMIT 1"
            };
            self.it.one(how, params![thread, out, at], |row| row.get(0)).flatten()
        };
        [first(false), first(true)].into_iter().flatten().min()
    }

    fn kept(&mut self, from: i64, before: (i64, i64), most: usize) -> Vec<Placed> {
        let how = "WHERE ifnull(kept, at) BETWEEN ?1 AND ?2 AND (ifnull(kept, at), id) < (?2, ?3) ORDER BY ifnull(kept, at) DESC, id DESC LIMIT ?4";
        self.find(how, params![from, before.0, before.1, most as i64])
    }

    fn on_the_way(&mut self) -> Vec<String> {
        self.it.find("SELECT what FROM on_the_way", [], |row| row.get(0))
    }
    fn set_on_the_way(&mut self, name: &str, what: Option<&str>) {
        match what {
            Some(what) => self.change("REPLACE INTO on_the_way VALUES (?1, ?2)", params![name, what]),
            None => self.change("DELETE FROM on_the_way WHERE name = ?1", [name]),
        }
    }

    fn note(&mut self, name: &str) -> Option<i64> {
        self.it.one("SELECT value FROM notes WHERE name = ?1", [name], |row| row.get(0))
    }
    fn set_note(&mut self, name: &str, value: i64) {
        self.change("REPLACE INTO notes VALUES (?1, ?2)", params![name, value]);
    }

    fn commit(&mut self) -> Vec<Block> {
        self.it.commit();
        Vec::new()
    }

    fn old_form(&mut self, whole: bool) -> io::Result<Option<Vec<u8>>> {
        self.old_form.as_ref().map_or(Ok(None), |path| text_of(path, whole))
    }
    fn old_form_missing(&self) -> bool {
        self.old_form.as_ref().is_some_and(|path| matches!(path.try_exists(), Ok(false)))
    }
    fn keep_old_form(&mut self, text: Vec<u8>) -> io::Result<()> {
        let Some(path) = &self.old_form else { return Ok(()) };
        // Never publish our mark over the previous copy while newer rows are only in the WAL.
        self.it.flush()?;
        // Written beside its place and then put there, so that there is always a whole one.
        let new = beside(path, ".new");
        // One that was left there may be a second name of the record's.
        let _ = fs::remove_file(&new);
        let write = || {
            let mut file = File::create_new(&new)?;
            #[cfg(test)]
            {
                super::tests::checkpoint("history-created");
                super::tests::checkpoint("full-history");
                let (first, rest) = text.split_at(text.len() / 2);
                file.write_all(first)?;
                super::tests::checkpoint("history-half");
                file.write_all(rest)?;
            }
            #[cfg(not(test))]
            file.write_all(&text)?;
            #[cfg(test)]
            super::tests::checkpoint("history-written");
            #[cfg(test)]
            super::tests::old_form_fits()?;
            file.sync_all()?;
            #[cfg(test)]
            super::tests::checkpoint("history-flushed");
            drop(file);
            fs::rename(&new, path)
        };
        write().inspect_err(|_| {
            // Half of one is of no use, and takes room.
            let _ = fs::remove_file(&new);
        })?;
        #[cfg(test)]
        super::tests::old_form_is_there();
        Ok(())
    }
    fn old_form_is(&mut self, record: &str) -> io::Result<()> {
        let Some(path) = &self.old_form else { return Ok(()) };
        let new = beside(path, ".new");
        fs::hard_link(record, &new)?;
        #[cfg(test)]
        super::tests::checkpoint("linked");
        fs::rename(&new, path)?;
        #[cfg(test)]
        super::tests::checkpoint("published-link");
        // It stays where the two were the same file already.
        let _ = fs::remove_file(&new);
        Ok(())
    }
    fn put_old_form_aside(&mut self, now: i64) -> io::Result<()> {
        self.old_form.as_ref().map_or(Ok(()), |path| fs::rename(path, beside(path, &format!(".unreadable-{now}"))))
    }

    fn room(&self) -> Option<u64> {
        self.old_form.as_deref().and_then(database::room_beside)
    }
    fn empty_log(&mut self) {
        self.it.empty_log();
    }
}
