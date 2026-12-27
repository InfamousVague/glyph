//! What has been read, on every device of the account. A mark is the time of the newest message read, and only ever moves
//! forward; so marks can come in any order and any number of times, and every device ends at the same.
use super::outside::{NetSent, Way, envelope, number, to_own};
use super::{READ, resend_after, watch};
use crate::chats::chat_read_up_to;
use crate::json;
use crate::json::{Json, Map};
use crate::packets::envelope::Envelope;
use crate::running::{Core, friend_notice_gone, space_read, spaces_read_marks};
use crate::time::DAY;
use std::collections::{HashMap, HashSet};

pub const MARKS: &str = "mine-read";
const OUT: &str = "read_out";
/// The most marks in one envelope, and how long they are gathered: all that is marked read at once goes together.
const MOST: usize = 400;
const GATHERED: i64 = 400;
/// How often marks go again while no device answers, until one does.
const TRIES: i64 = 5;
/// How far ahead of this device's clock a mark may be. It is the time a friend's device wrote on their message, whose
/// clock may be hours out.
const AHEAD: i64 = 2 * DAY;
/// For how many conversations it is remembered what the other devices said.
const HEARD: usize = 10_000;

/// Up to when each conversation has been read, by the friend's address, or `s:` and a space's seed.
#[derive(Default, Clone)]
struct Read {
    // The release sends keys in the order they were first noted. Updating
    // one moves the timestamp forward without changing its envelope.
    rows: Vec<(String, i64)>,
    positions: HashMap<String, usize>,
}

impl Read {
    fn put(&mut self, key: &str, at: i64) -> bool {
        if let Some(&i) = self.positions.get(key) {
            let had = &mut self.rows[i].1;
            let moved = at > *had;
            *had = at.max(*had);
            moved
        } else {
            self.positions.insert(key.into(), self.rows.len());
            self.rows.push((key.into(), at));
            true
        }
    }
}

fn written(rows: &[(String, i64)]) -> Json {
    Map(rows.iter().map(|(key, at)| (key.clone(), Json::Int(*at))).collect()).into()
}

/// One press of Mark all read can span several envelopes. Keep the whole
/// update until its last answer, even if newer marks arrive in the meantime.
struct Update {
    rows: Vec<(String, i64)>,
    fresh: HashSet<String>,
    from: usize,
    current: String,
    acked: bool,
}

#[derive(Default)]
pub struct Marks {
    /// Those the other devices are still to be told.
    waiting: Read,
    /// Which of them were read here. They are kept for the devices that are away or on another relay too.
    fresh: HashSet<String>,
    sending: Vec<Update>,
    told: Vec<Told>,
    tries: i64,
    /// How far the other devices said each conversation has been read.
    heard: HashMap<String, i64>,
}

/// Marks that went, and that no device has said it has.
struct Told {
    id: String,
    marks: Vec<(String, i64)>,
    fresh: bool,
    /// When a route took them.
    at: i64,
}

impl Marks {
    pub fn heard(&self, address: &str) -> i64 {
        self.heard.get(address).copied().unwrap_or(0)
    }
    pub fn due(&self) -> Option<i64> {
        self.told.iter().map(|it| it.at + resend_after(self.tries + 1)).min()
    }
    fn put_back(&mut self, told: Told) {
        for (key, at) in told.marks {
            self.waiting.put(&key, at);
            if told.fresh {
                self.fresh.insert(key);
            }
        }
    }
}

/// The person has read a conversation or a space here. Where that is before friends are begun it waits for them.
pub fn read_here(core: &mut Core, key: &str, at: i64) {
    note(core, key, at, false);
}

/// What was read and not told before the app was closed. Which of it was read here is not kept, and is said so twice at
/// worst.
pub fn load(core: &mut Core) {
    if let Some(Json::Map(kept)) = Json::read(core.kept(OUT)) {
        for (key, at) in kept.0.into_iter().take(MOST) {
            if let Some(at) = number(Some(&at)) {
                note(core, &key, at, false);
            }
        }
    }
    if !core.friends.marks.waiting.rows.is_empty() {
        keep(core);
        core.later(READ, GATHERED, send);
    }
}

fn keep(core: &mut Core) {
    let marks = &core.friends.marks;
    let mut all = marks.waiting.clone();
    for (key, at) in marks.sending.iter().flat_map(|it| &it.rows).chain(marks.told.iter().flat_map(|it| &it.marks)) {
        all.put(key, *at);
    }
    core.keep(OUT, if all.rows.is_empty() { String::new() } else { written(&all.rows).to_string() });
}

/// One has been read up to `at`, here or, where that is `passed_on`, on another device: the rest are told in a moment.
fn note(core: &mut Core, key: &str, at: i64, passed_on: bool) {
    if at <= 0 || !(key.starts_with('@') || key.starts_with("s:")) {
        return;
    }
    let marks = &mut core.friends.marks;
    if !marks.waiting.put(key, at) {
        return;
    }
    if !passed_on {
        marks.fresh.insert(key.into());
    }
    if core.friends.open {
        keep(core);
        core.later(READ, GATHERED, send);
    }
}

/// Tells the other devices what was gathered.
pub fn send(core: &mut Core) {
    core.not_later(READ);
    let marks = &mut core.friends.marks;
    if marks.waiting.rows.is_empty() {
        return;
    }
    let rows = std::mem::take(&mut marks.waiting).rows;
    let fresh = std::mem::take(&mut marks.fresh);
    next(core, Update { rows, fresh, from: 0, current: String::new(), acked: false });
}

fn next(core: &mut Core, mut update: Update) {
    let to = (update.from + MOST).min(update.rows.len());
    let said = envelope(core, MARKS, json!({"r": written(&update.rows[update.from..to])}));
    // All parts have the same destination, including a part consisting of
    // forwarded marks only when another part includes a local read.
    let way = if update.fresh.is_empty() { Way::HERE } else { Way::KEPT };
    let id = said.id.clone();
    update.current.clone_from(&id);
    update.acked = false;
    core.friends.marks.sending.push(update);
    to_own(core, said, false, way, move |core, sent| went(core, &id, &sent));
}

fn went(core: &mut Core, id: &str, sent: &NetSent) {
    let marks = &mut core.friends.marks;
    let Some(index) = marks.sending.iter().position(|it| it.current == id) else { return };
    let mut update = marks.sending.remove(index);
    if !sent.sent && !update.acked {
        // As in the released queue, a refusal stops the pass and puts back
        // every mark. A newer timestamp always wins.
        for (key, at) in update.rows {
            marks.waiting.put(&key, at);
        }
        marks.fresh.extend(update.fresh);
    } else {
        let to = (update.from + MOST).min(update.rows.len());
        if update.acked || sent.is_safe() {
            marks.tries = 0;
        } else if marks.tries < TRIES {
            let rows = update.rows[update.from..to].to_vec();
            marks.told.push(Told { id: id.into(), marks: rows, fresh: !update.fresh.is_empty(), at: core.now });
        }
        update.from = to;
        if to < update.rows.len() {
            next(core, update);
        }
    }
    keep(core);
    watch(core);
}

/// A device has those that went under that name.
pub fn came(core: &mut Core, id: &str) {
    let marks = &mut core.friends.marks;
    if let Some(update) = marks.sending.iter_mut().find(|it| it.current == id) {
        update.acked = true;
    }
    if let Some(at) = marks.told.iter().position(|it| it.id == id) {
        marks.told.remove(at);
        marks.tries = 0;
        keep(core);
    }
}

/// Says again what a route took and nobody answered for long enough, or `all` of it.
pub fn send_again(core: &mut Core, all: bool) {
    let now = core.now;
    let marks = &mut core.friends.marks;
    let wait = resend_after(marks.tries + 1);
    let due: Vec<_> = marks.told.extract_if(.., |it| all || now - it.at >= wait).collect();
    if !due.is_empty() {
        marks.tries += 1;
        due.into_iter().for_each(|told| marks.put_back(told));
        send(core);
    }
}

/// Marks from another device of the account. One that moves this device's is passed on.
pub fn take(core: &mut Core, envelope: &Envelope) {
    let Some(said) = envelope.body.get("r").and_then(Json::map) else { return };
    let last = core.now + AHEAD;
    let said: Vec<_> = said.0.iter().take(MOST).filter_map(|(key, at)| Some((key, number(Some(at)).filter(|at| (1..=last).contains(at))?))).collect();
    let heard = &mut core.friends.marks.heard;
    for (key, at) in &said {
        if key.starts_with('@') && (heard.len() < HEARD || heard.contains_key(*key)) {
            let had = heard.entry((*key).clone()).or_default();
            *had = (*had).max(*at);
        }
    }
    for (key, at) in said {
        if let Some(seed) = key.strip_prefix("s:") {
            if core.space_list.ready {
                if crate::spaces::list::read_up_to(core, seed, at) && core.friends.open {
                    note(core, key, at, true);
                }
                continue;
            }
            let key = key.clone();
            space_read(core, seed, at, move |core, moved| {
                if moved == Some(true) && core.friends.open {
                    note(core, &key, at, true);
                }
            });
        } else if chat_read_up_to(core, key, at) {
            note(core, key, at, true);
            if let Some((thread, false)) = core.chats.stands_unread(key) {
                friend_notice_gone(core, thread);
            }
        }
    }
}

/// Gives a device that is catching up every mark there is here, the newest first, however long ago it was read.
pub fn send_all(core: &mut Core, way: Way) {
    let send = move |core: &mut Core, spaces: Option<Vec<super::outside::SpaceRead>>| {
        if !core.friends.open {
            return;
        }
        let spaces = spaces.unwrap_or_default().into_iter().filter(|it| it.at > 0).map(|it| (format!("s:{}", it.seed), it.at));
        let mut all: Vec<_> = core.chats.read_marks().map(|(address, at)| (address.to_owned(), at)).chain(spaces).collect();
        all.sort_unstable_by_key(|(_, at)| std::cmp::Reverse(*at));
        all.truncate(MOST);
        if !all.is_empty() {
            let said = envelope(core, MARKS, json!({"r": written(&all)}));
            to_own(core, said, false, way, |_, _| {});
        }
    };
    if core.space_list.ready {
        let rows = core.space_list.marks().iter().map(|m| super::outside::SpaceRead { seed: m.seed.clone(), at: m.at }).collect();
        send(core, Some(rows));
    } else {
        spaces_read_marks(core, send);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::own::OwnHow;
    use crate::running::{QUESTIONS, tests::Device};
    use crate::wire::{In, Out, Put, Take};

    #[test]
    fn read_all_delivers_one_group_at_a_time_and_retries_the_whole_update() {
        // Recorded with 0.16.6 noteRead, _sendRead and _sendMarks. One local read
        // followed by 400 forwarded ones yields two kept sends, in that order.
        for refuse in [0, 1, 2] {
            let mut device = Device::new([]);
            device.turn(|core| {
                note(core, "@z", 5, false);
                for i in 0..400 {
                    note(core, &format!("s:{i}"), 5, true);
                }
                send(core);
            });
            let mut groups = Vec::new();
            while !device.asked.is_empty() {
                let request = device.asked.remove(0);
                assert_eq!(QUESTIONS[request.question as usize].name, "net_send_own");
                let mut input = In::new(&request.given);
                let letter = Envelope::read(<&[u8]>::take(&mut input).unwrap()).unwrap();
                let _hub = bool::take(&mut input).unwrap();
                let room = <Option<OwnHow> as Take>::take(&mut input).unwrap();
                let keys = &letter.body.get("r").unwrap().map().unwrap().0;
                groups.push((room, keys.len(), keys.first().unwrap().0.clone(), keys.last().unwrap().0.clone()));
                let mut response = Out::default();
                let accepted = groups.len() != refuse;
                NetSent { sent: accepted, held: accepted, ..NetSent::lost() }.put(&mut response);
                device.answer(request.ticket, Some(&response.0));
            }
            let mut expected = vec![(Some(OwnHow::Kept), 400, "@z".to_owned(), "s:398".to_owned())];
            if refuse != 1 {
                expected.push((Some(OwnHow::Kept), 1, "s:399".to_owned(), "s:399".to_owned()));
            }
            assert_eq!(groups, expected);
            let waiting = Json::read(device.kept(OUT)).and_then(|it| it.map().map(|map| map.0.len())).unwrap_or_default();
            assert_eq!(waiting, if refuse == 0 { 0 } else { 401 });
        }
    }
}
