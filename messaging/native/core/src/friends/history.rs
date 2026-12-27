//! What a device that has just been signed in on asks the account's others for, until one answers: the conversations they
//! hold. The account's backup has the friends and never what was said, and copies have only what is said from then on.
use super::outside::{Way, envelope, is_one, number, says, says_some, to_own};
use super::{Came, SECOND, since};
use crate::chats::{HANDED, PastRow, chat_keep_history};
use crate::crypto::random;
use crate::json;
use crate::json::{Json, Map};
use crate::packets::envelope::Envelope;
use crate::running::{Core, devices_listed};
use crate::text::base64::for_link;
use crate::time::HOUR;
use std::collections::HashMap;

/// The asking, `{n, d}`: its name and the asking device's number on the account's list. The answer in parts, `{n, a, r, ra}`:
/// a conversation, its rows and how far it has been read; then its end, `{n, e, c, d}`: 1 or, where it was cut, 2, how many
/// parts went and the answering device. And that the asker had that end, `{n, d}`.
pub const ASK: &str = "mine-ask";
pub const PAST: &str = "mine-past";
pub const GOT: &str = "mine-got";
/// The most parts one asking takes in.
const PARTS: u32 = 120;

#[derive(Default)]
pub struct History {
    /// This run's asking, and whether a route took it.
    asking: Option<Envelope>,
    asked: bool,
    parts: u32,
    rows: HashMap<String, usize>,
}

/// A name for an asking.
pub fn new_name() -> String {
    for_link(&random::<12>())
}

/// The name of this device's asking, made once: an answer the relay kept while the app was closed is still taken.
pub fn my_name(core: &mut Core) -> String {
    if core.kept("history_n").is_empty() {
        core.keep("history_n", new_name());
    }
    core.kept("history_n").into()
}

pub fn is_done(core: &Core) -> bool {
    core.kept("history_done") == "on"
}

/// How long after the last of that many askings the next is due.
fn backoff(tries: i64) -> i64 {
    ((30 * SECOND) << tries.clamp(0, 11)).min(12 * HOUR)
}

/// Asks where no answer has ended yet and it is due, once a run.
pub fn ask(core: &mut Core) {
    let Some(device) = core.friends.asks_as() else { return };
    let kept = |name| core.kept(name).parse().unwrap_or(0);
    let (tries, last): (i64, i64) = (kept("history_tries"), kept("history_last"));
    let now = core.now;
    if core.friends.history.asking.is_some() || is_done(core) || (last > 0 && now - last < backoff(tries - 1)) {
        return;
    }
    let body = json!({"n": my_name(core), "d": device});
    let asking = envelope(core, ASK, body);
    core.friends.history.asking = Some(asking.clone());
    to_own(core, asking.clone(), true, Way::KEPT, move |core, sent| {
        let history = &mut core.friends.history;
        // Another account may have been signed in to since.
        if history.asking.as_ref() != Some(&asking) {
            return;
        }
        if !sent.sent {
            // Asked again as the routes change.
            history.asking = None;
            return;
        }
        history.asked = true;
        core.keep("history_tries", (tries.max(0) + 1).to_string());
        core.keep("history_last", now.to_string());
    });
}

/// Another device is here. This run's asking goes to it by the account's room, where it may be on another relay than the
/// one that keeps the asking.
pub fn ask_again(core: &mut Core) {
    let history = &core.friends.history;
    if let Some(asking) = history.asking.clone().filter(|_| history.asked && !is_done(core)) {
        to_own(core, asking, true, Way::ROOM, |_, _| {});
    }
}

/// A part of an answer, to this asking or to one of what was missed ([`since`]); or this one's end.
pub fn take(core: &mut Core, came: &Came) {
    let body = &came.envelope.body;
    let Some(name) = says(body, "n") else { return };
    if since::take_part(core, &name, body) {
        return;
    }
    if *name != my_name(core) {
        return;
    }
    match number(body.get("e")) {
        Some(end @ (1 | 2)) => ended(core, end, body),
        _ => {
            let history = &mut core.friends.history;
            history.parts += 1;
            if history.parts > PARTS {
                return;
            }
            let Some((address, rows)) = part(body, |address| HANDED - history.rows.get(address).copied().unwrap_or(0)) else { return };
            *history.rows.entry(address.clone()).or_default() += rows.len();
            chat_keep_history(core, &address, rows, read_at(body));
        }
    }
}

fn ended(core: &mut Core, end: i64, body: &Map) {
    let me = core.friends.routes.device.clone();
    if let Some(me) = &me {
        let body = json!({"n": my_name(core), "d": me.as_str()});
        let got = envelope(core, GOT, body);
        to_own(core, got, true, Way::KEPT, |_, _| {});
    }
    if end == 2 {
        // Said anew: the person may have put it away since another device said so.
        core.keep("history_partial", String::new());
        core.keep("history_partial", "on".into());
    }
    let carried = number(body.get("c")).map_or(core.friends.history.parts > 0, |count| count > 0);
    if carried {
        return core.keep("history_done", "on".into());
    }
    // Nothing was in it, which ends the asking only once every other device on the account's list has said so.
    let Some(who) = says_some(body, "d").filter(|it| super::is_name(it) && !it.contains(',')) else { return };
    let mut empty: Vec<_> = core.kept("history_empty").split(',').filter(|it| !it.is_empty()).map(str::to_owned).collect();
    if !empty.iter().any(|it| *it == who) && empty.len() < 64 {
        empty.push(who.into());
    }
    core.keep("history_empty", empty.join(","));
    devices_listed(core, move |core, listed| {
        let others = listed.flatten().zip(me).map(|(listed, me)| listed.into_iter().filter(|it| *it != me).collect::<Vec<_>>());
        if core.friends.begun && others.is_some_and(|others| others.iter().all(|it| empty.contains(it))) {
            core.keep("history_done", "on".into());
        }
    });
}

/// A conversation and its rows as a part has them, no more than there is `room` for.
pub fn part(body: &Map, room: impl FnOnce(&str) -> usize) -> Option<(String, Vec<PastRow>)> {
    let address = says(body, "a").filter(|it| it.starts_with('@'))?.into_owned();
    let row = |it: &Json| {
        let it = it.list().filter(|it| it.len() > 2)?;
        let words = it[0].text().filter(|it| !it.is_empty())?.into_owned();
        let mid = it.get(3).and_then(Json::str).filter(|it| super::is_name(it)).unwrap_or_default().into();
        Some(PastRow { body: words, at: number(it.get(1))?, out: is_one(it.get(2)), mid, kept: 0 })
    };
    let rows: Vec<_> = body.get("r")?.list()?.iter().take(room(&address)).filter_map(row).collect();
    (!rows.is_empty()).then_some((address, rows))
}

/// How far the answering device has read a conversation; none from a version that does not say.
pub fn read_at(body: &Map) -> Option<i64> {
    number(body.get("ra")).filter(|at| *at >= 0)
}
