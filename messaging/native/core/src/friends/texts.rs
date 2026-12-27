//! What friends write to one another: sent again until the other app says that it has it, and kept once however often it
//! comes. Where no route is up that costs nothing it is not sent this way at all.
//!
//! What is on its way is kept with the app's choices, where versions before this one look for it. What was written to a
//! friend by username is kept with the rows of its conversation too, in the same moment; and so is what a friend by number
//! wrote, until the phone has it.
use super::outside::{NetSent, again, envelope, one, says, says_some, to_friend, tune};
use super::standing::{self, is_placeholder};
use super::{STORE, at_time, copies, resend_after, waits_to_be_written, watch};
use crate::chats::{ChatState, NOTES, chat_in, chat_out, chat_state, chat_take_back};
use crate::json;
use crate::json::Json;
use crate::packets::envelope::Envelope;
use crate::running::{Core, friend_notice, friend_wake, friends_did, phone_text_drop, phone_text_in, phone_text_out, phone_text_state};
use crate::time::{DAY, HOUR, MINUTE};
use std::collections::{HashMap, HashSet, VecDeque};

pub const OUT: &str = "friends_out";
pub const IN: &str = "friends_in";
/// How long something is sent again for before it has failed, and how long the phone is asked to keep something for.
const GIVE_UP: i64 = 3 * DAY;
/// How often someone whose app is closed is sent a wake.
const WAKE_AGAIN: i64 = 10 * MINUTE;
/// How many names of what was kept here are remembered.
const SEEN: usize = 1000;
/// The most that waits for the phone to keep it.
const COMING: usize = 500;
const FAILED: usize = 100;

#[derive(Default)]
pub struct Texts {
    waiting: Vec<Waiting>,
    /// Those of friends by username, whose rows are in the conversations, while these are not open.
    shut: Vec<Waiting>,
    /// Those that are to go again, one after another, and the one that is on its way.
    queue: VecDeque<String>,
    going: Option<String>,
    /// What was given up. The relay may still have it, and say much later that it came.
    failed: Vec<Waiting>,
    coming: Vec<Coming>,
    /// The names of what is kept here and of what this device sent, the newest last.
    seen: VecDeque<String>,
    seen_set: HashSet<String>,
    woke: HashMap<String, i64>,
}

/// Something that went to a friend, until they have it.
struct Waiting {
    id: String,
    address: String,
    /// The install it is sealed for; not known of one that an old version kept.
    to: Option<String>,
    words: String,
    tune: Option<String>,
    /// Its row, in the conversation or with the phone's messages.
    row: i64,
    first: i64,
    next: i64,
    tries: i64,
    /// No route has taken it yet.
    new: bool,
    /// Being sent for the first time, for the act of this ticket.
    ticket: Option<u32>,
}

/// Something a friend by number wrote that the phone has not kept yet.
struct Coming {
    id: String,
    address: String,
    words: String,
    at: i64,
    tune: Option<String>,
    first: i64,
    tries: u32,
    /// When the phone is asked again; none while it is being asked.
    next: Option<i64>,
}

impl Waiting {
    fn read(it: &Json) -> Option<Self> {
        let it = it.map()?;
        let text = |key| Some(says(it, key)?.into_owned());
        let number = |key| super::outside::number(it.get(key));
        Some(Self {
            id: text("i")?,
            address: text("a")?,
            to: text("d"),
            words: text("w")?,
            tune: tune(it),
            row: number("r")?,
            first: number("f")?,
            next: number("n")?,
            tries: number("t").unwrap_or(1),
            new: it.get("u").is_some(),
            ticket: None,
        })
    }
    fn write(&self) -> Json {
        json!({"i": self.id.as_str(), "a": self.address.as_str()})
            .and("d", self.to.as_deref())
            .and("w", Some(self.words.as_str()))
            .and("cs", self.tune.as_deref())
            .and("r", Some(self.row))
            .and("f", Some(self.first))
            .and("n", Some(self.next))
            .and("t", Some(self.tries))
            .and("u", one(self.new))
    }
    fn envelope(&self) -> Envelope {
        let body = json!({"t": self.words.as_str()}).and("cs", self.tune.as_deref());
        again(&self.id, "text", body, self.first)
    }
    fn is_username(&self) -> bool {
        self.address.starts_with('@')
    }
}

impl Coming {
    fn read(it: &Json) -> Option<Self> {
        let it = it.map()?;
        let text = |key| Some(says(it, key)?.into_owned());
        let number = |key| super::outside::number(it.get(key));
        let next = Some(0);
        let (first, at) = (number("first")?, number("at")?);
        Some(Self { id: text("came")?, address: text("a")?, words: text("w")?, at, tune: tune(it), first, tries: 0, next })
    }
    fn write(&self) -> Json {
        json!({"came": self.id.as_str(), "a": self.address.as_str(), "w": self.words.as_str(), "at": self.at, "first": self.first})
            .and("cs", self.tune.as_deref())
    }
}

impl Texts {
    fn one(&mut self, id: &str) -> Option<&mut Waiting> {
        self.waiting.iter_mut().find(|it| it.id == id)
    }
    pub fn due(&self) -> Option<i64> {
        self.waiting.iter().filter(|it| it.ticket.is_none()).map(|it| it.next).min()
    }
    pub fn has_seen(&self, id: &str) -> bool {
        self.seen_set.contains(id) || self.coming.iter().any(|it| it.id == id)
    }
}

pub fn load(core: &mut Core) {
    let names: Vec<String> = core.kept(IN).split(',').filter(|id| !id.is_empty()).map(Into::into).collect();
    names.into_iter().for_each(|id| remember(&mut core.friends.texts, id));
    let waiting = Json::read(core.kept(OUT)).iter().filter_map(Json::list).flatten().filter_map(Waiting::read).collect();
    core.friends.texts.waiting = waiting;
    shut(core);
}

/// Puts what waits for a friend by username aside.
fn shut(core: &mut Core) {
    let texts = &mut core.friends.texts;
    texts.shut.extend(texts.waiting.extract_if(.., |it| it.is_username()));
}

/// The conversations are open, and have what was put aside and what they kept in the moment of their rows.
pub fn opened(core: &mut Core) {
    let texts = &mut core.friends.texts;
    let mut waiting = std::mem::take(&mut texts.waiting);
    waiting.append(&mut texts.shut);
    for it in core.chats.on_the_way().iter().filter_map(|it| Json::read(it)) {
        if let Some(one) = Waiting::read(&it) {
            // The app was ended after the conversations were kept and before the rest was.
            if waiting.iter().all(|it| it.id != one.id) {
                waiting.push(one);
            }
        } else if let Some(one) = Coming::read(&it)
            && core.friends.texts.coming.iter().all(|it| it.id != one.id)
        {
            core.friends.texts.coming.push(one);
        }
    }
    // Another version may have kept them since, by other numbers than their rows have here.
    let mut news = false;
    for one in waiting.iter_mut().filter(|it| it.is_username()) {
        let row = core.chats.row_named(&one.address, &one.id, one.row);
        news |= std::mem::replace(&mut one.row, row) != row;
    }
    let over =
        |core: &mut Core, it: &Waiting| it.is_username() && matches!(core.chats.state_of(it.row), Some(ChatState::Delivered | ChatState::Failed));
    let (gone, waiting): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|it| over(core, it));
    core.friends.texts.waiting = waiting;
    if news || !gone.is_empty() {
        keep(core);
        gone.iter().for_each(|it| core.chats.set_on_the_way(&it.id, None));
    }
    store(core);
}

/// They are open no more, and what went to a friend by username goes again once they are.
pub fn closed(core: &mut Core) {
    end(core);
    core.friends.texts.failed.clear();
    shut(core);
}

/// Whoever waits for what became of something is told no more than that it is kept, and goes again.
pub fn end(core: &mut Core) {
    let going: Vec<_> = core.friends.texts.waiting.iter_mut().filter_map(|it| it.ticket.take()).collect();
    going.into_iter().for_each(|ticket| friends_did(core, ticket, true, None));
}

/// Keeps what waits where versions before this one look for it. One to a number is kept nowhere else, and so at once.
pub fn keep(core: &mut Core) {
    let texts = &core.friends.texts;
    let all = || texts.waiting.iter().chain(&texts.shut);
    let len = if all().all(Waiting::is_username) { all().count() } else { 0 };
    if !waits_to_be_written(core, OUT, len, keep) {
        let texts = &core.friends.texts;
        let all: Vec<_> = texts.waiting.iter().chain(&texts.shut).map(Waiting::write).collect();
        core.keep(OUT, Json::from(all).to_string());
    }
}

/// Takes one from what waits, wherever that is kept.
fn take_out(core: &mut Core, id: &str) -> Option<Waiting> {
    let texts = &mut core.friends.texts;
    let at = texts.waiting.iter().position(|it| it.id == id)?;
    let one = texts.waiting.remove(at);
    core.chats.set_on_the_way(id, None);
    keep(core);
    Some(one)
}

fn remember(texts: &mut Texts, id: String) {
    if texts.seen_set.insert(id.clone()) {
        texts.seen.push_back(id);
        if texts.seen.len() > SEEN
            && let Some(old) = texts.seen.pop_front()
        {
            texts.seen_set.remove(&old);
        }
    }
}

/// The message of that name is kept here, or is this device's own.
pub fn see(core: &mut Core, id: &str) {
    remember(&mut core.friends.texts, id.into());
    keep_seen(core);
}

pub fn keep_seen(core: &mut Core) {
    if !waits_to_be_written(core, IN, core.friends.texts.seen.len(), keep_seen) {
        let all = core.friends.texts.seen.make_contiguous().join(",");
        core.keep(IN, all);
    }
}

/// What became of a message of the person's.
fn set_state(core: &mut Core, one: &Waiting, state: ChatState) {
    if one.is_username() { chat_state(core, one.row, state) } else { phone_text_state(core, one.row, state) }
}

pub fn send(core: &mut Core, ticket: u32, address: &str, words: &str, tune: Option<&str>) {
    let can = !is_placeholder(address) && (core.friends.open || !address.starts_with('@'));
    let to = Some(address).filter(|_| can).and_then(|it| core.friends.to_reach(it));
    let Some(to) = to else { return friends_did(core, ticket, false, None) };
    // The row, the envelope and the copies for the account's other devices all have this one name and time.
    let id = envelope(core, "text", json!({})).id;
    let mut one = Waiting {
        id: id.clone(),
        address: address.into(),
        to: Some(to),
        words: words.into(),
        tune: tune.filter(|_| super::friend_sends_tune(address)).map(Into::into),
        row: 0,
        first: core.now,
        next: core.now + resend_after(1),
        tries: 1,
        new: true,
        ticket: Some(ticket),
    };
    if !one.is_username() {
        return on_the_phone(core, ticket, one, false);
    }
    one.row = chat_out(core, address, words, Some(one.first), Some(&id), None);
    core.chats.set_on_the_way(&id, Some(&one.write().to_string()));
    set_off(core, one);
}

/// Has the phone keep what goes to a friend by number. It is asked `again` where nothing was heard of it, by the same name:
/// it may have slept meanwhile, and what it kept would stand there as if it were on its way.
fn on_the_phone(core: &mut Core, ticket: u32, one: Waiting, again: bool) {
    let (address, words, id) = (one.address.clone(), one.words.clone(), one.id.clone());
    phone_text_out(core, &address, &words, one.first, &id, move |core, row| match row {
        _ if !core.friends.begun => friends_did(core, ticket, false, None),
        Some(row) => set_off(core, Waiting { row, next: core.now + resend_after(1), ..one }),
        None if !again => on_the_phone(core, ticket, one, true),
        None => friends_did(core, ticket, false, None),
    });
}

fn set_off(core: &mut Core, one: Waiting) {
    let id = one.id.clone();
    core.friends.texts.waiting.push(one);
    keep(core);
    go(core, &id);
}

fn go(core: &mut Core, id: &str) {
    let Some(one) = core.friends.texts.one(id) else { return };
    let (to, envelope, id) = (one.to.clone().unwrap_or_default(), one.envelope(), id.to_owned());
    to_friend(core, &to, envelope, false, move |core, sent| went(core, &id, sent));
}

/// It is known what became of one, or nobody can say: it may be with the friend, and goes again as if it were not.
fn went(core: &mut Core, id: &str, sent: Option<NetSent>) {
    if core.friends.texts.going.as_deref() == Some(id) {
        core.friends.texts.going = None;
        go_on(core);
    }
    let now = core.now;
    let Some(one) = core.friends.texts.one(id) else { return };
    let Some(sent) = sent else {
        if let Some(ticket) = one.ticket.take() {
            friends_did(core, ticket, true, None);
        }
        return watch(core);
    };
    if !sent.sent {
        // Refused as the person sent it, it is theirs to send again. Later on it only waits.
        if let Some(ticket) = one.ticket {
            let one = take_out(core, id).expect("one that waits");
            if one.is_username() {
                chat_take_back(core, one.row)
            } else {
                phone_text_drop(core, one.row)
            }
            friends_did(core, ticket, false, sent.refusal());
        }
        return;
    }
    if one.ticket.is_some() {
        // The first retry waits from acceptance. The envelope keeps its original time.
        one.next = now + resend_after(1);
    } else if sent.waits {
        // At this app's relay, which goes on trying theirs. Every other copy would only wait beside it.
        one.next = now + HOUR;
        keep(core);
    }
    first_time(core, id, sent.held);
    if sent.acked {
        came(core, id);
    }
    watch(core);
}

/// A route has taken one, for the first time maybe: it has been sent, the account's other devices are given a copy, and
/// the person's act is done.
fn first_time(core: &mut Core, id: &str, held: bool) {
    let Some(at) = core.friends.texts.waiting.iter().position(|it| it.id == id && it.new) else { return };
    // Out of the list while the rest of the core is told.
    let mut one = core.friends.texts.waiting.remove(at);
    let ticket = one.ticket.take();
    one.new = false;
    set_state(core, &one, ChatState::Sent);
    see(core, id);
    copies::add(core, &one.address, id, &one.words, one.first, copies::Of { out: true, ..Default::default() });
    if let Some(to) = one.to.as_deref().filter(|_| held) {
        wake(core, to);
    }
    core.friends.texts.waiting.insert(at, one);
    keep(core);
    if let Some(ticket) = ticket {
        friends_did(core, ticket, true, None);
    }
}

/// Whether the text of that name went to the install `who`, and waits or has failed.
pub fn is_for(core: &Core, who: &str, id: &str) -> bool {
    let friends = &*core.friends;
    let mut all = friends.texts.waiting.iter().chain(&friends.texts.failed).filter(|it| it.id == id);
    all.any(|it| it.to.as_deref() == Some(who) || friends.people.names(&it.address, who))
}

/// The friend's app has it.
pub fn came(core: &mut Core, id: &str) {
    first_time(core, id, false);
    let failed = &mut core.friends.texts.failed;
    let late = failed.iter().position(|it| it.id == id).map(|at| failed.remove(at));
    if let Some(one) = take_out(core, id).or(late) {
        set_state(core, &one, ChatState::Delivered);
    }
}

/// Sends again what is due, or `all` that waits, under the name it first had; and only ever to the install it was sealed for
/// first, while a record for that address still names it.
pub fn resend(core: &mut Core, all: bool) {
    if !core.friends.routes.up {
        return;
    }
    let (now, friends) = (core.now, &mut *core.friends);
    let mut over = Vec::new();
    let mut again = false;
    for one in friends.texts.waiting.iter_mut().filter(|it| it.ticket.is_none()) {
        if now - one.first > GIVE_UP {
            over.push(one.id.clone());
            continue;
        }
        let on_its_way = friends.texts.going.as_ref() == Some(&one.id) || friends.texts.queue.contains(&one.id);
        if on_its_way || !(all || one.next <= now) {
            continue;
        }
        let to = one.to.clone().or_else(|| friends.people.id_of(&one.address));
        if let Some(to) = to.filter(|to| friends.people.names(&one.address, to)) {
            one.to = Some(to);
            one.tries += 1;
            one.next = now + resend_after(one.tries);
            friends.texts.queue.push_back(one.id.clone());
            again = true;
        }
    }
    over.iter().for_each(|id| fail(core, id));
    if again {
        keep(core);
        go_on(core);
    }
}

/// Sends the next of those that are to go again.
fn go_on(core: &mut Core) {
    let texts = &mut core.friends.texts;
    while texts.going.is_none()
        && let Some(id) = texts.queue.pop_front()
    {
        if texts.waiting.iter().any(|it| it.id == id) {
            texts.going = Some(id.clone());
            return go(core, &id);
        }
    }
}

fn fail(core: &mut Core, id: &str) {
    if let Some(one) = take_out(core, id) {
        set_state(core, &one, ChatState::Failed);
        if let Some(ticket) = one.ticket {
            friends_did(core, ticket, true, None);
        }
        let failed = &mut core.friends.texts.failed;
        failed.truncate(FAILED - 1);
        failed.insert(0, one);
    }
}

/// What waits for an install that the record for its address no longer names can be read by nobody there.
pub fn fail_for_others(core: &mut Core) {
    let friends = &*core.friends;
    let lost = |it: &&Waiting| it.to.as_ref().is_some_and(|to| friends.people.is_another(&it.address, to));
    let all: Vec<_> = friends.texts.waiting.iter().filter(lost).map(|it| it.id.clone()).collect();
    all.iter().for_each(|id| fail(core, id));
}

pub fn held_for(core: &mut Core, to: &str, id: &str) -> Option<Vec<u8>> {
    let friends = &mut *core.friends;
    let one = friends.texts.one(id)?;
    let known = one.to.clone().or_else(|| friends.people.id_of(&one.address));
    (known.as_deref() == Some(to) && friends.people.names(&one.address, to)).then(|| one.envelope().write())
}

/// Something the person wrote to themself: kept, and given to the account's other devices.
pub fn note(core: &mut Core, words: &str) {
    let (id, at) = (envelope(core, "text", json!({})).id, core.now);
    chat_out(core, NOTES, words, Some(at), Some(&id), Some(ChatState::Delivered));
    see(core, &id);
    copies::add(core, NOTES, &id, words, at, copies::Of { out: true, ..Default::default() });
}

/// A friend wrote something, or it has come once more.
pub fn heard(core: &mut Core, address: &str, envelope: &Envelope) {
    let Some(words) = says_some(&envelope.body, "t") else { return };
    if core.friends.texts.has_seen(&envelope.id) {
        return;
    }
    standing::wrote(core, address);
    let tune = tune(&envelope.body);
    if !address.starts_with('@') {
        return came_by_number(core, address, &words, envelope, tune);
    }
    let kept = chat_in(core, address, &words, envelope.at, true, Some(&envelope.id));
    see(core, &envelope.id);
    if kept.tell {
        friend_notice(core, kept.thread, &words, tune.as_deref());
    }
    copies::add(core, address, &envelope.id, &words, kept.at, copies::Of { news: true, tune, ..Default::default() });
}

fn came_by_number(core: &mut Core, address: &str, words: &str, envelope: &Envelope, tune: Option<String>) {
    if core.friends.texts.coming.len() >= COMING {
        return;
    }
    let one = Coming {
        id: envelope.id.clone(),
        address: address.into(),
        words: words.into(),
        at: envelope.at,
        tune,
        first: core.now,
        tries: 0,
        next: Some(core.now),
    };
    // Their app has been told that it came and will not send it again.
    core.chats.set_on_the_way(&one.id, Some(&one.write().to_string()));
    core.friends.texts.coming.push(one);
    store(core);
}

/// Has the phone keep what has come, again after a while where it could not: its disk may be full.
fn store(core: &mut Core) {
    let now = core.now;
    let due = |it: &&mut Coming| it.next.is_some_and(|at| at <= now);
    let asked: Vec<_> = core.friends.texts.coming.iter_mut().filter(due).map(|it| (it.next = None, it.id.clone()).1).collect();
    for id in asked {
        let one = core.friends.texts.coming.iter().find(|it| it.id == id).expect("one that has come");
        let (address, words, at, tune) = (one.address.clone(), one.words.clone(), one.at, one.tune.clone());
        phone_text_in(core, &address, &words, at, &id.clone(), tune.as_deref(), move |core, kept| stored(core, &id, kept == Some(true)));
    }
    store_later(core);
}

fn stored(core: &mut Core, id: &str, kept: bool) {
    let now = core.now;
    let coming = &mut core.friends.texts.coming;
    let Some(at) = coming.iter().position(|it| it.id == id) else { return };
    if kept || now - coming[at].first > GIVE_UP {
        coming.remove(at);
        core.chats.set_on_the_way(id, None);
        if kept {
            see(core, id);
        }
    } else {
        coming[at].tries += 1;
        coming[at].next = Some(now + (super::SECOND << (coming[at].tries - 1).min(9)).min(5 * MINUTE));
    }
    store_later(core);
}

fn store_later(core: &mut Core) {
    let next = core.friends.texts.coming.iter().filter_map(|it| it.next).min();
    at_time(core, STORE, next, store);
}

/// One text with nothing in it, to a phone whose app is closed while the relay keeps something for it. It costs on this
/// phone's plan, and only ever goes to the number its own record gives that install: a group's admin could have listed
/// anyone's.
pub fn wake(core: &mut Core, id: &str) {
    let (now, friends) = (core.now, &mut *core.friends);
    let Some(address) = friends.people.address_of(id).filter(|it| !it.starts_with('@')) else { return };
    if friends.texts.woke.get(id).is_none_or(|at| now - at >= WAKE_AGAIN) {
        friends.texts.woke.insert(id.into(), now);
        let address = address.to_owned();
        friend_wake(core, id, &address);
    }
}
