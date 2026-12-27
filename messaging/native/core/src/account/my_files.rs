//! A person's own files go over to the drive of their new keys: each folder, then each file; one is taken off the old drive
//! only once the new one has it, so that a run cut off at any point loses nothing.
use crate::json;
use crate::json::{Json, Map};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub id: String,
    pub name: String,
    pub folder: Option<String>,
    pub size: i64,
}

impl File {
    fn folder_name(&self) -> &str {
        self.folder.as_deref().unwrap_or_default()
    }
}

/// What is on a drive.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drive {
    pub files: Vec<File>,
    pub folders: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Make this folder on the new drive.
    Folder(String),
    /// Put this file of the old drive on the new one, and say so to [`Going::is_going`] once it is on its way.
    Copy(String),
    /// Take this file off the old drive, and say so to [`Going::is_gone`] once it is.
    Delete(String),
}

/// How far that is, as it is kept.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Going {
    /// The files on their way, and those that are over and gone from the old drive.
    going: Vec<String>,
    gone: Vec<String>,
    of: usize,
    is_done: bool,
}

impl Going {
    pub fn read(kept: &Json) -> Self {
        let list = |key: &str| {
            let mut seen = HashSet::new();
            kept.get(key)
                .and_then(Json::list)
                .unwrap_or_default()
                .iter()
                .filter_map(Json::str)
                .filter(|id| seen.insert(*id))
                .map(Into::into)
                .collect()
        };
        let number = kept.get("of").and_then(Json::int).and_then(|it| usize::try_from(it).ok());
        Self { going: list("q"), gone: list("gone"), of: number.unwrap_or(0), is_done: kept.get("done").and_then(Json::bool) == Some(true) }
    }
    pub fn to_json(&self) -> Map {
        let list = |all: &[String]| Json::List(all.iter().map(|it| it.as_str().into()).collect());
        let mut all = json!({"of": self.of as i64, "q": list(&self.going), "gone": list(&self.gone), "copied": self.gone.len() as i64}).into_map();
        if self.is_done {
            all.set("done", true);
        }
        all
    }

    /// What is to be done next, of both drives as they are now. Not to be asked where one of them couldn't be read.
    pub fn next(&mut self, old: &Drive, new: &Drive) -> Vec<Do> {
        self.of = old.files.len() + self.gone.len();
        // The outer folders before those in them.
        let mut folders: Vec<_> = old.folders.iter().filter(|it| !new.folders.contains(it)).collect();
        folders.sort_by_key(|it| it.matches('/').count());
        // Two that look alike may be two files: each is there only once there are as many as here.
        let alike = |all: &Drive, file: &File| {
            all.files.iter().filter(|it| (&it.name, it.size, it.folder_name()) == (&file.name, file.size, file.folder_name())).count()
        };
        let is_there = |file: &File| alike(new, file) >= alike(old, file);
        let step = |file: &File| match is_there(file) {
            true => Some(Do::Delete(file.id.clone())),
            false => Some(Do::Copy(file.id.clone())).filter(|_| !self.going.contains(&file.id)),
        };
        folders.into_iter().cloned().map(Do::Folder).chain(old.files.iter().filter_map(step)).collect()
    }
    pub fn is_going(&mut self, file: &str) {
        if !self.going.iter().any(|id| id == file) {
            self.going.push(file.into());
        }
    }
    pub fn is_gone(&mut self, file: &str) {
        if !self.gone.iter().any(|id| id == file) {
            self.gone.push(file.into());
        }
    }

    /// Whether everything is over, once what there was to do was done. `old`: the drive as it was before that.
    pub fn is_over(&mut self, old: &Drive) -> bool {
        let is_over = old.files.iter().all(|it| self.gone.contains(&it.id));
        self.is_done |= is_over;
        is_over
    }
}

crate::wire! {
    pub struct RecoveryFile {
        pub id: String, pub name: String, pub folder: Option<String>, pub size: i64,
    }
    pub struct RecoveryDrive {
        pub files: Vec<RecoveryFile>, pub folders: Vec<String>,
    }
    pub struct RecoveryFileStep {
        pub id: String, pub copy: bool, pub folder: Option<String>,
    }
    pub struct RecoveryFiles {
        pub total: u32, pub folders: Vec<String>, pub steps: Vec<RecoveryFileStep>,
    }
    pub struct RecoveryCopied {
        pub kept: String, pub done: bool,
    }
}

impl RecoveryDrive {
    fn drive(self) -> Drive {
        let files = self.files.into_iter().map(|it| File { id: it.id, name: it.name, folder: it.folder, size: it.size }).collect();
        Drive { files, folders: self.folders }
    }
}

crate::calls! {
    now {
        pub fn recovery_files(kept: &str, old: RecoveryDrive, next: RecoveryDrive) -> RecoveryFiles {
            let mut it = Going::read(&Json::read(kept).unwrap_or_default());
            let old = old.drive();
            let actions = it.next(&old, &next.drive());
            let folders: HashMap<_, _> = old.files.into_iter().map(|file| (file.id, file.folder)).collect();
            let mut result = RecoveryFiles { total: it.of as u32, folders: vec![], steps: vec![] };
            // Keep the source order even when copies alternate with deletions.
            // If a fetch fails, the earlier confirmed removals have already run.
            for step in actions {
                match step {
                    Do::Folder(name) => result.folders.push(name),
                    Do::Copy(id) => result.steps.push(RecoveryFileStep { folder: folders[&id].clone(), id, copy: true }),
                    Do::Delete(id) => result.steps.push(RecoveryFileStep { id, copy: false, folder: None }),
                }
            }
            result
        }
        pub fn recovery_copied(kept: &str, old: RecoveryDrive, queued: Vec<&str>, gone: Vec<&str>) -> RecoveryCopied {
            let mut it = Going::read(&Json::read(kept).unwrap_or_default());
            let old = old.drive();
            it.of = old.files.len() + it.gone.len();
            for id in queued { it.is_going(id); }
            for id in gone { it.is_gone(id); }
            let done = it.is_over(&old);
            // The progress map may contain fields from another client.
            let mut progress = Json::read(kept).unwrap_or_default().into_map();
            for (key, value) in it.to_json().0 { progress.set(&key, value); }
            RecoveryCopied { kept: Json::from(progress).to_string(), done }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::install::account_choice_pieces;
    use crate::account::roster::{EntryAsk, EntryWaiting, entry_answer_result};
    use serde_json::Value;

    fn recorded() -> Value {
        serde_json::from_str(include_str!("../../vectors/account_files_dart_v1.json")).unwrap()
    }

    #[test]
    fn partial_recovery_keeps_dart_order_and_progress() {
        let expected = recorded();
        let file = |id: &str, folder: Option<&str>, size| RecoveryFile { id: id.into(), name: id.into(), folder: folder.map(str::to_owned), size };
        let old = RecoveryDrive {
            folders: vec!["Work/Jan".into(), "Work".into()],
            files: vec![file("a", None, 9), file("b", Some("Work"), 10), file("c", Some("Work/Jan"), 11), file("q", None, 5)],
        };
        let new = RecoveryDrive { folders: vec![], files: vec![old.files[0].clone(), old.files[2].clone()] };
        let kept = r#"{"q":["q","q"],"gone":["z","z"],"old":3}"#;
        let plan = recovery_files(kept, old.clone(), new);
        assert_eq!(plan.total, 5);
        let mut steps: Vec<_> = plan.folders.iter().map(|f| serde_json::json!(["folder", f])).collect();
        for step in plan.steps {
            steps.push(if step.copy { serde_json::json!(["copy", step.id, step.folder]) } else { serde_json::json!(["delete", step.id]) });
        }
        assert_eq!(expected["steps"], serde_json::json!(steps));
        let copied = recovery_copied(kept, old, vec!["b", "b"], vec!["a", "c", "c"]);
        assert_eq!(expected["kept"], serde_json::from_str::<Value>(&copied.kept).unwrap());
        assert_eq!(expected["done"], copied.done);
    }

    #[test]
    fn account_pieces_and_unanswered_requests() {
        let expected = recorded();
        let ids = ["a", "b", "c"].map(String::from).to_vec();
        assert_eq!(expected["pieces"], serde_json::json!(account_choice_pieces(ids, vec![0, 1, 2])));
        for i in 0..3 {
            let asks = ["a", "b"]
                .map(|request| EntryAsk {
                    request: request.into(),
                    by: String::new(),
                    name: String::new(),
                    platform: String::new(),
                    at: 100,
                    until: None,
                })
                .to_vec();
            let was = EntryWaiting { asks, answered: vec![] };
            let now = entry_answer_result(was.clone(), "a", i == 2, 100).unwrap_or(was);
            let pending = now.asks.into_iter().map(|a| a.request).collect::<String>();
            assert_eq!(expected["answers"][i], pending);
        }
    }
}
