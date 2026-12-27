//! One pass keeps the record and its plan between turns. The device writes each batch
//! to disk before doing the one operation for which the plan is waiting.
mod walk;
use super::send::UploadState;
use super::sync;
use super::sync::{Do, Left, Made, Not, Pass, Record, Said, Seen, Stamp, There, Write};
use crate::json;
use crate::json::Json;
use crate::running::Core;
use crate::text::units;
use crate::{calls, names, wire};

names! {
    pub enum FolderRemoval { Gone, Denied, Send }
    pub enum FolderWatch { Idle, Opening, Retiring, Active }
    pub enum FolderWatchEvent { Need, Attached, Failed, Stop, Gone }
    pub enum FolderCopy { Check, Partial, Whole }
    pub enum FolderWake { Ready, Busy, Again }
    pub enum FolderEvent { Begin, Changed, Over, Stop }
    pub enum FolderStep { Hash, Send, Bring, Remove, Aside, Over }
    pub enum RecordStep { Record, Journal, More }
    pub enum FolderFault { Skip, Taken, Stop }
}

wire! {
    pub struct FolderRecordPaths { pub journal: String, pub temporary: String, }
    pub struct FolderNames { pub bin: String, pub part: String, }
    pub struct FolderChannel<'a> {
        pub seed: &'a str,
        pub kind: &'a str,
    }
    pub struct FolderChoiceEntry {
        pub index: u32,
        pub space: Option<String>,
    }
    pub struct FolderListing {
        pub id: String,
        pub folder: Option<String>,
        pub name: String,
        pub size: i64,
        pub sha: String,
        pub at: i64,
    }
    pub struct FolderSkipCount {
        pub why: String,
        pub count: u32,
    }
    pub struct FolderDefaults {
        pub most: u32,
        pub walk_most: u32,
        pub hold_over: u32,
        pub quiet: i64,
        pub every: i64,
        pub settle: i64,
    }
    pub struct FolderTrigger {
        pub wake: FolderWake,
        pub running: bool,
        pub start: bool,
        pub cancel: bool,
        pub after: Option<i64>,
    }
    pub struct FolderQueued {
        pub up: bool,
        pub chat: bool,
        pub path: Option<String>,
        pub seed: String,
        pub state: UploadState,
    }
    pub struct FolderOutcome {
        pub wait: bool,
        pub stop: bool,
        pub error: Option<String>,
    }
    pub struct FolderChoice {
        pub root: Option<String>,
        pub name: Option<String>,
    }
    pub struct FolderFound {
        pub index: Option<u32>,
        pub refresh: bool,
    }
    pub struct FolderTarget {
        pub index: Option<u32>,
        pub blocked: bool,
    }
    pub struct FolderUpload {
        pub folder: Option<String>,
        pub name: String,
        pub sha: String,
        pub at: i64,
    }
    pub struct FolderJobFile {
        pub index: u32,
        pub hidden: bool,
    }
    pub struct LocalStamp {
        pub size:i64,
        pub modified:i64,
    }
    pub struct LocalEntry {
        pub path:String,
        pub stamp:LocalStamp,
    }
    pub struct DriveEntry {
        pub path:String,
        pub id:String,
        pub size:i64,
        pub sha:String,
        pub at:i64,
    }
    pub struct FolderScan {
        pub here: Vec<LocalEntry>,
        pub blocked: Vec<String>,
        pub unreadable: bool,
        pub capped: bool,
        pub skipped: Vec<String>,
    }
    pub struct FolderInput {
        pub name:String,
        pub root:String,
        pub record:Option<String>,
        pub journal:Option<Vec<u8>>,
        pub here:Vec<LocalEntry>,
        pub there:Vec<DriveEntry>,
        pub blocked:Vec<String>,
        pub unreadable:bool,
        pub capped:bool,
        pub largest:Option<i64>,
        pub free:Option<i64>,
        pub allow:Vec<String>,
        pub keep:Vec<String>,
        pub most:u32,
        pub hold:u32,
    }
    pub struct RecordWrite {
        pub step:RecordStep,
        pub text:String,
    }
    pub struct FolderReport {
        pub up:u32,
        pub down:u32,
        pub both:u32,
        pub removed_here:u32,
        pub removed_there:u32,
        pub held_here:Vec<String>,
        pub held_there:Vec<String>,
        pub skipped:Vec<String>,
        pub capped:bool,
        pub stopped:bool,
    }
    pub struct FolderJob {
        pub folder: Option<String>,
        pub name: String,
        pub writes:Vec<RecordWrite>,
        pub step:FolderStep,
        pub path:String,
        pub id:String,
        pub to:Vec<String>,
        pub over:Option<LocalStamp>,
        pub left:u32,
        pub report:Option<FolderReport>,
    }
    pub struct FolderResult {
        pub step:FolderStep,
        pub stamp:Option<LocalStamp>,
        pub sha:Option<String>,
        pub found:Option<DriveEntry>,
        pub removed:bool,
        pub fault:Option<FolderFault>,
    }
}

impl From<DriveEntry> for There {
    fn from(it: DriveEntry) -> Self {
        Self { path: it.path, id: it.id, size: it.size, sha: it.sha.to_lowercase(), at: it.at }
    }
}
impl From<Stamp> for LocalStamp {
    fn from(it: Stamp) -> Self {
        Self { size: it.size, modified: it.modified }
    }
}
impl From<LocalStamp> for Stamp {
    fn from(it: LocalStamp) -> Self {
        Self { size: it.size, modified: it.modified }
    }
}
impl From<Write> for RecordWrite {
    fn from(it: Write) -> Self {
        let (step, text) = match it {
            Write::Record(s) => (RecordStep::Record, s),
            Write::Journal(s) => (RecordStep::Journal, s),
            Write::More(s) => (RecordStep::More, s),
        };
        Self { step, text }
    }
}

fn pending(state: UploadState) -> bool {
    matches!(state, UploadState::Queued | UploadState::Running)
}

calls! {
    now {
        pub fn folder_record_paths(record: &str) -> FolderRecordPaths {
            FolderRecordPaths { journal: format!("{record}.log"), temporary: format!("{record}.tmp") }
        }
        pub fn folder_names() -> FolderNames {
            FolderNames { bin: sync::BIN.into(), part: sync::PART.into() }
        }
        pub fn folder_part(now: i64, serial: i64) -> String {
            format!("{}{now}-{serial}.part", sync::PART)
        }
        pub fn folder_supported(enabled: bool, web: bool, mac: bool, windows: bool, linux: bool) -> bool {
            enabled && !web && (mac || windows || linux)
        }
        pub fn folder_latest(now: i64, quiet: i64) -> i64 {
            now.saturating_sub(quiet).div_euclid(1000)
        }
        pub fn folder_moved(up: i64, down: i64, here: i64, there: i64) -> i64 {
            up.wrapping_add(down).wrapping_add(here).wrapping_add(there)
        }
        /// Preserve the order in which each reason first appeared in the walk,
        /// the host's skipped operations and the finished pass, respectively.
        pub fn folder_skip_counts(reasons: Vec<String>) -> Vec<FolderSkipCount> {
            let mut seen = std::collections::HashMap::<String, usize>::new();
            let mut counts = Vec::<FolderSkipCount>::new();
            for why in reasons {
                if let Some(&i) = seen.get(&why) {
                    counts[i].count += 1;
                } else {
                    seen.insert(why.clone(), counts.len());
                    counts.push(FolderSkipCount { why, count: 1 });
                }
            }
            counts
        }
        pub fn folder_walk_skips(reasons: Vec<&str>, drive: &str) -> Vec<String> {
            reasons.into_iter().map(|code| match code {
                "Unreadable" => "can't be read".into(),
                "Link" => "a link".into(),
                "TooDeep" => "too deep in folders".into(),
                "StillWritten" => "still being written".into(),
                _ => format!("with a name {drive} can't hold"),
            }).collect()
        }
        pub fn folder_pass_skips(reasons: Vec<&str>, drive: &str, limit: &str) -> Vec<String> {
            reasons.into_iter().map(|code| match code {
                "Capitals" => "with a name that differs only by capitals".into(),
                "NameHere" => format!("with a name {drive} can't hold"),
                "NameThere" => "with a name this computer can't hold".into(),
                "TooBig" => format!("too big (over {limit})"),
                "NoRoom" => format!("with no room left in {drive}"),
                "Changed" => "changed while syncing".into(),
                "TooManyCopies" => "with too many copies beside it".into(),
                "TooManyRemoved" => "with too many removed copies kept".into(),
                "OlderNotYours" => format!("whose older copy in {drive} isn't yours to remove"),
                "OlderNotRemoved" => format!("whose older copy in {drive} couldn't be removed yet"),
                "NotYours" => format!("that aren't yours to remove from {drive}, so they come back"),
                _ => "can't be read or written".into(),
            }).collect()
        }

        pub fn folder_defaults() -> FolderDefaults {
            FolderDefaults {
                most: sync::MOVES_MOST as u32, walk_most: sync::LOOKS_MOST as u32, hold_over: sync::GONE_MOST as u32,
                quiet: sync::QUIET, every: sync::EVERY, settle: sync::SETTLE,
            }
        }

        /// A drive can disappear during async watcher installation. Retire
        /// the late handle before the next pass can attach a replacement.
        pub fn folder_watch(state: FolderWatch, event: FolderWatchEvent, chosen: bool) -> FolderWatch {
            use FolderWatch::*;
            use FolderWatchEvent::*;
            match (state, event) {
                (Idle, Need) if chosen => Opening,
                (Opening, Attached) if chosen => Active,
                (Opening | Retiring, Attached | Failed) => Idle,
                (Opening | Retiring, Gone) => Retiring,
                (Active, Stop | Gone) => Idle,
                _ => state,
            }
        }

        /// A copy is first checked by length. Only a file that carried a
        /// digest needs its local contents read a second time.
        pub fn folder_copy(size: i64, written: i64, sha: &str, digest: Option<&str>) -> FolderCopy {
            use FolderCopy::*;
            match digest {
                _ if size != written => Partial,
                _ if sha.is_empty() => Whole,
                None => Check,
                Some(found) if found == sha.to_lowercase() => Whole,
                Some(_) => Partial,
            }
        }

        /// Recheck both the size and modification time immediately before a
        /// rename. A new file may never displace an existing directory or link.
        pub fn folder_unchanged(was: Option<LocalStamp>, current: Option<LocalStamp>, absent: bool) -> bool {
            match was {
                None => absent,
                Some(was) => current.is_some_and(|it| it.size == was.size && it.modified == was.modified),
            }
        }

        pub fn folder_status(stopped: Option<&str>, here: u32, there: u32, capped: bool, skipped: Vec<FolderSkipCount>) -> String {
            if let Some(why) = stopped { return format!("Stopped: {why}") }
            let held = u64::from(here) + u64::from(there);
            if held > 0 {
                let words = if held == 1 { "file is" } else { "files are" };
                return format!("Waiting for you: {held} {words} gone.")
            }
            let more = if capped { " More next time." } else { "" };
            if skipped.is_empty() { return format!("In step.{more}") }
            let n = skipped.iter().map(|s| u64::from(s.count)).sum::<u64>();
            let left = skipped.iter().map(|s| format!("{} {}", s.count, s.why)).collect::<Vec<_>>().join(", ");
            format!("In step, but for {n} left out ({left}).{more}")
        }

        /// A burst restarts the timer. During a pass all changes coalesce until its end.
        /// Stopping the watch cancels that follow-up without releasing an active pass.
        pub fn folder_trigger(wake: FolderWake, event: FolderEvent, chosen: bool, settle: i64) -> FolderTrigger {
            use FolderEvent::*;
            use FolderWake::*;
            let (wake, start, cancel, after) = match event {
                Begin if chosen && wake == Ready => (Busy, true, true, None),
                Changed if chosen && wake == Ready => (Ready, false, true, Some(settle)),
                Changed if chosen => (Again, false, false, None),
                Over if chosen && wake == Again => (Ready, false, true, Some(settle)),
                Over => (Ready, false, false, None),
                Stop => (if wake == Ready { Ready } else { Busy }, false, true, None),
                _ => (wake, false, false, None),
            };
            FolderTrigger { wake, running: wake != Ready, start, cancel, after }
        }

        /// A restored upload at the same local path may already be going to this drive.
        pub fn folder_pending(queue: Vec<FolderQueued>, path: &str, seed: &str) -> Option<u32> {
            queue.iter().position(|t| t.up && !t.chat && t.path.as_deref() == Some(path) && t.seed == seed && pending(t.state)).map(|i| i as u32)
        }

        /// A transfer removed from the page will never report another change.
        pub fn folder_outcome(state: UploadState, present: bool, error: Option<&str>, name: &str) -> FolderOutcome {
            let wait = present && pending(state);
            let stop = state == UploadState::Waiting;
            let error = match error.unwrap_or_default() {
                _ if wait || state == UploadState::Done => None,
                _ if stop => Some(format!("{name} can't be reached right now.")),
                e if e.starts_with("Too big") => Some("too big".into()),
                e if e.starts_with("Not enough room") => Some(format!("with no room left in {name}")),
                _ => Some("that didn't go up".into()),
            };
            FolderOutcome { wait, stop, error }
        }

        /// With no current choice, find spaces to resume. When checking
        /// conflicts include legacy reservations even for unknown space ids.
        pub fn folder_choices(paths: Vec<&str>, mine: Option<&str>, separator: &str) -> Vec<FolderChoiceEntry> {
            paths.iter().enumerate().filter_map(|(i,&path)| {
                let name = path.rsplit_once(separator).map_or(path, |(_,name)| name);
                let space = folder_choice_space(name);
                let include = match mine {
                    None => space.is_some(),
                    Some(own) => path != own && folder_other_choice(name),
                };
                include.then_some(FolderChoiceEntry {index:i as u32, space})
            }).collect()
        }
        /// A space can be watched by its room id even before its signer is ready.
        /// A chat with the same seed is never a substitute for that Files space.
        pub fn folder_selected(room: &str, channels: Vec<FolderChannel>) -> Option<u32> {
            channels.into_iter().position(|channel| {
                channel.kind == "files" && super::Place::of(channel.seed).is_some_and(|p| p.room == room)
            }).map(|i| i as u32)
        }
        /// The local and relay views of a path always use slash-separated names,
        /// including on Windows. A missing digest must instead be read locally.
        pub fn folder_digest(sha: Option<&str>) -> Option<String> {
            sha.filter(|sha|!sha.is_empty()).map(super::lower)
        }
        pub fn folder_listing(files: Vec<FolderListing>) -> Vec<DriveEntry> {
            files.into_iter().map(|file| {
                let path = if let Some(folder) = file.folder {format!("{folder}/{}",file.name)} else {file.name};
                DriveEntry {id:file.id, path, size:file.size, sha:super::lower(&file.sha), at:file.at}
            }).collect()
        }
        /// A stale cached row is no reason to ask the relay to delete anything.
        pub fn folder_removal(present: bool, permitted: bool) -> FolderRemoval {
            if !present {FolderRemoval::Gone}
            else if !permitted {FolderRemoval::Denied}
            else {FolderRemoval::Send}
        }
        pub fn folder_aside(was: Option<LocalStamp>, current: Option<LocalStamp>, absent: bool) -> bool {
            absent && was == current
        }
        /// Local choices are outside the account. Personal files predate spaces.
        pub fn folder_choice_file(space: Option<&str>) -> Option<String> {
            let Some(space) = space else { return Some("choice.json".into()) };
            ((1..=128).contains(&space.len()) && space.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)))
                .then(|| format!("space-{space}.json"))
        }
        pub fn folder_choice_space(name: &str) -> Option<String> {
            let space = name.strip_prefix("space-")?.strip_suffix(".json")?;
            folder_choice_file(Some(space)).map(|_| space.into())
        }
        /// Even a legacy choice with an unknown space id reserves its folder.
        pub fn folder_other_choice(name: &str) -> bool {
            name == "choice.json" || name.starts_with("space-") && name.ends_with(".json")
        }
        pub fn folder_choice_read(text: &str) -> FolderChoice {
            let j = Json::read(text).unwrap_or(Json::Null);
            let field = |key| j.get_text(key).filter(|s| !s.is_empty());
            FolderChoice { root: field("root"), name: field("name") }
        }
        pub fn folder_choice_write(root: Option<&str>, name: Option<&str>) -> String {
            json!({"root": root.unwrap_or_default()}).and("name", name).to_string()
        }
        pub fn folder_taken(path: &str, others: Vec<&str>, folds: bool) -> bool {
            others.iter().any(|other| sync::overlaps(path, other, folds))
        }
        /// Canonical paths lose trailing separators except for / and a drive root.
        pub fn folder_resolved(path: &str) -> String {
            let mut text = path;
            while text.len() > 1 && text.ends_with(['/', '\\']) {
                let bytes = text.as_bytes();
                if bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' { break }
                text = &text[..text.len() - 1];
            }
            text.into()
        }
        /// The first N files are independent of filesystem enumeration order.
        /// Keep hidden positions so the cap is reported at the same point.
        pub fn folder_order(names: Vec<&str>) -> Vec<FolderJobFile> {
            let mut indexes: Vec<_> = (0..names.len()).collect();
            indexes.sort_by(|&a, &b| units::order(names[a], names[b]));
            indexes.into_iter().map(|i| FolderJobFile { index: i as u32, hidden: sync::is_hidden(names[i]) }).collect()
        }
        /// Never probe a drive path that could escape the chosen folder.
        pub fn folder_probe(paths: Vec<String>) -> Vec<String> {
            paths.into_iter().filter(|s| sync::is_safe(s)).collect()
        }
        pub fn folder_available(limit: i64, used: i64) -> Option<i64> {
            (limit > 0).then(|| sync::unsealed(limit.saturating_sub(used)))
        }
        pub fn folder_parents(root: &str, path: &str) -> Option<Vec<String>> {
            walk::parents(root,path)
        }
        pub fn folder_target(root: &str, paths: Vec<&str>) -> FolderTarget {
            walk::target(root,paths)
        }
        /// A local upload can finish before the list has caught up. Refresh once before giving up.
        pub fn folder_uploaded(files: Vec<FolderUpload>, name: &str, folder: Option<&str>, sha: Option<&str>, refreshed: bool) -> FolderFound {
            let index = files.iter().enumerate().filter(|(_, f)| {
                f.name == name && f.folder.as_deref() == folder && sha.is_none_or(|sha| f.sha.is_empty() || f.sha == sha)
            }).max_by_key(|(i, f)| (f.at, std::cmp::Reverse(*i))).map(|(i, _)| i as u32);
            FolderFound {index,refresh:index.is_none() && !refreshed}
        }
        /// Inspect the entries a pass would resume with, without starting a pass.
        pub fn folder_entries(record: Option<&str>, journal: Option<&[u8]>) -> String {
            Record::read("", record, journal).shown().to_string()
        }
        /// A folder's kept name is tied to the room and the full local path.
        pub fn folder_record(room: &str, root: &str) -> String {
            Record::name(room, root)
        }
    }
    aside {
        /// Walk desktop metadata away from the UI. No contents are opened or changed.
        pub fn folder_scan(root: &str, listed: Vec<String>, latest: i64, limit: u32) -> Option<FolderScan> {
            walk::scan(root, listed, latest, limit)
        }
    }
    turn {
        /// Devices use one signer for all shared spaces. A personal drive
        /// signs separately and therefore has its own allowance.
        pub fn folder_pause(core: &mut Core, drive: Option<&str>, deleting: bool, now: i64) -> i64 {
            core.files.pacing.entry(drive.unwrap_or_default().into()).or_default().pause(deleting, now)
        }
        pub fn folder_begin(core: &mut Core, handle: u32, input: FolderInput) -> FolderJob {
            let record = Record::read(&input.root, input.record.as_deref(), input.journal.as_deref());
            let seen = Seen {
                here: input.here.into_iter().map(|it| (it.path, it.stamp.into())).collect(),
                there: input.there.into_iter().map(Into::into).collect(),
                blocked: input.blocked.into_iter().collect(),
                left: if input.unreadable { vec![Left::Unreadable] } else { Vec::new() },
                capped: input.capped,
                largest: input.largest,
                free: input.free,
            };
            let said = Said { allow: input.allow.into_iter().collect(), keep: input.keep.into_iter().collect() };
            let mut pass = Pass::limited(&input.name, seen, record, &said, input.most as usize, input.hold as usize);
            let job = next(&mut pass);
            core.files.folders.insert(handle, pass);
            job
        }
        pub fn folder_next(core: &mut Core, handle: u32, answer: FolderResult) -> Option<FolderJob> {
            let pass = core.files.folders.get_mut(&handle)?;
            let yes = match answer.fault {
                None => Ok(()),
                Some(FolderFault::Skip) => Err(Not::Left(Left::Unreadable)),
                Some(FolderFault::Taken) => Err(Not::Taken),
                Some(FolderFault::Stop) => Err(Not::Stop),
            };
            let made = answer.stamp.zip(answer.sha.as_ref()).map(|(it, sha)| Made { stamp: it.into(), sha: sha.clone() });
            match answer.step {
                FolderStep::Hash => pass.hashed(answer.sha.as_deref()),
                FolderStep::Send => pass.sent(yes.map(|()| (answer.found.map(Into::into), made))),
                FolderStep::Bring => pass.brought(yes.and_then(|()| made.ok_or(Not::Left(Left::Changed)))),
                FolderStep::Remove => pass.removed(yes.map(|()| answer.removed)),
                FolderStep::Aside => pass.moved(yes),
                FolderStep::Over => pass.stop(),
            }
            Some(next(pass))
        }
        /// The full state supersedes any remaining lines in this batch. A failure
        /// of that replacement itself must stop the pass without another retry.
        pub fn folder_recover(core: &mut Core, handle: u32, failed: RecordStep) -> Option<RecordWrite> {
            if failed == RecordStep::Record {None} else {folder_whole(core,handle)}
        }
        /// A failed journal is replaced by the complete state, before continuing.
        pub fn folder_whole(core: &mut Core, handle: u32) -> Option<RecordWrite> {
            Some(core.files.folders.get_mut(&handle)?.record.whole().into())
        }
        pub fn folder_end(core: &mut Core, handle: u32) {
            core.files.folders.remove(&handle);
        }
    }
}

fn next(pass: &mut Pass) -> FolderJob {
    use FolderStep as Step;
    let mut job = FolderJob {
        folder: None,
        name: String::new(),
        writes: Vec::new(),
        step: Step::Over,
        path: String::new(),
        id: String::new(),
        to: Vec::new(),
        over: None,
        left: 0,
        report: None,
    };
    for action in pass.todo() {
        job.step = match action {
            Do::Keep(it) => {
                job.writes.push(it.into());
                continue;
            }
            Do::Hash(path) => {
                job.path = path;
                Step::Hash
            }
            Do::Send(path) => {
                if let Some((folder, name)) = path.rsplit_once('/') {
                    job.folder = Some(folder.into());
                    job.name = name.into();
                } else {
                    job.name.clone_from(&path);
                }
                job.path = path;
                Step::Send
            }
            Do::Remove(id) => {
                job.id = id;
                Step::Remove
            }
            Do::Bring { id, to, over } => {
                job.id = id;
                job.to = to;
                job.over = over.map(Into::into);
                Step::Bring
            }
            Do::Aside { path, stamp, to } => {
                job.path = path;
                job.to = to;
                job.over = Some(stamp.into());
                Step::Aside
            }
            Do::Over => {
                let r = &pass.report;
                let skipped = r
                    .left
                    .iter()
                    .filter(|(why, _)| *why != Left::Unreadable)
                    .flat_map(|(why, n)| std::iter::repeat_n(format!("{why:?}"), *n))
                    .collect();
                job.report = Some(FolderReport {
                    up: r.up as u32,
                    down: r.down as u32,
                    both: r.both as u32,
                    removed_here: r.removed_here as u32,
                    removed_there: r.removed_there as u32,
                    held_here: r.held_here.clone(),
                    held_there: r.held_there.clone(),
                    skipped,
                    capped: r.capped,
                    stopped: r.stopped,
                });
                Step::Over
            }
        };
    }
    job.left = pass.left() as u32;
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watcher_and_queued_upload_decisions_follow_the_device() {
        let rows = Json::read(include_str!("../../vectors/file_wakes_v1.json")).unwrap();
        for series in rows.get("events").unwrap().list().unwrap() {
            let mut wake = FolderWake::Ready;
            for row in series.list().unwrap() {
                let r = row.list().unwrap();
                let event = match r[0].str().unwrap() {
                    "begin" => FolderEvent::Begin,
                    "over" => FolderEvent::Over,
                    "changed" => FolderEvent::Changed,
                    "stop" => FolderEvent::Stop,
                    _ => unreachable!(),
                };
                let step = folder_trigger(wake, event, true, 201);
                wake = step.wake;
                assert_eq!(step.running, r[1].bool().unwrap());
                assert_eq!(wake == FolderWake::Again, r[2].bool().unwrap());
                assert_eq!(step.start, r[3].bool().unwrap());
                assert_eq!(step.after, r[4].bool().unwrap().then_some(201));
                if step.after.is_some() || step.start || event == FolderEvent::Stop {
                    assert!(step.cancel);
                }
            }
        }
        assert!(!folder_trigger(FolderWake::Ready, FolderEvent::Begin, false, 20).start);
        assert!(folder_trigger(FolderWake::Ready, FolderEvent::Changed, false, 20).after.is_none());
        for row in rows.get("uploads").unwrap().list().unwrap() {
            let state = match row.get_str("state").unwrap() {
                "failed" => UploadState::Failed,
                "waiting" => UploadState::Waiting,
                "done" => UploadState::Done,
                _ => unreachable!(),
            };
            let result = folder_outcome(state, true, row.get_str("error"), "drive");
            assert!(!result.wait);
            assert_eq!(result.stop, state == UploadState::Waiting);
            assert_eq!(result.error.as_deref().unwrap_or("done"), row.get_str("answer").unwrap());
        }
        let job = |chat, seed: &str, state| FolderQueued { up: true, chat, path: Some("local".into()), seed: seed.into(), state };
        let queue = vec![
            job(true, "a", UploadState::Running),
            job(false, "b", UploadState::Queued),
            job(false, "a", UploadState::Waiting),
            job(false, "a", UploadState::Queued),
            job(false, "a", UploadState::Running),
        ];
        assert_eq!(folder_pending(queue, "local", "a"), Some(3));
        assert!(folder_outcome(UploadState::Running, true, None, "").wait);
        assert!(!folder_outcome(UploadState::Running, false, None, "").wait);
    }

    #[test]
    fn read_old_folder_choices_and_write_the_same_bytes() {
        let rows = Json::read(include_str!("../../vectors/file_adapters_v1.json")).unwrap();
        for row in rows.get("folder").unwrap().list().unwrap() {
            let text = row.get_str("text").unwrap();
            let choice = folder_choice_read(text);
            let name = row.get_str("space").and_then(|_| row.get_str("name"));
            assert_eq!((choice.root.as_deref(), choice.name.as_deref()), (row.get_str("root"), name));
            assert_eq!(folder_choice_write(choice.root.as_deref(), name), text);
        }
        assert_eq!(folder_choice_file(None).as_deref(), Some("choice.json"));
        assert_eq!(folder_choice_space("space-our_drive-1.json").as_deref(), Some("our_drive-1"));
        assert!(folder_choice_space("space-../outside.json").is_none());
        assert!(folder_choice_space("space-.json").is_none());
        assert!(folder_other_choice("space-.json"));
        assert!(folder_choice_read(r#"{"root":1}"#).root.is_none());
        assert!(folder_choice_read("{").root.is_none());
    }

    #[test]
    fn walk_the_same_paths_and_never_probe_outside_the_chosen_root() {
        let rows = Json::read(include_str!("../../vectors/file_adapters_v1.json")).unwrap();
        let names = rows.get("names").unwrap().list().unwrap();
        for name in folder_order(names.iter().map(|row| row.get_str("input").unwrap()).collect()) {
            assert_eq!(name.hidden, names[name.index as usize].get("hidden").unwrap().bool().unwrap());
        }
        let order = folder_order(vec!["\u{fffe}", "𝄞", "a"]);
        assert_eq!(order.iter().map(|e| e.index).collect::<Vec<_>>(), [2, 1, 0]);
        let paths = ["a/b", "a/../b", "a//b", "/b", "a\\b", "a/.b", "a/desktop.ini", "aux", "a/b/c/d/e/f/g/h/i/j"];
        assert_eq!(folder_probe(paths.map(str::to_string).to_vec()), ["a/b"]);
        assert!(folder_taken(r"C:\Files\a", vec!["c:/files"], true));
        assert!(!folder_taken("/files/a", vec!["/files/ab"], false));
        assert_eq!(folder_resolved("C:\\\\"), "C:\\");
        assert_eq!(folder_resolved("/"), "/");
        assert_eq!(folder_resolved("/tmp//"), "/tmp");
    }

    #[test]
    fn personal_drives_have_separate_allowances_and_deletions_only_spend_spare_room() {
        let mut core = Core::default();
        for _ in 0..12 {
            assert_eq!(folder_pause(&mut core, None, false, 100), 0);
        }
        assert_eq!(folder_pause(&mut core, Some("personal"), false, 100), 0);
        assert_eq!(folder_pause(&mut core, None, true, 100), 0);
        assert_eq!(folder_pause(&mut core, None, true, 100), 0);
        assert_eq!(folder_pause(&mut core, None, false, 101), 399_999);
    }
}

#[cfg(test)]
mod device_tests {
    use super::*;

    #[test]
    fn names_remain_compatible_with_the_existing_journal_and_hidden_parts() {
        let paths = folder_record_paths("state.json");
        assert_eq!(paths.journal, "state.json.log");
        assert_eq!(paths.temporary, "state.json.tmp");
        assert_eq!(folder_part(42, 3), ".ghost-sync-42-3.part");
        assert_eq!(folder_names().bin, ".ghost-deleted");
        assert_eq!([-1001, -999, 0, 999, 1001, 111222].map(|now| folder_latest(now, 1)), [-2, -1, -1, 0, 1, 111]);
        assert!(folder_supported(true, false, false, false, true));
        assert!(!folder_supported(true, true, true, false, false));
    }

    #[test]
    fn sync_report_preserves_the_first_occurrence_of_each_reason() {
        let counts = folder_skip_counts(["changed", "link", "changed", "blocked", "link", "changed"].map(String::from).into());
        assert_eq!(counts.iter().map(|r| (r.why.as_str(), r.count)).collect::<Vec<_>>(), [("changed", 3), ("link", 2), ("blocked", 1)]);
        assert_eq!(folder_moved(4, 3, 1, 2), 10);
        assert_eq!(
            folder_walk_skips(vec!["Unreadable", "Link", "TooDeep", "StillWritten", "bad"], "Files"),
            ["can't be read", "a link", "too deep in folders", "still being written", "with a name Files can't hold"]
        );
        assert_eq!(
            folder_pass_skips(vec!["TooBig", "OlderNotYours", "NotYours", "bad"], "Files", "37 B"),
            [
                "too big (over 37 B)",
                "whose older copy in Files isn't yours to remove",
                "that aren't yours to remove from Files, so they come back",
                "can't be read or written",
            ]
        );
    }
}
