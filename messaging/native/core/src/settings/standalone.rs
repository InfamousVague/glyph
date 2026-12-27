//! The unpaired device's record. The host serialises the file handles and reports
//! errors. Only changed choices have to cross the boundary on a normal save.
use super::record::{self, SettingsDelta, SettingsPatches};
use crate::json::Json;
use crate::running::{Core, Engine, Kept};
use crate::{calls, crypto, files, json, names, patterns, wire};
use std::collections::{HashMap, HashSet};

patterns! {
    OURS = r"^(standalone\.json(\.history)?(\.new|\.unreadable-[0-9]+)?|secret-chats\.key(\.unreadable-[0-9]+)?(-wal|-shm)?|identity\.key(\.new)?|secret-names\.json|secret-[a-z0-9_]+\.key(\.new)?)(\.[0-9]+\.[0-9]+\.[0-9a-f]{16}\.tmp)?$";
}

names! {
    pub enum StandaloneAction {
        Updates, Identity, Sign, Peers, ExportIdentity, ImportIdentity, DeleteSecret, KeepSecret, ReadSecret,
        Wipe, Restart, KeepBuddies, GetBuddies, Prefs, SetPref, Status, Unavailable, Empty, Nothing,
        Link, Photo, Pick, VoiceLength, VoiceStart, VoiceLevel, VoiceCancel, VoiceFinish, Chats,
    }
    pub enum StandaloneEvent {
        Opening, Loaded, Migrating, Choice, Directory, Block, Queue, Writing, BlocksDone, SnapshotSaved, Failed, Close,
    }
}

wire! {
    /// The host supplies only the presence of a secret. Its value stays with the key store.
    pub struct StandaloneRequest<'a> {
        pub method: &'a str,
        pub closed: bool,
        pub secret: bool,
        pub quiet: bool,
        pub uri: Option<&'a str>,
        pub most: Option<i64>,
    }
    pub struct StandaloneCommand {
        pub action: StandaloneAction,
        pub announce: bool,
        pub most: i64,
    }
    pub struct StandaloneStatus {
        pub is_default: bool,
        pub contacts: bool,
        pub notifications: bool,
        pub phone: bool,
        pub sms: bool,
    }
    /// Travels with the host's outstanding file handles across a core restart.
    pub struct StandalonePending {
        pub closed: bool,
        pub queued: bool,
        pub due: bool,
        pub within: bool,
        pub directory: bool,
    }
    pub struct StandaloneStep {
        pub next: StandalonePending,
        pub accept: bool,
        pub queue: bool,
        pub defer: bool,
        /// None means no snapshot. Some says whether to send the entire directory with it.
        pub write_directory: Option<bool>,
    }
    /// Strings cross the regular wire as UTF-8. Only an isolated UTF-16
    /// surrogate needs the original code units as well.
    pub struct ChoiceUnits {
        pub name: String,
        pub units: Vec<i16>,
    }
    pub struct StandaloneRead {
        pub prefs: Vec<Kept>,
        pub buddies: String,
        pub within: bool,
        pub ours: bool,
        pub halves: Vec<ChoiceUnits>,
    }
    pub struct StandaloneOpened {
        pub record: StandaloneRead,
        pub event: StandaloneEvent,
        pub unreadable: bool,
        pub old_blocks: bool,
    }
    pub struct StandaloneWrite {
        pub bytes: Option<Vec<u8>>,
        pub text: Option<String>,
        pub beside: Option<SettingsPatches>,
    }
    pub struct StoredIdentity {
        pub scalar: Vec<u8>,
        pub write: Option<String>,
    }
    pub struct SecretIndex {
        pub names: Vec<String>,
        pub write: Option<String>,
    }
}

#[derive(Default)]
pub struct Store {
    loaded: bool,
    prefs: Vec<Kept>,
    index: HashMap<String, usize>,
    buddies: String,
    halves: Vec<Kept>,
    revision: Option<String>,
    // No base means the next write must be whole, including after a failed write.
    base: Option<usize>,
    delta: HashMap<String, SettingsDelta>,
}
impl Engine for Store {}

impl Store {
    fn set(&mut self, Kept { name, value }: Kept) {
        let i = *self.index.entry(name.clone()).or_insert(self.prefs.len());
        if let Some(row) = self.prefs.get(i)
            && row.value == value
        {
            return;
        }
        if self.base.is_some() {
            let d = self.delta.entry(name.clone()).or_insert_with(|| {
                let base = self.prefs.get(i).map(|p| p.value.clone());
                SettingsDelta { name: name.clone(), kept: base.clone(), base, now: None }
            });
            d.now = Some(value.clone());
        }
        if let Some(row) = self.prefs.get_mut(i) {
            row.value = value;
        } else {
            self.prefs.push(Kept { name, value });
        }
    }

    fn committed(&mut self) {
        self.delta.retain(|_, d| {
            d.kept.clone_from(&d.now);
            d.kept != d.base
        });
    }

    fn save(&mut self, folder: bool) -> StandaloneWrite {
        let mut revise = self.revision.is_some();
        if folder && let Some(size) = self.base {
            let mut differences = self.delta.values().cloned().collect::<Vec<_>>();
            differences.sort_by_key(|d| self.index[&d.name]);
            if let Some(patch) = record::settings_beside(self.revision.as_deref().unwrap_or(""), differences)
                && !record::settings_too_long(patch.marks.as_deref().map_or(0, crate::text::units::length) as i64, size as i64)
            {
                if revise || (patch.marks.is_none() && patch.activity.is_none()) {
                    self.committed();
                    return StandaloneWrite { bytes: None, text: None, beside: Some(patch) };
                }
                revise = true;
            }
        }
        self.revision = revise.then(|| files::hex(&crypto::random::<8>()));
        let text = record::settings_compose(self.prefs.clone(), Some(&self.buddies), self.revision.as_deref(), self.halves.clone());
        self.base =
            Some(self.prefs.iter().map(|row| crate::text::units::length(&row.value)).sum::<usize>() + crate::text::units::length(&self.buddies));
        self.delta.clear();
        if folder {
            StandaloneWrite { bytes: Some(text.into_bytes()), text: None, beside: None }
        } else {
            StandaloneWrite { text: Some(text), bytes: None, beside: None }
        }
    }
}

calls! {
    now {
        /// Service calls answered on a device without an attached phone. The rest use the shared chat adapter.
        pub fn standalone_command(request: StandaloneRequest) -> StandaloneCommand {
            use StandaloneAction::*;
            let action = match request.method {
                "update" | "updateCheck" | "updateInstall" | "updatePage" | "updateBackground" => Updates,
                "netIdentity" => Identity,
                "netSign" => Sign,
                "netPeers" => Peers,
                "identityExport" => ExportIdentity,
                "identityImport" | "secretKeep" if request.closed => Nothing,
                "identityImport" => ImportIdentity,
                "secretKeep" if request.secret => KeepSecret,
                "secretKeep" => DeleteSecret,
                "secretRead" => ReadSecret,
                "wipeHere" => Wipe,
                "restartApp" => Restart,
                "buddiesKeep" => KeepBuddies,
                "buddiesKept" => GetBuddies,
                "prefs" => Prefs,
                "setPref" => SetPref,
                "status" => Status,
                "netSmsAvailable" => Unavailable,
                "netSmsDrain" | "groups" | "deskList" | "blockedNumbers" => Empty,
                "ownNumber" => Nothing,
                "openLink" => Link,
                "photo" if request.uri.is_some_and(|path| path.starts_with('/')) => Photo,
                "photo" => Nothing,
                "pickImages" => Pick,
                "voiceLength" => VoiceLength,
                "voiceStart" => VoiceStart,
                "voiceLevel" => VoiceLevel,
                "voiceCancel" => VoiceCancel,
                "voiceFinish" => VoiceFinish,
                _ => Chats,
            };
            StandaloneCommand { action, announce: action == KeepBuddies && !request.quiet, most: request.most.unwrap_or(5) }
        }

        /// No default messaging role or carrier is needed for username conversations.
        pub fn standalone_status() -> StandaloneStatus {
            StandaloneStatus { is_default: true, contacts: true, notifications: true, phone: false, sms: false }
        }

        pub fn standalone_idle() -> StandalonePending {
            StandalonePending { closed: false, queued: false, due: false, within: false, directory: false }
        }

        /// Coalesce choices until the next event-loop turn. Blocks go first so a failed browser write
        /// never removes the only readable copy of messages kept in the old record.
        pub fn standalone_step(pending: StandalonePending, event: StandaloneEvent, blocks: bool) -> StandaloneStep {
            use StandaloneEvent::*;
            let mut next = pending;
            let mut accept = true;
            let mut defer = false;
            let mut queue = false;
            let mut write_directory = None;
            match event {
                Opening => {
                    next.due = false;
                    next.directory = false;
                }
                Loaded | Migrating => next.within = event == Migrating,
                Directory | Choice | Block if next.closed => accept = false,
                Directory | Choice => {
                    next.due = true;
                    next.directory |= event == Directory;
                    defer = !next.queued;
                }
                Block => {
                    queue = !next.queued;
                    next.queued = true;
                }
                Queue => next.queued = true,
                Writing => next.queued = false,
                BlocksDone if standalone_due(next.due, next.within, blocks) => {
                    write_directory = Some(next.directory);
                    next.directory = false;
                    next.due = false;
                }
                BlocksDone => {}
                SnapshotSaved => next.within = false,
                Failed => {
                    next.due = true;
                    next.directory = true;
                }
                Close => next.closed = true,
            }
            StandaloneStep { next, accept, queue, defer, write_directory }
        }

        /// The account's other files in this folder are not ours to remove.
        pub fn standalone_files(names: Vec<String>) -> Vec<String> {
            names.into_iter().filter(|name| OURS.is_in(name)).collect()
        }
        pub fn standalone_secret(name: &str) -> String {
            let safe = name.chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_').collect::<String>();
            format!("secret-{safe}.key")
        }
        /// The live folder may know names whose index write did not finish. Keep those
        /// through the next save or wipe, together with any names read since then.
        pub fn standalone_secrets(text: &str, known: Vec<String>, add: Option<&str>) -> SecretIndex {
            let kept = Json::read(text).unwrap_or_default();
            let mut seen = HashSet::new();
            let mut names: Vec<String> = kept.list().unwrap_or_default().iter().map(Json::displayed)
                .filter(|s| seen.insert(s.clone())).collect();
            let saved = names.len();
            names.extend(known.into_iter().chain(add.map(str::to_owned)).filter(|s| seen.insert(s.clone())));
            let write = (add.is_some() && names.len() > saved).then(|| Json::from(names.clone()).to_string());
            SecretIndex { names, write }
        }
        pub fn standalone_identity(kept: Option<&str>) -> StoredIdentity {
            if let Some(scalar) = kept.filter(|s| s.len()==64).and_then(files::unhex).filter(|v| crypto::key_fits(v)) {
                return StoredIdentity { scalar, write: None };
            }
            let scalar = crypto::new_key();
            StoredIdentity { write: Some(files::hex(&scalar)), scalar }
        }
        pub fn standalone_note(note: Option<&str>) -> Option<String> {
            note.map(|n| json!({"prefs": json!({"acct_note": n})}).to_string())
        }
        pub fn standalone_due(changed: bool, within: bool, blocks: bool) -> bool {
            changed && !(within && blocks)
        }
        pub fn settings_patch(text: &str, revision: &str) -> Option<Vec<Kept>> {
            let file = Json::read(text)?;
            if file.get_str("base")? != revision { return None; }
            Some(file.get("changes")?.map()?.0.iter().filter_map(|(name, value)| {
                Some(Kept {name: name.clone(), value: value.text()?.into_owned()})
            }).collect())
        }
    }
    turn {
        /// Missing files start clean. Put malformed records aside and try the older blocks
        /// before any save, keeping the host's last good data intact on an I/O error.
        pub fn standalone_open(core: &mut Core, text: Option<&str>, marks: Option<&str>, activity: Option<&str>) -> StandaloneOpened {
            let parsed = standalone_read(core, text, marks, activity);
            let unreadable = parsed.is_none();
            let record = parsed.unwrap_or_else(|| StandaloneRead {
                prefs: vec![], buddies: "[]".into(), within: false, ours: false, halves: vec![],
            });
            let event = if record.within { StandaloneEvent::Migrating } else { StandaloneEvent::Loaded };
            StandaloneOpened { unreadable, old_blocks: !record.ours, event, record }
        }

        pub fn standalone_read(core: &mut Core, text: Option<&str>, marks: Option<&str>, activity: Option<&str>) -> Option<StandaloneRead> {
            let store = &mut *core.standalone;
            *store = Store::default();
            let record = record::settings_file(text.unwrap_or("{}"), false, marks, activity)?;
            store.loaded = true;
            store.revision = record.revision;
            store.halves = record.halves;
            store.buddies = record.buddies;
            for row in record.prefs { store.set(row); }
            if !record.within { store.base = text.map(crate::text::units::length); }
            for row in record.marks.into_iter().chain(record.activity).flatten() { store.set(row); }
            store.committed();
            Some(StandaloneRead {
                prefs: store.prefs.clone(), buddies: store.buddies.clone(),
                halves: store.halves.iter().filter_map(|row| {
                    let Json::Halves(raw) = Json::read(&row.value)? else { return None };
                    let i = *store.index.get(&row.name)?;
                    if store.prefs[i].value != String::from_utf16_lossy(&raw) { return None; }
                    Some(ChoiceUnits { name: row.name.clone(), units: raw.into_iter().map(|unit|unit as i16).collect() })
                }).collect(),
                within: record.within, ours: record.ours,
            })
        }
        /// A lost turn asks for the entire host snapshot once. Never replace a good
        /// record with just the choices that happened to change since the restart.
        pub fn standalone_save(core: &mut Core, folder: bool, changes: Vec<Kept>, buddies: Option<String>,
                               restore: bool, halves: Vec<ChoiceUnits>) -> Option<StandaloneWrite> {
            let store = &mut *core.standalone;
            if restore {
                *store = Store { loaded: true, ..Store::default() };
            }
            if !store.loaded { return None; }
            if let Some(next) = buddies && next != store.buddies {
                store.buddies = next;
                store.base = None;
            }
            for row in changes {
                // A literal replacement character has the same UTF-8 rendering
                // as a lone surrogate, but differs in the persisted JSON.
                let before = store.halves.len();
                store.halves.retain(|old| old.name != row.name);
                if store.halves.len() != before { store.base = None; }
                store.set(row);
            }
            for row in halves {
                let raw = Json::Halves(row.units.into_iter().map(|v| v as u16).collect());
                store.halves.push(Kept { name: row.name, value: raw.to_string() });
                store.base = None;
            }
            Some(store.save(folder))
        }
        pub fn standalone_failed(core: &mut Core) { core.standalone.base = None; }
        pub fn standalone_forget(core: &mut Core) { *core.standalone = Store::default(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_interrupted_index_write() {
        let recorded = Json::read(include_str!("../../vectors/standalone_store_v0166.json")).unwrap();
        let first = standalone_secrets(r#"["original","original"]"#, vec![], Some("first"));
        assert_eq!(first.write.as_deref(), recorded.get_str("saved"));
        let second = standalone_secrets("[]", first.names, Some("second"));
        let wiping = standalone_secrets("[]", second.names, None);
        assert_eq!(Json::from(wiping.names.clone()), *recorded.get("pending").unwrap());
        assert!(wiping.write.is_none());
        let next = standalone_secrets("[]", wiping.names, Some("third"));
        assert_eq!(next.write.as_deref(), recorded.get_str("repaired"));
        let again = standalone_secrets(next.write.as_deref().unwrap(), next.names, Some("first"));
        assert!(again.write.is_none());
    }

    fn request(method: &str) -> StandaloneRequest<'_> {
        StandaloneRequest { method, closed: false, quiet: false, secret: false, uri: None, most: None }
    }

    /// Captured by running the Dart adapter from 5450b89 against a fake phone, key store and write queue.
    #[test]
    fn replay_phone_secrets_and_batching() {
        use StandaloneAction::*;
        let cases = Json::read(include_str!("../../vectors/standalone_adapter_v1.json")).unwrap();
        for case in cases.list().unwrap() {
            let row = case.list().unwrap();
            let yes = |i: usize| row[i].bool().unwrap();
            match row[0].str().unwrap() {
                "secret" => {
                    let action =
                        standalone_command(StandaloneRequest { closed: yes(1), secret: !row[2].str().unwrap().is_empty(), ..request("secretKeep") })
                            .action;
                    let expected = match row[3].str() {
                        Some("keep") => KeepSecret,
                        Some("delete") => DeleteSecret,
                        None if row[3].is_null() => Nothing,
                        _ => panic!("unexpected secret operation"),
                    };
                    assert_eq!(action, expected);
                }
                "phone" => {
                    let method = row[1].str().unwrap();
                    let result = &row[2];
                    match standalone_command(request(method)).action {
                        Unavailable => assert_eq!(result.bool(), Some(false)),
                        Empty => assert!(result.list().unwrap().is_empty()),
                        Nothing => assert!(result.is_null()),
                        Chats => {
                            assert_eq!(method, "unknown");
                            assert!(result.is_null());
                        }
                        Status => {
                            let status = standalone_status();
                            for (key, actual) in [
                                ("isDefault", status.is_default),
                                ("contacts", status.contacts),
                                ("notifications", status.notifications),
                                ("sms", status.sms),
                                ("phone", status.phone),
                            ] {
                                assert_eq!(result.get(key).unwrap().bool(), Some(actual));
                            }
                        }
                        _ => panic!("unexpected standalone call: {method}"),
                    }
                }
                "queue" => {
                    let pending = StandalonePending { closed: yes(1), queued: yes(2), due: yes(3), ..standalone_idle() };
                    let event = if yes(4) { StandaloneEvent::Block } else { StandaloneEvent::Choice };
                    let step = standalone_step(pending, event, false);
                    assert_eq!((step.next.queued, step.next.due, yes(4) && step.accept, step.defer), (yes(5), yes(6), yes(7), yes(8)));
                    assert_eq!(step.queue, !yes(2) && yes(5));
                }
                _ => {}
            }
        }
    }

    #[test]
    fn migration_waits_for_blocks_and_replays_the_directory_on_failure() {
        use StandaloneEvent::*;
        let pending = standalone_step(standalone_idle(), Migrating, false).next;
        let pending = standalone_step(pending, Directory, false).next;
        let step = standalone_step(pending, BlocksDone, true);
        assert_eq!(step.write_directory, None);
        let step = standalone_step(step.next, BlocksDone, false);
        assert_eq!(step.write_directory, Some(true));
        let pending = standalone_step(step.next, Failed, false).next;
        let retry = standalone_step(pending, BlocksDone, false);
        assert_eq!(retry.write_directory, Some(true));
        let pending = standalone_step(retry.next, SnapshotSaved, false).next;
        let pending = standalone_step(pending, Choice, false).next;
        assert_eq!(standalone_step(pending, BlocksDone, true).write_directory, Some(false));
    }

    #[test]
    fn loading_and_platform_guards() {
        use StandaloneAction::*;
        let mut core = Core::default();
        assert!(!standalone_open(&mut core, None, None, None).unreadable);
        let older = standalone_open(&mut core, Some(r#"{"threads":[]}"#), None, None);
        assert_eq!(older.event, StandaloneEvent::Migrating);
        assert!(older.old_blocks);
        let current = standalone_open(&mut core, Some(r#"{"core":1}"#), None, None);
        assert_eq!(current.event, StandaloneEvent::Loaded);
        assert!(!current.old_blocks);
        let unreadable = standalone_open(&mut core, Some("{"), None, None);
        assert!(unreadable.unreadable && unreadable.old_blocks);
        assert_eq!(unreadable.record.buddies, "[]");
        assert!(unreadable.record.prefs.is_empty());
        assert_eq!(standalone_command(StandaloneRequest { closed: true, ..request("identityImport") }).action, Nothing);
        assert_eq!(standalone_command(StandaloneRequest { uri: Some("/file"), ..request("photo") }).action, Photo);
        assert_eq!(standalone_command(StandaloneRequest { uri: Some("file"), ..request("photo") }).action, Nothing);
        assert_eq!(standalone_command(request("pickImages")).most, 5);
        assert!(standalone_command(request("buddiesKeep")).announce);
        assert!(!standalone_command(StandaloneRequest { quiet: true, ..request("buddiesKeep") }).announce);
    }

    #[test]
    fn a_failed_patch_is_replaced_and_the_base_changes() {
        let mut core = Core::default();
        let base = format!(r#"{{"prefs":{{"theme":"{}"}},"rev":"a"}}"#, "x".repeat(500));
        let first = r#"{"base":"a","changes":{"voice_read":"one"}}"#;
        let file = standalone_read(&mut core, Some(&base), Some(first), None).unwrap();
        assert_eq!(file.prefs[1].value, "one");
        let change = |s: &str| vec![Kept { name: "voice_read".into(), value: s.into() }];
        let patch = standalone_save(&mut core, true, change("two"), None, false, vec![]).unwrap();
        assert_eq!(patch.beside.unwrap().marks.unwrap(), first.replace("one", "two"));
        standalone_failed(&mut core);
        let next = standalone_save(&mut core, true, vec![], None, false, vec![]).unwrap().bytes.unwrap();
        let next = std::str::from_utf8(&next).unwrap();
        let read = standalone_read(&mut core, Some(next), Some(first), None).unwrap();
        assert_eq!(read.prefs[1].value, "two");
        standalone_forget(&mut core);
        assert!(standalone_save(&mut core, true, change("three"), None, false, vec![]).is_none());
    }

    #[test]
    fn an_unpaired_unit_is_neither_erased_nor_confused_with_a_real_replacement() {
        let mut core = Core::default();
        let units = ChoiceUnits { name: "a".into(), units: vec![0xd800u16 as i16] };
        let changed = || vec![Kept { name: "a".into(), value: "�".into() }];
        let old = standalone_save(&mut core, false, changed(), Some("[]".into()), true, vec![units.clone()]).unwrap().text.unwrap();
        assert!(old.contains(r#""a":"\ud800""#));
        assert_eq!(standalone_read(&mut core, Some(&old), None, None).unwrap().halves, [units]);
        let bytes = standalone_save(&mut core, true, changed(), None, false, vec![]).unwrap().bytes.unwrap();
        let clean = String::from_utf8(bytes).unwrap();
        assert!(clean.contains(r#""a":"�""#));
    }

    #[test]
    fn wipe_leaves_other_apps_alone() {
        let ours = standalone_files(
            ["secret-chats.key-shm", "pairing.json", "secret-x.key", "secret-a.key.new", "identity.key", "secret_.key"].map(String::from).to_vec(),
        );
        assert_eq!(ours, ["secret-chats.key-shm", "secret-x.key", "secret-a.key.new", "identity.key"]);
        assert_eq!(standalone_note(Some("removed")).unwrap(), r#"{"prefs":{"acct_note":"removed"}}"#);
        let identity = standalone_identity(None);
        assert_eq!(standalone_identity(identity.write.as_deref()).scalar, identity.scalar);
    }
}
