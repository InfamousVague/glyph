//! What needs the phone, browser, or app. One subscriber, opened before profile_begin.
use super::outside::ProfileReply;
use crate::running::Core;
use crate::time::MINUTE;
use crate::wire;
use std::collections::BTreeMap;

wire! {
    /// Each nonzero ticket needs one answer. For done, number is the original request.
    pub struct ProfileTask {
        pub ticket: u32,
        pub kind: String,
        pub number: u32,
        pub value: String,
        pub other: Option<String>,
    }
}

type Then<T> = Box<dyn FnOnce(&mut Core, Option<T>) + Send>;
enum Answer {
    Yes(Then<bool>),
    Phone(Then<String>),
    Rpc(Then<ProfileReply>),
}

const TIMER: &str = "profile: tasks";

#[derive(Default)]
pub struct Tasks {
    pub out: Vec<ProfileTask>,
    serial: u32,
    waiting: BTreeMap<u32, (i64, Answer)>,
}

pub fn ending(core: &mut Core) -> Tasks {
    core.not_later(TIMER);
    let mut tasks = std::mem::take(&mut core.own_profile.tasks);
    tasks.waiting.clear();
    tasks.out.retain(|it| it.kind == "done");
    tasks
}

fn timer(core: &mut Core) {
    match core.own_profile.tasks.waiting.values().map(|(at, _)| *at).min() {
        Some(at) => core.later(TIMER, at.saturating_sub(core.now).max(0), expire),
        None => core.not_later(TIMER),
    }
}

fn expire(core: &mut Core) {
    let due: Vec<_> = core.own_profile.tasks.waiting.iter().filter_map(|(&n, (at, _))| (*at <= core.now).then_some(n)).collect();
    for n in due {
        answer(core, n, None, None, None);
    }
}

pub fn answer(core: &mut Core, ticket: u32, yes: Option<bool>, said: Option<String>, reply: Option<ProfileReply>) {
    let Some((_, action)) = core.own_profile.tasks.waiting.remove(&ticket) else { return };
    match action {
        Answer::Yes(then) => then(core, yes),
        Answer::Phone(then) => then(core, said),
        Answer::Rpc(then) => then(core, reply),
    }
    timer(core)
}

fn send(core: &mut Core, kind: &str, number: u32, value: &str, other: Option<&str>, then: Option<Answer>) {
    let tasks = &mut core.own_profile.tasks;
    let mut ticket = 0;
    if let Some(then) = then {
        tasks.serial = tasks.serial.wrapping_add(1).max(1);
        ticket = tasks.serial;
        tasks.waiting.insert(ticket, (core.now + 2 * MINUTE, then));
    }
    tasks.out.push(ProfileTask { ticket, kind: kind.into(), number, value: value.into(), other: other.map(str::to_owned) });
    if ticket != 0 {
        timer(core)
    }
}

pub fn notify(core: &mut Core, kind: &str, value: &str) {
    send(core, kind, 0, value, None, None)
}
pub fn profile_done(core: &mut Core, number: u32, error: Option<&str>, said: &str) {
    send(core, "done", number, said, error, None)
}
pub fn changed(core: &mut Core, part: &str) {
    send(core, "changed", 0, part, None, None)
}
pub fn profile_connect(core: &mut Core) {
    send(core, "connect", 0, "", None, None)
}
pub fn profile_number(core: &mut Core, number: &str) {
    send(core, "number", 0, number, None, None)
}
pub fn profile_pull(core: &mut Core, kind: &str, then: impl FnOnce(&mut Core, Option<bool>) + Send + 'static) {
    send(core, kind, 0, "", None, Some(Answer::Yes(Box::new(then))))
}
pub fn profile_shared(core: &mut Core, then: impl FnOnce(&mut Core, Option<bool>) + Send + 'static) {
    send(core, "shared", 0, "", None, Some(Answer::Yes(Box::new(then))))
}
pub fn profile_phone(core: &mut Core, what: &str, then: impl FnOnce(&mut Core, Option<String>) + Send + 'static) {
    send(core, "phone", 0, what, None, Some(Answer::Phone(Box::new(then))))
}
pub fn profile_sign(core: &mut Core, words: &[u8], then: impl FnOnce(&mut Core, Option<String>) + Send + 'static) {
    send(core, "sign", 0, &crate::text::base64::encode(words), None, Some(Answer::Phone(Box::new(then))))
}
pub fn profile_open(core: &mut Core, number: u32, url: &str, then: impl FnOnce(&mut Core, Option<bool>) + Send + 'static) {
    send(core, "open", number, url, None, Some(Answer::Yes(Box::new(then))))
}
pub fn profile_rpc(core: &mut Core, server: &str, body: &str, then: impl FnOnce(&mut Core, Option<ProfileReply>) + Send + 'static) {
    send(core, "rpc", 0, server, Some(body), Some(Answer::Rpc(Box::new(then))))
}
