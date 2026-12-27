//! The rail's own order: the circles and the networks' workspaces as the person put them, some of them in folders, and
//! the same on every device of the account.
//!
//! Each thing on the rail has a key: `c:` and a circle's seed, `w:` and a workspace's key. The order is kept as a list
//! of those keys and of folders, and goes whole to the account's other devices with when the person last changed it. The
//! newer wins. Which folders are open is each device's own.
//!
//! What is on the rail is the face's to say (`present`). A key kept for something not there now, a workspace whose
//! network is signed out for the moment, keeps its place for when it comes back. Anything new goes to the end.
use crate::json::{Json, Map};
use crate::net::own::{self, By, OwnHow};
use crate::packets::envelope::Envelope;
use crate::people::outside::OWN_HELLO;
use crate::running::{Core, Engine};
use crate::text::is_gap;
use crate::{calls, wire};
use serde::Serialize;
use serde_json::{Value, json};
use std::cmp::Ordering;
use std::collections::HashSet;

wire! {
    /// A folder on the rail.
    pub struct RailFolder {
        pub id: String,
        /// Empty where the person gave it none: the names of what is in it stand for it.
        pub name: String,
        /// One of the circles' colours, or empty.
        pub hue: String,
        pub open: bool,
        /// The keys in it, in order, of what is there now and what is not.
        pub items: Vec<String>,
    }
    /// One place on the rail as it is drawn: a folder with the things of it that are there now, or a thing alone.
    pub struct RailSlot {
        pub folder: Option<RailFolder>,
        pub items: Vec<String>,
    }
}

calls! {
    now {
        /// The rail as it is drawn, of the things in `present`: each where it was put, the new ones at the end. A folder
        /// with fewer than two of its things there is drawn as those things alone.
        pub fn rail_arrange(order: &str, present: Vec<&str>) -> Vec<RailSlot> {
            let here: HashSet<_> = present.iter().copied().collect();
            let mut seen = HashSet::new();
            let mut slots = Vec::new();
            let alone = |key: String| RailSlot { folder: None, items: vec![key] };
            for entry in entries(order) {
                let mut shown = |key: &String| here.contains(key.as_str()) && seen.insert(key.clone());
                match entry {
                    Entry::Thing(key) => slots.extend(shown(&key).then(|| alone(key))),
                    Entry::Folder(folder) => {
                        let items: Vec<_> = folder.items.iter().filter(|key| shown(key)).cloned().collect();
                        if items.len() < 2 {
                            slots.extend(items.into_iter().map(alone));
                        } else {
                            slots.push(RailSlot { folder: Some(folder), items });
                        }
                    }
                }
            }
            slots.extend(present.into_iter().map(String::from).filter(|key| seen.insert(key.clone())).map(alone));
            slots
        }
        /// The folders of an order.
        pub fn rail_folders(order: &str) -> Vec<RailFolder> {
            entries(order).into_iter().filter_map(|entry| if let Entry::Folder(folder) = entry { Some(folder) } else { None }).collect()
        }
    }
    turn {
        /// The rail begins, in the order it was kept in.
        pub fn rail_begin(core: &mut Core) {
            *core.rail = Order::kept(core);
        }
        /// Puts a thing or a folder before or after another on the rail, or at its end; a thing into a folder, there.
        pub fn rail_place(core: &mut Core, present: Vec<&str>, id: &str, folder: Option<&str>, before: Option<&str>, after: Option<&str>) {
            if core.rail.place(&present, id, folder, before, after) {
                changed(core);
            }
        }
        /// A thing dropped onto another: a new folder of both in the other's place, or into the folder the other is in,
        /// after it. The folder's id, or none where one of the two is not there any more.
        pub fn rail_combine(core: &mut Core, present: Vec<&str>, key: &str, onto: &str) -> Option<String> {
            let folder = core.rail.combine(&present, key, onto, core.now)?;
            changed(core);
            Some(folder)
        }
        /// Moves a thing or a folder up (-1) or down (1) by one among what is drawn beside it.
        pub fn rail_move(core: &mut Core, present: Vec<&str>, id: &str, by: i32) {
            if core.rail.step(&present, id, by) {
                changed(core);
            }
        }
        /// Takes a thing out of its folder, to just after the folder.
        pub fn rail_take_out(core: &mut Core, present: Vec<&str>, key: &str) {
            let folder = core.rail.holding(key).map(|folder| folder.id.clone());
            if folder.is_some() && core.rail.place(&present, key, None, None, folder.as_deref()) {
                changed(core);
            }
        }
        /// Opens or closes a folder, on this device alone.
        pub fn rail_toggle(core: &mut Core, folder: &str) {
            if let Some(folder) = core.rail.folder(folder) {
                folder.open = !folder.open;
                keep(core);
            }
        }
        pub fn rail_rename(core: &mut Core, folder: &str, name: &str) {
            let name = name.trim_matches(is_gap);
            if let Some(folder) = core.rail.folder(folder).filter(|folder| folder.name != name) {
                folder.name = name.into();
                changed(core);
            }
        }
        pub fn rail_recolor(core: &mut Core, folder: &str, hue: &str) {
            if let Some(folder) = core.rail.folder(folder).filter(|folder| folder.hue != hue) {
                folder.hue = hue.into();
                changed(core);
            }
        }
        /// Takes a folder away and leaves its things in its place.
        pub fn rail_dissolve(core: &mut Core, folder: &str) {
            if let Some(items) = core.rail.folder(folder).map(|folder| std::mem::take(&mut folder.items)) {
                let at = core.rail.at(folder).expect("a folder that was just there");
                core.rail.entries.splice(at..=at, items.into_iter().map(Entry::Thing));
                changed(core);
            }
        }
        /// Says the order to the account's other devices, and from now on each change of it: kept for them where it has one
        /// they were not told of, or else to those that are there, which answer where theirs is newer.
        pub fn rail_say(core: &mut Core) {
            core.rail.speaks = true;
            say(core);
        }
        /// The rail as another device of the account has it, and whether that asked for a newer one.
        pub fn rail_heard(core: &mut Core, at: i64, order: &str, ask: bool) {
            let Some(entries) = read(order) else { return };
            whose(core);
            let rail = &core.rail;
            match newer((at, order), (rail.made, &rail.written(false))) {
                Ordering::Greater => {
                    // Theirs, as they said it: nothing of this device's is left to send.
                    core.not_later(SAY);
                    (core.rail.made, core.rail.told) = (at, at);
                    keep_sync(core);
                    if order != core.rail.written(false) {
                        core.rail.take(entries);
                        keep(core);
                    }
                }
                Ordering::Less if ask => tell(core, core.rail.said(false), false, |_, _| {}),
                _ => {}
            }
        }
    }
    watch {
        /// The rail's order.
        pub fn rail(core: &Core) -> String {
            core.rail.written(true)
        }
    }
}

/// What the order is kept under, and what is known of the account's other devices.
const ORDER: &str = "rail_order";
const SYNC: &str = "rail_order_sync";

/// What an order is sent as.
pub const KIND: &str = "rail-mine";

const SAY: &str = "rail";
/// How long after a change it is said, so that a run of moves goes once.
const AFTER: i64 = 2_000;
/// How soon what could not be sent is tried again, and how many times: there may be no network yet as the app starts.
const RETRY: i64 = 5_000;
const TRIES: u32 = 24;

#[derive(Clone)]
enum Entry {
    Thing(String),
    Folder(RailFolder),
}

impl Entry {
    /// Whether this is the thing with that key, or the folder with that id.
    fn is(&self, id: &str) -> bool {
        match self {
            Self::Thing(key) => key == id,
            Self::Folder(folder) => folder.id == id,
        }
    }
}

#[derive(Default)]
pub struct Order {
    /// Whether it is the one that was kept: none is known before.
    begun: bool,
    entries: Vec<Entry>,
    /// Whose it is, when its person last changed it, and the last change of it that the others were told of.
    whose: String,
    made: i64,
    told: i64,
    /// Whether the account's other devices are to hear of it.
    speaks: bool,
    failed: u32,
}

impl Engine for Order {}

/// An order as it was kept or sent; none where it is no list. What is no entry in it is passed over.
fn read(order: &str) -> Option<Vec<Entry>> {
    let text = |from: &Value| from.as_str().map(String::from);
    let entry = |from: &Value| match from {
        Value::String(key) => Some(Entry::Thing(key.clone())),
        Value::Object(folder) => Some(Entry::Folder(RailFolder {
            id: text(folder.get("id")?)?,
            name: folder.get("name").and_then(text).unwrap_or_default(),
            hue: folder.get("hue").and_then(text).unwrap_or_default(),
            open: folder.get("open") == Some(&Value::Bool(true)),
            items: folder.get("items")?.as_array()?.iter().filter_map(text).collect(),
        })),
        _ => None,
    };
    Some(serde_json::from_str::<Vec<Value>>(order).ok()?.iter().filter_map(entry).collect())
}

fn entries(order: &str) -> Vec<Entry> {
    read(order).unwrap_or_default()
}

/// Which of two orders is kept, each with when it was made. Of two made at the same time, or before orders had one, the one
/// with more folders, then the longer, so that all devices keep the same.
pub fn newer((at, order): (i64, &str), (other_at, other): (i64, &str)) -> Ordering {
    let rank = |order: &str| (rail_folders(order).len(), order.encode_utf16().collect::<Vec<_>>());
    at.cmp(&other_at).then_with(|| {
        if order == other {
            return Ordering::Equal;
        }
        let ((folders, text), (other_folders, other_text)) = (rank(order), rank(other));
        folders.cmp(&other_folders).then(text.len().cmp(&other_text.len())).then(text.cmp(&other_text))
    })
}

impl Order {
    pub fn kept(core: &Core) -> Self {
        let mut rail = Self { begun: true, entries: entries(core.kept(ORDER)), ..Self::default() };
        match serde_json::from_str(core.kept(SYNC)) {
            Ok(Value::Object(kept)) => {
                let number = |name: &str| kept.get(name).and_then(Value::as_i64).unwrap_or(0);
                (rail.made, rail.told) = (number("at"), number("told"));
                rail.whose = kept.get("me").and_then(Value::as_str).unwrap_or_default().into();
            }
            _ => rail.made = rail.never(),
        }
        rail
    }

    /// When an order was made that no device was ever told of: before any change since, and after none at all.
    fn never(&self) -> i64 {
        i64::from(!self.entries.is_empty())
    }

    /// The order as JSON, with or without which folders are open.
    fn written(&self, open: bool) -> String {
        #[derive(Serialize)]
        #[serde(untagged)]
        enum Written<'a> {
            Thing(&'a str),
            Folder {
                id: &'a str,
                name: &'a str,
                hue: &'a str,
                #[serde(skip_serializing_if = "Option::is_none")]
                open: Option<bool>,
                items: &'a [String],
            },
        }
        let all: Vec<_> = self
            .entries
            .iter()
            .map(|entry| match entry {
                Entry::Thing(key) => Written::Thing(key),
                Entry::Folder(it) => Written::Folder { id: &it.id, name: &it.name, hue: &it.hue, open: open.then_some(it.open), items: &it.items },
            })
            .collect();
        serde_json::to_string(&all).expect("texts and lists")
    }

    /// The order for the account's record, and when it was made: none while nothing is on it. None before it is known.
    pub fn shared(&self) -> Option<Option<(i64, String)>> {
        self.begun.then(|| (!self.entries.is_empty()).then(|| (self.made, self.written(false))))
    }

    /// The order as the other devices are told it, and whether they are asked for a newer one.
    fn said(&self, ask: bool) -> Map {
        let mut said = Map(vec![("at".into(), self.made.into()), ("order".into(), self.written(false).into())]);
        if ask {
            said.set("ask", 1);
        }
        said
    }

    /// Takes another device's in place of this. A folder that is open here stays open.
    fn take(&mut self, theirs: Vec<Entry>) {
        let open: HashSet<_> = self.folders().filter(|folder| folder.open).map(|folder| folder.id.clone()).collect();
        self.entries = theirs;
        self.folders().for_each(|folder| folder.open = open.contains(&folder.id));
    }

    fn folders(&mut self) -> impl Iterator<Item = &mut RailFolder> {
        self.entries.iter_mut().filter_map(|entry| if let Entry::Folder(folder) = entry { Some(folder) } else { None })
    }

    fn folder(&mut self, id: &str) -> Option<&mut RailFolder> {
        self.folders().find(|folder| folder.id == id)
    }

    /// The folder a thing is in.
    fn holding(&mut self, key: &str) -> Option<&mut RailFolder> {
        self.folders().find(|folder| folder.items.iter().any(|item| item == key))
    }

    fn at(&self, id: &str) -> Option<usize> {
        self.entries.iter().position(|entry| entry.is(id))
    }

    /// Puts what was never put anywhere at the end, as it is drawn, so that a move among those keeps the rest where they were seen.
    fn adopt(&mut self, present: &[&str]) {
        for key in present {
            if self.holding(key).is_none() && !self.entries.iter().any(|entry| matches!(entry, Entry::Thing(it) if it == key)) {
                self.entries.push(Entry::Thing((*key).into()));
            }
        }
    }

    /// Takes a thing or a folder out from wherever it is.
    fn pick(&mut self, id: &str) -> Option<Entry> {
        for at in 0..self.entries.len() {
            if self.entries[at].is(id) {
                return Some(self.entries.remove(at));
            }
            if let Entry::Folder(folder) = &mut self.entries[at]
                && let Some(within) = folder.items.iter().position(|item| item == id)
            {
                return Some(Entry::Thing(folder.items.remove(within)));
            }
        }
        None
    }

    /// A folder with fewer than two things is none: the one left, if any, takes its place.
    fn tidy(&mut self) {
        self.entries = std::mem::take(&mut self.entries)
            .into_iter()
            .flat_map(|entry| match entry {
                Entry::Folder(folder) if folder.items.len() < 2 => folder.items.into_iter().map(Entry::Thing).collect(),
                entry => vec![entry],
            })
            .collect();
    }

    fn place(&mut self, present: &[&str], id: &str, folder: Option<&str>, before: Option<&str>, after: Option<&str>) -> bool {
        if [folder, before, after].contains(&Some(id)) {
            return false;
        }
        self.adopt(present);
        let Some(what) = self.pick(id) else { return false };
        match (folder.and_then(|folder| self.folder(folder)), what) {
            (Some(into), Entry::Thing(key)) => {
                let place = |beside: &str| into.items.iter().position(|item| item == beside);
                let at = if let Some(before) = before { place(before) } else { after.and_then(place).map(|at| at + 1) };
                into.items.insert(at.unwrap_or(into.items.len()), key);
            }
            (_, what) => {
                let at = before.and_then(|it| self.at(it)).or_else(|| Some(self.at(after?)? + 1));
                self.entries.insert(at.unwrap_or(self.entries.len()), what);
            }
        }
        self.tidy();
        true
    }

    fn combine(&mut self, present: &[&str], key: &str, onto: &str, now: i64) -> Option<String> {
        // A drop can end after a workspace was signed out or a circle left.
        if key == onto || !present.contains(&key) || !present.contains(&onto) {
            return None;
        }
        self.adopt(present);
        if let Some(there) = self.holding(onto).map(|folder| folder.id.clone()) {
            self.place(present, key, Some(&there), None, Some(onto));
            return Some(there);
        }
        self.pick(key)?;
        let at = self.at(onto)?;
        let id = (now * 1000..).map(|n| format!("f{}", base36(n))).find(|id| self.at(id).is_none())?;
        let folder = RailFolder { id: id.clone(), name: String::new(), hue: String::new(), open: false, items: vec![onto.into(), key.into()] };
        self.entries[at] = Entry::Folder(folder);
        self.tidy();
        Some(id)
    }

    fn step(&mut self, present: &[&str], id: &str, by: i32) -> bool {
        self.adopt(present);
        // The next one that is drawn, in that direction.
        let next = |drawn: &[bool], from: usize| {
            let mut to = from;
            loop {
                to = to.checked_add_signed(by.signum() as isize)?;
                if *drawn.get(to)? {
                    return Some(to);
                }
            }
        };
        if let Some(folder) = self.holding(id) {
            let drawn: Vec<_> = folder.items.iter().map(|item| present.contains(&item.as_str())).collect();
            let from = folder.items.iter().position(|item| item == id);
            let Some((from, to)) = from.and_then(|from| Some((from, next(&drawn, from)?))) else { return false };
            let item = folder.items.remove(from);
            folder.items.insert(to, item);
        } else {
            let drawn: Vec<_> = self.entries.iter().map(|entry| !matches!(entry, Entry::Thing(key) if !present.contains(&key.as_str()))).collect();
            let Some((from, to)) = self.at(id).and_then(|from| Some((from, next(&drawn, from)?))) else { return false };
            let entry = self.entries.remove(from);
            self.entries.insert(to, entry);
        }
        true
    }
}

pub(crate) fn base36(n: i64) -> String {
    let mut remaining = n.unsigned_abs();
    let mut digits = Vec::new();
    while remaining > 0 || digits.is_empty() {
        digits.push(char::from_digit((remaining % 36) as u32, 36).expect("a digit below 36"));
        remaining /= 36;
    }
    if n < 0 {
        digits.push('-');
    }
    digits.iter().rev().collect()
}

fn keep(core: &mut Core) {
    core.keep(ORDER, core.rail.written(true));
}

fn keep_sync(core: &mut Core) {
    let rail = &core.rail;
    core.keep(SYNC, format!(r#"{{"me":{},"at":{},"told":{}}}"#, json!(rail.whose), rail.made, rail.told));
}

/// The person changed it here.
fn changed(core: &mut Core) {
    keep(core);
    whose(core);
    // Later than the order it replaces, whatever this device's clock says.
    core.rail.made = core.now.max(core.rail.made.saturating_add(1));
    core.rail.failed = 0;
    keep_sync(core);
    if core.rail.speaks {
        core.later(SAY, AFTER, say);
    }
}

/// Where another account is signed in to than the one the order is of, another person's or the same one started over with
/// new keys, it stays, and gives way to any that account has.
fn whose(core: &mut Core) {
    if core.me.is_empty() || core.me == core.rail.whose {
        return;
    }
    if !core.rail.whose.is_empty() {
        (core.rail.made, core.rail.told) = (core.rail.never(), 0);
    }
    core.rail.whose = core.me.clone();
    keep_sync(core);
}

/// Another device of the account says that it is there, or how its rail is.
pub fn hear(core: &mut Core, kind: &str, body: &Map) {
    if !core.rail.speaks {
        return;
    }
    if kind == OWN_HELLO {
        return say(core);
    }
    if let (Some(at), Some(order)) = (body.get("at").and_then(Json::int), body.get("order").and_then(Json::str)) {
        rail_heard(core, at, order, body.get("ask").is_some_and(Json::is_one));
    }
}

/// Tells the account's other devices: kept for those that are away too, or those that are there now, in the account's room.
fn tell(core: &mut Core, said: Map, keep: bool, then: impl FnOnce(&mut Core, bool) + Send + 'static) {
    #[cfg(test)]
    if crate::net::is_played(core) {
        return crate::running::send_mine(core, KIND, &Json::from(said).to_string(), keep, |core, went| then(core, went == Some(true)));
    }
    let envelope = Envelope { ack: keep, ..Envelope::new(KIND, said, core.now) };
    let (by, room) = if keep { (By::Any, OwnHow::Kept) } else { (By::No, OwnHow::Live) };
    own::tell(core, envelope, by, Some(room), |core, went| then(core, went.via.is_some()));
}

fn say(core: &mut Core) {
    core.not_later(SAY);
    whose(core);
    let made = core.rail.made;
    let news = made > core.rail.told;
    tell(core, core.rail.said(!news), news, move |core, went| {
        if went {
            core.rail.failed = 0;
            if news && made > core.rail.told {
                core.rail.told = made;
                keep_sync(core);
            }
        } else {
            core.rail.failed += 1;
            if core.rail.failed <= TRIES && !core.is_later(SAY) {
                core.later(SAY, RETRY, say);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::running::signed_in;
    use crate::running::tests::Device;
    use crate::wire::{In, Take};

    /// What the app's Dart answered before this took its place: orders moved about at random, pairs of orders, and devices
    /// that hear of others while their network goes up and down.
    fn recorded() -> Value {
        serde_json::from_str(include_str!("../vectors/rail_v1.json")).unwrap()
    }

    fn texts(from: &Value) -> Vec<&str> {
        from.as_array().unwrap().iter().map(|it| it.as_str().unwrap()).collect()
    }

    #[test]
    fn an_order_is_changed_as_it_always_was() {
        for run in recorded()["orders"].as_array().unwrap() {
            let mut device = Device::new([(ORDER, run["start"].as_str().unwrap())]);
            for (step, one) in run["steps"].as_array().unwrap().iter().enumerate() {
                let (present, did) = (texts(&one["present"]), one["did"].as_array().unwrap());
                let word = |at: usize| did[at].as_str().unwrap();
                let maybe = |at: usize| did[at].as_str();
                device.now = step as i64 + 1;
                device.turn(|core| match word(0) {
                    "place" => rail_place(core, present.clone(), word(1), maybe(2), maybe(3), maybe(4)),
                    "combine" => assert_eq!(rail_combine(core, present.clone(), word(1), word(2)).as_deref(), maybe(3)),
                    "move" => rail_move(core, present.clone(), word(1), did[2].as_i64().unwrap() as i32),
                    "take_out" => rail_take_out(core, present.clone(), word(1)),
                    "toggle" => rail_toggle(core, word(1)),
                    "rename" => rail_rename(core, word(1), word(2)),
                    "recolor" => rail_recolor(core, word(1), word(2)),
                    "dissolve" => rail_dissolve(core, word(1)),
                    "replace" => {
                        core.rail.take(entries(word(1)));
                        keep(core);
                    }
                    other => panic!("{other}"),
                });
                assert_eq!(device.kept(ORDER), one["order"].as_str().unwrap(), "{step} {did:?}");
                let rail = rail(&device.core);
                assert_eq!(device.core.rail.written(false), one["shared"].as_str().unwrap(), "{step} {did:?}");
                let slots: Vec<_> = rail_arrange(&rail, present)
                    .into_iter()
                    .map(|slot| match slot.folder {
                        Some(folder) => json!([vec![folder.id], slot.items].concat()),
                        None => json!(slot.items[0]),
                    })
                    .collect();
                assert_eq!(json!(slots), one["slots"], "{step} {did:?}");
            }
        }
    }

    #[test]
    fn the_same_one_of_two_is_kept() {
        for one in recorded()["newer"].as_array().unwrap() {
            let (at, order) = (|n: usize| one[n].as_i64().unwrap(), |n: usize| one[n].as_str().unwrap());
            assert_eq!(newer((at(0), order(1)), (at(2), order(3))) as i64, at(4), "{one}");
        }
    }

    #[test]
    fn the_other_devices_are_told_as_they_always_were() {
        const KEYS: [&str; 7] = ["c:owls", "c:book", "c:alpha", "w:slack:T1", "w:discord:100", "w:discord:200", "c:é🚀"];
        for run in recorded()["devices"].as_array().unwrap() {
            let mut device = Device::new([(ORDER, run["start"].as_str().unwrap()), (SYNC, run["sync"].as_str().unwrap())]);
            device.now = 1000;
            device.core.me = "me".into();
            device.core.rail.speaks = true;
            let up = std::cell::Cell::new(true);
            for (step, one) in run["steps"].as_array().unwrap().iter().enumerate() {
                let did = one["did"].as_array().unwrap();
                let word = |at: usize| did[at].as_str().unwrap();
                let mut sent = Vec::new();
                let mut answer = |device: &mut Device| {
                    while let Some(asked) = device.asked.pop() {
                        let mut given = In::new(&asked.given);
                        assert_eq!(<&str>::take(&mut given), Some(KIND));
                        let body: Value = serde_json::from_str(<&str>::take(&mut given).unwrap()).unwrap();
                        let keep = bool::take(&mut given).unwrap();
                        sent.push(json!([body["at"], body["order"], body.get("ask").is_some(), keep]));
                        device.answer(asked.ticket, Some(&[u8::from(up.get())]));
                    }
                };
                match word(0) {
                    "place" => device.turn(|core| rail_place(core, KEYS.to_vec(), word(1), None, Some(word(2)), None)),
                    "heard" => device.turn(|core| rail_heard(core, did[1].as_i64().unwrap(), word(2), did[3] == true)),
                    "say" => device.turn(rail_say),
                    "up" => up.set(did[1] == true),
                    "account" => device.turn(|core| signed_in(core, word(1))),
                    "reopen" => {
                        let me = device.core.me.clone();
                        device.open_again();
                        (device.core.me, device.core.rail.speaks) = (me, true);
                    }
                    "wait" => device.wait(did[1].as_i64().unwrap(), &mut answer),
                    other => panic!("{other}"),
                }
                answer(&mut device);
                assert_eq!(json!([device.kept(ORDER), device.kept(SYNC), sent]), json!([one["order"], one["sync"], one["sent"]]), "{step} {did:?}");
            }
        }
    }

    #[test]
    fn a_device_stopped_after_every_turn_comes_to_the_same_order() {
        for run in recorded()["devices"].as_array().unwrap() {
            let ends = [false, true].map(|stopped| {
                let mut device = Device::new([(ORDER, run["start"].as_str().unwrap()), (SYNC, run["sync"].as_str().unwrap())]);
                for one in run["steps"].as_array().unwrap() {
                    let did = one["did"].as_array().unwrap();
                    let word = |at: usize| did[at].as_str().unwrap();
                    device.now += 1000;
                    if stopped {
                        device.open_again();
                    }
                    device.turn(|core| core.me = "me".into());
                    match word(0) {
                        "place" => device.turn(|core| rail_place(core, vec![word(1), word(2), "c:new"], word(1), None, Some(word(2)), None)),
                        "heard" => device.turn(|core| rail_heard(core, did[1].as_i64().unwrap(), word(2), true)),
                        _ => {}
                    }
                }
                device.turn(rail_say);
                (device.kept(ORDER).to_owned(), device.kept(SYNC).to_owned(), device.asked.pop().unwrap().given)
            });
            assert_eq!(ends[0], ends[1]);
        }
    }
}
