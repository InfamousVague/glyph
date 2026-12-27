//! Spaces in the device's database: a row for every room, message and line of a book.
use super::books::{Book, Line};
use super::shelf::{Message, Shelf, units};
use crate::blocks::Block;
use crate::database::Database;
use rusqlite::{Result, Row, params};

pub const TABLES: &str = "
    CREATE TABLE spaces (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE);
    CREATE TABLE space_messages (
        space INTEGER NOT NULL, id BLOB NOT NULL, at INTEGER NOT NULL, author TEXT NOT NULL, body TEXT NOT NULL,
        PRIMARY KEY (space, id)
    );
    CREATE INDEX space_messages_placed ON space_messages (space, at, id);
    CREATE TABLE space_books (
        space INTEGER NOT NULL, book INTEGER NOT NULL, about TEXT NOT NULL, who TEXT NOT NULL,
        first INTEGER NOT NULL, last INTEGER NOT NULL, said TEXT NOT NULL,
        PRIMARY KEY (space, book, about, who)
    ) WITHOUT ROWID;
";

pub struct Shelved(pub Database);

/// The number of the room that is the first thing given.
const ROOM: &str = "(SELECT id FROM spaces WHERE name = ?1)";

fn message(row: &Row) -> Result<Message> {
    Ok(Message { id: id(row.get(0)?), at: row.get(1)?, author: row.get(2)?, body: row.get(3)? })
}

/// The id with these [`units`].
fn id(units: Vec<u8>) -> String {
    String::from_utf16_lossy(&units.chunks_exact(2).map(|unit| u16::from_be_bytes([unit[0], unit[1]])).collect::<Vec<_>>())
}

impl Shelved {
    fn make_room(&self, room: &str) {
        self.0.change("INSERT OR IGNORE INTO spaces (name) VALUES (?1)", [room]);
    }
}

impl Shelf for Shelved {
    fn forget(&mut self) {
        for table in ["space_messages", "space_books", "spaces"] {
            self.0.change(&format!("DELETE FROM {table}"), []);
        }
    }

    fn message(&self, room: &str, id: &str) -> Option<Message> {
        let of = format!("SELECT id, at, author, body FROM space_messages WHERE space = {ROOM} AND id = ?2");
        self.0.one(&of, params![room, units(id)], message)
    }
    fn put(&mut self, room: &str, it: &Message) {
        self.make_room(room);
        let how = format!("REPLACE INTO space_messages (space, id, at, author, body) VALUES ({ROOM}, ?2, ?3, ?4, ?5)");
        self.0.change(&how, params![room, units(&it.id), it.at, it.author, it.body]);
    }
    fn take_out(&mut self, room: &str, id: &str) {
        self.0.change(&format!("DELETE FROM space_messages WHERE space = {ROOM} AND id = ?2"), params![room, units(id)]);
    }
    fn count(&self, room: &str) -> usize {
        let count = self.0.one(&format!("SELECT count(*) FROM space_messages WHERE space = {ROOM}"), [room], |row| row.get::<_, i64>(0));
        count.unwrap_or(0) as usize
    }
    fn before(&self, room: &str, place: Option<(i64, &str)>, most: usize) -> Vec<Message> {
        let of =
            |place: &str| format!("SELECT id, at, author, body FROM space_messages WHERE space = {ROOM} {place} ORDER BY at DESC, id DESC LIMIT ?2");
        let most = most as i64;
        match place {
            Some((at, id)) => self.0.find(&of("AND (at, id) < (?3, ?4)"), params![room, most, at, units(id)], message),
            None => self.0.find(&of(""), params![room, most], message),
        }
    }
    fn first(&self, room: &str) -> Option<(i64, String)> {
        let of = format!("SELECT at, id FROM space_messages WHERE space = {ROOM} ORDER BY at, id LIMIT 1");
        self.0.one(&of, [room], |row| Ok((row.get(0)?, id(row.get(1)?))))
    }

    fn lines(&self, room: &str) -> Vec<(Book, String, Line)> {
        let of = format!("SELECT book, about, who, first, last, said FROM space_books WHERE space = {ROOM}");
        let lines = self.0.find(&of, [room], |row| {
            let line = Line { who: row.get(2)?, first: row.get(3)?, last: row.get(4)?, said: row.get(5)? };
            Ok((row.get::<_, u8>(0)?, row.get(1)?, line))
        });
        lines.into_iter().filter_map(|(book, about, line)| Some((*Book::ALL.get(book as usize)?, about, line))).collect()
    }
    fn write(&mut self, room: &str, book: Book, about: &str, line: &Line) {
        self.make_room(room);
        let how = format!("REPLACE INTO space_books (space, book, about, who, first, last, said) VALUES ({ROOM}, ?2, ?3, ?4, ?5, ?6, ?7)");
        self.0.change(&how, params![room, book as u8, about, line.who, line.first, line.last, line.said]);
    }
    fn strike(&mut self, room: &str, book: Book, about: &str, who: &str) {
        let how = format!("DELETE FROM space_books WHERE space = {ROOM} AND book = ?2 AND about = ?3 AND who = ?4");
        self.0.change(&how, params![room, book as u8, about, who]);
    }

    fn commit(&mut self) -> Vec<Block> {
        self.0.commit();
        Vec::new()
    }
}
