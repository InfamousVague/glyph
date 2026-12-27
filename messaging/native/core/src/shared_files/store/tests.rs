use super::*;
use std::sync::LazyLock;

static CASES: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../../vectors/file_relay_adapter_v1.json")).unwrap());

fn records(key: &str) -> &'static [Json] {
    CASES.get(key).unwrap().list().unwrap()
}

#[test]
fn reads_and_writes_the_devices_exact_info_and_part_records() {
    for row in records("info") {
        let input = row.get("input").unwrap().to_string();
        let stored = row.get_str("stored").unwrap();
        assert_eq!(files_write_info(files_read_info(&input)), stored);
        let reply = files_relay_reply(FileAnswer { status: 200, body: input.into_bytes(), pause: None }, FileReplyKind::Info);
        assert_eq!(files_write_info(reply.info.unwrap()), stored);
    }
}

#[test]
fn relay_errors_and_delay_headers_retain_the_original_answers() {
    for row in records("response") {
        let status = row.get("status").unwrap().int().unwrap();
        let body = row.get_str("body").unwrap().as_bytes().to_vec();
        let reply = files_relay_reply(FileAnswer { status, body, pause: Some(7) }, FileReplyKind::Other);
        assert_eq!(reply.status, status);
        if let Some(error) = row.get_str("error") {
            assert_eq!(reply.error.unwrap_or_else(|| format!("The files server said {status}.")), error);
        }
        let fields = row.get("ok").unwrap_or(row);
        assert_eq!(reply.seq, fields.get("seq").and_then(Json::whole));
        assert_eq!(reply.have, fields.get("have").and_then(Json::whole));
    }
    for row in records("wait") {
        assert_eq!(files_retry_after(row.get_str("input")), row.get("value").unwrap().int());
    }
    assert_eq!(files_header_extra(16_383), 0);
    assert_eq!(files_header_extra(16_384), 1000);
    let headers = files_http_headers("abc", &[1, 2], 123, Some(&[3, 4]), Some("hash"), 42);
    let fields = headers.iter().map(|h| (h.name.as_str(), h.value.as_str())).collect::<Vec<_>>();
    assert_eq!(
        fields,
        [
            ("authorization", "Ghost abc"),
            ("x-ghost-key", "AQI="),
            ("x-ghost-time", "123"),
            ("x-ghost-sig", "AwQ="),
            ("x-ghost-body-sha256", "hash"),
            ("x-ghost-body-length", "42"),
        ]
    );
}

#[test]
fn partial_and_full_reads_deliver_the_same_interval() {
    for status in [200, 206] {
        let bytes: Vec<_> = (0..32).collect();
        for length in 1..32 {
            let mut skip = files_read_start(status, 7).unwrap();
            let mut left = Some(19);
            let mut got = Vec::new();
            let body = if status == 200 { &bytes[..] } else { &bytes[7..] };
            for piece in body.chunks(length) {
                let slice = files_read_slice(skip, left, piece.len() as i64);
                got.extend_from_slice(&piece[slice.first as usize..slice.until as usize]);
                (skip, left) = (slice.skip, slice.left);
                if left == Some(0) {
                    break;
                }
            }
            assert_eq!(got, bytes[7..26]);
        }
    }
    assert!(files_read_start(404, 10).is_none());
    for input in [r#"{"seq":2}"#, r#"{"ops":[],"seq":1.2}"#, r#"{"ops":[false],"seq":1}"#] {
        let answer = FileAnswer { status: 200, body: input.as_bytes().to_vec(), pause: None };
        assert_eq!(files_relay_reply(answer, FileReplyKind::Log).status, 0);
    }
}

#[test]
fn room_notifications_and_retry_boundaries_are_unchanged() {
    for text in records("ping") {
        let bytes = text.str().unwrap().as_bytes();
        let seq = files_heard(bytes).unwrap().seq.unwrap();
        assert_eq!(files_ping(seq, false).unwrap(), bytes);
        assert!(files_ping(seq, true).is_none());
    }
    assert!(files_heard(br#"{"t":"text","seq":1}"#).is_none());
    assert!(files_heard(br#"{"t":"files","seq":1.2}"#).unwrap().seq.is_none());
    for row in records("refresh") {
        let wait = row.get("waiting").unwrap().bool().unwrap();
        let offline = row.get("status").unwrap().int() == Some(0);
        let elapsed = row.get("elapsed").unwrap().int().unwrap();
        assert_eq!(files_refresh(wait, offline, elapsed), row.get("read").unwrap().bool().unwrap());
    }
}

#[test]
fn initial_roster_notes_only_and_drive_retries_are_scoped_to_the_account() {
    let core = &mut Core::default();
    let rosters =
        |a, b| vec![FileRosterSeen { seed: "a".into(), version: a, manage: true }, FileRosterSeen { seed: "b".into(), version: b, manage: false }];
    let first = files_relay_work(core, 0, rosters(5, 3));
    assert!(first.drive && first.push.is_empty());
    core.now = 599_999;
    let later = files_relay_work(core, 0, rosters(6, 4));
    assert!(!later.drive && later.push == [0]);
    core.now = 600_000;
    let retry = files_relay_work(core, 0, rosters(4, 5));
    assert!(retry.drive && retry.push.is_empty());
    files_drive_kept(core, 0);
    core.now += 600_000;
    assert!(!files_relay_work(core, 0, rosters(6, 5)).drive);
    assert!(files_relay_work(core, 1, vec![]).drive);
    files_drive_kept(core, 0);
    core.now += 600_000;
    assert!(files_relay_work(core, 1, vec![]).drive);
}

#[test]
fn uploaded_name_cache_name_and_copy_boundaries() {
    let rows = Json::read(include_str!("../../../vectors/file_adapters_v1.json")).unwrap();
    for row in rows.get("names").unwrap().list().unwrap() {
        assert_eq!(files_cached_name(row.get_str("input").unwrap()), row.get_str("cached").unwrap());
    }
    assert_eq!(files_upload_name(r"C:\tmp\work.pdf", true, false, None).name, "work.pdf");
    assert_eq!(files_upload_name(r"C:\tmp\work.pdf", false, false, None).name, "C__tmp_work.pdf");
    assert_eq!(files_retain(true, 65 << 20), FileRetention::Move);
    assert_eq!(files_retain(false, 64 << 20), FileRetention::Copy);
    assert_eq!(files_retain(false, (64 << 20) + 1), FileRetention::Skip);
    assert_eq!(files_other_parts(vec!["a", "b", "c"], vec!["b"]), [0, 2]);
}

#[test]
fn released_descriptors_keep_their_byte_order_and_list_rules() {
    let rows = Json::read(include_str!("../../../vectors/file_models_v1.json")).unwrap();
    let mut files = Vec::new();
    let mut measures = Vec::new();
    for row in rows.get("descriptors").unwrap().list().unwrap() {
        let text = row.str().unwrap();
        let file = files_read_descriptor(text, -1).unwrap();
        assert_eq!(files_write_descriptor(file.clone()), text);
        files.push(FileSortKey { name: file.name, mime: file.mime, size: file.size, at: file.at });
        measures.push(FileMeasure { folder: file.folder, size: file.size });
        let bad = text.replace(&"a".repeat(64), &"A".repeat(64));
        assert!(files_read_descriptor(&bad, 0).is_none());
    }
    for (sort, order) in rows.get("orders").unwrap().members() {
        let expected: Vec<_> = order.list().unwrap().iter().map(|n| n.int().unwrap() as u32).collect();
        assert_eq!(files_order(files.clone(), sort), expected);
    }
    let folders: Vec<_> = rows.get("folders").unwrap().list().unwrap().iter().map(|n| n.str().unwrap()).collect();
    let children: Vec<_> = rows.get("children").unwrap().list().unwrap().iter().map(|n| n.str().unwrap()).collect();
    assert_eq!(files_subfolders(folders.clone(), Some("Home")), children);
    let totals = files_totals(measures, folders);
    assert_eq!(totals.bytes, 58);
    assert_eq!(totals.counts.len(), rows.get("counts").unwrap().members().len());
    for entry in totals.counts {
        let counts = rows.get("counts").unwrap().get(&entry.path).unwrap().list().unwrap();
        assert_eq!((entry.files as i64, entry.folders as i64), (counts[0].int().unwrap(), counts[1].int().unwrap()));
    }
}
