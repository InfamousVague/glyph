//! What Signal's helper and WhatsApp's have alike. The account is a phone's, which lets this device in with a code; a chat
//! of two is known by the person's own id; and neither service keeps messages, so all there are come as they are written.
use super::*;
use crate::linked::whole;
use std::collections::HashSet;

/// How many messages are said to be read at once: the newest.
const READ: usize = 20;

/// What is known of the account's groups while the helper runs, and when they were last listed.
#[derive(Default)]
pub struct Book {
    groups: HashSet<String>,
    listed_at: Option<i64>,
}

/// One of the two.
pub trait Phone: Network {
    /// How its lines call the id of a person.
    const WHO: &'static str;
    /// The key a file can be brought down by.
    const FILE_KEY: &'static str;

    fn book(&mut self) -> &mut Book;
    /// What someone can be looked up by there, from how it was typed.
    fn sought(query: &str) -> Option<String>;
    /// Says that messages of one writer were read. They come the newest first.
    fn read(all: &[&Message]) -> (&'static str, Json);
    /// What the account may change in a group.
    fn may_change(_group: &mut LinkedGroup) {}
    /// A person's number, where their id says it.
    fn number_of(_who: &str) -> Option<String> {
        None
    }
}

/// `+` and the digits of a phone number with its country code, however it is written. None for what is none.
pub fn phone_number(written: &str) -> Option<String> {
    let number: String = units::trim(written).chars().filter(|it| !crate::text::is_gap(*it) && !matches!(it, '.' | '(' | ')' | '-')).collect();
    let digits = number.strip_prefix('+')?;
    let fits = (7..=15).contains(&digits.len()) && digits.bytes().all(|it| it.is_ascii_digit()) && !digits.starts_with('0');
    fits.then_some(number)
}

/// A number as a service gives it, with its `+`.
pub fn plus(number: &str) -> String {
    let number = units::trim(number);
    if number.starts_with(|it: char| it.is_ascii_digit()) { format!("+{number}") } else { number.into() }
}

/// The files of a message on WhatsApp, which says of a sticker only that its file is one.
pub fn with_stickers(media: Option<&Json>) -> Option<Json> {
    let sticker = |it: &Json| {
        let is_one = it.get("pointer").and_then(|it| it.get("kind")).and_then(Json::str) == Some("sticker");
        if is_one { with(it.clone(), "sticker", true) } else { it.clone() }
    };
    media.and_then(Json::list).map(|it| Json::List(it.iter().map(sticker).collect()))
}

impl<N: Phone> Helper<N> {
    // --- signing in

    /// The person begins to link this device. The code to scan comes as [`LinkedSigning::link`].
    pub fn sign_in(&mut self, now: i64) {
        self.now = now;
        self.begin_signing(Self::link);
        self.settle();
    }
    pub(super) fn link(&mut self) {
        self.ask("link", json!({"name": "Uplink"}), |it, answer| {
            if let Err(why) = answer {
                it.not_in(LinkedTrouble::Refused, &why.refusal().1);
            }
        });
    }
    pub(super) fn ask_who_is_in(&mut self) {
        self.ask("status", json!({}), |it, answer| match answer {
            Ok(said) if flag(said.get("linked")) => it.linked(&said),
            none => it.nobody_is_in(&none),
        });
    }
    /// The account is shown by its number, or else its name.
    fn linked(&mut self, said: &Json) {
        let words = |key: &str| units::trim(&word(said.get(key))).to_owned();
        let name = Some(words("number")).filter(|it| !it.is_empty()).unwrap_or_else(|| words("name"));
        self.network.book().listed_at = None;
        self.signed_in(json!({"ev": "linked", "me": words(N::WHO), "name": name}), said);
    }

    // --- what the helper says that both say

    /// Takes a line that both have. False for one that is the network's own.
    pub(super) fn heard_alike(&mut self, ev: &str, m: &Map) -> bool {
        match ev {
            "qr" => {
                self.signing.get_or_insert_with(LinkedSigning::begun).link = word(m.get("url"));
            }
            "linked" => self.linked(&m.clone().into()),
            "link_failed" => self.not_in(LinkedTrouble::Refused, &word(m.get("error"))),
            "unlinked" => {
                self.trouble = Some(LinkedTrouble::Removed);
                self.hear(json!({"ev": "unlinked"}));
            }
            "contacts" => self.take_contacts(m.get("list")),
            "name" => self.take_person(m, None),
            "group" => self.take_group(m),
            "disconnected" => self.up = Some(false),
            "connected" => {
                self.up = Some(true);
                // Names and groups may be others by now. They are not asked for each time the connection comes back.
                let listed = self.network.book().listed_at;
                if listed.is_none_or(|at| self.now.saturating_sub(at) > MINUTE) {
                    self.hear(json!({"ev": "connected"}));
                }
            }
            _ => return false,
        }
        true
    }

    fn take_contacts(&mut self, list: Option<&Json>) {
        for it in list.and_then(Json::list).unwrap_or_default().iter().filter_map(Json::map) {
            self.take_person(it, Some(true));
        }
    }
    pub(super) fn take_person(&mut self, m: &Map, is_contact: Option<bool>) {
        let mut line = Map(vec![("ev".into(), "name".into()), ("id".into(), word(m.get(N::WHO)).into())]);
        put(&mut line, "name", m.get("name").cloned());
        put(&mut line, "handle", Some(plus(&word(m.get("number")))));
        put(&mut line, "avatar", m.get("avatar").cloned());
        put(&mut line, "contact", is_contact);
        self.hear(line.into());
    }
    fn take_group(&mut self, m: &Map) {
        let id = word(m.get("id"));
        if id.is_empty() {
            return;
        }
        let word = |key: &str| m.get(key).cloned().unwrap_or(Json::Null);
        self.hear(json!({"ev": "name", "id": id.clone(), "name": word("title"), "avatar": word("avatar")}));
        self.is_said_a_group(&id);
    }
    pub(super) fn is_said_a_group(&mut self, chat: &str) {
        self.network.book().groups.insert(chat.into());
        self.mark_group(chat);
    }
    /// Has a group's chat said to be one, once there is one: a group nobody has written in is in no list.
    pub(super) fn mark_group(&mut self, chat: &str) {
        let is_told = self.account.chat(chat).is_none_or(|it| flag(it.get("group")));
        if !is_told && self.network.book().groups.contains(chat) {
            self.hear(json!({"ev": "chat", "id": chat, "group": true}));
        }
    }
    pub fn is_group(&mut self, chat: &str) -> bool {
        self.network.book().groups.contains(chat) || self.account.chat(chat).is_some_and(|it| flag(it.get("group")))
    }

    /// Whether someone has a name here. A number is none.
    pub(super) fn is_named(&self, who: &str) -> bool {
        let it = self.account.someone(who);
        !it.name.is_empty() && it.name != it.phone
    }
    /// A message or a page says who someone is: by name, and by the number in their id.
    pub(super) fn meet(&mut self, who: &str, name: &str) {
        let number = N::number_of(who).filter(|_| self.account.someone(who).phone.is_empty());
        if !name.is_empty() || number.is_some() {
            self.hear(json!({"ev": "name", "id": who, "name": name, "handle": number}));
        }
    }

    // --- who they are

    /// The account's contacts and then its groups. The ask they answer is done `then`.
    pub(super) fn list(&mut self, ticket: i64, then: fn(&mut Self)) {
        self.network.book().listed_at = Some(self.now);
        self.ask("contacts", json!({}), move |it, answer| {
            let Ok(contacts) = answer else { return it.answer(ticket, answer) };
            it.take_contacts(Some(&contacts));
            it.ask("groups", json!({}), move |it, answer| {
                let groups = answer.as_ref().ok().and_then(Json::list).unwrap_or_default();
                groups.iter().filter_map(Json::map).for_each(|group| it.take_group(group));
                it.answer(ticket, answer.map(|_| Json::List(Vec::new())));
                then(it);
            });
        });
    }
    /// Looks up someone who may not be known here, by the whole of what the service knows them by. What it finds is no
    /// contact of the account's.
    pub fn look_up(&mut self, now: i64, query: &str) -> Result<i64, LinkedRefusal> {
        self.now = now;
        let query = N::sought(query).ok_or(LinkedRefusal::Unfit)?;
        self.search(json!({"query": query}), |_, _| true)
    }

    /// The chat with someone: there is one as soon as a message is sent in it.
    pub fn open_chat(&mut self, now: i64, who: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask(now)?;
        if who.is_empty() || self.account.me_in("") == Some(who) {
            return Err(LinkedRefusal::Unfit);
        }
        self.meet(who, "");
        Ok(self.opened(who))
    }

    // --- blocking

    /// Blocks a person on the service itself, or no longer.
    pub fn block(&mut self, now: i64, who: &str, on: bool) -> Result<i64, LinkedRefusal> {
        self.may_ask(now)?;
        if self.is_group(who) {
            return Err(LinkedRefusal::Unfit);
        }
        let ticket = self.account.ticket();
        self.ask("block", with(json!({"on": on}), N::WHO, who), move |it, answer| it.end(ticket, answer, |_, _, _| {}));
        self.settle();
        Ok(ticket)
    }
    /// Everyone blocked there, by name or else by number.
    pub fn blocked(&mut self, now: i64) -> Result<i64, LinkedRefusal> {
        self.may_ask(now)?;
        let ticket = self.account.ticket();
        self.ask("blocked", json!({}), move |it, answer| {
            it.end(ticket, answer, |_, said, end| end.people = said.list().unwrap_or_default().iter().map(person::<N>).collect());
        });
        self.settle();
        Ok(ticket)
    }

    // --- what is done in a chat

    /// How a reaction is asked for, but for its message, and who wrote that.
    pub(super) fn reaction(&mut self, args: &Map) -> Option<(Map, Message)> {
        let (chat, id) = (word(args.get("to")), word(args.get("target")));
        let target = self.account.held(&chat, &id)?.clone();
        let of = |key: &str| args.get(key).cloned().unwrap_or(Json::Null);
        Some((json!({"to": of("to"), "emoji": of("emoji"), "remove": of("remove")}).into_map(), target))
    }

    /// Says what was read to each writer, one after another.
    pub(super) fn tell_read(&mut self, ticket: i64, chat: String) {
        let all = self.account.messages_of(&chat);
        let mut by_writer: Vec<(&str, Vec<&Message>)> = Vec::new();
        for it in all.iter().rev().filter(|it| !it.mine()).take(READ) {
            match by_writer.iter_mut().find(|had| had.0 == it.from()) {
                Some(had) => had.1.push(it),
                None => by_writer.push((it.from(), vec![it])),
            }
        }
        let line = |(writer, all): (&str, Vec<&Message>)| {
            let (key, which) = N::read(&all);
            with(json!({"to": chat.clone(), "author": writer}), key, which)
        };
        let lines = by_writer.into_iter().map(line).collect();
        self.say_read(ticket, lines);
    }
    fn say_read(&mut self, ticket: i64, mut lines: VecDeque<Json>) {
        let Some(line) = lines.pop_front() else { return self.answer(ticket, Ok(Json::Null)) };
        self.ask("read", line, move |it, _| it.say_read(ticket, lines));
    }

    pub(super) fn send_file(&mut self, ticket: i64, args: Map, read: fn(&mut Self, &str, Json) -> Json) {
        let chat = word(args.get("to"));
        self.ask("send_media", args.into(), move |it, answer| {
            let answer = answer.map(|said| read(it, &chat, said));
            it.answer(ticket, answer);
            it.mark_group(&chat);
        });
    }
    /// Has a file brought down, where the service said what by.
    pub(super) fn bring(&mut self, ticket: i64, args: Map) {
        if args.get("pointer").and_then(|it| it.get(N::FILE_KEY)).is_none_or(Json::is_null) {
            return self.account.refused(ticket, LinkedRefusal::Unknown, "");
        }
        self.pass(ticket, "download", args.into());
    }

    // --- groups

    /// A group in full, for the page about it.
    pub fn group_details(&mut self, now: i64, chat: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask(now)?;
        if !self.is_group(chat) {
            return Err(LinkedRefusal::ChatGone);
        }
        let ticket = self.account.ticket();
        self.ask("group_info", json!({"to": chat}), move |it, answer| it.end(ticket, answer, |it, said, end| it.group_is(said, end)));
        self.settle();
        Ok(ticket)
    }
    pub(super) fn group_is(&mut self, said: Json, end: &mut LinkedEnd) {
        let Json::Map(m) = said else { return };
        self.take_group(&m);
        let mut group = LinkedGroup::read(&m);
        let everyone = |key: &str| m.get(key).and_then(Json::list).unwrap_or_default();
        for (into, key) in [(&mut group.people, "people"), (&mut group.pending, "pending"), (&mut group.requesting, "requesting")] {
            for it in everyone(key) {
                let mut one = person::<N>(it);
                let known = self.account.someone(&one.id);
                if one.name.is_empty() {
                    one.name = if known.name.is_empty() { one.phone.clone() } else { known.name };
                }
                one.picture = one.picture.or(known.picture);
                into.push(one);
            }
        }
        let me = everyone("people").iter().find(|it| flag(it.get("me")));
        group.me = me.map(|it| word(it.get(N::WHO))).unwrap_or_default();
        N::may_change(&mut group);
        end.group = Some(group);
    }
}

impl LinkedGroup {
    /// What the helpers of both say of a group, but for who is in it and what can be changed.
    pub(super) fn read(m: &Map) -> Self {
        let words = |key: &str| word(m.get(key));
        Self {
            title: units::trim(&words("title")).into(),
            description: words("description"),
            picture: m.get("avatar").and_then(Json::str).map(Into::into),
            timer: whole(m.get("timer")).unwrap_or(0),
            people: Vec::new(),
            pending: Vec::new(),
            requesting: Vec::new(),
            me: String::new(),
            admin: flag(m.get("admin")),
            admins_edit: words("edit_info") == "admins",
            admins_add: words("add_members") == "admins",
            admins_write: flag(m.get("announcements_only")),
            invite_link: m.get("invite_link").and_then(Json::str).map(Into::into),
            changes: LinkedChanges::Nothing,
            can_edit: false,
            can_add: false,
            can_remove: false,
            can_set_admins: false,
            can_set_rules: false,
            members: None,
        }
    }
}

/// Someone in a list of the helper's.
fn person<N: Phone>(it: &Json) -> LinkedPerson {
    let words = |key: &str| units::trim(&word(it.get(key))).to_owned();
    let (name, phone) = (words("name"), plus(&words("number")));
    let picture = it.get("avatar").and_then(Json::str).map(Into::into);
    LinkedPerson { name, phone, picture, admin: flag(it.get("admin")), owner: flag(it.get("owner")), ..LinkedPerson::of(&words(N::WHO)) }
}
