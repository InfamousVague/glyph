//! A helper that is played: what it was asked and has yet to answer, by the words of its own line.
use super::*;
use crate::linked::shelf::Memory;

mod bits_runs;
mod exchanges;
mod hostile;
mod rules;
mod runs;
mod telegram_rules;
mod telegram_runs;

pub const NOW: i64 = 1_790_000_000_000;

struct Play<N: Network> {
    it: Helper<N>,
    now: i64,
    asked: Vec<Map>,
}

impl<N: Network> Play<N> {
    /// `sign_out`: the word that was kept of it.
    fn new(network: N, service: LinkedService, sign_out: &str) -> Self {
        Self { it: Helper::new(network, Account::on(service, Box::new(Memory::default())), sign_out), now: NOW, asked: Vec::new() }
    }
    /// One whose helper runs.
    fn started(network: N, service: LinkedService) -> Self {
        let mut it = Self::new(network, service, "");
        it.it.started(NOW, None);
        it
    }

    fn hear(&mut self) -> &mut Vec<Map> {
        self.asked.extend(self.it.lines().iter().map(|it| Json::read(it).unwrap().into_map()));
        &mut self.asked
    }
    /// What it is asked for and has not answered, in this order.
    fn ops(&mut self) -> Vec<String> {
        self.hear().iter().map(|it| word(it.get(Self::key()))).collect()
    }
    fn key() -> &'static str {
        if N::FORM == Form::Tagged { "@type" } else { "op" }
    }
    fn next(&mut self, op: &str) -> Map {
        let ops = self.ops();
        let place = ops.iter().position(|it| it == op).unwrap_or_else(|| panic!("not asked for {op} but {ops:?}"));
        self.asked.remove(place)
    }
    /// What it was asked for by a request, but for what names that.
    fn args(mut asked: Map) -> Json {
        ["id", "op", "@type", "@extra"].iter().for_each(|key| _ = asked.remove(key));
        asked.into()
    }
    fn answer(&mut self, asked: &Map, answer: Result<Json, &str>) {
        let line = match (N::FORM == Form::Tagged, answer) {
            (true, Ok(result)) => with(result, "@extra", asked.get("@extra").cloned()),
            (true, Err(words)) => json!({"@type": "error", "code": 400, "message": words, "@extra": asked.get("@extra").cloned()}),
            (false, Ok(result)) => json!({"id": asked.get("id").cloned(), "ok": true, "result": result}),
            (false, Err(words)) => json!({"id": asked.get("id").cloned(), "ok": false, "error": words}),
        };
        self.says(line);
    }
    /// Answers what it was asked for by `op`, and gives that.
    fn does(&mut self, op: &str, result: Json) -> Json {
        let asked = self.next(op);
        self.answer(&asked, Ok(result));
        Self::args(asked)
    }
    fn refuses(&mut self, op: &str, words: &str) -> Json {
        let asked = self.next(op);
        self.answer(&asked, Err(words));
        Self::args(asked)
    }
    fn says(&mut self, line: Json) {
        self.it.came(self.now, format!("{line}\n").as_bytes());
    }
    fn later(&mut self, by: i64) {
        self.now += by;
        self.it.tick(self.now);
    }

    fn end(&mut self, ticket: i64) -> LinkedEnd {
        let all = std::mem::take(&mut self.it.account.ended);
        all.into_iter().find(|it| it.ticket == ticket).unwrap()
    }
    /// The words of a chat, and which of its messages they are.
    fn shows(&self, chat: &str) -> Vec<(String, String)> {
        self.it.account.messages(chat).into_iter().map(|it| (it.id, it.text)).collect()
    }
    /// Whether a message of a chat is known to stay there.
    fn stays(&self, chat: &str, id: &str) -> bool {
        self.it.account.messages(chat).iter().any(|it| it.id == id && it.stays)
    }
    fn last(&self, chat: &str) -> LinkedMessage {
        self.it.account.messages(chat).pop().unwrap()
    }
    fn send(&mut self, chat: &str, text: &str) -> i64 {
        let ticket = self.it.account.send(self.now, chat, &words(text)).unwrap();
        self.it.settle();
        ticket
    }
}

fn words(text: &str) -> LinkedWords {
    LinkedWords { text: text.into(), target: None, thread: None, mentions: Vec::new(), notify: false, broadcast: false }
}
/// What `ids` and words of messages are, to be held to what [`Play::shows`].
fn all(rows: &[(&str, &str)]) -> Vec<(String, String)> {
    rows.iter().map(|it| (it.0.into(), it.1.into())).collect()
}
/// A change to a group that changes nothing.
fn nothing() -> LinkedGroupChange {
    LinkedGroupChange {
        title: None,
        description: None,
        picture: None,
        timer: None,
        add: Vec::new(),
        remove: Vec::new(),
        admin: Vec::new(),
        unadmin: Vec::new(),
        admins_write: None,
        admins_edit: None,
        admins_add: None,
        leave: false,
    }
}
