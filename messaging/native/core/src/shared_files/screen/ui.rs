//! Device choices for the files screen. The host holds the file handles,
//! picker and widgets. Indices refer to snapshots supplied by that host.
use crate::shared_files::{kinds::Kind, list, model, platform::FileLaunch};
use crate::text::{letters::is_word, units};
use crate::{names, wire};
use std::collections::{HashMap, HashSet};

names! {
    pub enum FileFolderRemoval { Empty, Protected, Contents }
    pub enum FileCacheIssue { None, Both, Usage, Limits, Incomplete }
    pub enum FileCacheReport { Failed, Partial, Saved, Cleared, Busy, Empty }
    pub enum FileCacheChoice { Stay, Confirm, Apply }
    pub enum FileDealAction { Revoke, Enable, Renew }
    pub enum FileDealState { Revoked, Expired, Open, Until }
}
wire! {
    pub struct FileFolderReply<'a> {
        pub tool: &'a str,
        /// Missing executable. A cancellation has a real exit status.
        pub status: Option<i64>,
        pub stdout: &'a str,
    }
    pub struct FileFolderChoice {
        pub run: Option<FileLaunch>,
        pub path: Option<String>,
    }
    pub struct FileFolderBranch {
        pub parent: Option<String>,
        pub children: Vec<String>,
    }
    pub struct FileDriveIndex {
        pub branches: Vec<FileFolderBranch>,
        pub counts: Vec<u32>,
    }
    pub struct FileDriveRows {
        pub open: Vec<String>,
        pub visible: Vec<String>,
    }
    pub struct FilePreviewInfo<'a> {
        pub name: &'a str,
        pub mime: &'a str,
        pub heic: bool,
        pub chat: bool,
        pub ready: bool,
        pub listed: bool,
        pub wide: bool,
        pub save: bool,
        pub share: bool,
    }
    pub struct FilePreviewTools {
        pub gone: bool,
        pub save: bool,
        pub share: bool,
        pub menu: bool,
    }
    pub struct FileUploadTools {
        pub retry: bool,
        pub cancel: bool,
        pub progress: bool,
    }
    pub struct FilePageTools {
        pub add: bool,
        pub pick: bool,
        pub empty: bool,
        pub sort: bool,
    }
    pub struct FileLinkDefaults {
        pub vault: String,
        pub life: String,
        pub watermark: bool,
        pub downloads: bool,
    }
    pub struct FileHeaderTools {
        pub links: bool,
        pub chat: bool,
        pub invite: bool,
        pub settings: bool,
        pub up: bool,
    }
    pub struct FileExternalTools {
        pub warn: bool,
        pub open: bool,
        pub mixer: bool,
        pub play: bool,
    }
    pub struct FileCacheTools {
        pub limits: bool,
        pub downloads: bool,
        pub streams: bool,
    }
    pub struct FileLinkTools {
        pub state: FileDealState,
        pub action: FileDealAction,
        pub views: u32,
    }
}

/// Only a missing executable can fall through to another tool. Dismissing
/// the first dialog must never cause the next one to appear.
pub(super) fn chooser(system: &str, prompt: &str, home: Option<&str>, powershell: &str, reply: Option<FileFolderReply<'_>>) -> FileFolderChoice {
    let mut answer = FileFolderChoice { run: None, path: None };
    if let Some(ref done) = reply {
        if done.status == Some(0) {
            let text = done.stdout;
            let path = text.strip_suffix("\r\n").or_else(|| text.strip_suffix('\n')).unwrap_or(text);
            answer.path = (!path.is_empty()).then(|| path.to_owned());
        }
        if done.status.is_some() || system != "linux" || done.tool != "zenity" {
            return answer;
        }
    }
    // The prompt may contain an untrusted space title. Scripts can contain
    // only letters, numbers and the same punctuation allowed by the old UI.
    let clean: String = prompt.chars().map(|c| if is_word(c) || " ._-".contains(c) { c } else { ' ' }).collect();
    let words = units::trim(&clean);
    let (program, args) = match system {
        "macos" => ("osascript", vec!["-e".into(), format!("POSIX path of (choose folder with prompt \"{words}\")")]),
        "windows" => (
            powershell,
            vec![
                "-NoProfile".into(),
                "-STA".into(),
                "-Command".into(),
                format!(
                    "[Console]::OutputEncoding = [Text.Encoding]::UTF8; Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.FolderBrowserDialog; $d.Description = '{words}'; $d.ShowNewFolderButton = $true; if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {{ [Console]::Out.Write($d.SelectedPath) }}"
                ),
            ],
        ),
        "linux" if reply.is_none() => ("zenity", vec!["--file-selection".into(), "--directory".into(), format!("--title={words}")]),
        "linux" => ("kdialog", vec!["--getexistingdirectory".into(), home.unwrap_or(".").into(), "--title".into(), words.into()]),
        _ => return answer,
    };
    answer.run = Some(FileLaunch { program: program.into(), args });
    answer
}

/// Sort and count once per snapshot. A folder disclosure only reads this index.
pub(super) fn index(folders: Vec<String>, kinds: Vec<u32>) -> FileDriveIndex {
    let mut groups: HashMap<Option<String>, usize> = HashMap::new();
    let mut branches: Vec<FileFolderBranch> = vec![];
    for path in folders {
        let parent = list::parent(&path).map(str::to_owned);
        let i = *groups.entry(parent.clone()).or_insert_with(|| {
            branches.push(FileFolderBranch { parent, children: vec![] });
            branches.len() - 1
        });
        branches[i].children.push(path);
    }
    for group in &mut branches {
        group.children.sort_by_cached_key(|p| crate::shared_files::lower(p).encode_utf16().collect::<Vec<_>>());
    }
    let mut counts = vec![0; Kind::ALL.len()];
    for kind in kinds {
        if let Some(n) = counts.get_mut(kind as usize) {
            *n += 1;
        }
    }
    FileDriveIndex { branches, counts }
}

pub(super) fn sidebar(
    branches: Vec<FileFolderBranch>,
    mut open: Vec<String>,
    show: Option<&str>,
    toggle: Option<&str>,
    refresh: bool,
) -> FileDriveRows {
    let groups: HashMap<_, _> = branches.iter().map(|g| (g.parent.as_deref(), &g.children)).collect();
    if refresh {
        open.retain(|p| groups.contains_key(&Some(p.as_str())));
    }
    if let Some(path) = show {
        for item in model::file_folder_line(path) {
            if !open.contains(&item) {
                open.push(item);
            }
        }
    }
    if let Some(path) = toggle {
        if let Some(i) = open.iter().position(|p| p == path) {
            open.remove(i);
        } else {
            open.push(path.to_owned());
        }
    }
    let expanded: HashSet<_> = open.iter().map(String::as_str).collect();
    let mut visible = vec![];
    let mut pending: Vec<&String> = vec![];
    if let Some(roots) = groups.get(&None) {
        pending.extend(roots.iter().rev());
    }
    let mut seen = HashSet::new();
    while let Some(path) = pending.pop() {
        if !seen.insert(path) {
            continue;
        }
        if expanded.contains(path.as_str())
            && let Some(children) = groups.get(&Some(path.as_str()))
        {
            pending.extend(children.iter().rev());
        }
        visible.push(path.clone());
    }
    FileDriveRows { open, visible }
}
