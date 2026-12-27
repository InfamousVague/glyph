//! The device keeps the open file and the bytes. The core orders the reads and writes.
use super::book::{self, FileFailure};
use super::client::{Answer, Why};
use super::downloads::{self, Do, Downloads, Fault};
use crate::json::Json;
use crate::running::{self, Core};
use crate::spaces::file::File;
use crate::{calls, names, wire};

names! {
    pub enum DownloadStep { Cut, Read, Write, Forget, Hash, Place, Drop, Here, Failed, Moved }
}

wire! {
    pub struct DownloadClose {
        pub delete: bool,
        pub complete: bool,
    }
    pub struct DownloadJob {
        pub step: DownloadStep,
        pub number: i64,
        pub first: i64,
        pub start: i64,
        pub last: i64,
        pub length: i64,
        pub wait: i64,
        pub failure: Option<FileFailure>,
    }
}

pub(super) struct Receiving {
    list: Downloads,
    id: u64,
}

calls! {
    now {
        pub fn download_close(browser: bool, discard: bool, failed: bool) -> DownloadClose {
            DownloadClose { delete: discard && !browser, complete: !failed }
        }
        /// A short read looks offline. A complete response that could not be opened is corrupt.
        pub fn download_status(got: i64, expected: i64, opened: Option<bool>) -> Option<i64> {
            if got != expected {
                return Some(0);
            }
            opened.map(|ok| if ok { 200 } else { -2 })
        }
        /// Parallel reads for this device and its connection.
        pub fn file_readers(call: bool, cores: u32) -> u32 {
            downloads::ways(call, cores as usize) as u32
        }
    }
    turn {
        /// Continue at the last whole chunk already on the device.
        pub fn download_begin(core: &mut Core, handle: u32, file: &str, length: i64, ways: u32) -> bool {
            let Some(file) = Json::read(file).and_then(|json| File::read(&json)) else { return false };
            let mut list = Downloads::new(ways.clamp(1, 4) as usize);
            let id = list.fetch("", &file);
            list.begun(id, Some(length), core.now);
            core.files.receiving.insert(handle, Receiving { list, id });
            drive(core, handle);
            true
        }
        /// Stop without publishing any bytes still on their way.
        pub fn download_end(core: &mut Core, handle: u32) {
            core.files.receiving.remove(&handle);
            wake(core);
        }
        /// How much of the requested range has arrived.
        pub fn download_reading(core: &mut Core, handle: u32, number: i64, got: i64) {
            change(core, handle, |it, now| it.list.reading(number as u64, got, now));
        }
        /// The host has opened a lot or reports why it couldn't.
        pub fn download_came(core: &mut Core, handle: u32, number: i64, status: i64, pause: Option<i64>) {
            let result = match status {
                200 | 206 => Ok(()),
                -2 => Err(Fault::Shut),
                _ => Err(Fault::Relay(Answer { status, pause, ..Default::default() }.read().err().unwrap_or_else(|| Why::Strange.into()))),
            };
            change(core, handle, |it, now| it.list.came(number as u64, result, now));
        }
        /// Finish one ordered write.
        pub fn download_written(core: &mut Core, handle: u32, number: i64, done: bool) {
            change(core, handle, |it, now| it.list.written(number as u64, done, now));
        }
        /// Check the contents before publishing.
        pub fn download_hashed(core: &mut Core, handle: u32, sha: Option<String>) {
            change(core, handle, |it, _| it.list.hashed(it.id, sha.as_deref()));
        }
        /// The checked file has its final name.
        pub fn download_placed(core: &mut Core, handle: u32, done: bool) {
            change(core, handle, |it, _| it.list.placed(it.id, done));
        }
    }
}

fn change(core: &mut Core, handle: u32, f: impl FnOnce(&mut Receiving, i64)) {
    let Some(it) = core.files.receiving.get_mut(&handle) else { return };
    f(it, core.now);
    drive(core, handle);
}

fn drive(core: &mut Core, handle: u32) {
    use DownloadStep as Step;
    let it = &mut core.files.receiving.get_mut(&handle).unwrap().list;
    let done = it.all.first().map_or(0, |it| it.done);
    for action in it.todo() {
        let mut job = DownloadJob { step: Step::Moved, number: 0, first: 0, start: 0, last: 0, length: 0, wait: 0, failure: None };
        job.step = match action {
            Do::Begin(_) | Do::Changed => continue,
            Do::Cut { length, .. } => {
                job.length = length;
                Step::Cut
            }
            Do::Read { number, request, first, .. } => {
                job.number = number as i64;
                job.first = first;
                job.start = request.passed_over(200);
                job.length = request.most();
                job.last = range_end(job.start, job.length);
                job.wait = request.patience();
                Step::Read
            }
            Do::Write { number, .. } => {
                job.number = number as i64;
                Step::Write
            }
            Do::Forget(n) => {
                job.number = n as i64;
                Step::Forget
            }
            Do::Hash(_) => Step::Hash,
            Do::Place(_) => Step::Place,
            Do::Drop(_) => Step::Drop,
            Do::Here(_) => Step::Here,
            Do::Failed(_, fault) => {
                job.failure = Some(match fault {
                    Fault::Relay(no) => book::fail(no),
                    Fault::Shut => FileFailure { status: -2, message: "The file didn't open: it was changed on the way, or isn't whole.".into() },
                    Fault::Different => FileFailure { status: -2, message: "The file came down different from what was added.".into() },
                    Fault::Disk => FileFailure { status: 0, message: "Couldn't save the file.".into() },
                });
                Step::Failed
            }
            Do::Moved => {
                job.length = done;
                Step::Moved
            }
        };
        running::download_do(core, handle, job);
    }
    if core.files.receiving[&handle].list.all.is_empty() {
        core.files.receiving.remove(&handle);
    }
    wake(core);
}

fn wake(core: &mut Core) {
    let soon = core.files.receiving.values().filter_map(|it| it.list.wake()).min();
    match soon {
        None => core.not_later("files.receive"),
        Some(at) => core.later("files.receive", (at - core.now).max(1), |core| {
            let due =
                core.files.receiving.iter().filter(|(_, it)| it.list.wake().is_some_and(|at| at <= core.now)).map(|(&id, _)| id).collect::<Vec<_>>();
            for id in due {
                change(core, id, |it, now| it.list.pass(now));
            }
        }),
    }
}

fn range_end(start: i64, length: i64) -> i64 {
    start.saturating_add(length.saturating_sub(1))
}

#[test]
fn byte_ranges_and_stopped_files_match_the_device() {
    let v: serde_json::Value = serde_json::from_str(include_str!("../../vectors/nearby_host_v1.json")).unwrap();
    for r in v["downloads"].as_array().unwrap() {
        assert_eq!(range_end(r[0].as_i64().unwrap(), r[1].as_i64().unwrap()), r[2].as_i64().unwrap());
    }
    for r in v["finish"].as_array().unwrap() {
        let plan = download_close(r[0].as_bool().unwrap(), r[1].as_bool().unwrap(), r[2].as_bool().unwrap());
        assert_eq!(plan.delete, r[3].as_bool().unwrap());
        assert_eq!(plan.complete, r[4].as_bool().unwrap());
    }
    for r in v["bytes"].as_array().unwrap() {
        if r[2] == false {
            continue;
        }
        let n = r[0].as_i64().unwrap();
        let status = download_status(n, 16, None).or_else(|| download_status(n, 16, r[1].as_bool()));
        assert_eq!(status, r[3].as_i64());
    }
}
