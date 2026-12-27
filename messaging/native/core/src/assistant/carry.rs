//! The form a chat was kept in before it had rows of its own: one text with all of it, under `claude_dm`, `codex_dm` or
//! `local_dm` among the app's choices. It is read once, and still written now and then, so that the version before this one
//! finds it where it looks.
use super::dm::Chat;
use super::shelf::{AWAY, Kind, MESSAGE, NOTE, STATE};
use crate::json;
use crate::json::Json;

/// The note that it was read.
const READ: &str = "old form read";
/// How it begins where nobody has written over it since the core did.
const OURS: &str = "{\"core\":1,";

impl Chat {
    /// Takes in what was kept in the form before, in place of what is held: the first time, and where another version wrote
    /// it since. What makes no sense in it is left out alone. False where it is no such text at all.
    pub fn read_old(&mut self, text: &str) -> bool {
        let was_read = !self.shelf.all(NOTE).is_empty();
        if was_read && text.starts_with(OURS) {
            return true;
        }
        let Some(all) = Json::read(text).filter(|it| it.map().is_some()) else { return false };
        let rows = |key| all.get(key).and_then(Json::list).unwrap_or_default();
        self.clear();
        self.hold(rows(MESSAGE), rows(STATE), rows(AWAY));
        for (kind, id) in self.rows() {
            self.keep(kind, &id);
        }
        // On failure stop before recording the import or handing back a marked copy.
        // The original text is still available when the account next opens.
        if let Err(error) = self.shelf.flush() {
            crate::calls::Refusal::from(error).stop();
        }
        self.shelf.put(NOTE, READ, "");
        true
    }

    /// All of it in that form.
    pub fn old_form(&self) -> String {
        let of = |wanted: Kind| {
            let rows = self.rows().into_iter().filter(|(kind, _)| *kind == wanted);
            rows.filter_map(|(kind, id)| self.row(kind, &id)).collect::<Vec<_>>()
        };
        json!({"core": 1, "m": of(MESSAGE), "s": of(STATE), "a": of(AWAY)}).to_string()
    }

    fn rows(&self) -> Vec<(Kind, String)> {
        let messages = self.messages.iter().map(|it| (MESSAGE, it.id.clone()));
        let states = self.states.keys().map(|it| (STATE, it.clone()));
        messages.chain(states).chain(self.away.keys().map(|it| (AWAY, it.clone()))).collect()
    }
}
