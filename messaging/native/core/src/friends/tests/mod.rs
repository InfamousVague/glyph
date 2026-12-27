use super::outside::*;
use super::*;
use crate::chats::{ChatState, PastRow, chat_in, chat_keep_history, chat_read, chat_rows, chat_with, chats_friends, chats_notes};
use crate::json::{Json, Map};
use crate::net::own::OwnHow;
use crate::running::tests::Device;
use crate::running::{Asked, QUESTIONS, signed_in};
use crate::time::{DAY, HOUR, MINUTE};
use crate::wire::{In, Out, Put, Take};
use std::collections::BTreeMap;
use std::path::PathBuf;

mod friendship;
mod groups;
pub mod hostile;
mod level;
mod messages;
mod opening;
mod replayed;

#[test]
fn the_phone_and_its_paired_computer_recognise_the_same_devices_as_before() {
    let cases = Json::read(include_str!("../../../vectors/friends_devices_v1.json")).unwrap();
    for row in cases.list().unwrap() {
        let [mine, paired, keyed, device, hub, linked, reply, here, asked, want] = row.list().unwrap() else { panic!() };
        let (device, hub) = (device.str().unwrap(), hub.str().unwrap());
        assert_eq!(own_device_present(mine.str().is_some(), keyed.bool().unwrap()), here.bool().unwrap());
        let account = own_device_account(device, hub, mine.str(), paired.str());
        assert_eq!(Json::from(account.iter().cloned().collect::<Vec<_>>()), *asked);
        let name = account.and(reply.str()).filter(|it| *it != "error");
        let linked = if linked.bool().unwrap() { vec![hub] } else { vec![] };
        assert_eq!(own_device_vouched(device, hub, name, linked).as_deref(), want.str());
    }
}

/// A day like any other, by a clock that is right.
const T0: i64 = 1_800_000_000_000;

/// Devices that speak to one another: over relays, which keep what is for one that is away, and over the rooms the devices
/// of an account share. Each runs a core of its own and has a clock of its own.
struct World {
    now: i64,
    all: Vec<Node>,
    letters: Vec<Letter>,
    /// How long a letter is on its way; none where it is lost.
    way: fn(&Letter) -> Option<i64>,
    /// What the routes say of everything, where they take nothing; and whether a relay goes on trying for who is away.
    refuses: Option<&'static str>,
    waits: bool,
}

struct Node {
    device: Device,
    /// Where it keeps the conversations; in memory where it has no database.
    file: Option<PathBuf>,
    /// The name of the account's key, what the relay calls this device, and its number on the account's list.
    id: &'static str,
    hub: String,
    number: &'static str,
    phone: bool,
    on: bool,
    up: bool,
    relay: &'static str,
    /// How far its clock is ahead.
    ahead: i64,
    people: Vec<FriendRecord>,
    listed: Vec<String>,
    blocked: Vec<String>,
    /// What the phone keeps for friends by number, and the groups: each `who: words`.
    rows: Vec<(String, ChatState)>,
    /// How often the phone can't keep something.
    full: usize,
    /// The rows of what the person wrote by its name, and how often the phone sleeps as it keeps some, so that it isn't heard.
    named: BTreeMap<String, i64>,
    sleeps: usize,
    groups: BTreeMap<String, GroupRecord>,
    /// Those no route takes anything for just now.
    unreached: Vec<&'static str>,
    lines: Vec<String>,
    did: BTreeMap<u32, (bool, Option<String>)>,
    /// What it was told to show or play.
    told: Vec<String>,
    /// Every envelope it gave to the routes, with how: `to friend`, `kept`, `here`, `room` or `live`.
    said: Vec<(String, Envelope)>,
    /// For each device it is asked to vouch for.
    vouched: Vec<(String, String, String)>,
    spaces: BTreeMap<String, i64>,
    probes: usize,
    /// The questions it can't answer just now, and what came that it could not take yet.
    cannot: Vec<&'static str>,
    early: Vec<Letter>,
}

#[derive(Clone)]
struct Letter {
    at: i64,
    from: usize,
    to: usize,
    via: &'static str,
    /// Whether it says that one came, and not something itself.
    ack: Option<String>,
    bytes: Vec<u8>,
    /// It waits for its device to be there.
    kept: bool,
}

impl Letter {
    fn envelope(&self) -> Envelope {
        Envelope::read(&self.bytes).unwrap()
    }
    fn is(&self, kind: &str) -> bool {
        self.ack.is_none() && self.envelope().kind == kind
    }
}

fn record(address: &str, stands: Stands) -> FriendRecord {
    FriendRecord { address: address.into(), on: true, stands, id: Some(id_of(address)), others: Vec::new() }
}

/// The accounts of these tests, by what a friend knows them as.
fn id_of(address: &str) -> String {
    match standing::digits(address).trim_start_matches('@') {
        "maya" | "5550001111" => "maya",
        "sam" | "5550002222" => "sam",
        "ann" | "5550003333" => "ann",
        "dan" | "5550004444" => "dan",
        // The phones of the recorded group.
        other if other.starts_with("1555000") => return format!("{other:0>32}"),
        other => return format!("id-{other}"),
    }
    .into()
}
/// What someone is called, by the name of their key.
fn name_of(id: &str) -> String {
    if id.starts_with("0000") { format!("+{}", id.trim_start_matches('0')) } else { id.into() }
}

/// What the network does with something that came. False where it waits, as friends can't take it yet.
fn friends_heard(core: &mut Core, from: &str, mine: bool, device: Option<&str>, via: Option<&str>, bytes: &[u8]) -> bool {
    let Some(envelope) = Envelope::read(bytes) else { return true };
    let ready = can_hear(core, from, &envelope.kind);
    if ready {
        hear(core, from, mine, device, via.unwrap_or_default(), envelope);
    }
    ready
}

impl World {
    fn new() -> Self {
        Self { now: T0, all: Vec::new(), letters: Vec::new(), way: |_| Some(20), refuses: None, waits: false }
    }

    /// A device of the account `id`, on. It knows `people`, all friends.
    fn add(&mut self, id: &'static str, number: &'static str, people: &[&str]) -> usize {
        self.add_with(id, number, people.iter().map(|it| record(it, Stands::Yes)).collect(), [])
    }
    fn add_with<'a>(
        &mut self,
        id: &'static str,
        number: &'static str,
        people: Vec<FriendRecord>,
        kept: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> usize {
        let node = Node {
            device: Device::new(kept),
            file: None,
            id,
            hub: format!("hub-{id}-{number}"),
            number,
            phone: false,
            on: false,
            up: true,
            relay: "wss://one.test",
            ahead: 0,
            people,
            listed: Vec::new(),
            blocked: Vec::new(),
            rows: Vec::new(),
            full: 0,
            named: BTreeMap::new(),
            sleeps: 0,
            groups: BTreeMap::new(),
            unreached: Vec::new(),
            lines: Vec::new(),
            did: BTreeMap::new(),
            told: Vec::new(),
            said: Vec::new(),
            vouched: Vec::new(),
            spaces: BTreeMap::new(),
            probes: 0,
            cannot: Vec::new(),
            early: Vec::new(),
        };
        self.all.push(node);
        let list = |it: &Self| it.all.iter().map(|it| (it.id, it.number.to_owned(), it.hub.clone())).collect::<Vec<_>>();
        let list = list(self);
        for node in &mut self.all {
            node.vouched = list.iter().filter(|it| it.0 == node.id).map(|it| (it.1.clone(), it.2.clone(), format!("{}'s {}", it.0, it.1))).collect();
        }
        self.all.len() - 1
    }
    /// Has a device keep its conversations in a database.
    fn on_disk(&mut self, node: usize, name: &str) {
        let file = std::env::temp_dir().join(format!("uplink-core-{}-friends-{name}.db", std::process::id()));
        std::fs::remove_file(&file).ok();
        std::fs::remove_file(file.with_extension("old")).ok();
        self.all[node].file = Some(file);
    }
    /// Three devices of two friends: Maya's phone and computer, and Sam's.
    fn of_three() -> (Self, usize, usize, usize) {
        let mut world = Self::new();
        let all = [("maya", "phone", "@sam"), ("maya", "mac", "@sam"), ("sam", "phone", "@maya")]
            .map(|(id, number, friend)| world.add(id, number, &[friend]));
        all.iter().for_each(|it| world.open(*it));
        (world, all[0], all[1], all[2])
    }

    fn turn<T>(&mut self, node: usize, what: impl FnOnce(&mut Core) -> T) -> T {
        let it = &mut self.all[node];
        it.device.now = self.now + it.ahead;
        let said = it.device.turn(what);
        self.serve(node);
        self.hear_again(node);
        said
    }
    /// What waited comes now, where friends can take it.
    fn hear_again(&mut self, node: usize) {
        let now = self.now;
        let ready = |it: &mut Letter| can_hear(&self.all[node].device.core, self.all[it.from].id, &it.envelope().kind);
        let mut early = self.all[node].early.clone();
        self.letters.extend(early.extract_if(.., ready).map(|it| Letter { at: now, ..it }));
        self.all[node].early = early;
    }

    /// Opens the app on a device, with what it kept.
    fn open(&mut self, node: usize) {
        let it = &mut self.all[node];
        it.device.now = self.now + it.ahead;
        it.on = true;
        it.device.open_again();
        if let Some(file) = it.file.clone() {
            let old = file.with_extension("old");
            let begun = it.device.turn(|core| crate::chats::chats_begin(core, file.to_str(), old.to_str(), 0, None, None, false));
            assert!(begun.unwrap().read);
        }
        let (id, phone, friends) =
            (it.id, it.phone, it.people.iter().filter_map(|it| it.address.strip_prefix('@')).map(str::to_owned).collect::<Vec<_>>());
        self.turn(node, |core| {
            signed_in(core, id);
            let friends: Vec<_> = friends.iter().map(String::as_str).collect();
            chats_friends(core, friends.clone(), friends);
            chats_notes(core, true);
        });
        let routes = self.routes(node);
        self.turn(node, |core| friends_begin(core, phone, routes));
        if phone {
            self.turn(node, super::groups::groups_begin);
        }
        self.arrive(node);
    }
    fn close(&mut self, node: usize) {
        self.all[node].on = false;
        self.all[node].early.clear();
        self.all[node].device.asked.clear();
    }
    fn routes(&self, node: usize) -> Routes {
        let it = &self.all[node];
        Routes { up: it.up, relay: it.relay.into(), device: Some(it.number.into()) }
    }
    fn go(&mut self, node: usize, up: bool) {
        self.all[node].up = up;
        self.routes_changed(node);
    }
    fn routes_changed(&mut self, node: usize) {
        let routes = self.routes(node);
        self.turn(node, |core| friends_routes(core, routes));
        self.arrive(node);
    }
    /// What was kept for a device is handed over to it.
    fn arrive(&mut self, node: usize) {
        if self.is_there(node) {
            let now = self.now;
            self.letters.iter_mut().filter(|it| it.to == node && it.kept).for_each(|it| (it.kept, it.at) = (false, now + 10));
        }
    }
    fn is_there(&self, node: usize) -> bool {
        self.all[node].on && self.all[node].up
    }

    fn wait(&mut self, ms: i64) {
        let until = self.now + ms;
        let mut steps = 0;
        loop {
            let wakes = self.all.iter().enumerate().filter(|(_, it)| it.on).filter_map(|(node, it)| Some((it.device.wake? - it.ahead, node, None)));
            let letters = self.letters.iter().enumerate().filter(|(_, it)| !it.kept).map(|(n, it)| (it.at, it.to, Some(n)));
            let Some((at, node, letter)) = wakes.chain(letters).min().filter(|it| it.0 <= until) else { break };
            self.now = self.now.max(at);
            match letter {
                Some(n) => {
                    let letter = self.letters.remove(n);
                    self.deliver(letter);
                }
                None => self.turn(node, crate::running::_wake),
            }
            steps += 1;
            assert!(steps < 2_000_000, "they go on without end");
        }
        self.now = until;
    }

    fn deliver(&mut self, letter: Letter) {
        let Letter { from, to, via, .. } = letter;
        if !self.is_there(to) {
            // Written into a connection that had died, unless something keeps it.
            return;
        }
        if let Some(id) = letter.ack {
            let (who, mine) = (self.all[from].id, self.all[from].id == self.all[to].id);
            return self.turn(to, |core| acked(core, who, mine, &id));
        }
        let envelope = letter.envelope();
        let (id, hub, mine) = (self.all[from].id, self.all[from].hub.clone(), self.all[from].id == self.all[to].id);
        if !self.turn(to, |core| friends_heard(core, id, mine, mine.then_some(&hub), Some(via), &letter.bytes)) {
            self.all[to].early.push(letter);
        }
        if envelope.ack {
            self.post(Letter { at: 0, from: to, to: from, via, ack: Some(envelope.id), bytes: Vec::new(), kept: false });
        }
    }
    fn post(&mut self, mut letter: Letter) {
        if let Some(ms) = (self.way)(&letter) {
            letter.at = self.now + ms;
            self.letters.push(letter);
        }
    }

    /// Answers what a device asks, until it asks no more.
    fn serve(&mut self, node: usize) {
        while !self.all[node].device.asked.is_empty() {
            let asked = self.all[node].device.asked.remove(0);
            let mut out = Out::default();
            let went = self.answer(node, &asked, &mut out);
            if asked.ticket != 0 {
                let it = &mut self.all[node];
                it.device.now = self.now + it.ahead;
                it.device.answer(asked.ticket, went.then_some(&out.0));
            }
        }
    }

    fn answer(&mut self, node: usize, asked: &Asked, out: &mut Out) -> bool {
        let from = &mut In::new(&asked.given);
        macro_rules! given {
            ($($name:ident: $t:ty),*) => { $( let $name = <$t as Take>::take(from).unwrap(); )* assert!(from.finished()); };
        }
        let name = QUESTIONS[asked.question as usize].name;
        match name {
            "net_send" => {
                given!(to: String, bytes: &[u8], metered: bool);
                let _ = metered;
                self.send(node, &to, bytes).put(out);
            }
            "net_send_now" => {
                given!(to: String, bytes: &[u8]);
                self.send(node, &to, bytes);
            }
            "net_send_own" => {
                given!(bytes: &[u8], hub: bool, room: Option<OwnHow>, relay: bool);
                let _ = hub;
                self.send_own(node, bytes, room, relay).put(out);
            }
            _ => return self.all[node].answer(name, from, out),
        }
        true
    }

    fn log(&mut self, node: usize, how: &str, bytes: &[u8]) {
        self.all[node].said.push((how.into(), Envelope::read(bytes).unwrap()));
    }

    fn send(&mut self, from: usize, to: &str, bytes: &[u8]) -> NetSent {
        self.log(from, to, bytes);
        let mut sent = NetSent { known: true, sent: false, held: false, acked: false, waits: false, why: vec!["hub: not up".into()] };
        if !self.is_there(from) {
            return sent;
        }
        if let Some(why) = self.refuses {
            sent.why = vec![why.into()];
            return sent;
        }
        if self.all[from].unreached.contains(&to) {
            sent.why = vec!["lan: not on this network now".into()];
            return sent;
        }
        let all: Vec<_> = (0..self.all.len()).filter(|&it| self.all[it].id == to).collect();
        sent.known = !all.is_empty();
        let there: Vec<_> = all.iter().copied().filter(|&it| self.is_there(it)).collect();
        sent.sent = !all.is_empty();
        sent.held = sent.sent && there.is_empty();
        sent.waits = sent.held && self.waits;
        for to in if there.is_empty() { all } else { there.clone() } {
            let letter = Letter { at: 0, from, to, via: "hub", ack: None, bytes: bytes.into(), kept: there.is_empty() };
            if letter.kept { self.letters.push(letter) } else { self.post(letter) }
        }
        sent
    }

    fn send_own(&mut self, from: usize, bytes: &[u8], room: Option<OwnHow>, relay: bool) -> NetSent {
        let how = match (room, relay) {
            (Some(OwnHow::Kept), true) => "kept",
            (Some(OwnHow::Kept), false) => "room",
            (Some(OwnHow::Live), _) => "live",
            (None, _) => "here",
        };
        self.log(from, how, bytes);
        let mut sent = NetSent { known: true, sent: false, held: false, acked: false, waits: false, why: Vec::new() };
        if !self.is_there(from) {
            return sent;
        }
        let others: Vec<_> = (0..self.all.len()).filter(|&it| it != from && self.all[it].id == self.all[from].id).collect();
        let near = |world: &Self, to: usize| world.is_there(to) && world.all[to].relay == world.all[from].relay;
        let any_near = others.iter().any(|&to| near(self, to));
        for to in others {
            let letter = |via, kept| Letter { at: 0, from, to, via, ack: None, bytes: bytes.into(), kept };
            if relay && near(self, to) {
                self.post(letter("hub", false));
            } else if room == Some(OwnHow::Kept) {
                let there = self.is_there(to);
                if there { self.post(letter("own", false)) } else { self.letters.push(letter("own", true)) }
            } else if room == Some(OwnHow::Live) && self.is_there(to) {
                self.post(letter("own-live", false));
            } else if relay && !any_near {
                self.letters.push(letter("hub", true));
            }
        }
        sent.sent = true;
        sent.held = room == Some(OwnHow::Kept) || (relay && !any_near);
        sent
    }

    // --- what a person does and sees

    fn write(&mut self, node: usize, address: &str, words: &str) -> u32 {
        let ticket = self.all[node].did.len() as u32 + 1;
        self.turn(node, |core| friend_send(core, ticket, address, words, Some("01234")));
        ticket
    }
    /// A conversation as it is shown, the oldest first: `<` for what came and `>` for what went, with what became of it.
    fn shown(&mut self, node: usize, address: &str) -> Vec<String> {
        let rows = self.turn(node, |core| {
            let thread = chat_with(core, address);
            chat_rows(core, thread, 0)
        });
        let line = |row: &crate::chats::ChatRow| if row.out { format!("> {} {:?}", row.body, row.state) } else { format!("< {}", row.body) };
        rows.iter().rev().map(line).collect()
    }
    /// Its messages without what became of them.
    fn words(&mut self, node: usize, address: &str) -> Vec<(String, i64, bool)> {
        let rows = self.turn(node, |core| {
            let thread = chat_with(core, address);
            chat_rows(core, thread, 0)
        });
        rows.into_iter().rev().map(|row| (row.body, row.at, row.out)).collect()
    }
    fn unread(&mut self, node: usize, address: &str) -> bool {
        self.all[node].device.core.chats.stands_unread(address).is_some_and(|it| it.1)
    }
    fn read(&mut self, node: usize, address: &str) {
        self.turn(node, |core| {
            let thread = chat_with(core, address);
            chat_read(core, thread);
        });
    }
    fn core(&mut self, node: usize) -> &mut Core {
        &mut self.all[node].device.core
    }
    fn kept(&self, node: usize, name: &str) -> &str {
        self.all[node].device.kept(name)
    }
    fn said(&self, node: usize, kind: &str) -> Vec<(&str, &Envelope)> {
        self.all[node].said.iter().filter(|(_, it)| it.kind == kind).map(|(how, it)| (how.as_str(), it)).collect()
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        if let Some(file) = &self.file {
            crate::chats::chats_end(&mut self.device.core);
            std::fs::remove_file(file).ok();
            std::fs::remove_file(file.with_extension("old")).ok();
        }
    }
}

impl Node {
    /// Keeps what the person wrote, once by its name.
    fn keep(&mut self, id: String, line: String, out: &mut Out) -> bool {
        let rows = &mut self.rows;
        let row = *self.named.entry(id).or_insert_with(|| {
            rows.push((line, ChatState::Sending));
            rows.len() as i64 - 1
        });
        row.put(out);
        let heard = self.sleeps == 0;
        self.sleeps = self.sleeps.saturating_sub(1);
        heard
    }

    fn answer(&mut self, name: &str, from: &mut In<'_>, out: &mut Out) -> bool {
        macro_rules! given {
            ($($name:ident: $t:ty),*) => { $( let $name = <$t as Take>::take(from).unwrap(); )* assert!(from.finished()); };
        }
        match name {
            _ if self.cannot.contains(&name) => return false,
            "friend_records" => {
                FriendRecords { all: self.people.clone(), listed: self.listed.clone(), blocked: self.blocked.clone() }.put(out);
            }
            "friend_set" => {
                given!(address: String, stands: Stands);
                match self.people.iter_mut().find(|it| standing::digits(&it.address) == standing::digits(&address)) {
                    Some(one) => one.stands = stands,
                    None => self.people.push(FriendRecord { on: false, id: None, ..record(&address, stands) }),
                }
            }
            "friend_offer_keys" => {
                given!(address: String);
                self.told.push(format!("key to {address}"));
                true.put(out);
            }
            "relay_answers" => {
                self.probes += 1;
                (self.probes > 1).put(out);
            }
            "friend_wake" => {
                given!(id: String, address: String);
                self.told.push(format!("wake {id} at {address}"));
            }
            "device_vouch" => {
                given!(device: String, hub: String);
                self.vouched.iter().find(|it| it.0 == device && it.1 == hub).map(|it| it.2.clone()).put(out);
            }
            "devices_listed" => Some(self.vouched.iter().map(|it| it.0.clone()).collect::<Vec<_>>()).put(out),
            "history_sent" => {
                given!(name: String);
                self.told.push(format!("history to {name}"));
            }
            "spaces_read_marks" => self.spaces.iter().map(|(seed, at)| SpaceRead { seed: seed.clone(), at: *at }).collect::<Vec<_>>().put(out),
            "space_read" => {
                given!(seed: String, at: i64);
                let had = self.spaces.entry(seed).or_default();
                (at > *had).put(out);
                *had = at.max(*had);
            }
            "phone_text_out" => {
                given!(address: String, words: String, at: i64, id: String);
                let _ = at;
                return self.keep(id, format!("> {address}: {words}"), out);
            }
            "phone_text_state" | "group_text_state" => {
                given!(row: i64, state: ChatState);
                self.rows[row as usize].1 = state;
            }
            "phone_text_drop" => {
                given!(row: i64);
                self.rows[row as usize].0 = "taken back".into();
            }
            "phone_text_in" => {
                given!(address: String, words: String, at: i64, id: String, tune: Option<String>);
                let _ = (at, id, tune);
                if self.full > 0 {
                    self.full -= 1;
                    return false;
                }
                self.rows.push((format!("< {address}: {words}"), ChatState::Received));
                true.put(out);
            }
            "friend_notice" => {
                given!(thread: i64, words: String, tune: Option<String>);
                let _ = thread;
                self.told.push(format!("notice {words} {}", tune.unwrap_or_default()));
            }
            "friend_notice_gone" => self.told.push("notice gone".into()),
            "friend_sound" => self.told.push("sound".into()),
            "friend_typing" => {
                given!(address: String, id: String, on: bool, here: Option<bool>, at: i64);
                let _ = (id, at);
                self.told.push(format!("{address} types {on} {here:?}"));
            }
            "group_typing" => {
                given!(group: String, id: String, on: bool, at: i64);
                let _ = (group, at);
                self.told.push(format!("{id} types {on} in a group"));
            }
            "friends_did" => {
                given!(ticket: u32, went: bool, said: Option<String>);
                assert!(self.did.insert(ticket, (went, said)).is_none(), "an act is done once");
            }
            "groups_kept" => self.groups.values().cloned().collect::<Vec<_>>().put(out),
            "group_draft" => {
                given!(id: String, name: String, addresses: Vec<String>);
                let me = GroupMember { address: String::new(), admin: true, me: true, ..member(self.id, "") };
                let members = [me].into_iter().chain(addresses.iter().map(|it| member(&id_of(it), it))).collect();
                GroupRecord { id, name, v: 1, gone: false, members }.put(out);
            }
            "group_member" => {
                given!(address: String);
                member(&id_of(&address), &address).put(out);
            }
            "group_save" => {
                given!(group: GroupRecord);
                let mut group = group;
                group.members.iter_mut().for_each(|it| it.name = name_of(&it.id));
                group.put(out);
                self.groups.insert(group.id.clone(), group);
            }
            "group_text_out" => {
                given!(group: String, words: String, id: String);
                let _ = group;
                if !self.named.contains_key(&id) {
                    self.lines.push(format!("me: {words}"));
                }
                return self.keep(id, words, out);
            }
            "group_text_in" => {
                given!(group: String, who: String, words: String, at: i64);
                let _ = (group, at);
                self.lines.push(format!("{}: {words}", name_of(&who)));
            }
            "group_note" => {
                given!(group: String, words: String);
                let _ = group;
                self.lines.push(format!("* {words}"));
            }
            "send_mine" => return false,
            other => panic!("{other} is not answered here"),
        }
        true
    }
}

fn member(id: &str, address: &str) -> GroupMember {
    GroupMember { id: id.into(), key: format!("key-of-{}", name_of(id)), address: address.into(), name: String::new(), admin: false, me: false }
}

/// Puts `rows` into the conversation with `address`, each `(words, when, whether ours)`, as if they had come one by one.
fn hold(core: &mut Core, address: &str, rows: &[(&str, i64, bool)]) {
    for (n, (words, at, out)) in rows.iter().enumerate() {
        let id = format!("{address}-{n}-{at}");
        if *out {
            crate::chats::chat_out(core, address, words, Some(*at), Some(&id), Some(ChatState::Sent));
        } else {
            chat_in(core, address, words, *at, false, Some(&id));
        }
    }
}
