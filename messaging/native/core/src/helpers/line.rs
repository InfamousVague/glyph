//! A helper's lines, read and written as bytes come. Each is a map in JSON: a request with a number, the answer to one, in
//! any order, or what the helper says by itself. Nothing here runs a program: the host does, and hands its bytes over.
use crate::json::{Json, Map};
use std::collections::BTreeMap;
use zeroize::{Zeroize, Zeroizing};

/// The longest line a helper takes.
pub const MOST_ASKED: usize = 8 << 20;
/// The longest line taken of a helper. A longer one is left out.
pub const MOST_HEARD: usize = 32 << 20;

/// How a request and its answer name one another.
#[derive(Clone, Copy, PartialEq)]
pub enum Form {
    /// `{…, "id": 7, "op": "send"}`, and `{"id": 7, "ok": true, "result": …}` or `{"id": 7, "ok": false, "error": "…"}`.
    Numbered,
    /// Telegram's library: `{"@type": "sendMessage", …, "@extra": "q7"}`, and any line with the same `@extra`. It is of the
    /// type `error` where the thing was not done.
    Tagged,
}

/// Why something that was asked was not done.
#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    /// The helper said so, in its own words, and by a number where it has one for it.
    Told(String, i64),
    /// It did not answer in time. It may have been done.
    Late,
    /// The helper ended, or the account was let go of, before it answered.
    Ended,
    /// It is more than one line holds.
    TooLarge,
}

/// One line of a helper.
pub enum Said<T> {
    /// What was asked with `T` has its answer.
    Answer(T, Result<Json, Failure>),
    Event(Map),
}

struct Waiting<T> {
    /// When it is given up.
    until: i64,
    /// Whether it is something the person has it do, and no word on how things stand.
    is_work: bool,
    then: T,
}

/// One helper's line. `T` is what an answer is for.
pub struct Line<T> {
    form: Form,
    /// What came of a line whose end has yet to come, and whether that is more than is taken.
    begun: Vec<u8>,
    is_over: bool,
    asked: i64,
    waiting: BTreeMap<i64, Waiting<T>>,
}

impl<T> Line<T> {
    pub fn new(form: Form) -> Self {
        Self { form, begun: Vec::new(), is_over: false, asked: 0, waiting: BTreeMap::new() }
    }

    /// The line that asks for `op`, to be answered before `until`. `args` may hold a password, so none of it is left in
    /// memory but the line itself. Gives `then` back where it is too long to be said.
    pub fn ask(&mut self, op: &str, mut args: Map, until: i64, then: T) -> Result<Zeroizing<String>, T> {
        self.asked += 1;
        // What names the request stands last.
        if self.form == Form::Numbered {
            args.set("id", self.asked);
            args.set("op", op);
        } else {
            args.set("@type", op);
            args.set("@extra", format!("q{}", self.asked));
        }
        let mut args = Json::Map(args);
        let mut line = args.secret();
        args.zeroize();
        if line.len() >= MOST_ASKED {
            return Err(then);
        }
        line.push('\n');
        let is_work = !["ping", "status", "pingProxy"].contains(&op);
        self.waiting.insert(self.asked, Waiting { until, is_work, then });
        Ok(line)
    }

    /// Whether anything is on its way that would be lost with the helper.
    pub fn is_busy(&self) -> bool {
        self.waiting.values().any(|it| it.is_work)
    }

    /// Takes the bytes the helper wrote, in the pieces they come in.
    pub fn came(&mut self, bytes: &[u8]) -> Vec<Said<T>> {
        let mut all = Vec::new();
        for piece in bytes.split_inclusive(|it| matches!(it, b'\n' | b'\r')) {
            let is_whole = matches!(piece.last(), Some(b'\n' | b'\r'));
            self.is_over |= self.begun.len() + piece.len() > MOST_HEARD;
            if self.is_over {
                self.begun = Vec::new();
            } else {
                self.begun.extend_from_slice(piece);
            }
            if is_whole {
                let line = std::mem::take(&mut self.begun);
                self.is_over = false;
                all.extend(self.read(&line));
            }
        }
        all
    }

    /// None for what is no line of a helper's, and for an answer nobody waits for any more.
    fn read(&mut self, line: &[u8]) -> Option<Said<T>> {
        let Json::Map(mut m) = Json::read(std::str::from_utf8(line).ok()?)? else { return None };
        let words = |m: &Map, key: &str| m.get(key).and_then(Json::text).unwrap_or_default().into_owned();
        if self.form == Form::Tagged {
            let Some(tag) = m.get("@extra") else { return Some(Said::Event(m)) };
            let then = self.waiting.remove(&tag.str()?.strip_prefix('q')?.parse().ok()?)?.then;
            let is_error = m.get("@type").and_then(Json::str) == Some("error");
            let code = m.get("code").and_then(Json::whole).unwrap_or(0);
            return Some(Said::Answer(then, if is_error { Err(Failure::Told(words(&m, "message"), code)) } else { Ok(m.into()) }));
        }
        let (Some(id), Some(ok)) = (m.get("id").and_then(Json::int), m.get("ok")) else { return Some(Said::Event(m)) };
        let is_done = *ok == Json::Bool(true);
        let then = self.waiting.remove(&id)?.then;
        let answer = if is_done { Ok(m.remove("result").unwrap_or(Json::Null)) } else { Err(Failure::Told(words(&m, "error"), 0)) };
        Some(Said::Answer(then, answer))
    }

    /// When [`Line::late`] has something to give.
    pub fn wake(&self) -> Option<i64> {
        self.waiting.values().map(|it| it.until).min()
    }
    /// What was not answered in time. An answer that comes after all is for nothing.
    pub fn late(&mut self, now: i64) -> Vec<T> {
        let late: Vec<_> = self.waiting.iter().filter(|it| it.1.until <= now).map(|it| *it.0).collect();
        late.iter().filter_map(|id| self.waiting.remove(id)).map(|it| it.then).collect()
    }
    /// What will not be answered any more, in the order it was asked: the helper ended, or its account was let go of.
    pub fn give_up(&mut self) -> Vec<T> {
        std::mem::take(&mut self.waiting).into_values().map(|it| it.then).collect()
    }
    /// The helper ended. What the next one writes begins a line of its own.
    pub fn ended(&mut self) {
        self.begun = Vec::new();
        self.is_over = false;
    }
}
