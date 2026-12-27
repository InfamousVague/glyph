//! Captured from the Dart adapters at 5be2be49 with synthetic files, fake storage, network answers and a fixed clock.
//! Retain the pre-handoff answers for deltas and the journal, and the saved transfer field captured at 891d5d6.
use super::super::{deals::*, device::*, model::*};
use super::*;
use crate::json::Map;
use std::sync::LazyLock;

static CASES: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/file_store_dart_v1.json")).unwrap());

fn cases(name: &str) -> impl Iterator<Item = &'static [Json]> {
    CASES.get(name).unwrap().list().unwrap().iter().map(|row| row.list().unwrap())
}

fn strings(row: &Json) -> Vec<String> {
    row.list().unwrap().iter().map(|s| s.str().unwrap().to_owned()).collect()
}

fn numbers(row: &Json) -> Vec<i64> {
    row.list().unwrap().iter().map(|s| s.int().unwrap()).collect()
}

#[test]
fn services_preserve_the_relays_prefix_and_escape_each_segment_once() {
    for row in cases("route") {
        let files = files_service(row[1].str().unwrap(), strings(&row[2]), false);
        assert_eq!((files.scheme.as_str(), &files.segments), (row[3].str().unwrap(), &strings(&row[4])));
        let share = files_service(&files.scheme, files.segments, true);
        assert_eq!(share.segments, strings(&row[5]));
        assert_eq!(deal_host(row[6].str().unwrap(), row[7].int().map(|p| p as u32)), row[8].str().unwrap());
    }
    for row in cases("path") {
        let path = files_request_path(row[0].str().unwrap(), "room", row[1].str().unwrap(), "GET");
        let full = row[2].str().unwrap();
        assert_eq!(path.full, full);
        assert_eq!(path.path, full.split('?').next().unwrap());
        assert_eq!(path.query.as_deref(), full.split_once('?').map(|(_, q)| q));
        assert!(!path.signed);
    }
    assert!(files_request_path("/files", "room", "/log?after=1", "POST").signed);
    for row in cases("idle") {
        let pace = files_pace();
        assert_eq!((pace.idle, pace.connect), (row[0].int().unwrap(), row[1].int().unwrap()));
    }
    for row in cases("short") {
        assert_eq!(fetch_reason(row[0].str().unwrap()), row[1].str().unwrap());
    }
    for row in cases("filter") {
        let headers = [row[0].str().unwrap(), "x-id"];
        let sent: Vec<_> = files_fetch_headers(headers.to_vec()).into_iter().map(|i| headers[i as usize]).collect();
        assert_eq!(sent, strings(&row[1]));
    }
}

#[test]
fn share_route_answers_keys_and_headers() {
    for row in cases("end") {
        assert_eq!(deal_end(row[0].str(), 1_712_345_678_901), row[1].int());
    }
    for row in cases("keys") {
        let keys = deal_keys(row[0].str());
        assert_eq!(keys, row[1].str().unwrap());
        let added = deal_key_changed(&keys, "a", Some(&[1, 2, 3]));
        assert_eq!(added, row[2].str().unwrap());
        assert_eq!(deal_key_changed(&added, "a", None), row[3].str().unwrap());
    }
    for row in cases("headers") {
        let headers = deal_headers(&[1, 2, 3], 123, &[4, 5, 6], row[0].str());
        let actual = Json::Map(Map(headers.into_iter().map(|h| (h.name, Json::Text(h.value))).collect()));
        assert_eq!(actual, row[1]);
    }
    for row in cases("reply") {
        let answer = deal_answer(row[0].int().unwrap(), row[1].str().unwrap());
        assert_eq!(answer.error.as_deref(), row[3].str());
        if let Some(text) = row[2].str() {
            assert_eq!(answer.text, text);
        }
    }
}

#[test]
fn relay_manifest_and_display_fields_do_not_change() {
    for row in cases("manifest") {
        let details =
            LinkDetails { title: "My room".into(), from: "Ada".into(), files: vec![row[0].str().unwrap().into()], watermark: true, downloads: true };
        if Json::read(&details.files[0]).unwrap().get_str("id") == Some("unknown") {
            assert!(deal_make("room", &[0; 32], 0, details.clone()).is_none());
        }
        assert_eq!(deal_manifest(details).as_deref(), row[1].str());
    }
    for row in cases("read") {
        let read = deal_description(row[0].str().unwrap());
        let Some(fields) = row[1].list() else {
            assert!(read.is_none());
            continue;
        };
        let read = read.unwrap();
        assert_eq!(read.title, fields[0].str().unwrap());
        assert_eq!(Some(read.watermark), fields[1].bool());
        assert_eq!(Some(read.downloads), fields[2].bool());
        let files = fields[3].list().unwrap();
        assert_eq!(read.files.len(), files.len());
        for (file, pair) in read.files.iter().zip(files) {
            let pair = pair.list().unwrap();
            assert_eq!(file.name, pair[0].str().unwrap());
            assert_eq!(file.size, pair[1].int().unwrap());
        }
    }
}

#[test]
fn batches_replace_old_lines_and_repair_only_the_current_write() {
    use FileJournalEvent::*;
    let batch = |previous, whole, mark| files_journal(previous, Add, Some(FileBatch { mark, whole, tail: true }));
    for row in cases("tail") {
        assert_eq!(files_tail_path(row[0].str().unwrap()), row[1].str().unwrap());
    }
    for row in cases("batch") {
        let first = batch(None, !row[0].is_null(), 1);
        let second = batch(Some(first), !row[1].is_null(), 2);
        assert_eq!(Some(second.mark), row[2].get("n").unwrap().int());
        assert_eq!(if second.reset { row[1].str() } else { row[0].str() }, row[2].get_str("whole"));
        assert_eq!(if second.reset { "two" } else { "onetwo" }, row[2].get_str("tail").unwrap());
    }
    for row in cases("done") {
        let mark = row[0].get("n").unwrap().int().unwrap();
        let whole = row[0].get_str("whole").is_some();
        let tail = !row[0].get_str("tail").unwrap().is_empty();
        let first = files_journal(None, Add, Some(FileBatch { mark, whole, tail }));
        let taken = files_journal(Some(first), Flush, None);
        let later = batch(Some(taken), false, if row[2].bool().unwrap() { mark } else { mark + 1 });
        let event = if row[1].is_null() { Failed } else { Saved };
        let next = files_journal(Some(later), event, Some(FileBatch { mark, whole, tail }));
        assert_eq!(Some(next.retry), row[3].bool());
        let next = files_journal(Some(next), Flush, None);
        assert_eq!(next.rebuild, row[4].get_str("whole").is_some());
        assert_eq!(Some(next.mark), row[4].get("n").unwrap().int());
        assert_eq!(if next.rebuild { "" } else { "next" }, row[4].get_str("tail").unwrap());
    }
}

#[test]
fn stage_an_entire_feed_before_replacing_the_last_good_log() {
    use FileDelta::*;
    for row in cases("feed") {
        let mut log = vec![1, 2, 3];
        let mut staged = vec![5, 6];
        let entries = numbers(&row[3]);
        let after = row[1].int().unwrap();
        let Some(plan) =
            files_delta(row[0].int().map(|i| i as u32), staged.len() as u32, row[2].bool().unwrap(), entries.len() as u32, after, log.len() as i64)
        else {
            assert!(row[4].is_null());
            continue;
        };
        if plan.reset {
            staged.clear();
        }
        match plan.apply {
            Stage | Finish => {
                staged.extend(entries);
                if plan.apply == Finish {
                    log = std::mem::take(&mut staged);
                }
            }
            Splice => {
                log.truncate(after as usize);
                log.extend(entries);
            }
            Same => {}
        }
        let expected = row[4].list().unwrap();
        assert_eq!(log, numbers(&expected[0]));
        assert_eq!(staged, numbers(&expected[1]));
        assert_eq!(matches!(plan.apply, Splice | Finish), expected[2].bool().unwrap());
        assert_eq!(log.len() as i64, expected[3].int().unwrap());
    }
    for row in cases("same") {
        let bit = |flag: i64| u32::from(row[1].int().unwrap() & flag != 0);
        let change = files_list_update(FileListDelta {
            after: row[0].int().unwrap(),
            files: bit(1),
            folders: bit(2),
            entries: bit(4),
            rows: bit(8),
            removed: bit(16),
            added: bit(32),
            lost: bit(64),
            revision: 3 + i64::from(bit(128)),
            previous: 3,
        });
        assert_eq!(Some(change.unchanged), row[2].bool());
    }
}

#[test]
fn operation_shape_and_field_order() {
    use FileOpKind::*;
    for row in cases("op") {
        let text = row[0].str().unwrap();
        let entry = Json::read(text).unwrap();
        let id = entry.get_str("id").unwrap_or_default();
        let folder = entry.get_str("d");
        let written = match entry.get_str("t").unwrap() {
            "add" => file_operation(Add, &entry.get("f").unwrap().to_string(), None),
            "roster" => file_operation(Roster, &entry.get("r").unwrap().to_string(), None),
            "ren" => file_operation(Rename, id, entry.get_str("n")),
            "mv" => file_operation(Move, id, folder),
            "del" => file_operation(Delete, id, None),
            "dir" => file_operation(Folder, folder.unwrap(), None),
            "rmdir" => file_operation(Unfolder, folder.unwrap(), None),
            "mvdir" => file_operation(MoveFolder, folder.unwrap(), entry.get_str("to")),
            _ => panic!("unknown operation"),
        };
        assert_eq!(written.as_deref(), Some(text));
    }
    for row in cases("clear") {
        assert_eq!(file_clear(Some(row[0].str().unwrap().as_bytes())).as_deref(), row[1].str());
    }
    assert_eq!(files_direct(vec![None, Some("a"), Some("a/b"), Some("a")], Some("a")), [1, 3]);
}

#[test]
fn store_counts_roles_and_reconnects() {
    for row in cases("name") {
        let names = row[0].list().unwrap();
        let n = names.len() as u32;
        let mut search = files_author_search(n, None, None);
        while let Some(i) = search.next {
            search = files_author_search(n, Some(i), names[i as usize].str());
        }
        assert_eq!(search.name.as_deref().unwrap_or("me"), row[1].str().unwrap());
    }
    for row in cases("count") {
        let found = row[2].bool().unwrap();
        let view = files_count(found && row[1].bool().unwrap(), found && row[0].bool().unwrap(), 3);
        assert_eq!(view.count.map(i64::from), row[3].int());
        assert_eq!(Some(view.loading), row[4].bool());
    }
    for row in cases("offline") {
        assert_eq!(files_offline(row[0].bool().unwrap()).map(|f| f.message).as_deref(), row[1].str());
    }
    for row in cases("roster") {
        let version = row[1].int().filter(|_| row[0].bool().unwrap());
        assert_eq!(version.is_some(), row[3].bool().unwrap());
        assert_eq!(version.is_some() && !row[2].bool().unwrap() && files_notice(version, 3), row[4].bool().unwrap());
    }
    for row in cases("access") {
        let me = row[0].str();
        assert_eq!(files_edit(me, row[1].bool()), row[3].bool().unwrap());
        assert_eq!(files_edit(me, row[2].bool()), row[4].bool().unwrap());
    }
    for row in cases("wake") {
        let spaces = [(true, true), (false, false), (true, false), (true, true), (false, true)];
        let work = files_circles_ready(spaces.into_iter().map(|(deferred, circle)| DeferredFiles { deferred, circle, waiting: false }).collect());
        assert_eq!(work.into_iter().map(|it| i64::from(it.index)).collect::<Vec<_>>(), numbers(&row[0]));
    }
}

#[test]
fn failures_chat_wait_and_restored_uploads_keep_their_original_explanations() {
    for row in cases("failure") {
        let failure = files_failure(row[0].int().unwrap(), row[1].str().unwrap());
        assert_eq!(Some(failure.status), row[2].int());
        assert_eq!(failure.message, row[3].str().unwrap());
    }
    for row in cases("chat") {
        let state = UploadState::named(row[0].str().unwrap()).unwrap();
        let upload = super::super::send::UploadView {
            handle: 1,
            state,
            retryable: true,
            done: 0,
            blob: None,
            error: row[1].str().map(str::to_owned),
            tries: 1,
        };
        let update = files_chat_update(None, upload, 1, false);
        assert_eq!(update.value.waiting.as_deref(), row[2].str());
        assert_eq!(files_saved_error(state, row[1].str()).as_deref(), row[3].str());
    }
    for row in cases("queue") {
        let mut live = strings(&row[0]);
        let pending = row[1].list().unwrap().iter().filter_map(Json::str).map(str::to_owned).collect::<Vec<_>>();
        let take = files_restore_order(live.clone(), pending.clone());
        live.extend(take.into_iter().map(|i| pending[i as usize].clone()));
        assert_eq!(live, strings(&row[2]));
    }
}

#[test]
fn visible_uploads_and_abandoned_blobs_use_their_own_space() {
    for row in cases("blobs") {
        let seed = row[0].str().unwrap();
        let sources =
            [("a", Some("one")), ("b", Some("two")), ("a", None), ("a", Some("three")), ("b", Some("one")), ("b", Some("two")), ("b", Some(""))];
        let transfers = sources.into_iter().map(|(seed, blob)| FileTransferSeen { seed, blob }).collect();
        let parts = ["one", "two", "three", "", "unheld"];
        let shown = files_space_parts(seed, parts.to_vec(), transfers);
        let held = strings(&row[1]);
        let expected = parts
            .iter()
            .enumerate()
            .filter_map(|(i, part)| (!held.iter().any(|name| name.as_str() == *part)).then_some(i as u32))
            .collect::<Vec<_>>();
        assert_eq!(shown, expected);
        use super::super::screen::{FilePaneUpload, files_visible_uploads};
        let transfers = (0..8).map(|i| FilePaneUpload { seed: if i & 1 != 0 { "a" } else { "b" }, up: i & 2 != 0, chat: i & 4 != 0 }).collect();
        let visible = files_visible_uploads(seed, transfers);
        assert_eq!(visible.into_iter().map(i64::from).collect::<Vec<_>>(), numbers(&row[2]));
    }
}

#[test]
fn transport_failures_are_offline_and_preserve_the_device_explanation() {
    use FileIssue::*;
    for row in cases("transport") {
        let (kind, detail) = match row[0].str().unwrap() {
            "socket" => (Connection, "disconnected"),
            "socketOs" => (Connection, "with os"),
            "http" => (Connection, "broken"),
            "timeout" => (Timeout, ""),
            "secure" => (Secure, ""),
            "keys" => (Keys, ""),
            "stopped" => (Stopped, ""),
            "missing" => (Missing, ""),
            "incomplete" => (Incomplete, ""),
            _ => unreachable!(),
        };
        let failure = files_issue(kind, detail);
        assert_eq!(Some(failure.status), row[1].int());
        assert_eq!(failure.message, row[2].str().unwrap());
    }
    for row in cases("fetch") {
        let failure = files_issue(Fetch, row[0].str().unwrap());
        assert_eq!(Some(failure.status), row[1].int());
        assert_eq!(failure.message, row[2].str().unwrap());
    }
}

#[test]
fn stop_before_decoding_a_thumbnail_outside_its_budget() {
    use FileThumbRoute::*;
    for row in cases("piece") {
        assert_eq!(Some(files_pace().piece), row[0].int());
    }
    for row in cases("thumb") {
        let route = files_thumb_route(row[0].int().unwrap() as u32, row[1].int(), row[2].int().unwrap());
        // The recorded video decoder hands its output to the in-memory path.
        let result = match route {
            Skip => None,
            Disk => Some("disk"),
            Frame | Memory => Some("memory"),
        };
        assert_eq!(result, row[3].str());
        if route == Frame {
            assert_eq!(row[0].int(), Some(1));
            assert!(row[1].is_null());
        }
    }
}

#[test]
fn an_old_signature_is_removed_before_resigning() {
    use super::super::book::file_op_words;
    for row in cases("sign") {
        let input = row[0].str().unwrap();
        let job = file_op_words(input, "room", 1, "", 2, &[]);
        let signed = file_signed(&job.unsigned, &[1, 2, 3]).unwrap();
        let mut full = Json::read(&signed).unwrap().into_map();
        // The recording used a signer that did not add the room binding. Check it separately.
        let binding = full.remove("g").unwrap();
        assert_eq!(binding, crate::json!({"sp":"room","pr":1,"rv":2,"k":"","ph":""}));
        assert_eq!(Json::Map(full).to_string(), row[1].str().unwrap());
        assert!(Json::read(&job.unsigned).unwrap().get("gs").is_none());
    }
}
