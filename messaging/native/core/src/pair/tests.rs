use super::*;
use crate::files::{hex, unhex};
use crate::running::tests::Device;
use crate::time::MINUTE;
use phone::*;
use texts::*;

#[test]
fn both_ends_match_the_recorded_pairing_and_frames() {
    let v = Json::read(include_str!("../../vectors/desk_vectors.json")).unwrap();
    let field = |k| v.get_str(k).unwrap();
    let bytes = |k| unhex(field(k)).unwrap();
    let input = |k| unhex(v.get("input").unwrap().get_str(k).unwrap()).unwrap();
    let offer = Offer::read(field("offerText")).unwrap();
    assert_eq!(offer.as_text(true), field("offerLink"));
    assert_eq!(Offer::read(field("offerLink")).unwrap().as_text(false), field("offerText"));
    let secret = input("secret");
    let desk = outside::agree(&input("deskPrivate"), &bytes("phonePublic"), &secret).unwrap();
    let phone = outside::agree(&input("phonePrivate"), &bytes("deskPublic"), &secret).unwrap();
    assert!(crate::crypto::same(&desk, &phone) && hex(&phone) == field("pairKey"));
    assert_eq!(generation(&desk), field("gen"));
    assert_eq!(code(&desk), field("code"));
    for (key, who, channel, token) in [(&desk[..], "id", "relayChannel", "relayToken"), (&secret[..], "pairingId", "pairingChannel", "pairingToken")]
    {
        let info = Json::read(&outside::pair_relay(key, false, &offer.relay).unwrap()).unwrap();
        assert_eq!(info.get_str("id"), Some(field(who)));
        assert_eq!(info.get_str("channel"), Some(field(channel)));
        assert!(info.get("hello").unwrap().get_str("auth") == Some(field(token)));
    }
    let mut pair = vec![];
    for (phone, own, peer) in [(false, "deskEphemeral", "phoneEphemeralPublic"), (true, "phoneEphemeral", "deskEphemeralPublic")] {
        let (channel, next) = Channel::open(phone, &desk, &input(own), &bytes(peer), &input("deskNonce"), &input("phoneNonce")).unwrap();
        assert!(hex(&next) == field("nextLink"));
        assert_eq!(generation(&next), field("nextGen"));
        pair.push(channel);
    }
    for frame in v.get("frames").unwrap().list().unwrap() {
        let send = usize::from(frame.get_str("from") == Some("phone"));
        let m = Json::read(frame.get_str("text").unwrap()).unwrap();
        let sealed = pair[send].seal(&m).unwrap();
        assert!(hex(&sealed[1..]) == frame.get_str("sealed").unwrap());
        assert!(pair[1 - send].read(&sealed).as_ref() == Some(&m));
        assert!(pair[1 - send].read(&sealed).is_none());
    }
}

#[test]
fn stamps_match_the_device() {
    let examples = Json::read(include_str!("../../vectors/desk_stamp_v1.json")).unwrap();
    for v in examples.list().unwrap() {
        let m = v.get("m").unwrap().to_string();
        assert_eq!(pair_stamp(&m).as_deref(), v.get_str("s"));
        let answer = Json::read(&pair_stamped(v.get_str("s"), &m).unwrap()).unwrap();
        assert!(answer.get("same").unwrap().is_one())
    }
}

#[test]
fn android_pair_admit_keeps_the_endpoint_between_the_line_and_frame() {
    use crate::wire::{In, Out, Put, Take};

    let endpoint = PairEndpoint { local: true, name: "desk", app: "A", how: "both" };
    let mut out = Out::default();
    7u32.put(&mut out);
    endpoint.put(&mut out);
    b"hi".as_slice().put(&mut out);

    // DeskSession.step and receive write a little-endian line, a flag, three texts, then the frame.
    let bytes = b"\x07\0\0\0\x01\x04\0\0\0desk\x01\0\0\0A\x04\0\0\0both\x02\0\0\0hi";
    assert_eq!(out.0.as_slice(), bytes);
    let mut input = In::new(bytes);
    assert_eq!(u32::take(&mut input), Some(7));
    assert_eq!(PairEndpoint::take(&mut input), Some(endpoint));
    assert_eq!(<&[u8]>::take(&mut input), Some(b"hi".as_slice()));
    assert!(input.finished());
}

fn frame(core: &mut Core, step: &PairStep) -> PairStep {
    pair_frame(core, 1, &step.frames[0])
}

fn connect(desk: &mut Core, phone: &mut Core, key: Option<&[u8]>, link: Option<&[u8]>, next: Option<&[u8]>) -> PairStep {
    let computer = PairEndpoint { local: true, name: "desk", app: "1", how: "both" };
    let device = PairEndpoint { local: true, name: "phone", app: "1", how: "local" };
    let init = pair_dial(desk, 1, computer, key, link);
    let response = pair_accept(phone, 1, device, &init.frames[0], key, None, next);
    let ready = frame(desk, &response);
    frame(phone, &ready)
}

#[test]
fn both_confirm_then_a_send_and_a_change_of_keys() {
    let (desk, phone) = (&mut Core::default(), &mut Core::default());
    let offer = pair_offer(desk, "computer", "both", "wss://relay").unwrap();
    assert!(pair_scan(phone, &offer, Some("local")));
    let back = connect(desk, phone, None, None, None);
    let ready = frame(desk, &back);
    assert_eq!(ready.state.unwrap().code, back.state.unwrap().code);
    assert!(pair_request(desk, 1, "send", None, 20_000).frames.is_empty());
    let mine = pair_confirm(desk, 1);
    assert!(pair_material(desk, 1).is_none());
    frame(phone, &mine);
    let theirs = pair_confirm(phone, 1);
    for f in theirs.frames {
        pair_frame(desk, 1, &f);
    }
    let key = pair_material(desk, 1).unwrap();
    assert!(pair_material(phone, 1).unwrap() == key);
    for it in [&mut *desk, &mut *phone] {
        assert!(!pair_stored(it, 1, true).state.unwrap().pairing)
    }
    let req = pair_request(desk, 1, "conversations", None, 20_000);
    assert!(frame(phone, &req).message.is_some());
    let reply = pair_answer(phone, 1, 1, "[]", None);
    assert!(frame(desk, &reply).message.is_some());
    assert!(frame(desk, &reply).state.is_none());
    pair_close(phone, 1);
    let hold = connect(desk, phone, Some(&key), None, None);
    assert!(hold.frames.is_empty());
    assert_eq!(hold.state.unwrap().save, PairSave::Hold);
    let next = pair_material(phone, 1).unwrap();
    let ready = pair_stored(phone, 1, true);
    let write = frame(desk, &ready);
    assert!(write.frames.is_empty());
    assert_eq!(write.state.unwrap().save, PairSave::Link);
    assert!(pair_material(desk, 1).unwrap() == next);
    let changed = pair_stored(desk, 1, true);
    assert_eq!(frame(phone, &changed).state.unwrap().save, PairSave::Promote);
    assert!(pair_stored(phone, 1, true).state.unwrap().live);
    assert!(choose(&key, Some(&next), None, None).is_none());
    assert!(choose(&key, None, Some(&next), Some(&generation(&next))).unwrap().1);
    assert!(choose(&key, None, Some(&next), None).is_some());
}

#[test]
fn interrupted_rotation_does_not_acknowledge_an_unsaved_key() {
    let (desk, phone) = (&mut Core::default(), &mut Core::default());
    let key = [1; 32];
    connect(desk, phone, Some(&key), None, None);
    let ready = pair_stored(phone, 1, true);
    frame(desk, &ready);
    let end = pair_stored(desk, 1, false);
    assert!(end.state.is_none() && end.frames.is_empty());
    let next = pair_material(phone, 1);
    assert!(next.is_none());
}

#[test]
fn old_hello_and_refusal_on_different_routes() {
    let (desk, phone) = (&mut Core::default(), &mut Core::default());
    let key = [2; 32];
    let endpoint = |local, name| PairEndpoint { local, name, app: "", how: "both" };
    let mut ask = pair_dial(desk, 1, endpoint(true, "desk"), Some(&key), None);
    let mut old = greeting(&ask.frames[0]).unwrap().into_map();
    old.remove("r");
    let reply = pair_accept(phone, 1, endpoint(true, "phone"), &hello(old.into()), Some(&key), None, None);
    let back = frame(phone, &frame(desk, &reply));
    assert!(frame(desk, &back).state.unwrap().live);
    desk.now = 20_000;
    let ping = pair_due(desk, 1);
    frame(desk, &frame(phone, &ping));
    assert!(pair_state(desk, 1).unwrap().live);
    pair_close(desk, 1);
    for local in [true, false] {
        ask = pair_dial(desk, 1, endpoint(local, "desk"), Some(&key), None);
        let reply = pair_accept(phone, 2, endpoint(local, "phone"), &ask.frames[0], None, None, None);
        assert_eq!(frame(desk, &reply).refused, !local);
    }
}

#[test]
fn limits_and_the_two_piece_upload_window() {
    let core = &mut Core::default();
    let id = "01234567";
    let bytes = (0..2 * PIECE + 9).map(|n| n as u8).collect::<Vec<_>>();
    let put =
        |core: &mut Core, args: &str| Json::read(&pair_phone(core, "desk", "put", args, None)).unwrap().get("r").and_then(|r| r.get("have")?.int());
    let first = pair_put(id, &bytes, 0, true);
    assert_eq!(put(core, &first[0]), Some(PIECE as i64));
    let both = pair_put(id, &bytes, PIECE as i64, true);
    assert_eq!(put(core, &both[1]), Some(PIECE as i64));
    assert!(pair_take(core, "desk", id).is_none());
    assert_eq!(put(core, &both[0]), Some(bytes.len() as i64));
    assert!(pair_take(core, "other", id).is_none());
    assert!(pair_take(core, "desk", id).unwrap() == bytes);
    assert!(pair_take(core, "desk", id).is_none());
    assert_eq!(put(core, &first[0]), Some(PIECE as i64));
    core.now = 5 * MINUTE + 1;
    assert_eq!(put(core, &both[0]), None);
    let send = r#"{"body":"a","addresses":["1"],"key":"k1"}"#;
    assert!(pair_phone(core, "desk", "send", send, None).contains("method"));
    assert!(pair_phone(core, "desk", "send", send, None).contains("wait"));
    pair_sent(core, "k1");
    assert!(pair_phone(core, "desk", "send", send, Some(-123)).contains("again"));
}

#[test]
fn the_list_is_whole_before_it_is_kept_and_the_same_send_waits_for_reconnection() {
    let mut device = Device::new([]);
    let d = &mut device.core;
    pair_texts(d, "{}");
    let rows = r#"[{"id":4,"unread":true,"date":42,"people":[{"address":"+1 (555) 000-1000"}]},{"id":4,"date":4}]"#;
    pair_list(d, rows, false);
    assert!(pair_keep_list(d).is_none());
    pair_list(d, rows, true);
    assert_eq!(pair_ahead(d), vec![4]);
    assert_eq!(pair_mark(d, 4, false), r#"{"4":42}"#);
    assert!(pair_owe_read(d, 4, r#"{"unread":true,"date":42}"#));
    assert!(!pair_owe_read(d, 4, r#"{"unread":true,"date":43}"#));
    assert_eq!(pair_queue(d, "k", vec!["5550001000".into()], "waiting"), Some(4));
    assert_eq!(pair_flush(d, None, false), pair_flush(d, None, false));
    assert!(pair_messages(d, 4, None).contains("waiting"));
    assert_eq!(pair_messages(d, 4, Some(100)), "[]");
    pair_flush(d, Some("k"), false);
    assert_eq!(pair_messages(d, 4, None), "[]");
    assert!(pair_read(d, 4, 10, false).wait);
    assert_eq!(pair_list(d, "[]", true), [4]);
}

#[test]
fn a_linked_phone_adds_texts_without_taking_over_username_delivery() {
    use PairDeskFinish::*;
    use PairDeskSource::{Own, Phone as Linked, Skip};
    let d = &mut Core::default();
    for (method, first, finish, value, side) in [
        ("conversations", Linked, Append, "[]", "both"),
        ("searchContacts", Linked, Append, "[]", "both"),
        ("e2eList", Linked, AppendPeers, "[]", "both"),
        ("conversationsPage", Linked, Page, r#"{"items":[],"next":null}"#, "both"),
        ("archivedCount", Linked, Count, "0", "both"),
        ("deleteThreads", Skip, Divide, "null", "both"),
        ("setOpenThread", Own, AlsoPhone, "null", "both"),
        ("status", Own, Status, r#"{"phone":true,"sms":true}"#, "own"),
        ("netSmsAvailable", Skip, Answer, "false", "own"),
        ("netSmsDrain", Skip, Answer, "[]", "own"),
    ] {
        assert_eq!(pair_desk_plan(method), Some(PairDeskPlan { first, finish, value: value.into() }), "{method}");
        assert_eq!(pair_route(d, method, "{}"), side);
    }
    assert!(services::pair_own_page(None));
    assert!(services::pair_own_page(Some(0)));
    assert!(!services::pair_own_page(Some(2)));
    assert!(pair_desk_plan("send").is_none());
    assert_eq!(pair_route(d, "send", r#"{"addresses":["@ann"]}"#), "own");
    assert_eq!(pair_route(d, "send", r#"{"addresses":["+15550100"]}"#), "phone");
}

#[test]
fn missing_phone_rows_only_remove_messages_once_the_list_is_loaded() {
    let d = &mut Core::default();
    assert!(pair_rows(d, 1, "[1]", 120, false, None));
    assert_eq!(pair_changed(d, 1, None), "");
    assert_eq!(pair_messages(d, 1, None), "[1]");
    assert_eq!(pair_changed(d, 1, Some(r#"{"id":1}"#)), "read");
    assert_eq!(pair_changed(d, 1, None), "gone");
    assert_eq!(pair_messages(d, 1, None), "[]");
    assert!(pair_order(d).is_empty());
}

#[test]
fn replay_retains_offline_work_and_advances_past_refusals() {
    use PairReconnect::*;
    use PairReplayStatus::*;
    assert_eq!(pair_reconnect(), [Capabilities, Sends, Reads, Invalidate, Notify]);
    assert_eq!(pair_replay(Offline), PairReplayPlan { advance: false, failed: false });
    assert_eq!(pair_replay(Refused), PairReplayPlan { advance: true, failed: true });
    assert_eq!(pair_replay(Accepted), PairReplayPlan { advance: true, failed: false });
}

#[test]
fn one_full_retry_keeps_the_original_revision_and_respects_quiet_reads() {
    let d = &mut Core::default();
    let page = |n: i64| Json::List((n..n + 80).rev().map(|i| json!({"kind":"sms","id":i,"date":i})).collect()).to_string();
    pair_rows(d, 1, &page(1), 120, false, None);
    pair_stale(d, Some(1));
    let read = pair_read(d, 1, 120, false);
    assert!(read.window);
    assert_eq!(read.limit, 40);
    let first = pair_fetched(d, 1, read.clone(), &page(101), false, false);
    assert!(!first.accepted && !first.notify && first.record.is_none());
    assert_eq!(first.retry_limit, Some(120));
    let bad = pair_fetched(d, 1, read.clone(), "null", true, false);
    assert!(!bad.accepted && bad.retry_limit.is_none());
    pair_stale(d, Some(1));
    let full = pair_fetched(d, 1, read, &page(101), true, false);
    assert!(full.accepted && full.notify && full.record.is_some() && full.retry_limit.is_none());
    let newer = pair_read(d, 1, 120, false);
    assert!(newer.limit > 0);
    let quiet = pair_fetched(d, 1, newer.clone(), "[2]", true, true);
    assert!(quiet.accepted && !quiet.notify && quiet.record.is_some());
    let same = pair_fetched(d, 1, newer, "[2]", true, false);
    assert!(same.accepted && !same.notify && same.record.is_none());
}

#[test]
fn windows_only_join_at_an_overlap() {
    let d = &mut Core::default();
    let page = |n: i64| Json::List((n..n + 40).rev().map(|i| json!({"kind":"sms","id":i,"date":i})).collect()).to_string();
    pair_rows(d, 1, &page(1), 120, false, None);
    assert!(!pair_rows(d, 1, &page(100), 120, true, None));
    assert!(pair_rows(d, 1, &page(20), 120, true, None));
    assert_eq!(Json::read(&pair_messages(d, 1, None)).unwrap().list().unwrap().len(), 59);
    let sealed = outside::pair_cache(&[1; 32], b"[]").unwrap();
    assert_eq!(outside::pair_recall(&[1; 32], &sealed).unwrap(), b"[]");
    assert!(outside::pair_recall(&[2; 32], &sealed).is_none());
}

#[test]
fn a_malformed_phone_cursor_does_not_truncate_the_mirror() {
    let mut device = Device::new([]);
    let d = &mut device.core;
    pair_texts(d, "{}");
    pair_list(d, r#"[{"id":9}]"#, true);
    pair_page(d, None).unwrap();
    assert!(pair_page(d, Some(r#"{"items":[{"id":1}],"next":"1"}"#)).is_none());
    assert_eq!(pair_order(d), [9]);
    pair_page(d, None).unwrap();
    let done = pair_page(d, Some(r#"{"items":[{"id":2}],"next":null}"#)).unwrap();
    assert!(done.ask.is_none());
    assert_eq!(pair_order(d), [2]);
}

#[test]
fn only_a_complete_read_can_replace_the_conversation_list() {
    let mut device = Device::new([]);
    let d = &mut device.core;
    pair_texts(d, "{}");
    pair_list(d, r#"[{"id":9}]"#, true);
    let first = pair_page(d, None).unwrap();
    assert_eq!(first.ask.as_deref(), Some(r#"{"limit":250,"offset":0,"pinned":true}"#));
    let next = pair_page(d, Some(r#"{"items":[{"id":1,"date":8,"archived":true}],"next":1}"#)).unwrap();
    assert_eq!(next.ask.as_deref(), Some(r#"{"limit":250,"offset":1,"pinned":false}"#));
    assert_eq!(pair_order(d), [9]);
    pair_stale(d, None);
    let done = pair_page(d, Some(r#"{"items":[{"id":1,"date":7},{"id":2,"date":10}]}"#)).unwrap();
    assert!(done.changed && done.ask.is_none());
    assert_eq!(done.gone, [9]);
    assert_eq!(pair_order(d), [2, 1]);
    assert_eq!(pair_visible(d, true, 0), r#"[{"id":1,"date":8,"archived":true}]"#);
    assert_eq!(pair_visible(d, false, 10), "[]");
    let index = pair_index(d);
    assert!(index.whole && !index.current && index.archived == 1);
}

#[test]
fn stale_responses_and_late_disk_completions_cannot_hide_new_rows() {
    let mut device = Device::new([]);
    let d = &mut device.core;
    pair_texts(d, "{}");
    assert_eq!(pair_open_read(d, 7, None, true, false), PairOpenRead { wait_for: None, refresh: false, local_limit: Some(300) });
    assert_eq!(pair_open_read(d, 7, Some(12), false, false).wait_for, Some(12));
    let read = pair_read(d, 7, 10, false);
    pair_stale(d, Some(7));
    let a = pair_arrival(d, 7, "[1]", read.want, false, read.revision);
    assert!(a.record.is_some());
    assert!(pair_open_read(d, 7, Some(10), false, true).refresh);
    assert!(!pair_open_read(d, 7, Some(10), false, false).refresh);
    let again = pair_read(d, 7, 10, false);
    assert!(again.limit > 0);
    let b = pair_arrival(d, 7, "[2]", again.want, false, again.revision);
    assert!(!pair_saved(d, 7, a.revision));
    assert!(pair_saved(d, 7, b.revision));
    assert_eq!(pair_read(d, 7, 10, false).limit, 0);
    pair_edited(d, Some(7));
    let edit = pair_read(d, 7, 10, false);
    assert!(edit.wait);
    let same = pair_arrival(d, 7, "[2]", edit.want, false, edit.revision);
    assert!(!same.retry && same.record.is_none());
    assert_eq!(pair_messages(d, 7, None), "[2]");
}

#[test]
fn an_old_read_receipt_cannot_mark_a_newer_text_as_seen() {
    let mut device = Device::new([]);
    let d = &mut device.core;
    pair_texts(d, "{}");
    pair_list(d, r#"[{"id":4,"unread":true,"date":42}]"#, true);
    let mark = pair_mark_here(d, 4);
    assert!(mark.changed);
    assert_eq!(mark.record, r#"{"4":42}"#);
    assert_eq!(pair_read_debts(d), [4]);
    pair_list(d, r#"[{"id":4,"unread":true,"date":43}]"#, false);
    assert_eq!(pair_receipted(d, 4), "{}");
    assert!(pair_cached(d, 4).unwrap().contains(r#""unread":true"#));
}

#[test]
fn windowed_transfers_wait_for_a_whole_first_chunk_and_confirm_both() {
    let n = PIECE as i64;
    let batch = pair_upload_batch(2 * n + 1, 0, true).unwrap();
    assert!(batch.window);
    assert_eq!(batch.ranges, [PairRange { start: 0, end: n }]);
    assert!(!pair_upload_batch(2 * n, 0, true).unwrap().window);
    assert!(pair_upload_batch(0, 0, true).is_none());
    assert!(pair_upload_batch(12 * 1024 * 1024 + 1, 0, true).is_none());
    let next = pair_upload_batch(2 * n + 1, n, true).unwrap();
    assert_eq!(next.ranges, [PairRange { start: n, end: 2 * n }, PairRange { start: 2 * n, end: 2 * n + 1 }]);
    let receipt = |have| json!({"have":have}).to_string();
    assert_eq!(pair_uploaded(next.clone(), vec![receipt(2 * n), receipt(n)]), None);
    assert_eq!(pair_uploaded(next, vec![receipt(2 * n + 1), receipt(n)]), Some(2 * n + 1));
    assert_eq!(pair_part_offsets(n, 2 * n + 1, n, true, 1, false), [n, 2 * n]);
    assert_eq!(pair_part_offsets(n, 2 * n + 1, n, true, 1, true), [n]);
    assert_eq!(pair_part_offsets(n, 2 * n + 1, n - 1, true, 1, false), [n]);
    assert!(pair_part_valid(0, None, 0, 0, false));
    assert!(!pair_part_valid(0, None, n, 0, false));
    assert!(!pair_part_valid(n, Some(2 * n + 1), 2 * n, n, true));
    assert!(!pair_part_valid(n, Some(2 * n + 1), 2 * n + 1, n - 1, true));
    assert!(pair_part_valid(n, Some(2 * n + 1), 2 * n + 1, n - 1, false));
}

#[test]
fn pressure_evicts_rows_but_does_not_repeat_a_complete_read() {
    let d = &mut Core::default();
    let page = Json::List((1..=64_i64).rev().map(|i| json!({"kind":"sms","id":i,"date":i})).collect()).to_string();
    for id in 1..=12 {
        let read = pair_read(d, id, 120, false);
        let fetched = pair_arrival(d, id, &page, read.want, false, read.revision);
        assert!(pair_saved(d, id, fetched.revision));
    }
    assert_eq!(pair_trim(d, None, vec![1], true), [2, 3, 4, 5]);
    assert!(pair_resident(d, 1));
    assert!(!pair_resident(d, 2));
    assert!(pair_rows(d, 2, &page, 120, false, Some(true)));
    assert_eq!(pair_read(d, 2, 120, false).limit, 0);
    pair_stale(d, Some(3));
    assert!(pair_rows(d, 3, &page, 120, false, Some(true)));
    let stale = pair_read(d, 3, 120, false);
    assert!(stale.window && !stale.wait && stale.limit == 40);
    pair_edited(d, None);
    assert!(pair_rows(d, 4, &page, 120, false, Some(true)));
    assert!(pair_read(d, 4, 120, false).wait);
    pair_clear_cache(d);
    assert!(pair_rows(d, 5, &page, 120, false, Some(true)));
    assert_eq!(pair_read(d, 5, 120, false).limit, 120);
}

#[test]
fn cached_conversation_and_people_have_different_miss_rules() {
    let mut device = Device::new([]);
    let d = &mut device.core;
    pair_texts(d, "{}");
    let first = pair_lookup(d, "archivedCount", None, false);
    assert!(first.answer.is_none() && first.no_args && first.offline == "0");
    pair_list(d, r#"[{"id":1,"archived":true,"people":["A"]},{"id":2,"people":[]}]"#, true);
    assert_eq!(pair_lookup(d, "archivedCount", None, false).answer.as_deref(), Some("1"));
    assert_eq!(pair_lookup(d, "people", Some(1), false).answer.as_deref(), Some(r#"["A"]"#));
    assert_eq!(pair_lookup(d, "people", Some(2), false).answer.as_deref(), Some("[]"));
    let missing = pair_lookup(d, "people", Some(3), true);
    assert!(missing.answer.is_none() && !missing.remember && missing.offline == "[]");
    assert_eq!(pair_lookup(d, "conversation", Some(3), true).answer.as_deref(), Some("null"));
    let fetch = pair_lookup(d, "conversation", Some(3), false);
    assert!(fetch.answer.is_none() && fetch.remember && fetch.offline == "null");
}

#[test]
fn desktop_call_routes_the_original_owners_before_any_deletion() {
    use crate::chats::{chat_with, chats_begin, chats_delete};
    let mut device = Device::new([]);
    let d = &mut device.core;
    assert!(chats_begin(d, None, None, 0, None, None, false).is_ok());
    let local = chat_with(d, "@ann");
    let phone = local + 90;
    let args = format!(r#"{{"threads":[{phone},{local},{local},{phone}]}}"#);
    let call = pair_desk_call(d, "deleteThreads", &args).unwrap();
    assert_eq!(call.plan.finish, PairDeskFinish::Divide);
    assert_eq!(call.groups.len(), 2);
    assert!(call.groups[0].own && !call.groups[1].own);
    assert_eq!(call.groups[0].threads, [local, local]);
    let args = format!(r#"{{"thread":{local}}}"#);
    assert_eq!(pair_desk_call(d, "messages", &args).unwrap().plan.first, PairDeskSource::Own);
    chats_delete(d, vec![local]);
    assert_eq!(call.groups[1].threads, [phone, phone]);
    assert_eq!(pair_desk_call(d, "messages", &args).unwrap().plan.first, PairDeskSource::StrictPhone);
    assert!(pair_desk_call(d, "deleteThreads", r#"{"threads":[1,"2"]}"#).is_none());
}

#[test]
fn desktop_call_adds_local_rows_only_to_the_first_phone_page() {
    let d = &mut Core::default();
    for offset in ["null", "0", "1", "2", "-1"] {
        for archived in [true, false] {
            let args = format!(r#"{{"offset":{offset},"archived":{archived}}}"#);
            let call = pair_desk_call(d, "conversationsPage", &args).unwrap();
            assert_eq!(call.local_page, matches!(offset, "null" | "0"));
            assert_eq!(call.archived, archived);
            assert_eq!(call.plan.first, PairDeskSource::Phone);
            assert_eq!(call.plan.value, r#"{"items":[],"next":null}"#);
        }
    }
    assert_eq!(pair_desk_call(d, "send", r#"{"addresses":["@ann"]}"#).unwrap().plan.first, PairDeskSource::Own);
    assert_eq!(pair_desk_call(d, "send", r#"{"addresses":["123"]}"#).unwrap().plan.first, PairDeskSource::StrictPhone);
}

fn desktop_answers() -> Json {
    Json::read(include_str!("../../vectors/phone_desktop_v7.json")).unwrap()
}

#[test]
fn delete_message_without_a_thread_uses_the_row_not_its_label() {
    use crate::chats::{chat_out, chat_with, chats_begin};
    let mut device = Device::new([]);
    let d = &mut device.core;
    assert!(chats_begin(d, None, None, 0, None, None, false).is_ok());
    let thread = chat_with(d, "@ann");
    let id = chat_out(d, "@ann", "hi", None, None, None);
    for case in desktop_answers().get("delete").unwrap().list().unwrap() {
        let row = case.list().unwrap();
        let mut args = row[0].clone();
        if args.get("id").and_then(Json::int) == Some(1) {
            args = args.and("id", Some(id));
        }
        if args.get("thread").and_then(Json::int) == Some(5) {
            args = args.and("thread", Some(thread));
        }
        let call = pair_desk_call(d, "deleteMessage", &args.to_string()).unwrap();
        assert_eq!(call.plan.first == PairDeskSource::StrictPhone, row[1].bool().unwrap(), "{case}");
    }
}

#[test]
fn the_first_piece_reserves_the_window_and_the_send_has_its_own_key() {
    let v = desktop_answers();
    let key = services::pair_transfer_id(false);
    assert!(crate::files::is_hex(&key, v.get("name").unwrap().int().unwrap() as usize));
    for case in v.get("upload").unwrap().list().unwrap() {
        let row = case.list().unwrap();
        assert!(crate::files::is_hex(&services::pair_transfer_id(true), row[1].int().unwrap() as usize));
        let mut window = row[0].bool().unwrap();
        let mut previous = None;
        let mut answers = vec![];
        let mut pieces = vec![];
        loop {
            let plan = pair_upload_plan(786_442, window, previous, answers);
            assert!(plan.issue.is_none());
            let Some(batch) = plan.batch else { break };
            answers = vec![];
            for range in &batch.ranges {
                pieces.push(json!([range.start, batch.window]));
                answers.push(json!({"have": range.end}).to_string());
                window = !window;
            }
            previous = Some(batch);
        }
        assert_eq!(Json::from(pieces), row[2]);
    }
}

#[test]
fn the_desktop_sends_the_original_phone_envelopes() {
    for case in desktop_answers().get("calls").unwrap().list().unwrap() {
        let row = case.list().unwrap();
        let request = services::pair_phone_call(row[0].str().unwrap(), vec!["translate", "ownNumber"], &row[1].to_string()).unwrap();
        let args = request.args.map(|s| Json::read(&s).unwrap());
        assert_eq!(json!([request.method, args, i64::from(request.timeout)]), row[2]);
    }
    let defaults = services::pair_desk_defaults();
    let values = json!([defaults.enter_sends, i64::from(defaults.pictures), i64::from(defaults.files), i64::from(defaults.upload_bytes)]);
    assert_eq!(values, *desktop_answers().get("defaults").unwrap());
    assert_eq!(
        services::pair_submission("sendGmGroup", "k", r#"{"conv":"c","body":"Hi"}"#, None, vec![]).as_deref(),
        Some(r#"{"conv":"c","body":"Hi","key":"k"}"#)
    );
}

#[test]
fn replay_preserves_read_order_and_stops_at_the_last_original_send() {
    use mirror::*;
    let v = desktop_answers();
    let d = &mut Core::default();
    let phone = pair_mirror_start(d, r#"{"5":2,"3":1}"#).phone;
    assert_eq!(Json::from(pair_read_debts(d)), *v.get("order").unwrap());
    assert_eq!(d.pair.texts.read_waiting(), r#"{"5":2,"3":1}"#);
    pair_list(d, r#"[{"id":4,"people":[{"address":"1"}]}]"#, true);
    pair_mirror_queue(d, phone, "first", vec!["1".into()], "one").unwrap();
    let start = pair_replay_begin(d, PairReconnect::Sends, phone).unwrap();
    pair_mirror_queue(d, phone, "second", vec!["1".into()], "two").unwrap();
    let done = pair_replay_next(d, start.token, PairReplayStatus::Accepted, None).unwrap();
    assert!(done.next.is_none());
    assert_eq!(done.waiting, 1);
    let left = pair_replay_begin(d, PairReconnect::Sends, phone).unwrap();
    let args = Json::read(&left.args).unwrap();
    assert_eq!(json!([args.get_str("key").unwrap()]), *v.get("snapshot").unwrap());
}

#[test]
fn a_refusal_restores_only_the_read_that_was_already_pending() {
    use mirror::*;
    let d = &mut Core::default();
    pair_mirror_start(d, r#"{"4":41}"#);
    pair_list(d, r#"[{"id":4,"unread":true,"date":42}]"#, true);
    let ticket = pair_mirror_mark(d, 4);
    assert_eq!(pair_mirror_refused(d, ticket.clone()).as_deref(), Some(r#"{"4":41}"#));
    assert!(!pair_owe_read(d, 4, r#"{"unread":true,"date":"malformed"}"#));
    pair_list(d, r#"[{"id":4,"unread":true,"date":43}]"#, true);
    pair_mirror_mark(d, 4);
    assert!(pair_mirror_refused(d, ticket).is_none());
    assert_eq!(d.pair.texts.read_waiting(), r#"{"4":43}"#);
}

#[test]
fn released_desktop_failure_traces() {
    use mirror::*;
    use services::*;
    for case in desktop_answers().get("failures").unwrap().list().unwrap() {
        let row = case.list().unwrap();
        let failure = row[0].str().unwrap();
        let action = row[1].str().unwrap();
        let d = &mut Core::default();
        let phone = pair_mirror_start(d, if action == "readReplay" { r#"{"4":42,"5":43}"# } else { "{}" }).phone;
        pair_list(d, r#"[{"id":4,"date":42,"unread":true,"people":[{"address":"4"}]},{"id":5,"people":[{"address":"5"}]}]"#, true);
        let mut threw = false;
        let mut trace = vec![];
        if action == "markRead" {
            trace.push("markRead".to_owned());
            let ticket = pair_mirror_mark(d, 4);
            if failure == "success" {
                pair_mirror_settle(d, ticket, true);
            } else if pair_initial_error(action, failure == "lost").action == PairInitialAction::KeepRead {
                pair_mirror_settle(d, ticket, false);
            } else {
                pair_mirror_refused(d, ticket);
                threw = true;
            }
        } else {
            let phase = if action == "sendReplay" {
                for key in ["4", "5"] {
                    pair_mirror_queue(d, phone, key, vec![key.into()], "hi").unwrap();
                }
                PairReconnect::Sends
            } else {
                PairReconnect::Reads
            };
            let mut work = pair_replay_begin(d, phase, phone);
            while let Some(request) = work {
                trace.push(request.method);
                let status = if failure == "success" || trace.len() > 1 {
                    PairReplayStatus::Accepted
                } else if let Some(status) = pair_replay_error(phase, failure == "lost", failure == "refused") {
                    status
                } else {
                    pair_replay_abort(d, request.token);
                    threw = true;
                    break;
                };
                work = pair_replay_next(d, request.token, status, Some(r#"{"unread":true,"date":42}"#)).and_then(|next| next.next);
            }
        }
        let mut waiting = vec![];
        for thread in [4, 5] {
            for w in Json::read(&pair_waiting(d, thread)).unwrap().list().unwrap() {
                waiting.push(json!([thread, w.get_str("state") == Some("failed")]));
            }
        }
        let actual = json!([failure, action, threw, pair_read_debts(d), waiting, trace]);
        assert_eq!(actual, *case);
    }
}

#[test]
fn typed_desktop_steps_apply_phone_and_local_contributions_in_order() {
    use PairDeskStep::*;
    let d = &mut Core::default();
    for (method, wanted) in [
        ("conversations", vec![Phone, AppendOwn]),
        ("searchContacts", vec![Phone, AppendOwn]),
        ("e2eList", vec![Phone, SelectPeers, AppendOwn]),
        ("conversationsPage", vec![Phone, CopyPage, AddPage]),
        ("archivedCount", vec![Phone, AddCount]),
        ("status", vec![Own, MergeStatus]),
        ("deleteThreads", vec![Delete]),
        ("setOpenThread", vec![Own, NotifyPhone]),
        ("netSmsAvailable", vec![Value]),
        ("ownNumber", vec![StrictPhone]),
        ("prefs", vec![Own]),
    ] {
        let call = pair_desk_call(d, method, "{}").unwrap();
        assert_eq!(call.steps, wanted, "{method}");
        if method == "archivedCount" {
            assert_eq!(call.plan.value, "0");
        }
        if method == "status" {
            assert_eq!(call.plan.value, r#"{"phone":true,"sms":true}"#);
        }
    }
    let next = pair_desk_call(d, "conversationsPage", r#"{"offset":2}"#).unwrap();
    assert_eq!(next.steps, [Phone, CopyPage]);
}

#[test]
fn phone_reads_the_greeting_before_consulting_either_store() {
    assert!(pair_phone_lookup(b"{}").is_none());
    let old = pair_phone_lookup(b"\x01{\"v\":2,\"id\":\"a\"}").unwrap();
    assert!(!old.saved && !old.pending);
    let offer = pair_phone_lookup(b"\x01{\"v\":1,\"id\":\"b\",\"pair\":true}").unwrap();
    assert!(offer.pairing && offer.pending && !offer.saved);
    let known = pair_phone_lookup(b"\x01{\"v\":1,\"id\":\"c\",\"g\":\"label\"}").unwrap();
    assert!(known.saved && !known.pending && !known.pairing);
    assert_eq!(known.label.as_deref(), Some("label"));
    let (key, current, next) = ([1; 32], [2; 32], [3; 32]);
    assert_eq!(pair_phone_key(&key, None, None, None), Some(false));
    assert_eq!(pair_phone_key(&key, Some(&current), None, None), None);
    assert_eq!(pair_phone_key(&key, Some(&current), Some(&next), Some(&generation(&next))), Some(true));
}
