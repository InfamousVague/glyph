//! WhatsApp. A person's id says their number (`<number>@s.whatsapp.net`), and what was written before this device was let in
//! comes a chat at a time.
use super::phone::{Book, Phone, phone_number, with_stickers};
use super::*;
use crate::linked::whole;

/// For how many seconds the first code of a round of linking can be scanned; the others for less. So it says that a new
/// round began, and that the code to type is of the last.
const FIRST_CODE: i64 = 60;

#[derive(Default)]
pub struct WhatsApp {
    book: Book,
}

impl Network for WhatsApp {
    fn limit(op: &str) -> i64 {
        SECOND
            * match op {
                "download" | "send_media" => 190,
                "send" | "react" | "delete" | "read" | "groups" | "group_info" | "pair_phone" => 75,
                _ => 30,
            }
    }
    fn begin(it: &mut Helper<Self>) {
        it.ask_who_is_in();
    }
    fn heard(it: &mut Helper<Self>, m: &Map) {
        let ev = word(m.get("ev"));
        if ev == "qr" && whole(m.get("timeout")) == Some(FIRST_CODE) && it.signing.as_ref().is_some_and(|it| !it.code.is_empty()) {
            it.signing = None;
            it.trouble = Some(LinkedTrouble::RanOut);
        }
        if it.heard_alike(&ev, m) {
            return;
        }
        let (chat, target) = (word(m.get("chat")), word(m.get("target_id")));
        match ev.as_str() {
            "pair_code" => it.coded(&m.clone().into()),
            // The account stays signed in.
            "banned" => {
                it.trouble = Some(LinkedTrouble::Held);
                it.account.trouble = m.get("error").and_then(Json::str).map(Into::into);
                it.account.news.list = true;
            }
            "history" => it.history(&chat, m),
            "message" => {
                if let Some(mut line) = it.message(&chat, m) {
                    line.set("ev", "message");
                    // It counts as unread however long it was on its way.
                    line.set("late", true);
                    it.hear(line.into());
                }
            }
            "reaction" => it.hear(with(m.clone().into(), "target", target)),
            "edited" => it.hear(json!({"ev": "edited", "chat": chat, "target": target, "text": m.get("text").cloned()})),
            "deleted" => it.hear(json!({"ev": "deleted", "chat": chat, "target": target})),
            // No screen tells a message that was read from one that was sent, so a receipt says nothing.
            _ => {}
        }
    }
    fn asked(it: &mut Helper<Self>, ask: Ask) {
        let Ask { ticket, op, mut args } = ask;
        let chat = word(args.get("to"));
        match op {
            "chats" => it.list(ticket, |_| {}),
            "history" => it.answer(ticket, Ok(json!({"messages": Json::List(Vec::new())}))),
            "read" => it.tell_read(ticket, chat),
            "download" => it.bring(ticket, args),
            "send_media" => {
                it.meet(&chat, "");
                it.send_file(ticket, args, |_, _, said| said);
            }
            "send" => {
                it.mark_group(&chat);
                it.meet(&chat, "");
                if let Some(quote) = args.remove("quote") {
                    let of = |key: &str| quote.get(key).cloned();
                    args.set("quote", json!({"id": of("id"), "author": of("author"), "text": of("text")}));
                }
                it.pass(ticket, "send", args.into());
            }
            "react" => match it.reaction(&args) {
                Some((mut line, target)) => {
                    line.set("author", if target.mine() { "" } else { target.from() });
                    line.set("target", target.id);
                    it.pass(ticket, "react", line.into());
                }
                None => it.account.refused(ticket, LinkedRefusal::MessageGone, ""),
            },
            "delete" => it.pass(ticket, "delete", args.into()),
            // It is not told that somebody writes.
            "typing" => it.answer(ticket, Ok(Json::Null)),
            _ => it.account.refused(ticket, LinkedRefusal::Unknown, ""),
        }
    }
    fn forget(&mut self) {
        *self = Self::default();
    }
}

impl Phone for WhatsApp {
    const WHO: &'static str = "jid";
    const FILE_KEY: &'static str = "kind";

    fn book(&mut self) -> &mut Book {
        &mut self.book
    }
    fn sought(query: &str) -> Option<String> {
        phone_number(query)
    }
    fn read(all: &[&Message]) -> (&'static str, Json) {
        ("ids", Json::List(all.iter().map(|it| it.id.as_str().into()).collect()))
    }
    fn number_of(who: &str) -> Option<String> {
        let number = who.strip_suffix("@s.whatsapp.net")?;
        (!number.is_empty() && number.bytes().all(|it| it.is_ascii_digit())).then(|| format!("+{number}"))
    }
}

impl Helper<WhatsApp> {
    /// Has a code to type on the phone in place of one to scan. It is of a round of linking of its own, so that it is
    /// good for as long as it can be.
    pub fn pair(&mut self, now: i64, phone: &str) {
        self.now = now;
        let digits: String = phone.chars().filter(char::is_ascii_digit).collect();
        if digits.len() < 7 {
            self.trouble = Some(LinkedTrouble::NoNumber);
            return;
        }
        self.begin_signing(move |it| {
            it.link();
            it.ask("pair_phone", json!({"phone": digits}), |it, answer| match answer {
                Ok(said) => it.coded(&said),
                // There is still one to scan.
                Err(why) => {
                    it.trouble = Some(LinkedTrouble::Refused);
                    it.account.trouble = Some(why.refusal().1).filter(|it| !it.is_empty());
                }
            });
        });
        self.settle();
    }
    fn coded(&mut self, said: &Json) {
        if let Some(signing) = &mut self.signing {
            signing.code = word(said.get("code"));
        }
    }

    /// A message as the account has it. Whom it names there is named here, where nothing better is known. None for one that
    /// is here already: another with its id, which anyone can write, does not take its place.
    fn message(&mut self, chat: &str, m: &Map) -> Option<Map> {
        let from = word(m.get("from"));
        let who = if flag(m.get("group")) { from.as_str() } else { chat };
        let name = Some(units::trim(&word(m.get("name"))).to_owned()).filter(|_| !self.is_named(who) && !flag(m.get("mine")));
        self.meet(who, &name.unwrap_or_default());
        self.meet(&from, "");
        self.meet(&word(m.get("quote").and_then(|it| it.get("author"))), "");
        if self.account.held(chat, &word(m.get("id"))).is_some() {
            if flag(m.get("group")) {
                self.is_said_a_group(chat);
            }
            return None;
        }
        let mut line = m.clone();
        line.remove("name");
        line.set("chat", chat);
        put(&mut line, "media", with_stickers(m.get("media")));
        Some(line)
    }

    /// One chat as it was before this device was let in.
    fn history(&mut self, chat: &str, m: &Map) {
        let is_new = self.account.chat(chat).is_none();
        let name = units::trim(&word(m.get("name"))).to_owned();
        if !self.is_named(chat) {
            self.meet(chat, &name);
        }
        let all = m.get("messages").and_then(Json::list).unwrap_or_default().iter().filter_map(Json::map);
        let messages: Vec<Json> = all.filter_map(|it| Some(self.message(chat, it)?.into())).collect();
        self.hear(json!({"ev": "page", "chat": chat, "messages": messages}));
        let mut line = Map(vec![("ev".into(), "chat".into()), ("id".into(), chat.into())]);
        put(&mut line, "group", Some(true).filter(|_| flag(m.get("group"))));
        // For a chat that was here, the count is what came since.
        put(&mut line, "unread", whole(m.get("unread")).filter(|_| is_new));
        put(&mut line, "last", whole(m.get("last")));
        self.hear(line.into());
    }
}
