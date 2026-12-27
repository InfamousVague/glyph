//! The Human check. A first message from someone new is held back, out of the list and with no alert, until whoever
//! wrote it answers a small question that is sent in the chat. Two wrong answers and nothing more is sent.
//!
//! A chat's questions come from its network and its id. So another device of the account asks the same, and takes one it
//! finds in the chat for its own.
use super::{LinkedChat, said, whole, word};
use crate::json::{Json, Map};
use crate::text::{fold, units};
use crate::{calls, json, names, wire};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

names! {
    /// What a question of the Human check is.
    pub enum CheckKind { Sum, Word, Riddle }

    /// Where a chat stands that the Human check holds, or held.
    pub enum CheckStand {
        /// Held: its messages are being looked at, or the question is about to go.
        Checking,
        /// Held: the question was sent.
        Asked,
        /// Held: the question could not be sent. The person lets the chat in or blocks it.
        Unsent,
        /// Held, and nothing is ever sent, as on Discord.
        Manual,
        /// Held after two wrong answers.
        Failed,
        /// Let in by the right answer.
        Passed,
        /// Let in by the person, by hand or by writing in it.
        Released,
        Blocked,
    }
}

wire! {
    pub struct CheckEntry {
        pub stand: CheckStand, pub title: String, pub question: Option<CheckQuestion>,
        pub tries: u32, pub at: i64, pub judged: i64, pub tried: i64,
    }
    pub struct CheckQuestion {
        pub kind: CheckKind,
        pub text: String,
        /// What counts as right, in small letters and digits alone.
        pub answers: Vec<String>,
    }
}

calls! {
    now {
        pub fn check_marker() -> String { MARK.into() }
        pub fn check_retry() -> i64 { RETRY_AFTER }
        pub fn check_key(network:&str) -> String { format!("humancheck_{network}") }
        pub fn check_read(raw:&str) -> Option<CheckQuestion> { CheckQuestion::read(&Json::read(raw)?) }
        pub fn check_kind(kind:&str) -> CheckKind { CheckKind::named(kind).unwrap_or(CheckKind::Riddle) }
        pub fn check_encode(question:CheckQuestion) -> String { question.json().to_string() }
        pub fn check_entry(row:CheckEntry) -> String {
            let CheckEntry { stand, title, question, tries, at, judged, tried } = row;
            Held { stand, title, question, tries, at, judged, tried, doing: Doing::Nothing }.json().to_string()
        }
        /// The question for a chat; `tries` wrong answers came before it.
        pub fn check_question(network: &str, chat: &str, tries: u32) -> CheckQuestion {
            question(network, chat, tries)
        }
        /// What is sent, which says that it is automatic. `again`: after a wrong answer.
        pub fn check_words(question: &str, again: bool) -> String {
            if again {
                format!("{MARK}, one more try: {question}")
            } else {
                format!("{MARK} from my messaging app: I see messages from new people once they answer this. {question}")
            }
        }
        /// Whether a reply answers a question.
        pub fn check_passes(question: CheckQuestion, reply: &str) -> bool {
            question.is_answered_by(reply)
        }
    }
}

type Question = CheckQuestion;

/// What every check begins with, which is how one is known in a chat.
const MARK: &str = "Automatic check";

const NUMBERS: [&str; 21] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
    "twenty",
];
const ORDINALS: [&str; 6] = ["first", "second", "third", "fourth", "fifth", "sixth"];
/// Six words each, none of them twice in one, so that the word asked for is plainly that one.
const SENTENCES: [&str; 8] = [
    "Quiet rivers carry smooth stones downstream",
    "Several orange kites circle windy hills",
    "Bright lanterns guide sleepy sailors home",
    "Curious foxes explore frosty meadows early",
    "Tiny robots polish silver spoons daily",
    "Warm bread fills small kitchens slowly",
    "Purple clouds drift over sandy beaches",
    "Brave turtles cross busy country roads",
];
const RIDDLES: [(&str, &[&str]); 8] = [
    ("What has hands but can't clap?", &["clock", "watch"]),
    ("What has keys but opens no locks?", &["piano", "keyboard"]),
    ("What gets wetter the more it dries?", &["towel"]),
    ("What has a neck but no head?", &["bottle", "shirt", "guitar"]),
    ("What goes up but never comes down?", &["age"]),
    ("What has one eye but can't see?", &["needle"]),
    ("What has teeth but can't bite?", &["comb", "zipper", "saw"]),
    ("What has legs but can't walk?", &["table", "chair"]),
];

/// The question for a chat; `tries` wrong answers came before it.
pub fn question(network: &str, chat: &str, tries: u32) -> Question {
    let seed =
        format!("{network}:{chat}:{tries}").encode_utf16().fold(0x811c_9dc5_u32, |hash, unit| (hash ^ u32::from(unit)).wrapping_mul(0x0100_0193));
    let mut dice = Dice::of(seed);
    match dice.under(3) {
        0 => {
            let (a, b) = (2 + dice.under(8), 2 + dice.under(8));
            let is_plus = dice.under(2) == 0 || a == b;
            let (high, low) = if is_plus { (a, b) } else { (a.max(b), a.min(b)) };
            let answer = if is_plus { a + b } else { high - low };
            let text = format!("What is {} {} {}? Reply with the number.", NUMBERS[high], if is_plus { "plus" } else { "minus" }, NUMBERS[low]);
            Question { kind: CheckKind::Sum, text, answers: vec![answer.to_string()] }
        }
        1 => {
            let sentence = SENTENCES[dice.under(SENTENCES.len())];
            let at = dice.under(ORDINALS.len());
            let word = sentence.split(' ').nth(at).unwrap_or_default().to_lowercase();
            Question {
                kind: CheckKind::Word,
                text: format!("Reply with the {} word of this sentence: \"{sentence}.\"", ORDINALS[at]),
                answers: vec![word],
            }
        }
        _ => {
            let (riddle, answers) = RIDDLES[dice.under(RIDDLES.len())];
            Question { kind: CheckKind::Riddle, text: format!("{riddle} Reply in a word."), answers: answers.iter().map(|it| (*it).into()).collect() }
        }
    }
}

/// The numbers Dart's own generator gives for a seed, by which every device there is chooses its questions.
struct Dice(u64);

impl Dice {
    fn of(seed: u32) -> Self {
        let mut n = u64::from(seed);
        n = (!n).wrapping_add(n << 21);
        n ^= n >> 24;
        n = n.wrapping_mul(265);
        n ^= n >> 14;
        n = n.wrapping_mul(21);
        n ^= n >> 28;
        n = n.wrapping_add(n << 31);
        let mut it = Self(if n == 0 { 0x5a17 } else { n });
        for _ in 0..4 {
            it.next();
        }
        it
    }
    fn next(&mut self) -> u32 {
        self.0 = 0xffff_da61_u64.wrapping_mul(self.0 & 0xffff_ffff).wrapping_add(self.0 >> 32);
        self.0 as u32
    }
    /// One of `0..most`. A number from the uneven end of what there is, which comes up once in millions, is thrown again.
    fn under(&mut self, most: usize) -> usize {
        let most = most as u64;
        loop {
            let it = u64::from(self.next());
            if it - it % most + most <= 1 << 32 {
                return (it % most) as usize;
            }
        }
    }
}

impl Question {
    /// What is sent, which says that it is automatic.
    pub fn message(&self, again: bool) -> String {
        check_words(&self.text, again)
    }

    /// Whether a reply answers it. A short one with the right word in it does ("it's 12", "A clock!"). A long one doesn't,
    /// nor one with every number in it.
    pub fn is_answered_by(&self, reply: &str) -> bool {
        let words = plain_words(reply);
        if self.kind == CheckKind::Sum {
            let mut numbers = words.iter().filter(|it| it.bytes().all(|c| c.is_ascii_digit()));
            let only = numbers.next().filter(|_| numbers.next().is_none());
            return words.len() <= 6 && only.is_some_and(|it| self.answers.contains(it));
        }
        // A word in the plural counts as the word.
        let is_right = |word: &str| self.answers.iter().any(|it| word == it || (word.len() > 3 && word.strip_suffix('s') == Some(it)));
        words.len() <= if self.kind == CheckKind::Word { 5 } else { 8 } && words.iter().any(|it| is_right(it))
    }

    fn json(&self) -> Json {
        json!({"kind": format!("{:?}", self.kind).to_lowercase(), "q": self.text.clone(), "a": self.answers.clone()})
    }
    fn read(from: &Json) -> Option<Self> {
        let kind = from.map()?.get("kind").map_or(Some(CheckKind::Sum), |it| CheckKind::named(it.str()?));
        let answers = from.get("a").and_then(Json::list).unwrap_or_default().iter().map(said).collect();
        Some(Self { kind: kind.unwrap_or(CheckKind::Riddle), text: word(from.get("q")), answers })
    }
}

/// The words of a text to compare: small letters and digits alone, with a number's name as its digits.
pub fn plain_words(text: &str) -> Vec<String> {
    let text: String = fold(text).filter(|c| *c != '\'').collect();
    let words = text.split(|c: char| !matches!(c, 'a'..='z' | '0'..='9')).filter(|it| !it.is_empty());
    words.map(|it| NUMBERS.iter().position(|name| *name == it).map_or(it.into(), |n| n.to_string())).collect()
}

fn is_check(text: &str) -> bool {
    text.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}').starts_with(MARK)
}

impl CheckStand {
    pub fn is_held(self) -> bool {
        !matches!(self, Self::Passed | Self::Released | Self::Blocked)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    pub stand: CheckStand,
    /// Its name as it was held, for when the network is away.
    pub title: String,
    /// The one asked last.
    pub question: Option<Question>,
    /// Wrong answers so far.
    pub tries: u32,
    /// When it was held.
    pub at: i64,
    /// The time of the newest message that was judged.
    pub(crate) judged: i64,
    /// When its messages were last asked for.
    pub(crate) tried: i64,
    doing: Doing,
}

#[derive(Clone, Debug, PartialEq)]
enum Doing {
    Nothing,
    /// Its messages are fetched, as it stood at this time.
    Fetching(i64),
    /// A question is on its way, after so many wrong answers and to what was written until this time.
    Asking(Question, u32, i64),
}

/// A network's chats as they are, to be looked at.
pub struct Look<'a> {
    pub network: &'a str,
    pub chats: &'a [LinkedChat],
    /// Whether the person has groups held too.
    pub groups: bool,
    /// Whether a chat is with people, and with none of the network's contacts.
    pub is_strange: &'a dyn Fn(&LinkedChat) -> bool,
    /// Whether a chat was blocked or deleted.
    pub is_gone: &'a dyn Fn(&str) -> bool,
}

impl Look<'_> {
    fn may_ask(&self, chat: &LinkedChat) -> bool {
        !chat.service && (self.groups || !chat.group) && (self.is_strange)(chat)
    }
}

/// What is to be done for a chat, and answered for.
#[derive(Clone, Debug, PartialEq)]
pub enum Errand {
    /// Its messages are wanted: [`HumanCheck::fetched`], within [`FETCH_FOR`].
    Fetch(String),
    /// This is to be sent in it: [`HumanCheck::sent`].
    Say(String, String),
}

/// How long messages are waited for, and after how long they are asked for again.
pub const FETCH_FOR: i64 = 20_000;
const RETRY_AFTER: i64 = 60_000;

/// A message as this has to know it. Not of something that happened in the chat ("Esther joined").
pub struct Said<'a> {
    pub mine: bool,
    pub text: &'a str,
}

/// What is kept for a network.
#[derive(Default)]
struct Guard {
    /// When it was first guarded. Nothing older is held.
    since: Option<i64>,
    /// Conversations already: those there were then, and those let in since.
    known: BTreeSet<String>,
    chats: BTreeMap<String, Held>,
}

/// The networks the person has guarded. The host keeps what [`HumanCheck::changed`] says, and gives it to
/// [`HumanCheck::guard`] as the app starts.
#[derive(Default)]
pub struct HumanCheck {
    guards: HashMap<String, Guard>,
    changed: HashSet<String>,
}

impl HumanCheck {
    /// Guards a network from now on. `kept` is what was kept for it; empty where it was never guarded.
    pub fn guard(&mut self, network: &str, kept: &str) {
        let mut guard = Guard::read(kept);
        for it in guard.chats.values_mut().filter(|it| network == "discord" && it.stand.is_held()) {
            it.stand = CheckStand::Manual;
        }
        self.guards.insert(network.into(), guard);
    }
    /// Holds nothing on a network any more. What was kept stays kept.
    pub fn let_be(&mut self, network: &str) {
        self.guards.remove(network);
    }
    pub(crate) fn since(&self, network: &str) -> Option<i64> {
        self.guards.get(network)?.since
    }

    /// What is to be kept now, by the name it is kept under.
    pub fn changed(&mut self) -> Vec<(String, String)> {
        let changed = std::mem::take(&mut self.changed);
        changed.iter().filter_map(|network| Some((check_key(network), self.guards.get(network)?.text()))).collect()
    }

    /// The chats of a network that are held, or were, by their ids.
    pub fn chats(&self, network: &str) -> impl Iterator<Item = (&String, &Held)> {
        self.guards.get(network).into_iter().flat_map(|it| &it.chats)
    }
    pub fn holds(&self, network: &str, chat: &str) -> bool {
        self.guards.get(network).and_then(|it| it.chats.get(chat)).is_some_and(|it| it.stand.is_held())
    }

    /// When messages that did not come are to be asked for again, by another [`HumanCheck::review`].
    pub fn wake_at(&self, network: &str) -> Option<i64> {
        let waits = |it: &&Held| it.stand == CheckStand::Checking && it.doing == Doing::Nothing;
        self.chats(network).map(|it| it.1).filter(waits).map(|it| it.tried.saturating_add(RETRY_AFTER)).min()
    }

    /// Looks at a network's chats as they are now: holds the new ones, and has the answers judged.
    pub fn review(&mut self, now: i64, look: &Look) -> Vec<Errand> {
        let Some(guard) = self.guards.get_mut(look.network) else { return Vec::new() };
        let Some(since) = guard.since else {
            guard.since = Some(now);
            guard.known.extend(look.chats.iter().map(|it| it.id.clone()));
            self.changed.insert(look.network.into());
            return Vec::new();
        };
        let mut errands = Vec::new();
        let mut changed = false;
        for chat in look.chats {
            let id = &chat.id;
            // A check that another device of the account sent is no sign of a conversation.
            let is_check = is_check(&chat.said);
            let Some(held) = guard.chats.get_mut(id) else {
                if (look.is_gone)(id) {
                    continue;
                }
                let is_new = chat.at > since && (!chat.from_me || is_check);
                if guard.known.contains(id) {
                    if !(is_new && chat.from_me && look.may_ask(chat)) {
                        continue;
                    }
                    guard.known.remove(id);
                } else if !is_new {
                    guard.known.insert(id.clone());
                    changed = true;
                    continue;
                } else if !look.may_ask(chat) {
                    continue;
                }
                let held = guard.chats.entry(id.clone()).or_insert(Held::new(look.network, &chat.title, now));
                errands.extend(held.fetch(now, chat.at).map(|()| Errand::Fetch(id.clone())));
                changed = true;
                continue;
            };
            if !held.stand.is_held() {
                continue;
            }
            if !look.may_ask(chat) {
                guard.chats.remove(id);
                guard.known.insert(id.clone());
                changed = true;
                continue;
            }
            if held.stand == CheckStand::Checking {
                if now >= held.tried.saturating_add(RETRY_AFTER) {
                    errands.extend(held.fetch(now, chat.at).map(|()| Errand::Fetch(id.clone())));
                    changed = true;
                }
            } else if chat.from_me {
                if !is_check {
                    held.stand = CheckStand::Released;
                    changed = true;
                }
            } else if held.stand == CheckStand::Asked && chat.at != held.judged {
                errands.extend(held.fetch(now, chat.at).map(|()| Errand::Fetch(id.clone())));
            }
        }
        if changed {
            self.changed.insert(look.network.into());
        }
        errands
    }

    /// A chat's messages, oldest first; none where they did not come. Whether the chat may still be asked in is looked at
    /// again, as much may have happened meanwhile.
    pub fn fetched(&mut self, look: &Look, chat: &str, messages: Option<&[Said]>) -> Option<Errand> {
        let guard = self.guards.get_mut(look.network)?;
        let held = guard.chats.get_mut(chat)?;
        let Doing::Fetching(at) = std::mem::replace(&mut held.doing, Doing::Nothing) else { return None };
        let messages = messages.filter(|_| matches!(held.stand, CheckStand::Checking | CheckStand::Asked))?;
        self.changed.insert(look.network.into());
        let may_ask = look.chats.iter().any(|it| it.id == chat && look.may_ask(it)) && !(look.is_gone)(chat);
        let is_talk = held.stand == CheckStand::Checking && messages.iter().any(|it| it.mine && !is_check(it.text));
        if !may_ask || is_talk {
            guard.chats.remove(chat);
            guard.known.insert(chat.into());
            return None;
        }
        let ask = |tries| question(look.network, chat, tries);
        let tries = if held.stand == CheckStand::Checking { held.asks(messages, ask) } else { held.judges(messages, at) }?;
        let text = ask(tries).message(tries > 0);
        held.doing = Doing::Asking(ask(tries), tries, at);
        Some(Errand::Say(chat.into(), text))
    }

    /// Whether a question went.
    pub fn sent(&mut self, network: &str, chat: &str, went: bool) {
        let Some(held) = self.held(network, chat) else { return };
        let Doing::Asking(question, tries, at) = std::mem::replace(&mut held.doing, Doing::Nothing) else { return };
        if matches!(held.stand, CheckStand::Checking | CheckStand::Asked) {
            if went {
                held.question = Some(question);
            }
            if tries > 0 {
                held.judged = at;
            }
            held.stand = if went { CheckStand::Asked } else { CheckStand::Unsent };
            held.tries = tries;
            self.changed.insert(network.into());
        }
    }

    /// The person let a chat in, or blocked who is in it.
    pub fn decide(&mut self, network: &str, chat: &str, lets_in: bool) {
        if let Some(held) = self.held(network, chat) {
            held.stand = if lets_in { CheckStand::Released } else { CheckStand::Blocked };
            self.changed.insert(network.into());
        }
    }

    fn held(&mut self, network: &str, chat: &str) -> Option<&mut Held> {
        self.guards.get_mut(network)?.chats.get_mut(chat)
    }
}

impl Held {
    fn new(network: &str, title: &str, now: i64) -> Self {
        let stand = if network == "discord" { CheckStand::Manual } else { CheckStand::Checking };
        Self { stand, title: title.into(), question: None, tries: 0, at: now, judged: 0, tried: 0, doing: Doing::Nothing }
    }
    /// Has its messages fetched, where nothing is under way.
    fn fetch(&mut self, now: i64, at: i64) -> Option<()> {
        (self.doing == Doing::Nothing && matches!(self.stand, CheckStand::Checking | CheckStand::Asked)).then(|| {
            self.doing = Doing::Fetching(at);
            self.tried = if self.stand == CheckStand::Checking { now } else { self.tried };
        })
    }

    /// Whether the first question is to be sent, as nought wrong answers. One that is there already, which another device
    /// of the account sent, is this one's too.
    fn asks(&mut self, messages: &[Said], ask: impl Fn(u32) -> Question) -> Option<u32> {
        let sent = messages.iter().filter(|it| it.mine).count() as u32;
        let Some(tries) = sent.checked_sub(1) else { return Some(0) };
        self.stand = if tries >= 2 { CheckStand::Failed } else { CheckStand::Asked };
        self.question = Some(ask(tries));
        self.tries = tries;
        None
    }

    /// Judges what was written after the last question. Gives how many answers were wrong, where one more is to be asked.
    fn judges(&mut self, messages: &[Said], at: i64) -> Option<u32> {
        let after = messages.iter().rposition(|it| it.mine).map_or(0, |last| last + 1);
        let answers: Vec<_> = messages[after..].iter().filter(|it| !units::trim(it.text).is_empty()).collect();
        let question = self.question.as_ref()?;
        if answers.iter().any(|it| question.is_answered_by(it.text)) {
            self.stand = CheckStand::Passed;
        } else if !answers.is_empty() {
            if self.tries == 0 {
                return Some(1);
            }
            self.stand = CheckStand::Failed;
            self.tries += 1;
        }
        self.judged = at;
        None
    }

    fn json(&self) -> Json {
        let mut it = Map::default();
        it.set("s", format!("{:?}", self.stand).to_lowercase());
        if !self.title.is_empty() {
            it.set("t", self.title.clone());
        }
        if let Some(question) = &self.question {
            it.set("c", question.json());
        }
        for (key, n) in [("n", i64::from(self.tries)), ("at", self.at), ("j", self.judged), ("tr", self.tried)] {
            if n > 0 || key == "at" {
                it.set(key, n);
            }
        }
        it.into()
    }
    fn read(from: &Json) -> Option<Self> {
        let n = |key| whole(from.get(key)).unwrap_or(0);
        Some(Self {
            stand: CheckStand::named(from.get("s")?.str()?)?,
            title: word(from.get("t")),
            question: from.get("c").and_then(Question::read),
            tries: n("n").clamp(0, 9) as u32,
            at: n("at"),
            judged: n("j"),
            tried: n("tr"),
            doing: Doing::Nothing,
        })
    }
}

impl Guard {
    fn read(kept: &str) -> Self {
        let json = Json::read(kept).unwrap_or(Json::Null);
        let chats = json.get("chats").and_then(Json::map).map(|it| it.0.as_slice()).unwrap_or_default();
        Self {
            since: whole(json.get("since")),
            known: json.get("known").and_then(Json::list).unwrap_or_default().iter().map(said).collect(),
            chats: chats.iter().filter_map(|(id, it)| Some((id.clone(), Held::read(it)?))).collect(),
        }
    }
    fn text(&self) -> String {
        let chats = Map(self.chats.iter().map(|(id, it)| (id.clone(), it.json())).collect());
        let known: Vec<_> = self.known.iter().cloned().collect();
        json!({"since": self.since.map_or(Json::Null, Json::Int), "known": known, "chats": chats}).to_string()
    }
}

// A synchronous host keeps the requests it has in flight alongside the record, never in the record.
crate::wire! {
    pub struct GuardPending {
        pub chat: String,
        pub at: i64,
        /// None while fetching the history, the try number while sending.
        pub asking: Option<u32>,
    }
}

impl HumanCheck {
    pub(crate) fn restore(&mut self, network: &str, pending: Vec<GuardPending>) {
        for it in pending {
            if let Some(held) = self.held(network, &it.chat) {
                held.doing = match it.asking {
                    Some(tries) => Doing::Asking(question(network, &it.chat, tries), tries, it.at),
                    None => Doing::Fetching(it.at),
                };
            }
        }
    }

    pub(crate) fn pending(&self, network: &str) -> Vec<GuardPending> {
        self.chats(network)
            .filter_map(|(id, held)| {
                let (at, asking) = match held.doing {
                    Doing::Nothing => return None,
                    Doing::Fetching(at) => (at, None),
                    Doing::Asking(_, tries, at) => (at, Some(tries)),
                };
                Some(GuardPending { chat: id.clone(), at, asking })
            })
            .collect()
    }
}
