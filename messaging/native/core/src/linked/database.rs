//! The linked accounts in the device's database: a row for every chat, message and person of each network.
use super::chat::{Chat, Person};
use super::message::Message;
use super::shelf::{Shelf, read};
use crate::blocks::Block;
use crate::database::Database;
use rusqlite::params;
use std::collections::{BTreeMap, HashMap};

pub const TABLES: &str = "
    CREATE TABLE linked_chats (
        network TEXT NOT NULL, id TEXT NOT NULL, body TEXT NOT NULL, tail TEXT NOT NULL,
        PRIMARY KEY (network, id)
    ) WITHOUT ROWID;
    CREATE TABLE linked_messages (
        network TEXT NOT NULL, place INTEGER NOT NULL, chat TEXT NOT NULL, at INTEGER NOT NULL, id TEXT NOT NULL, body TEXT NOT NULL,
        PRIMARY KEY (network, place)
    );
    CREATE INDEX linked_messages_placed ON linked_messages (network, chat, at, place);
    CREATE TABLE linked_people (
        network TEXT NOT NULL, id TEXT NOT NULL, name TEXT NOT NULL, handle TEXT NOT NULL, face TEXT NOT NULL,
        PRIMARY KEY (network, id)
    ) WITHOUT ROWID;
    CREATE TABLE linked_notes (network TEXT NOT NULL, what TEXT NOT NULL, said TEXT NOT NULL, PRIMARY KEY (network, what)) WITHOUT ROWID;
";

/// The account of a network in it.
pub struct Shelved(pub Database, pub &'static str);

impl Shelf for Shelved {
    fn lasts(&self) -> bool {
        true
    }
    fn database_id(&self) -> Option<String> {
        // The empty network belongs to the database, so an account being forgotten never changes this.
        let sql = "SELECT said FROM linked_notes WHERE network = '' AND what = 'database'";
        if let Some(id) = self.0.one(sql, [], |row| row.get(0)) {
            return Some(id);
        }
        let id = super::carry::new_mark();
        self.0.change("INSERT INTO linked_notes (network, what, said) VALUES ('', 'database', ?1)", [&id]);
        Some(id)
    }
    fn chats(&self) -> BTreeMap<String, Chat> {
        let sql = "SELECT id, body, tail FROM linked_chats WHERE network = ?1";
        let rows = self.0.find(sql, [self.1], |row| Ok((row.get(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)));
        rows.into_iter().map(|(id, body, tail)| (id, Chat::kept(read(&body), &read(&tail)))).collect()
    }
    fn messages(&self, chat: &str) -> Vec<Message> {
        let sql = "SELECT id, at, place, body FROM linked_messages WHERE network = ?1 AND chat = ?2 ORDER BY at, place";
        self.0.find(sql, [self.1, chat], |row| Ok(Message::kept(row.get(0)?, row.get(1)?, row.get(2)?, read(&row.get::<_, String>(3)?))))
    }
    fn people(&self) -> HashMap<String, Person> {
        let sql = "SELECT id, name, handle, face FROM linked_people WHERE network = ?1";
        let person = |row: &rusqlite::Row| Ok((row.get(0)?, Person { name: row.get(1)?, handle: row.get(2)?, face: row.get(3)? }));
        self.0.find(sql, [self.1], person).into_iter().collect()
    }
    fn note(&self, what: &str) -> Option<String> {
        self.0.one("SELECT said FROM linked_notes WHERE network = ?1 AND what = ?2", [self.1, what], |row| row.get(0))
    }
    fn last_place(&self) -> i64 {
        let place = self.0.one("SELECT max(place) FROM linked_messages WHERE network = ?1", [self.1], |row| row.get::<_, Option<i64>>(0));
        place.flatten().unwrap_or(0)
    }

    fn put(&mut self, id: &str, chat: &Chat) {
        let (body, tail) = chat.written();
        self.0.change("REPLACE INTO linked_chats (network, id, body, tail) VALUES (?1, ?2, ?3, ?4)", params![self.1, id, body, tail]);
    }
    fn remove(&mut self, id: &str) {
        self.0.change("DELETE FROM linked_messages WHERE network = ?1 AND chat = ?2", [self.1, id]);
        self.0.change("DELETE FROM linked_chats WHERE network = ?1 AND id = ?2", [self.1, id]);
    }
    fn put_message(&mut self, chat: &str, it: &Message) {
        let sql = "REPLACE INTO linked_messages (network, place, chat, at, id, body) VALUES (?1, ?2, ?3, ?4, ?5, ?6)";
        self.0.change(sql, params![self.1, it.place, chat, it.at, it.id, it.written()]);
    }
    fn drop_message(&mut self, _: &str, place: i64) {
        self.0.change("DELETE FROM linked_messages WHERE network = ?1 AND place = ?2", params![self.1, place]);
    }
    fn put_person(&mut self, id: &str, it: &Person) {
        let sql = "REPLACE INTO linked_people (network, id, name, handle, face) VALUES (?1, ?2, ?3, ?4, ?5)";
        self.0.change(sql, params![self.1, id, it.name, it.handle, it.face]);
    }
    fn set_note(&mut self, what: &str, said: Option<&str>) {
        match said {
            Some(said) => self.0.change("REPLACE INTO linked_notes (network, what, said) VALUES (?1, ?2, ?3)", [self.1, what, said]),
            None => self.0.change("DELETE FROM linked_notes WHERE network = ?1 AND what = ?2", [self.1, what]),
        }
    }
    fn forget(&mut self) {
        for table in ["linked_chats", "linked_messages", "linked_people", "linked_notes"] {
            self.0.change(&format!("DELETE FROM {table} WHERE network = ?1"), [self.1]);
        }
    }

    fn flushed(&self) -> bool {
        self.0.flush().is_ok()
    }
    fn commit(&mut self) -> Vec<Block> {
        self.0.commit();
        Vec::new()
    }
}
