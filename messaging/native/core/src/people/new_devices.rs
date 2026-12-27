//! The devices each friend was heard from, so that one that is new is told of. One that says which it takes the place of
//! is held for a week: only when the other is still heard from beside it is it one more.
use super::{listed, under};
use crate::files::is_hex;
use crate::json;
use crate::json::{Json, Map};
use crate::running::Core;
use crate::time::DAY;
use crate::wire;
use std::collections::BTreeMap;

const KEPT: &str = "friend_devices";
/// A friend's devices of the first day are what they have.
const KNOWN_AFTER: i64 = DAY;
const HELD_FOR: i64 = 7 * DAY;
/// Devices that come within a day of each other are told of once.
const TOGETHER: i64 = DAY;
const DEVICES: usize = 24;
const NOTES: usize = 10;
const FRIENDS: usize = 2000;

wire! {
    /// So many new devices of a friend's were heard from at about the same time.
    pub struct NewDevices {
        pub at: i64,
        pub count: i64,
    }
}

#[derive(Default)]
pub struct Known(BTreeMap<String, Peer>);

#[derive(Default)]
struct Peer {
    first: i64,
    devices: Vec<(String, i64)>,
    /// When one was heard from first, and which device it said it takes the place of; empty for one of an old version,
    /// which said no name.
    held: Vec<(String, i64, String)>,
    notes: Vec<NewDevices>,
}

impl Known {
    pub fn read(kept: &str) -> Self {
        let Some(Json::Map(all)) = Json::read(kept) else { return Self::default() };
        Self(all.0.into_iter().filter_map(|(id, peer)| Some((id, Peer::read(&peer)?))).collect())
    }

    fn write(&self) -> String {
        if self.0.is_empty() { String::new() } else { Json::Map(Map(self.0.iter().map(|(id, it)| (id.clone(), it.write())).collect())).to_string() }
    }

    pub fn notes(&self, id: &str) -> Vec<NewDevices> {
        self.0.get(id).map(|it| it.notes.clone()).unwrap_or_default()
    }

    /// Notes a device of a friend's. True where anything of it is to be kept.
    fn heard(&mut self, id: &str, device: &str, replaces: Option<&str>, unnamed_old: bool, now: i64) -> bool {
        let Some(peer) = self.0.get_mut(id) else {
            self.0.insert(id.into(), Peer { first: now, devices: vec![(device.into(), now)], ..Peer::default() });
            if self.0.len() > FRIENDS {
                let oldest = self.0.iter().min_by_key(|(_, it)| it.first).map(|(id, _)| id.clone()).unwrap_or_default();
                self.0.remove(&oldest);
            }
            return true;
        };
        let lapsed = peer.lapse(now);
        if peer.has(device) {
            // It was to be gone, and is still there: whatever took its place is one more.
            return peer.note_held(device) || lapsed;
        }
        peer.devices.push((device.into(), now));
        if peer.devices.len() > DEVICES {
            let oldest = (0..peer.devices.len()).min_by_key(|&i| peer.devices[i].1).unwrap_or(0);
            peer.devices.remove(oldest);
        }
        if now - peer.first >= KNOWN_AFTER {
            match replaces.filter(|it| peer.has(it)).or(unnamed_old.then_some("")) {
                Some(before) => peer.hold(device, before.into(), now),
                None => peer.note(now),
            }
        }
        true
    }
}

impl Peer {
    fn read(kept: &Json) -> Option<Self> {
        let pairs = |name: &str| under(kept, name).iter().filter(|(id, _)| is_hex(id, 32));
        let held = |(id, it): &(String, Json)| match it.list()? {
            [at, before] => Some((id.clone(), at.int()?, before.str()?.into())),
            _ => None,
        };
        let note = |it: &Json| match it.list()? {
            [at, count] => Some(NewDevices { at: at.int()?, count: count.int()? }),
            _ => None,
        };
        kept.get("d")?.map()?;
        Some(Self {
            first: kept.get("f")?.int()?,
            devices: pairs("d").filter_map(|(id, at)| Some((id.clone(), at.int()?))).collect(),
            held: pairs("h").filter_map(held).collect(),
            notes: listed(kept, "n").iter().filter_map(note).collect(),
        })
    }

    fn write(&self) -> Json {
        let mut all = Map(vec![("f".into(), self.first.into())]);
        all.set("d", Map(self.devices.iter().map(|(id, at)| (id.clone(), (*at).into())).collect()));
        if !self.held.is_empty() {
            all.set("h", Map(self.held.iter().map(|(id, at, before)| (id.clone(), json!([*at, &**before]))).collect()));
        }
        if !self.notes.is_empty() {
            all.set("n", self.notes.iter().map(|it| json!([it.at, it.count])).collect::<Vec<_>>());
        }
        all.into()
    }

    fn has(&self, device: &str) -> bool {
        self.devices.iter().any(|(id, _)| id == device)
    }

    fn lapse(&mut self, now: i64) -> bool {
        let had = self.held.len();
        self.held.retain(|(_, at, _)| now - at < HELD_FOR);
        self.held.len() < had
    }

    fn hold(&mut self, device: &str, before: String, now: i64) {
        self.held.retain(|(id, ..)| id != device);
        self.held.push((device.into(), now, before));
        if self.held.len() > DEVICES {
            self.held.remove(0);
        }
    }

    /// Tells of those that were held as taking the place of `before`.
    fn note_held(&mut self, before: &str) -> bool {
        let held: Vec<_> = self.held.extract_if(.., |(_, _, it)| it == before).collect();
        held.iter().for_each(|(_, at, _)| self.note(*at));
        !held.is_empty()
    }

    fn note(&mut self, at: i64) {
        if let Some(last) = self.notes.last_mut().filter(|it| (at - it.at).abs() < TOGETHER) {
            last.count += 1;
            return;
        }
        self.notes.push(NewDevices { at, count: 1 });
        self.notes.sort_by_key(|it| it.at);
        if self.notes.len() > NOTES {
            self.notes.remove(0);
        }
    }
}

fn keep(core: &mut Core) {
    let kept = core.people.new_devices.write();
    core.keep(KEPT, kept);
}

/// What was kept is read first, where the list has not begun.
fn known(core: &mut Core) -> &mut Known {
    if !core.people.ready && core.people.new_devices.0.is_empty() {
        core.people.new_devices = read(core);
    }
    &mut core.people.new_devices
}

/// A friend was heard from on `device`, which `replaces` another, or comes from a version that did not name its devices.
pub fn heard(core: &mut Core, id: &str, device: &str, replaces: Option<&str>, unnamed_old: bool) {
    let now = core.now;
    if known(core).heard(id, device, replaces, unnamed_old, now) {
        keep(core);
    }
}

/// A friend was heard from on a device that says no name: one that was held as taking its place is one more.
pub fn heard_unnamed(core: &mut Core, id: &str) {
    let now = core.now;
    let Some(peer) = known(core).0.get_mut(id) else { return };
    let lapsed = peer.lapse(now);
    if peer.note_held("") || lapsed {
        keep(core);
    }
}

pub fn forget(core: &mut Core, id: &str) {
    if core.people.new_devices.0.remove(id).is_some() {
        keep(core);
    }
}

pub fn read(core: &Core) -> Known {
    Known::read(core.kept(KEPT))
}
