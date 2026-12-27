//! The helper programs, fetched as a network is first switched on. What each must be is written into this build of the app:
//! only a file of that size and SHA-256 is ever run, wherever it came from. One that is here already is checked before every
//! start as well, since any program of the person's can write to where it is kept.
//!
//! Whoever runs this fetches, reads and moves the files: each [`HelperStep`] is done and then told of.
mod device;
use crate::{names, wire};
use device::{
    HelperChoice, HelperCleanup, HelperDevice, HelperFetchProgress, HelperKeys, HelperLife, HelperLocal, HelperPaths, HelperPermissions,
    HelperProgram, HelperRuntime,
};
use std::collections::{BTreeMap, VecDeque};

wire! {
    /// What a helper must be in this build.
    pub struct HelperFilePin {
        /// What its file is called.
        pub file: String,
        /// The version of its source it was built from.
        pub version: String,
        pub sha: String,
        pub bytes: i64,
    }

    /// One thing to be done with a helper's file.
    pub struct HelperStep {
        pub name: String,
        pub task: HelperTask,
        /// Where the file is kept, in the folder of the helpers, and where it is fetched from, under the address of them:
        /// `<name>/<sha>/<file>`. While it comes in, and until it was checked, it is there with `.part` behind its name.
        pub place: String,
        /// How many bytes it has. No more than that is taken.
        pub bytes: i64,
    }
}

names! {
    pub enum HelperTask {
        /// Bring it down, going on from the part that is there. Told by [`Store::fetched`].
        Fetch,
        /// Say how large the part is, and its SHA-256. Told by [`Store::checked`].
        CheckPart,
        /// The same for the file that is here.
        Check,
        /// Make the part a program that can be run, and only then give it its own name. Told by [`Store::placed`].
        Place,
        /// Delete the part: it is not the file.
        DropPart,
        /// Delete the file: it is not what it was.
        Drop,
        /// Delete the folders of this helper but the one of `place`: they are of other versions.
        DropOthers,
        /// Delete `place`, the whole folder of this helper.
        Clear,
    }

    /// Why a helper is not here.
    pub enum HelperFault {
        /// It could not be brought down, or not be kept.
        Unreached,
        /// What came is not the file this build asks for.
        WrongFile,
    }
}

/// The helpers of this build for this kind of device.
#[derive(Default)]
pub struct Store {
    pins: BTreeMap<String, HelperFilePin>,
    /// Those that are on their way: what is being done, and how many bytes are here.
    going: BTreeMap<String, (HelperTask, i64)>,
    faults: BTreeMap<String, HelperFault>,
    /// What is to be done, in this order. Whoever takes a step leaves the others.
    pub steps: VecDeque<HelperStep>,
    /// What came of each that was wanted: where it is, or none. It may be started at once.
    pub ready: Vec<(String, Option<String>)>,
}

impl HelperFilePin {
    /// `<name>:<file>:<version>:<sha>:<bytes>`, as a release names it to the build.
    fn read(words: &str) -> Option<(String, Self)> {
        let [name, file, version, sha, bytes] = words.split(':').collect::<Vec<_>>().try_into().ok()?;
        let is_hex = |it: &str, long: usize| it.len() == long && it.bytes().all(|it| matches!(it, b'0'..=b'9' | b'a'..=b'f'));
        let is_name = !name.is_empty() && name.bytes().all(|it| it.is_ascii_lowercase());
        // It is a file in the folder it is put in, and nowhere else.
        let is_file = file.starts_with(|it: char| it.is_ascii_lowercase())
            && file.bytes().all(|it| it.is_ascii_lowercase() || it.is_ascii_digit() || matches!(it, b'-' | b'.'));
        let bytes = Some(bytes).filter(|it| it.bytes().all(|it| it.is_ascii_digit())).and_then(|it| it.parse().ok()).filter(|it| *it > 0)?;
        let is_one = is_name && is_file && is_hex(version, 12) && is_hex(sha, 64);
        is_one.then(|| (name.into(), Self { file: file.into(), version: version.into(), sha: sha.into(), bytes }))
    }
}

impl Store {
    /// `pins`: those of this kind of device, with commas between them. Anything else among them is left out.
    #[cfg(test)]
    pub fn new(pins: &str) -> Self {
        Self { pins: pins.split(',').filter_map(HelperFilePin::read).collect(), ..Self::default() }
    }
    /// What a helper must be here. None where this build has none for this device, and the network can't be switched on.
    pub fn pin(&self, name: &str) -> Option<&HelperFilePin> {
        self.pins.get(name)
    }
    /// Where its file is once it is here.
    pub fn place(&self, name: &str) -> Option<String> {
        self.pin(name).map(|it| format!("{name}/{}/{}", it.sha, it.file))
    }
    pub fn fault(&self, name: &str) -> Option<HelperFault> {
        self.faults.get(name).copied()
    }
    /// How much of it is here, from 0 to 1. None while it is not being fetched.
    #[cfg(test)]
    pub fn part(&self, name: &str) -> Option<f64> {
        let (task, got) = self.going.get(name)?;
        let all = self.pin(name)?.bytes;
        (*task != HelperTask::Check).then(|| (*got as f64 / all as f64).clamp(0.0, 1.0))
    }

    /// A helper is to be started. `size` is how large its file is here, if it is. What comes of it stands in
    /// [`Store::ready`]; asked for again meanwhile, it is the same one that is waited for.
    pub fn want(&mut self, name: &str, size: Option<i64>) {
        let Some(bytes) = self.pin(name).map(|it| it.bytes) else { return self.ready.push((name.into(), None)) };
        if !self.going.contains_key(name) {
            self.faults.remove(name);
            self.step(name, if size == Some(bytes) { HelperTask::Check } else { HelperTask::Fetch });
        }
    }
    /// So many bytes of it are here.
    #[cfg(test)]
    pub fn came(&mut self, name: &str, got: i64) {
        if let Some((HelperTask::Fetch, here)) = self.going.get_mut(name) {
            *here = got;
        }
    }
    pub fn fetched(&mut self, name: &str, is_here: bool) {
        match self.is_at(name, HelperTask::Fetch) {
            true if is_here => self.step(name, HelperTask::CheckPart),
            true => self.failed(name, HelperFault::Unreached),
            false => {}
        }
    }
    pub fn checked(&mut self, name: &str, size: i64, sha: &str) {
        let is_it = self.pin(name).is_some_and(|it| it.bytes == size && it.sha == sha);
        match (self.going.get(name).map(|it| it.0), is_it) {
            (Some(HelperTask::Check), true) => self.done(name),
            (Some(HelperTask::Check), false) => {
                self.also(name, HelperTask::Drop);
                self.step(name, HelperTask::Fetch);
            }
            (Some(HelperTask::CheckPart), true) => self.step(name, HelperTask::Place),
            // The next try begins anew, and not from this.
            (Some(HelperTask::CheckPart), false) => {
                self.also(name, HelperTask::DropPart);
                self.failed(name, HelperFault::WrongFile);
            }
            _ => {}
        }
    }
    pub fn placed(&mut self, name: &str, is_there: bool) {
        match self.is_at(name, HelperTask::Place) {
            true if is_there => {
                self.also(name, HelperTask::DropOthers);
                self.done(name);
            }
            true => self.failed(name, HelperFault::Unreached),
            false => {}
        }
    }

    /// It is waited for no longer. Whatever is under way with its file is to stop, and what is said of it is for nothing.
    pub fn cancel(&mut self, name: &str) {
        if self.going.remove(name).is_some() {
            self.steps.retain(|it| it.name != name);
            self.ready.push((name.into(), None));
        }
    }
    /// Whether it is being brought down still.
    pub fn is_wanted(&self, name: &str) -> bool {
        self.going.contains_key(name)
    }
    /// Its network was switched off, and nothing else runs it.
    #[cfg(test)]
    pub fn forget(&mut self, name: &str) {
        self.cancel(name);
        self.faults.remove(name);
        self.steps.push_back(HelperStep { name: name.into(), task: HelperTask::Clear, place: name.into(), bytes: 0 });
    }

    fn is_at(&self, name: &str, task: HelperTask) -> bool {
        self.going.get(name).is_some_and(|it| it.0 == task)
    }
    fn step(&mut self, name: &str, task: HelperTask) {
        self.going.entry(name.into()).or_insert((task, 0)).0 = task;
        self.also(name, task);
    }
    fn also(&mut self, name: &str, task: HelperTask) {
        if let (Some(place), Some(bytes)) = (self.place(name), self.pin(name).map(|it| it.bytes)) {
            self.steps.push_back(HelperStep { name: name.into(), task, place, bytes });
        }
    }
    fn done(&mut self, name: &str) {
        self.going.remove(name);
        self.ready.push((name.into(), self.place(name)));
    }
    fn failed(&mut self, name: &str, why: HelperFault) {
        self.going.remove(name);
        self.faults.insert(name.into(), why);
        self.ready.push((name.into(), None));
    }
}

use crate::calls;
use crate::running::{Core, Engine};

impl Engine for Store {}

/// A timestamp written by this app or its earlier standalone writer.
fn history_time(stamp: &str) -> bool {
    let digits = stamp.strip_prefix('-').unwrap_or(stamp);
    !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit())
}

pub(crate) fn history_aside(name: &str) -> bool {
    name.strip_prefix("chats.json.unreadable-").is_some_and(history_time)
}

/// Keep the current copy. Its empty record tells another database about the sign-out.
pub(crate) fn history_copy(name: &str) -> bool {
    history_aside(name)
        || matches!(name, "chats.json.new" | "chats.json.tmp")
        || name.strip_prefix("chats.json.").and_then(|s| s.strip_suffix(".tmp")).is_some_and(history_time)
}

wire! {
    pub struct PinnedHelper {
        pub name: String,
        pub pin: HelperFilePin,
    }
    /// File operations, in order, and the outcome once they are done.
    pub struct HelperWork {
        pub steps: Vec<HelperStep>,
        pub ready: Option<String>,
        pub fault: Option<HelperFault>,
    }
}

impl Store {
    fn work(&mut self, name: &str) -> HelperWork {
        let ready = self.ready.pop().and_then(|(_, place)| place);
        HelperWork { steps: self.steps.drain(..).collect(), ready, fault: self.fault(name) }
    }
}

calls! {
    now {
        pub fn helper_device(os: &str, version: &str) -> HelperDevice { device::device(os, version) }
        pub fn helper_paths(input: HelperPaths) -> Vec<String> { device::paths(input) }
        pub fn helper_program(binary: String, args: Vec<String>, android: bool) -> HelperProgram { device::program(binary, args, android) }
        pub fn helper_permissions(os: &str, mode: i64) -> Option<HelperPermissions> { device::permissions(os, mode) }
        pub fn helper_local(expected: Option<i64>, size: Option<i64>) -> HelperLocal {
            let kept = expected.is_some() && size == expected;
            HelperLocal { kept, wanting: expected.is_some() && !kept }
        }
        pub fn helper_pick(name: &str, release: bool, beside: Option<&str>, offered: bool, fetch: bool, kept: bool) -> HelperChoice {
            device::choose(name, release, beside, offered, fetch, kept)
        }
        pub fn helper_fetch_progress(got: i64, bytes: i64, elapsed: i64) -> HelperFetchProgress {
            HelperFetchProgress { part:(got as f64 / bytes.max(1) as f64).clamp(0.0,1.0), tell:elapsed > 200_000 }
        }
        pub fn helper_keys(network: &str, stored: Option<&str>, locked: Option<bool>, made: Option<&str>) -> HelperKeys {
            device::keys(network, stored, locked, made)
        }
        pub fn helper_key_line(key: &[u8]) -> String { device::line(key) }
        /// The device supplies only regular files directly inside this network's folder.
        pub fn helper_history_copies(names: Vec<String>) -> Vec<String> {
            names.into_iter().filter(|name| history_copy(name)).collect()
        }
        pub fn helper_cleanup(session: bool, head: Option<&[u8]>, body: Option<&str>, files: Option<bool>) -> HelperCleanup {
            device::cleanup(session, head, body, files)
        }
        pub fn helper_life(input: HelperRuntime) -> HelperLife { device::life(input) }
        pub fn helper_recovered(away: bool, back: bool, stopped: bool) -> bool { away && back && stopped }
        pub fn helper_clear_left(choice: Option<&str>, signed_out: bool, empty: bool) -> bool {
            choice.map_or(signed_out && empty, |kept| kept == "off")
        }
        pub fn helper_retire(path: &str, keep: &str) -> bool { !path.ends_with(keep) }
        /// Pins built into an Android release. Only shared libraries can be started by its linker.
        pub fn helper_android(words: &str) -> Vec<PinnedHelper> {
            words.split(',').filter_map(|one| {
                let (name, pin) = HelperFilePin::read(one)?;
                let stem = pin.file.strip_prefix("lib")?.strip_suffix(".so")?;
                if stem.is_empty() || !stem.bytes().all(|b| b.is_ascii_lowercase()) || one.rsplit_once(':')?.1.starts_with('0') {
                    return None;
                }
                Some(PinnedHelper { name, pin })
            }).collect()
        }
        /// Whether the session needs its original key, even when the key store is locked.
        pub fn helper_sealed(head: &[u8]) -> bool {
            head.starts_with(super::kept::MARK.as_bytes())
        }
    }
    turn {
        /// Checks the helper named by this build each time it is to start.
        pub fn helper_want(core: &mut Core, name: &str, pin: HelperFilePin, size: Option<i64>) -> HelperWork {
            let store = &mut *core.helper_files;
            let valid = !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase())
                && pin.file.starts_with(|c: char| c.is_ascii_lowercase())
                && pin.file.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.'))
                && pin.bytes > 0 && pin.sha.len() == 64 && pin.sha.bytes().all(|b| b.is_ascii_hexdigit());
            if !valid || store.is_wanted(name) {
                return HelperWork { steps: vec![], ready: None, fault: Some(HelperFault::Unreached) };
            }
            store.pins.insert(name.to_owned(), pin);
            store.want(name, size);
            store.work(name)
        }
        /// A file operation finished. Neither a partial file nor an unchecked one is ever handed back to run.
        pub fn helper_did(core: &mut Core, name: &str, task: HelperTask, size: i64, sha: &str) -> HelperWork {
            let store = &mut *core.helper_files;
            if store.is_at(name, task) {
                match task {
                    HelperTask::Fetch => store.fetched(name, true),
                    HelperTask::Check | HelperTask::CheckPart => store.checked(name, size, sha),
                    HelperTask::Place => store.placed(name, true),
                    _ => {}
                }
            }
            store.work(name)
        }
        /// The caller stopped waiting or could not finish a file operation.
        pub fn helper_cancel(core: &mut Core, name: &str) {
            let store = &mut *core.helper_files;
            store.cancel(name);
            store.work(name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checking_two_programs_at_once_keeps_their_answers_apart() {
        let mut core = Core::default();
        let sha = "f".repeat(64);
        let pins = helper_android(&format!("a:liba.so:0123456789ab:{sha}:5,b:libb.so:0123456789ab:{sha}:6,c:other:0123456789ab:{sha}:6"));
        assert_eq!(pins.len(), 2);
        for it in pins {
            assert_eq!(helper_want(&mut core, &it.name, it.pin, Some(5)).steps.len(), 1);
        }
        helper_cancel(&mut core, "b");
        assert!(helper_did(&mut core, "b", HelperTask::Fetch, 0, "").steps.is_empty());
        assert_eq!(helper_did(&mut core, "a", HelperTask::Check, 5, &sha).ready, Some(format!("a/{sha}/liba.so")));
    }
}
