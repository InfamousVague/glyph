//! The form a linked account was kept in before it had rows of its own: `chats.json`, one text with all of it. It is read
//! once, and still written now and then, so that the version before this one finds it where it looks.
//!
//! On Signal and WhatsApp it has people by their numbers, and says which chats are groups in a list of its own.
use super::account::Account;
use super::chat::{Chat, Person};
use super::message::Message;
use super::shown::{LinkedService, LinkedWorkspace};
use super::{flag, put, whole, word};
use crate::helpers::{phone, signal};
use crate::json;
use crate::json::{Json, Map};
use crate::text::units;
use std::collections::HashSet;

/// The note that it was read.
pub(super) const READ: &str = "old form read";
/// The last place the older app was given. A delayed message can have an earlier time but not an earlier place.
pub(super) const THROUGH: &str = "exported through";
/// Follows the linked account between databases, changing on sign-out. It contains no account details.
const HISTORY: &str = "history";
/// An incomplete replacement for a damaged file cannot tell us which rows were deleted.
const RECOVERY: &str = "recovery";
/// Kept only in the local shelf, never in the compatibility file.
const WAITING: &str = "waiting for owner";
/// How it begins where nobody has written over it since the core did.
const OURS: &str = "{\"core\":1,";

pub(super) fn new_mark() -> String {
    format!("{:032x}", u128::from_le_bytes(crate::crypto::random()))
}

/// A workspace, as a helper gives it and as it is kept. None for one with no id.
pub fn workspace(from: &Json) -> Option<LinkedWorkspace> {
    let text = |key: &str| word(from.get(key));
    let id = Some(text("id")).filter(|it| !it.is_empty())?;
    let name = Some(units::trim(&text("name")).to_owned()).filter(|it| !it.is_empty());
    Some(LinkedWorkspace {
        id,
        name: name.unwrap_or_else(|| text("domain")),
        domain: text("domain"),
        url: text("url"),
        icon: from.get("icon").and_then(Json::str).filter(|it| !it.is_empty()).map(Into::into),
        me: text("me"),
        my_name: text("my_name"),
        connected: from.get("connected") != Some(&Json::Bool(false)),
        muted: flag(from.get("muted")),
        muted_until: whole(from.get("muted_until")).filter(|until| *until > 0),
    })
}

pub fn workspace_json(it: &LinkedWorkspace) -> Json {
    let mut out = Map::default();
    for (key, one) in [("id", &it.id), ("name", &it.name), ("domain", &it.domain), ("url", &it.url), ("me", &it.me), ("my_name", &it.my_name)] {
        out.set(key, one.as_str());
    }
    out.set("icon", it.icon.clone().map_or(Json::Null, Json::Text));
    out.set("connected", it.connected);
    put(&mut out, "muted", Some(true).filter(|_| it.muted));
    put(&mut out, "muted_until", it.muted_until);
    out.into()
}

/// Rows the other writer was never given, and the chat they need if it was not in the file.
struct Pending {
    chat: String,
    body: Map,
    rows: Vec<Message>,
}

impl Account {
    fn keeps_history(&self) -> bool {
        matches!(self.service, LinkedService::Signal | LinkedService::WhatsApp)
    }

    pub(super) fn put_aside(&mut self) {
        if self.keeps_history() {
            self.shelf.set_note(READ, Some(""));
            if self.chats.is_empty() && self.shelf.note(HISTORY).is_none() {
                self.shelf.set_note(RECOVERY, Some(""));
            }
        }
    }

    pub(super) fn mark_history(&mut self) {
        // A legacy writer cannot pass on a mark. A temporary store reading its non-empty file
        // knows nothing about a change of login, so must not invent one.
        if self.keeps_history()
            && self.shelf.note(HISTORY).is_none()
            && self.shelf.note(RECOVERY).is_none()
            && (!self.has_something() || self.shelf.note(READ).is_none())
        {
            self.shelf.set_note(HISTORY, Some(&new_mark()));
        }
    }

    pub(super) fn mark_exported_rows(&mut self) {
        if self.keeps_history() {
            self.shelf.set_note(THROUGH, Some(&self.places.to_string()));
        }
    }

    /// The file written by the app always has both maps, even after signing out. Do not mistake
    /// an unrelated object or a damaged collection for a request to empty the account.
    pub(crate) fn read_old_file(&mut self, text: &str) -> Option<bool> {
        let all = Json::read(text)?;
        if !Self::has_history(&all, "chats") {
            return None;
        }
        Some(self.take_old(text, &all))
    }

    pub(crate) fn has_history(all: &Json, chats: &str) -> bool {
        let Some(chats) = all.get(chats).and_then(Json::map) else { return false };
        let Some(messages) = all.get("messages").and_then(Json::map) else { return false };
        chats.0.iter().all(|(_, chat)| chat.map().is_some())
            && messages.0.iter().all(|(_, rows)| rows.list().is_some_and(|rows| rows.iter().all(|row| row.map().is_some())))
    }

    /// Also exercise the row reader on partial collections, independently of the file checks.
    #[cfg(test)]
    pub fn read_old(&mut self, text: &str) -> bool {
        Json::read(text).filter(|it| it.map().is_some()).is_some_and(|all| self.take_old(text, &all))
    }

    /// Only rows included in a previous export can have been deleted in the other app. The first
    /// core exports recorded only the clock. Before any export there is nothing to discard.
    fn keep_pending(&mut self, recovery: bool) -> Vec<Pending> {
        let note = |key| self.shelf.note(key).and_then(|it| it.parse::<i64>().ok());
        let (through, exported) = (note(THROUGH), note(super::accounts::EXPORTED));
        let mut pending = Vec::new();
        for (chat, had) in std::mem::take(&mut self.chats) {
            let mut rows = had.messages.unwrap_or_else(|| self.shelf.messages(&chat));
            rows.retain(|it| {
                recovery
                    || match through {
                        Some(place) => it.place > place,
                        None => exported.is_none_or(|when| it.at > when),
                    }
            });
            self.shelf.remove(&chat);
            if recovery || !rows.is_empty() {
                pending.push(Pending { chat, body: had.is, rows });
            }
        }
        pending
    }

    /// The old writer did not name the owner. Keep only the rows it could not have deleted
    /// out of view until the helper confirms whose they are, even across another restart.
    fn wait_for_owner(&mut self, me: String, pending: Vec<Pending>, repair: bool) {
        let chats = pending
            .into_iter()
            .map(|it| {
                let rows = it.rows.into_iter().map(|row| json!([row.id, row.at, row.is])).collect::<Vec<_>>();
                json!([it.chat, it.body, rows])
            })
            .collect::<Vec<_>>();
        let people =
            std::mem::take(&mut self.people.all).into_iter().map(|(id, who)| json!([id, who.name, who.handle, who.face])).collect::<Vec<_>>();
        let contacts = std::mem::take(&mut self.contacts).into_iter().collect::<Vec<_>>();
        let saved = json!({"me":me, "chats":chats, "repair":repair, "people":people, "contacts":contacts});
        self.forget();
        self.shelf.set_note(WAITING, Some(&saved.to_string()));
    }

    pub(super) fn confirm_owner(&mut self, me: &str) {
        if me.is_empty() || !self.keeps_history() {
            return;
        }
        let Some(saved) = self.shelf.note(WAITING).and_then(|it| Json::read(&it)) else { return };
        self.shelf.set_note(WAITING, None);
        if saved.get_str("me") != Some(me) {
            // The file belongs to a new login. Keep its rows, but not the previous owner's.
            self.shelf.set_note(RECOVERY, None);
            self.shelf.set_note(HISTORY, Some(&new_mark()));
            self.erased = true;
            return;
        }
        if flag(saved.get("repair")) {
            self.shelf.set_note(RECOVERY, None);
        }
        for who in saved.get("contacts").and_then(Json::list).unwrap_or_default().iter().filter_map(Json::str) {
            self.has_new_contacts |= self.contacts.insert(who.into());
        }
        for person in saved.get("people").and_then(Json::list).unwrap_or_default() {
            if let Some([id, name, handle, face]) = person.list()
                && let Some(id) = id.str()
                && !self.people.all.contains_key(id)
            {
                self.people.learn(id, &word(Some(name)), &word(Some(handle)), &word(Some(face)));
            }
        }
        let mut pending = Vec::new();
        for one in saved.get("chats").and_then(Json::list).unwrap_or_default() {
            let Some([chat, body, messages]) = one.list() else { continue };
            let mut rows = Vec::new();
            for message in messages.list().unwrap_or_default() {
                let Some([id, at, fields]) = message.list() else { continue };
                self.places += 1;
                rows.push(Message::kept(word(Some(id)), at.int().unwrap_or_default(), self.places, fields.clone().into_map()));
            }
            pending.push(Pending { chat: word(Some(chat)), body: body.clone().into_map(), rows });
        }
        self.restore_pending(pending);
        self.news.whole = true;
    }

    /// A row present on both sides is taken once from the file, with its edits and transfers.
    fn restore_pending(&mut self, pending: Vec<Pending>) {
        for Pending { chat, body, mut rows } in pending {
            let _ = self.opened(&chat);
            let current = self.chats.entry(chat.clone()).or_insert_with(|| Chat { is: body.clone(), ..Chat::fresh() });
            let known: HashSet<_> = current.all().iter().map(|it| it.id.as_str()).collect();
            rows.retain(|it| !known.contains(it.id.as_str()));
            if rows.is_empty() {
                continue;
            }
            for mut row in rows {
                row.changed = true;
                row.give_up();
                current.place(row);
            }
            if let Some(newest) = current.all().last().map(|it| it.at).filter(|at| *at > current.number("last")) {
                current.set("last", newest);
                let unread = whole(body.get("unread")).unwrap_or_default();
                current.set("unread", current.number("unread").max(unread));
            }
            self.settle(&chat);
        }
    }

    fn take_old(&mut self, text: &str, all: &Json) -> bool {
        if text.starts_with(OURS) && self.shelf.note(READ).is_some() {
            let matches = match self.shelf.database_id() {
                Some(id) => all.get("db").and_then(Json::str) == Some(id.as_str()),
                None => all.get("db").is_none(),
            };
            if matches {
                return false;
            }
        }
        let history = all.get(HISTORY).and_then(Json::str);
        let changed = history.is_some_and(|there| match self.shelf.note(HISTORY) {
            Some(here) => there != here,
            // A database that had only an unmarked history now sees a fresh login. Until the
            // first successful read it has no baseline for comparison.
            None => self.shelf.note(READ).is_some(),
        });
        let empty = |key: &str| all.get(key).is_none_or(|it| it.members().is_empty());
        let cleared = empty("chats") && empty("messages");
        // An empty file is how the former app signed out. A different history also covers a sign-out
        // followed by a new sign-in before this database is opened again.
        let recovery = self.keeps_history() && history.is_none() && all.get(RECOVERY) == Some(&Json::Bool(true));
        let repair = recovery && !self.chats.is_empty() && self.shelf.note(RECOVERY).is_none();
        let mut pending = if self.keeps_history() && (!cleared || recovery) && !changed {
            self.keep_pending(recovery)
        } else {
            self.forget();
            Vec::new()
        };
        if self.keeps_history() {
            let incomplete = recovery && (!repair || self.me.is_some());
            if history.is_some() {
                self.shelf.set_note(HISTORY, history);
            } else if let Some(owner) = self.me.clone() {
                self.wait_for_owner(owner, std::mem::take(&mut pending), repair);
            }
            self.shelf.set_note(RECOVERY, incomplete.then_some(""));
        }
        self.shelf.set_note(READ, Some(""));
        let pairs = |key: &str| all.get(key).and_then(Json::map).map(|it| it.0.as_slice()).unwrap_or_default();
        for (id, body) in pairs("chats") {
            if let Some(body) = body.map() {
                self.chats.insert(id.clone(), Chat { is: body.clone(), ..Chat::fresh() });
            }
        }
        for id in all.get("groups").and_then(Json::list).unwrap_or_default() {
            if let Some(it) = self.chats.get_mut(&super::said(id)) {
                it.is.set("group", true);
            }
        }
        for key in ["names", "handles", "numbers", "avatars"] {
            for (who, said) in pairs(key) {
                let said = units::trim(said.str().unwrap_or_default());
                let of = |it: &str| if it == key { said } else { "" };
                self.people.learn(who, of("names"), of("handles"), of("avatars"));
                self.people.learn(who, "", &phone::plus(of("numbers")), "");
            }
        }
        all.get("workspaces").and_then(Json::list).unwrap_or_default().iter().for_each(|it| self.take_workspace(it));
        let unique = self.keeps_history();
        for (chat, messages) in pairs("messages") {
            let mut ids = HashSet::new();
            for m in messages.list().unwrap_or_default().iter().filter_map(Json::map) {
                self.places += 1;
                let mut is = m.clone();
                let mut id = is.remove("id").map(|it| super::said(&it)).unwrap_or_default();
                let at = whole(is.remove("ts").as_ref()).unwrap_or(0);
                let place = self.places;
                match self.service {
                    LinkedService::Signal => {
                        if id.is_empty() {
                            id = at.to_string();
                            if ids.contains(&id) {
                                id = format!("{id}-{}", word(is.get("from")));
                            }
                        }
                        read_signal(&mut is, &id);
                    }
                    LinkedService::WhatsApp => put(&mut is, "media", phone::with_stickers(m.get("media"))),
                    _ => {}
                }
                if unique && !id.is_empty() && !ids.insert(id.clone()) {
                    continue;
                }
                let mut it = Message { id, at, is, place, changed: true };
                it.give_up();
                self.made(chat).place(it);
            }
            self.settle(chat);
        }
        self.restore_pending(pending);
        self.shelf.set_note("sources", all.get("localSources").map(Json::to_string).as_deref());
        self.chats.values_mut().for_each(|it| it.is_new = false);
        true
    }

    /// All of it in that form. Without `is_ours` it is as another version writes it, and is taken in the next time.
    pub fn old_form(&self, is_ours: bool) -> String {
        let chats = self.chats.iter().map(|(id, it)| (id.clone(), it.is.clone().into())).collect();
        let is_signal = self.service == LinkedService::Signal;
        let message = |it: &Message| {
            let mut out = Map(vec![("id".into(), it.id.as_str().into()), ("ts".into(), it.at.into())]);
            out.0.extend(it.is.0.iter().cloned());
            if is_signal {
                write_signal(&mut out);
            }
            Json::Map(out)
        };
        let messages = self.chats.keys().map(|id| {
            let all = self.messages_of(id);
            let newest = &all[all.len().saturating_sub(self.service.keeps())..];
            (id.clone(), Json::List(newest.iter().map(message).collect()))
        });
        let messages = messages.filter(|it| it.1 != Json::List(Vec::new())).collect();
        let mut people: Vec<_> = self.people.all.iter().collect();
        people.sort_by_key(|it| it.0);
        let said = |of: fn(&Person) -> &String| {
            let all = people.iter().filter(|it| !of(it.1).is_empty());
            Map(all.map(|it| (it.0.clone(), of(it.1).as_str().into())).collect())
        };
        let mut all = Map::default();
        put(&mut all, "core", Some(1).filter(|_| is_ours));
        if is_ours {
            put(&mut all, "db", self.shelf.database_id());
        }
        put(&mut all, HISTORY, self.shelf.note(HISTORY));
        put(&mut all, RECOVERY, self.shelf.note(RECOVERY).map(|_| true));
        all.set("chats", Map(chats));
        put(&mut all, "localSources", self.shelf.note("sources").and_then(|it| Json::read(&it)));
        if !self.workspaces.is_empty() {
            all.set("workspaces", Json::List(self.workspaces.iter().map(workspace_json).collect()));
        }
        all.set("messages", Map(messages));
        for (key, of) in [("names", (|it| &it.name) as fn(&Person) -> &String), ("avatars", |it| &it.face), ("handles", |it| &it.handle)] {
            let said = said(of);
            // This one came later than the others.
            if key != "handles" || !said.0.is_empty() {
                all.set(key, said);
            }
        }
        if matches!(self.service, LinkedService::Signal | LinkedService::WhatsApp) {
            all.set("numbers", said(|it| &it.handle));
            let groups = self.chats.iter().filter(|it| it.1.flag("group")).map(|it| Json::from(it.0.as_str()));
            all.set("groups", groups.collect::<Vec<_>>());
        }
        Json::Map(all).to_string()
    }
}

/// A message of Signal's as it was kept: it knew no id but its time, and had the places of names in its words.
fn read_signal(it: &mut Map, id: &str) {
    if let Some(Json::Map(mut quote)) = it.remove("quote") {
        let of = whole(quote.get("ts")).map(|at| at.to_string()).unwrap_or_default();
        if quote.get("id").is_none() {
            quote.set("id", of);
        }
        it.set("quote", quote);
    }
    let names = it.remove("mentions");
    put(it, "entities", names.as_ref().map(|it| signal::names(Some(it))).filter(|it| !it.is_empty()));
    if flag(it.get("mine")) && word(it.get("from")).is_empty() {
        it.set("local_id", id);
    }
}
fn write_signal(it: &mut Map) {
    let name = |it: &Json| json!({"aci": word(it.get("user")), "start": it.get("start").cloned(), "length": it.get("length").cloned()});
    let names = it.get("entities").and_then(Json::list).map(|all| all.iter().map(name).collect::<Vec<_>>());
    put(it, "mentions", names);
    if it.get("local_id").is_some() {
        it.set("from", "");
    }
}
