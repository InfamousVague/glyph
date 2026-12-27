//! The chats with assistants in the device's database: a row for every message and task.
use super::shelf::{Kind, Shelf};
use crate::blocks::Block;
use crate::database::Database;

pub const TABLES: &str = "
    CREATE TABLE assistant_rows (chat TEXT NOT NULL, kind TEXT NOT NULL, id TEXT NOT NULL, body TEXT NOT NULL, PRIMARY KEY (chat, kind, id));
";

/// The chat of this name in it.
pub struct Shelved(pub Database, pub String);

impl Shelf for Shelved {
    fn all(&self, kind: Kind) -> Vec<(String, String)> {
        let sql = "SELECT id, body FROM assistant_rows WHERE chat = ?1 AND kind = ?2";
        self.0.find(sql, [self.1.as_str(), kind], |row| Ok((row.get(0)?, row.get(1)?)))
    }
    fn put(&mut self, kind: Kind, id: &str, body: &str) {
        self.0.change("REPLACE INTO assistant_rows (chat, kind, id, body) VALUES (?1, ?2, ?3, ?4)", [self.1.as_str(), kind, id, body]);
    }
    fn remove(&mut self, kind: Kind, id: &str) {
        self.0.change("DELETE FROM assistant_rows WHERE chat = ?1 AND kind = ?2 AND id = ?3", [self.1.as_str(), kind, id]);
    }

    fn flush(&self) -> std::io::Result<()> {
        self.0.flush()
    }

    fn commit(&mut self) -> Vec<Block> {
        self.0.commit();
        Vec::new()
    }
}
