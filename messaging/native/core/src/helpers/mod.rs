//! How the app speaks with the helper programs of other apps. Each is a program beside the app that keeps the connection
//! to one service, a line of JSON each way ([`line`]). What its lines say is told to the account in the one form
//! [`crate::linked`] holds, and what the account asks for is asked of the helper in the helper's own.
//!
//! Whoever runs this starts and ends the programs, hands their bytes to [`Helper::came`], writes what [`Helper::lines`]
//! gives, and says the time. Nothing in here waits: a [`Helper`] is told what happened, and queues what is to be done.
pub mod accounts;
mod calls;
mod content;
pub mod google;
pub mod kept;
mod line;
pub mod matrix;
pub mod phone;
pub mod signal;
mod spoken;
pub mod store;
pub mod telegram;
pub mod whatsapp;

#[cfg(test)]
mod tests;

pub use calls::CALLS;
#[cfg(test)]
pub(crate) use calls::{linked_ask, linked_is_here};
pub use spoken::Spoken;

use crate::json::{Json, Map};
use crate::linked::*;
use crate::linked::{flag, put, word};
use crate::sign_ins::checks::{self, Answer};
use crate::text::{base64, units};
use crate::time::MINUTE;
use crate::{json, names, wire};
use line::{Failure, Form, Line, Said};
use std::collections::VecDeque;
use telegram::{LinkedCodeWay, LinkedStep};
use zeroize::{Zeroize, Zeroizing};

const SECOND: i64 = 1_000;
/// How long someone's profile is good for.
const PROFILE_FOR: i64 = 5 * MINUTE;

names! {
    /// Why an account is not signed in, or not as it should be. Its helper may have words of its own for it.
    pub enum LinkedTrouble {
        /// The helper has not let go of the account that was signed out of. It is to be tried again.
        StillOut,
        /// The service did not let this device in.
        Refused,
        /// The code was typed or scanned too late.
        RanOut,
        /// What was typed is no phone number with its country code.
        NoNumber,
        /// The service took this device off the account.
        Removed,
        /// The service keeps the account from writing for a while.
        Held,
        /// The service asks to wait before it is tried again.
        Wait,
        /// The code is not the one that was sent.
        WrongCode,
        WrongPassword,
        /// The service does not let anyone in with this number any more.
        Barred,
        /// This build of the app is not one the service lets in.
        WrongApp,
        /// The account is to be made ready in the service's own app first.
        Unready,
    }
}

wire! {
    /// What an account's helper says of its service.
    pub struct LinkedAnswer {
        pub connected: bool,
        /// The service answered lately, by any road, and when, and how long it took.
        pub answered: bool,
        pub heard: Option<i64>,
        pub took: Option<i64>,
        /// Why the service will not have this device for now, in its words.
        pub held: Option<String>,
        /// Its app on the phone has not been opened in a long while, after which it lets this device go.
        pub phone_idle: bool,
        /// The workspaces that are not connected, by their ids.
        pub out: Vec<String>,
    }

    /// How an account stands in ways that only some networks have.
    pub struct LinkedStage {
        /// What a sign-in waits for on Telegram, how the code reaches the person, and the number a text of it goes to.
        pub step: Option<LinkedStep>,
        pub code_by: Option<LinkedCodeWay>,
        pub code_to: String,
        /// What the person wrote to remember their password by.
        pub hint: String,
        /// Something the person gave Telegram to sign in with has not been answered.
        pub waits: bool,
        /// The list of chats is still coming, and much with it.
        pub lists: bool,
        /// Telegram's client has closed. It is to be let go of, and another made where a sign-in is under way.
        pub closed: bool,
        /// The Matrix server a sign-in was about to go to without encryption. The person is asked first.
        pub plain_server: Option<String>,
        /// Whether the person's recovery key has signed this device on Matrix.
        pub verified: bool,
    }

    /// Signing in with another device: what is shown of it.
    pub struct LinkedSigning {
        /// What the other device scans; empty until the service has given it.
        pub link: String,
        /// What is typed there in its place.
        pub code: String,
        /// Whether it was scanned, who did where the service says so, and whether they have agreed to it there.
        pub scanned: bool,
        pub who: String,
        pub agreed: bool,
        /// A page they are to go through yet.
        pub page: String,
    }
}

impl From<Answer> for LinkedAnswer {
    fn from(it: Answer) -> Self {
        let Answer { connected, answered, heard, took, held, phone_idle, out } = it;
        Self { connected, answered, heard, took, held, phone_idle, out }
    }
}

impl LinkedSigning {
    /// One that nothing has come of yet.
    fn begun() -> Self {
        Self { link: String::new(), code: String::new(), scanned: false, who: String::new(), agreed: false, page: String::new() }
    }
}

/// What is done with an answer.
type Then<N> = Box<dyn FnOnce(&mut Helper<N>, Result<Json, Failure>) + Send>;
type After<N> = Box<dyn FnOnce(&mut Helper<N>, bool) + Send>;

/// What is a network's own: what its helper's lines say, and how it is asked for things.
pub trait Network: Sized + Send + 'static {
    const FORM: Form = Form::Numbered;
    /// What signs out there.
    const SIGN_OUT: &'static str = "unlink";

    /// How long `op` may take: longer than the helper gives it, so that its own reason for a failure comes.
    fn limit(op: &str) -> i64;
    /// The helper runs, and is asked who is signed in.
    fn begin(it: &mut Helper<Self>);
    /// The helper says something by itself.
    fn heard(it: &mut Helper<Self>, m: &Map);
    /// The account asks for something. Its ticket is to be answered.
    fn asked(it: &mut Helper<Self>, ask: Ask);
    /// It says something while a sign-out has yet to be told. Nothing it says of the account is taken.
    fn heard_leaving(it: &mut Helper<Self>, m: &Map) {
        if m.get("ev").and_then(Json::str) == Some("linked") {
            it.tell_leaving();
        }
    }
    /// Whether the helper has anyone to sign out.
    fn has_account(_it: &Helper<Self>) -> bool {
        true
    }
    /// Asks whether the service still answers, for [`Helper::ping`].
    fn ping(it: &mut Helper<Self>, number: u32, by_hand: bool) {
        it.ping_by_line(number, by_hand);
    }
    /// Lets go of what is known of the account.
    fn forget(&mut self);
}

/// One helper and the account it speaks for.
pub struct Helper<N: Network> {
    pub account: Account,
    /// When the program is to be started again, and whether a sign-out waits for it.
    pub program: checks::Helper,
    pub network: N,
    /// A sign-in that is under way.
    pub signing: Option<LinkedSigning>,
    pub trouble: Option<LinkedTrouble>,
    /// What the helper said of its connection. Whoever takes it leaves nothing.
    pub up: Option<bool>,
    /// What came of [`Helper::ping`], by its numbers.
    pub pinged: Vec<(u32, Option<Answer>)>,
    line: Line<Then<N>>,
    lines: Vec<Zeroizing<String>>,
    /// What could not even be asked.
    failed: VecDeque<(Then<N>, Failure)>,
    is_running: bool,
    /// The helper is being told of a sign-out, and what is to be done once it was, or was not.
    is_telling: bool,
    after: Vec<After<N>>,
    now: i64,
}

impl Failure {
    /// The same as an account has it.
    fn refusal(self) -> (LinkedRefusal, String) {
        match self {
            Self::Told(words, _) => (LinkedRefusal::Told, words),
            Self::Late => (LinkedRefusal::Late, String::new()),
            Self::Ended => (LinkedRefusal::Away, String::new()),
            Self::TooLarge => (LinkedRefusal::Unfit, String::new()),
        }
    }
}

impl<N: Network> Helper<N> {
    /// `sign_out` is the word that was kept of [`checks::Helper::sign_out`].
    pub fn new(network: N, account: Account, sign_out: &str) -> Self {
        Self {
            account,
            program: checks::Helper::new(sign_out),
            network,
            signing: None,
            trouble: None,
            up: None,
            pinged: Vec::new(),
            line: Line::new(N::FORM),
            lines: Vec::new(),
            failed: VecDeque::new(),
            is_running: false,
            is_telling: false,
            after: Vec::new(),
            now: 0,
        }
    }

    // --- what whoever runs the program says

    /// The program runs. It is given the `key` its files are sealed with before all else, where it seals them, and then
    /// told of a sign-out that no helper has heard of yet.
    pub fn started(&mut self, now: i64, key: Option<&[u8; 32]>) {
        self.now = now;
        self.program.up(now);
        self.is_running = true;
        if let Some(key) = key {
            let text = Zeroizing::new(base64::encode(key));
            self.lines.push(Zeroizing::new(["{\"op\":\"seal_key\",\"key\":\"", text.as_str(), "\"}\n"].concat()));
        }
        self.once_out(|it, is_out| if is_out { N::begin(it) } else { it.stands(LinkedStanding::SignedOut) });
        self.settle();
    }

    /// The program wrote this, whole lines or not.
    pub fn came(&mut self, now: i64, bytes: &[u8]) {
        self.now = now;
        for said in self.line.came(bytes) {
            match said {
                Said::Answer(then, answer) => then(self, answer),
                Said::Event(m) if self.program.sign_out_waits => N::heard_leaving(self, &m),
                Said::Event(m) => N::heard(self, &m),
            }
            self.settle();
        }
    }

    /// The program ended, or could not be started. Nothing it was asked will be answered. `on`: the network is still
    /// switched on, so that it is to be started again.
    pub fn ended(&mut self, now: i64, on: bool) {
        self.now = now;
        self.program.ended(on, now);
        if self.account.is_ready() {
            self.up = Some(false);
        }
        self.is_running = false;
        self.line.ended();
        self.lines.clear();
        self.signing = None;
        self.give_up();
        self.account.lost();
    }

    /// When [`Helper::tick`] has something to do, or the program is to be started again.
    pub fn wake(&self) -> Option<i64> {
        [self.line.wake(), self.account.wake_at(), self.program.wake()].into_iter().flatten().min()
    }
    pub fn tick(&mut self, now: i64) {
        self.now = now;
        self.account.wake(now);
        for then in self.line.late(now) {
            then(self, Err(Failure::Late));
        }
        self.settle();
    }

    /// What is to be written to the program, in this order. Each line is let go of once it was: it may hold a password.
    pub fn lines(&mut self) -> Vec<Zeroizing<String>> {
        std::mem::take(&mut self.lines)
    }
    /// Whether anything is on its way that would be lost with the program.
    pub fn is_busy(&self) -> bool {
        self.line.is_busy()
    }

    /// Asks whether the service still answers, under a number for [`Helper::pinged`].
    pub fn ping(&mut self, now: i64, number: u32, by_hand: bool) {
        self.now = now;
        N::ping(self, number, by_hand);
        self.settle();
    }
    /// A helper that does not know that word is asked for its status.
    fn ping_by_line(&mut self, number: u32, by_hand: bool) {
        let args = if by_hand { json!({"now": true}) } else { json!({}) };
        self.ask("ping", args, move |it, answer| match answer {
            Ok(said) if said.map().is_some() => it.pinged.push((number, Some(Answer::read(&said, false)))),
            Err(why) if !matches!(&why, Failure::Told(words, _) if words.contains("\"ping\"")) => it.pinged.push((number, None)),
            _ => it.ask("status", json!({}), move |it, answer| {
                let said = answer.ok().filter(|it| it.map().is_some());
                it.pinged.push((number, said.map(|it| Answer::read(&it, true))));
            }),
        });
    }

    // --- leaving

    /// The person signed out. All that is held of the account goes at once, and the helper is told as soon as one can hear
    /// it: [`checks::Helper::sign_out`] is to be kept until then. The ticket ends once one was told, or could not be now.
    pub fn sign_out(&mut self, now: i64) -> i64 {
        self.now = now;
        (self.trouble, self.up) = (None, None);
        let ticket = self.account.ticket();
        let out = move |it: &mut Self, is_out: bool| {
            let refusal = (!is_out).then_some(LinkedRefusal::Away);
            it.account.ended.push(LinkedEnd { refusal, ..LinkedEnd::of(ticket) });
        };
        if !N::has_account(self) {
            self.let_go();
            self.stands(LinkedStanding::SignedOut);
            out(self, true);
        } else {
            self.program.sign_out_waits = true;
            // Told once at a time, so that none said late ends a sign-in made since.
            if !self.is_telling {
                self.let_go();
            }
            self.once_out(out);
        }
        self.settle();
        ticket
    }

    fn tell_leaving(&mut self) {
        if std::mem::replace(&mut self.is_telling, true) {
            return;
        }
        self.ask(N::SIGN_OUT, json!({}), |it, answer| {
            it.is_telling = false;
            if answer.is_ok() {
                // The helper may have said something of the account before it was told.
                let signing = it.signing.take();
                it.let_go();
                it.signing = signing;
                it.program.sign_out_waits = false;
            }
            for then in std::mem::take(&mut it.after) {
                then(it, !it.program.sign_out_waits);
            }
        });
    }

    /// Does `then` once the helper knows of the last sign-out, or could not be told.
    fn once_out(&mut self, then: impl FnOnce(&mut Self, bool) + Send + 'static) {
        if !self.program.sign_out_waits {
            return then(self, true);
        }
        self.after.push(Box::new(then));
        self.tell_leaving();
    }

    /// Whatever waits for an answer gets none.
    fn give_up(&mut self) {
        let waiting = self.line.give_up().into_iter().map(|then| (then, Failure::Ended));
        self.failed.extend(waiting);
        let was_running = std::mem::replace(&mut self.is_running, false);
        self.settle();
        self.is_running = was_running;
    }
    fn let_go(&mut self) {
        self.signing = None;
        self.give_up();
        self.account.forget();
        self.network.forget();
    }

    // --- asking

    /// Asks the helper for something. `then` is told what became of it, at the latest once its time is over.
    fn ask(&mut self, op: &str, args: Json, then: impl FnOnce(&mut Self, Result<Json, Failure>) + Send + 'static) {
        self.ask_within(N::limit(op), op, args, then);
    }
    fn ask_within(&mut self, limit: i64, op: &str, mut args: Json, then: impl FnOnce(&mut Self, Result<Json, Failure>) + Send + 'static) {
        if !self.is_running {
            args.zeroize();
            return self.failed.push_back((Box::new(then), Failure::Ended));
        }
        match self.line.ask(op, args.into_map(), self.now + limit, Box::new(then)) {
            Ok(line) => self.lines.push(line),
            Err(then) => self.failed.push_back((then, Failure::TooLarge)),
        }
    }
    /// Asks for what the account does, whose ticket it is.
    fn pass(&mut self, ticket: i64, op: &str, args: Json) {
        self.ask(op, args, move |it, answer| it.answer(ticket, answer));
    }
    fn answer(&mut self, ticket: i64, answer: Result<Json, Failure>) {
        match answer {
            Ok(said) => self.account.answered(self.now, ticket, Ok(&said)),
            Err(why) => {
                let (refusal, words) = why.refusal();
                self.account.refused(ticket, refusal, &words);
            }
        }
    }
    /// The end of something the account has no part in, from what was answered.
    fn end(&mut self, ticket: i64, answer: Result<Json, Failure>, read: impl FnOnce(&mut Self, Json, &mut LinkedEnd)) {
        let mut end = LinkedEnd::of(ticket);
        match answer {
            Ok(said) => read(self, said, &mut end),
            Err(why) => {
                let (refusal, words) = why.refusal();
                (end.refusal, end.words) = (Some(refusal), words);
            }
        }
        self.account.ended.push(end);
    }

    /// The person asks for something now. Only a helper that has the account signed in can do it.
    fn may_ask(&mut self, now: i64) -> Result<(), LinkedRefusal> {
        self.now = now;
        if self.account.is_ready() { Ok(()) } else { Err(LinkedRefusal::Away) }
    }
    /// The chat that was asked for is there already.
    fn opened(&mut self, chat: &str) -> i64 {
        let ticket = self.account.ticket();
        self.account.ended.push(LinkedEnd { chat: Some(chat.into()), ..LinkedEnd::of(ticket) });
        ticket
    }
    /// Has people searched for in the service's own directory.
    fn search(&mut self, args: Json, fits: fn(&Self, &LinkedPerson) -> bool) -> Result<i64, LinkedRefusal> {
        self.may_ask(self.now)?;
        let ticket = self.account.ticket();
        self.ask("lookup", args, move |it, answer| {
            it.end(ticket, answer, |it, said, end| {
                end.people = found(&said, it.account.me_in(""));
                end.people.retain(|who| fits(it, who));
            });
        });
        self.settle();
        Ok(ticket)
    }

    /// Has what the account asks for asked, until there is no more of it.
    fn settle(&mut self) {
        loop {
            if let Some((then, why)) = self.failed.pop_front() {
                then(self, Err(why));
            } else if self.account.asks.is_empty() {
                return;
            } else {
                let ask = self.account.asks.remove(0);
                N::asked(self, ask);
            }
        }
    }

    // --- the account

    fn hear(&mut self, line: Json) {
        self.account.heard(self.now, &line);
    }
    fn stands(&mut self, standing: LinkedStanding) {
        self.account.standing = standing;
        self.account.news.list = true;
    }
    /// The person begins to sign in. `then` goes on once the last sign-out is through.
    fn begin_signing(&mut self, then: impl FnOnce(&mut Self) + Send + 'static) {
        (self.trouble, self.account.trouble) = (None, None);
        self.signing = Some(LinkedSigning::begun());
        self.stands(LinkedStanding::SignedOut);
        self.once_out(move |it, is_out| match is_out {
            false => it.not_in(LinkedTrouble::StillOut, ""),
            // Whoever left it meanwhile is not signed in.
            true if it.signing.is_some() => then(it),
            true => {}
        });
    }
    fn not_in(&mut self, why: LinkedTrouble, words: &str) {
        self.signing = None;
        self.trouble = Some(why);
        self.account.trouble = Some(words.to_owned()).filter(|it| !it.is_empty());
        self.stands(LinkedStanding::SignedOut);
    }
    /// The helper was asked who is signed in, and has nobody.
    fn nobody_is_in(&mut self, answer: &Result<Json, Failure>) {
        if answer.is_ok() {
            self.account.clear_left();
        }
        self.stands(LinkedStanding::SignedOut);
    }
    /// The helper has the account signed in, as `linked` says it for [`Account::heard`].
    fn signed_in(&mut self, linked: Json, said: &Json) {
        if self.program.sign_out_waits {
            return self.tell_leaving();
        }
        (self.signing, self.trouble) = (None, None);
        // It may be connected already, and have said so before anyone heard it.
        if let Some(up) = said.get("connected").and_then(Json::bool) {
            self.up = Some(up);
        }
        self.hear(linked);
    }
}

/// `args` with one thing more, whose name is the network's.
fn with(args: Json, key: &str, one: impl Into<Json>) -> Json {
    let mut args = args.into_map();
    args.set(key, one);
    args.into()
}

/// The most people a search gives.
const MOST_FOUND: usize = 50;

/// Those a search found, but for bots and the account itself. Whoever has no name is called by their username, their number
/// or at last their id. None is a contact, whatever the helper says.
fn found(rows: &Json, me: Option<&str>) -> Vec<LinkedPerson> {
    let mut all: Vec<LinkedPerson> = Vec::new();
    for it in rows.list().unwrap_or_default().iter().filter(|it| !flag(it.get("bot"))) {
        let words = |key: &str| units::trim(&word(it.get(key))).to_owned();
        let (id, handle, phone) = (words("id"), words("handle"), words("number"));
        if id.is_empty() || Some(id.as_str()) == me {
            continue;
        }
        let handle = Some(handle.strip_prefix('@').unwrap_or(&handle)).filter(|it| !it.is_empty()).map(|it| format!("@{it}")).unwrap_or_default();
        let name = [&words("name"), &handle, &phone, &id].into_iter().find(|it| !it.is_empty()).cloned().unwrap_or_default();
        let one = LinkedPerson { name, handle, phone, ..LinkedPerson::of(&id) };
        match all.iter_mut().find(|had| had.id == id) {
            Some(had) => *had = one,
            None => all.push(one),
        }
        if all.len() == MOST_FOUND {
            break;
        }
    }
    all
}
