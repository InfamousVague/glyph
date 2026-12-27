use super::{at, list, number, text, yes};
use crate::json::Json;
use crate::shared_files::device::*;
use crate::shared_files::send::{UploadState, UploadView};
use std::sync::LazyLock;

static DATA: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/files_flush_v1.json")).unwrap());

#[test]
fn pending_lines_replacement_and_disk_failures() {
    use FileJournalEvent::*;
    for series in list(at(&DATA, "series")) {
        let mut previous = None;
        let mut whole = None;
        let mut tail = String::new();
        for event in list(series) {
            let row = list(event);
            let mark = number(&row[1]);
            previous = Some(match text(&row[0]) {
                "stage" => {
                    let write = FileBatch { mark, whole: row[2].str().is_some(), tail: !text(&row[3]).is_empty() };
                    let next = files_journal(previous, Add, Some(write));
                    if next.reset {
                        whole = row[2].str();
                        tail.clear();
                    }
                    tail.push_str(text(&row[3]));
                    next
                }
                "ack" => {
                    let batch = FileBatch { mark, whole: yes(&row[2]), tail: yes(&row[3]) };
                    let next = files_journal(previous, if yes(&row[4]) { Saved } else { Failed }, Some(batch));
                    assert_eq!(next.retry, yes(&row[5]));
                    next
                }
                "flush" => {
                    let next = files_journal(previous, Flush, None);
                    assert_eq!(next.mark, mark);
                    assert_eq!(if next.rebuild { Some("REPAIR") } else { whole }, row[2].str());
                    assert_eq!(if next.rebuild { "" } else { tail.as_str() }, text(&row[3]));
                    whole = None;
                    tail.clear();
                    next
                }
                _ => panic!(),
            });
        }
    }
}

#[test]
fn paged_replacements_require_a_contiguous_prefix() {
    for row in list(at(&DATA, "changes")) {
        let [part, staged, more, entries, after, expected] = list(row) else { panic!() };
        let part = part.int().map(|n| n as u32);
        let patch = files_delta(part, number(staged) as u32, yes(more), number(entries) as u32, number(after), 3);
        if let Some(patch) = patch {
            assert_eq!(patch.reset, part == Some(0));
            assert_eq!(format!("{:?}", patch.apply).to_lowercase(), text(expected));
        } else {
            assert_eq!(text(expected), "error");
        }
    }
}

#[test]
fn unopened_native_queues_and_attachment_notifications() {
    for (bits, expected) in list(at(&DATA, "queue")).iter().enumerate() {
        let route = files_exit_queue(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
        assert_eq!(format!("{route:?}").to_lowercase(), text(expected));
    }
    for row in list(at(&DATA, "chat")) {
        let [state, error, failed, waiting, notify] = list(row) else { panic!() };
        let state = UploadState::ALL.iter().copied().find(|s| format!("{s:?}").to_lowercase() == text(state)).unwrap();
        let upload = UploadView { handle: 1, state, retryable: true, done: 1, blob: None, error: error.str().map(str::to_owned), tries: 1 };
        let old = FileChatProgress { progress: 0.25, waiting: None, retryable: true };
        let got = files_chat_update(Some(old), upload, 4, yes(failed));
        assert_eq!(got.value.waiting.as_deref(), waiting.str());
        assert_eq!(got.notify, yes(notify));
    }
}
