//! What a model said, in the device's database.
use super::asked::Kind;
use super::kept::Sentence;
use crate::database::Database;
use rusqlite::params;

pub const TABLES: &str = "
    CREATE TABLE sentences (
        name TEXT PRIMARY KEY, account TEXT NOT NULL, kind TEXT NOT NULL, text TEXT NOT NULL, model TEXT NOT NULL,
        at INTEGER NOT NULL, came INTEGER NOT NULL, sent INTEGER
    ) WITHOUT ROWID;
";

/// The sentences of an account. Those of another that was signed in to here are let go of.
pub fn open(file: &Database, account: &str) -> Vec<(String, Sentence)> {
    file.change("DELETE FROM sentences WHERE account != ?1", [account]);
    let read = |row: &rusqlite::Row| {
        let Some(kind) = Kind::of(&row.get::<_, String>(1)?) else { return Ok(None) };
        let it = Sentence { kind, text: row.get(2)?, model: row.get(3)?, at: row.get(4)?, came: row.get(5)?, sent: row.get(6)? };
        Ok(Some((row.get(0)?, it)))
    };
    let sql = "SELECT name, kind, text, model, at, came, sent FROM sentences";
    file.find(sql, [], read).into_iter().flatten().collect()
}

pub fn keep(file: &Database, account: &str, name: &str, it: Option<&Sentence>) {
    let Some(it) = it else { return file.change("DELETE FROM sentences WHERE name = ?1", [name]) };
    let sql = "REPLACE INTO sentences (name, account, kind, text, model, at, came, sent) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)";
    file.change(sql, params![name, account, it.kind.word(), it.text, it.model, it.at, it.came, it.sent]);
}
