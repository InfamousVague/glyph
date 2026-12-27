use super::{keys::*, local::*, mms::*, page::*, pdu::*, phone::*};
use crate::json::Json;
use crate::time::{DAY, MINUTE, SECOND};
use crate::{crypto, text::base64};

#[test]
fn the_carrier_announcement_and_report_keep_their_names_and_dates() {
    let bytes=b"\x8c\x82\x98TID1\0\x8d\x92\x89\x18\x80+15551112222/TYPE=PLMN\0\x8a\x80\x8e\x02\x30\x39\x88\x05\x81\x03\x02\xa3\0\x83http://mmsc.example/abc?x=1\0";
    let m = pdu_read(bytes).unwrap();
    assert_eq!(m.kind, 0x82);
    assert_eq!(m.from.as_deref(), Some("+15551112222"));
    assert_eq!(m.location.as_deref(), Some("http://mmsc.example/abc?x=1"));
    assert_eq!(pdu_ack(m.transaction.as_deref().unwrap()), b"\x8c\x83\x98TID1\0\x8d\x92\x95\x81");
    let report = pdu_read(b"\x8c\x86\x8d\x92\x8bMSG-42\0\x97+15551234567/TYPE=PLMN\0\x85\x04\x65\0\0\0\x95\x81").unwrap();
    assert_eq!(report.date, Some(0x65000000));
    assert_eq!(report.message_id.as_deref(), Some("MSG-42"));
    assert_eq!(sms_receipt(report.kind.into(), report.status, None, None).as_deref(), Some("delivered"));
    assert_eq!(sms_receipt(0x86, Some(0x81), None, Some("read")), None);
    assert_eq!(sms_receipt(0x88, None, Some(0x81), None), None);
}

#[test]
fn the_carrier_can_write_a_charset_as_a_long_integer() {
    let pdu=b"\x8c\x84\x98TID9\0\x97\x18\xea+15550002222/TYPE=PLMN\0\x96\x07\xeaHey!!\0\x84\xb3\x01\x11\x0b\x04\x83\x81\x01\x6a\x8etext_0.txt\0hi everyone";
    let message = pdu_read(pdu).unwrap();
    assert_eq!(message.subject.as_deref(), Some("Hey!!"));
    assert_eq!(message.to, ["+15550002222"]);
    let text = &message.parts[0];
    assert_eq!(text.charset, 106);
    assert_eq!(text.location.as_deref(), Some("text_0.txt"));
    assert_eq!(text.data, b"hi everyone");
    assert!(pdu_read(b"\x8c\x84\x84\xb3\x01\xff\xff\xff\xff\xff\x7f").is_none());
    assert!(pdu_read(b"\x96\x05\xea\x01").is_none());
}

#[test]
fn one_slide_carries_words_photos_and_sound() {
    let part = |kind: &str, id: &str, data: Vec<u8>| MmsPart {
        content_type: kind.into(),
        data,
        charset: 106,
        name: Some(id.into()),
        location: Some(id.into()),
        content_id: Some(id.into()),
    };
    let parts = vec![
        part("image/jpeg", "image.jpg", vec![78; 5000]),
        part("text/plain", "text.txt", "Hello 👻 group".as_bytes().into()),
        part("audio/mp4", "voice.m4a", vec![21; 40000]),
    ];
    let bytes = pdu_send(vec!["+1 (555) 123-4567", "5559876543", "a@example.org"], parts.clone(), None, true, false, 0x1ab);
    assert!(bytes.starts_with(b"\x8c\x80\x98T1ab\0\x8d\x92\x89\x01\x81\x97+15551234567/TYPE=PLMN\0"));
    let m = pdu_read(&bytes).unwrap();
    assert_eq!(m.to, ["+15551234567", "5559876543", "a@example.org"]);
    assert_eq!(m.content_type.as_deref(), Some("application/vnd.wap.multipart.related"));
    assert!(String::from_utf8_lossy(&m.parts[0].data).contains(r#"<audio src="voice.m4a"/>"#));
    assert_eq!(m.parts[1..], parts);
}

#[test]
fn a_send_waits_only_for_a_connection_and_only_twice() {
    for (code, http) in [(3, 0), (6, 0), (8, 0), (4, 503), (4, 0)] {
        let outcome = |n| mms_outcome(code, http, None, "", n);
        assert_eq!([outcome(1).retry_after, outcome(2).retry_after, outcome(3).retry_after], [20 * SECOND, 90 * SECOND, 0]);
    }
    assert_eq!(mms_next_try(false, 1), None);
    assert_eq!(mms_next_try(true, 2), Some(3));
    assert_eq!(mms_next_try(true, 3), None);
    for (code, http) in [(11, 0), (12, 0), (13, 0), (4, 413), (5, 0), (-1, 0)] {
        assert_eq!(mms_outcome(code, http, None, "", 1).retry_after, 0);
    }
    let reply = mms_outcome(-1, 0, Some(0x84), " Unknown subscriber ", 1);
    assert!(!reply.sent && reply.smaller && reply.retry_after == 0);
    assert_eq!(reply.reason, "the carrier doesn't know the number it is for: \"Unknown subscriber\"");
    assert!(mms_outcome(-1, 0, Some(128), "OK", 1).sent);
    assert_eq!(mms_budget(300 * 1024, 0, 0, 2, false), 146 * 1024);
    assert_eq!(mms_budget(300 * 1024, 0, 0, 2, true), 140 * 1024);
}

#[test]
fn a_fetch_keeps_its_first_date_and_an_address_can_take_the_transaction_once() {
    let address = "http://mms.example:9000/path?id=";
    let fetch = mms_fetch(address, " tid ", false, 404);
    assert!(fetch.ask_with_id && !fetch.gone);
    assert_eq!(fetch.host, "mms.example");
    let again = mms_fetch(address, " tid ", true, 404);
    assert!(again.gone && !again.ask_with_id);
    assert_eq!(again.address, format!("{address}tid"));
    let all = mms_waiting(vec![], Some(address), "tid", Some(2), 10).keep;
    assert_eq!(all, [format!("{address}\x01tid\x012\x0110\x011\x0110")]);
    let lines = || vec![all[0].as_str()];
    let due = |at| mms_waiting(lines(), None, "", None, 10 + at);
    assert!(due(2 * MINUTE).due.is_empty());
    assert_eq!(due(2 * MINUTE + 1).due.len(), 1);
    assert!(due(5 * DAY).keep.is_empty());
    assert!(mms_waiting(lines(), Some(address), "", None, 5000).keep.is_empty());
    assert!(mms_kept(0, 14 * DAY));
    assert!(!mms_kept(0, 14 * DAY + 1));
}

#[test]
fn two_phones_agree_on_the_text_and_number() {
    let [a, b] = [1, 2].map(|n| crypto::public_key(&[n; 32]).unwrap());
    assert_eq!(sms_key_in(&sms_key_text(&a, true)), Some(a.clone()));
    assert!(sms_key_in(&sms_key_text(&[0; 33], false)).is_none());
    assert_eq!(sms_safety(&a, &b), sms_safety(&b, &a));
    assert_eq!(sms_safety(&a, &b).len(), 35);
    let key = crypto::p256::conversation_key(&[1; 32], &b).unwrap();
    let wire = sms_seal(&key, "See you 👻").unwrap();
    assert!(wire.starts_with("ghost:e1:") && !wire.contains('='));
    assert_eq!(sms_read(Some(&key), &wire).words, "See you 👻");
    assert_eq!(sms_read(Some(&[0; 32]), &wire).kind.as_deref(), Some("undecryptable"));
    assert_eq!(sms_read(None, &sms_key_text(&b, true)).preview, "Encryption key");
}

#[test]
fn a_new_key_waits_for_the_person_and_plain_text_warnings_can_be_dismissed() {
    use SmsChange::*;
    let [a, b] = [1, 2].map(|n| base64::encode(&crypto::public_key(&[n; 32]).unwrap()));
    let update = |record: &str, change, value: &str| sms_change(record, "5551234567", change, value).unwrap();
    let offered = update("", Offer, "");
    assert!(!offered.on);
    let peer = update(&offered.record, Receive, &a);
    assert!(peer.on);
    let peer = update(&peer.record, Verify, "");
    let peer = update(&peer.record, Friend, "yes");
    let peer = update(&peer.record, Arrived, "hi");
    assert!(peer.warn && peer.unseen == 1);
    let peer = update(&peer.record, Dismiss, "");
    assert_eq!(peer.unseen, 0);
    let peer = update(&peer.record, Arrived, "hi");
    assert!(!peer.warn && peer.unseen == 1);
    let peer = update(&peer.record, Arrived, "ghost:e1:abc");
    assert_eq!(peer.unseen, 0);
    let changed = update(&peer.record, Receive, &b);
    assert!(!changed.on);
    let record = Json::read(&changed.record).unwrap();
    assert_eq!(record.get_str("state"), Some("pending"));
    assert_eq!(record.get("verified"), Some(&Json::Bool(false)));
    assert!(record.get("friend").is_none());
    assert!(update(&changed.record, Offer, "").on);
}

#[test]
fn discovery_does_not_change_a_reaction_or_the_next_days_display() {
    let hello = |body: &str, now: i64| sms_hello(body, true, false, "none", 0, now);
    assert!(hello("yes", DAY - 1).is_none());
    assert!(hello("Loved “yes”", DAY).is_none());
    let words = hello("yes", DAY).unwrap();
    assert!(sms_known(&words));
    assert_eq!(sms_read(None, &words).words, "yes");
    let value = "wash:#112233,#aaaaaa,#abcdef,#012ABC";
    assert_eq!(sms_background_in(&sms_background(value, false).unwrap()).as_deref(), Some(value));
    assert!(!sms_wear(2, "image", true, false));
    assert!(sms_wear(2, "image", true, true));
}

#[test]
fn unread_marks_and_dates_apply_to_both_sources() {
    let head = |thread, date| SmsHead { thread, date, unread: true };
    let stamp = |thread, at| SmsTime { thread, at };
    let page = sms_chats(
        vec![head(1, 90), head(2, 50)],
        vec![head(2, 95), head(3, 80), head(4, 99), head(5, 100)],
        vec![stamp(4, 99)],
        vec![stamp(2, 95)],
        Some(80),
        Some(100),
        None,
    );
    assert_eq!(page.len(), 3);
    assert_eq!((page[0].provider, page[0].bridge, page[0].unread), (Some(1), Some(0), false));
    assert_eq!(page[2].bridge, Some(1));
    let row = |kind: &str, id, date| SmsRow { kind: kind.into(), id, date, outgoing: false, read: false };
    let messages = sms_page(vec![row("sms", 1, 60), row("sms", 2, 50), row("mms", 1, 50), row("rcs", 3, 10)], vec!["sms:1"], vec!["mms:1"], 2);
    assert_eq!(messages.unread, 2);
    assert_eq!(messages.positions[0].row, 1);
    assert_eq!(messages.positions[1].original, Some(0));
    assert_eq!(sms_row_state(true, 1, 129, 0x82, None), "downloading");
    assert_eq!(sms_row_state(false, 2, 0, 0, None), "delivered");
}

#[test]
fn unavailable_provider_keeps_pending_edits_until_the_owner_is_known() {
    let owner = |name: &str, available, thread| SmsOwner { name: name.into(), available, thread };
    let moved = sms_move_edits(vec!["sms:1", "v1:11:sms:2"], vec![owner("sms:1", false, None), owner("v1:11:sms:2", false, None)]);
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0].destination.as_deref(), Some("pending:sms:1"));
    let moved = sms_move_edits(vec!["pending:sms:1"], vec![owner("pending:sms:1", true, Some(1))]);
    assert!(moved[0].sealed);
    assert_eq!(moved[0].destination.as_deref(), Some("v1:1:sms:1"));
    let held = || vec!["v1:1:sms:1", "v1:11:sms:2"];
    assert!(!sms_edit(1, "sms:1", held()).keep_first);
    assert!(sms_forget(held(), Some(1), None, false).is_empty());
    assert_eq!(sms_forget(held(), Some(1), None, true), ["v1:1:sms:1"]);
    assert_eq!(sms_move_drafts(vec!["-3"])[0].destination.as_deref(), Some("v1:-3"));
}

#[test]
fn group_members_keep_their_own_addresses() {
    let id = "00112233445566778899aabbccddeeff";
    let group = sms_standin(id, false);
    assert_eq!(group, "gghhiijjkkllmmnnooppaabbccddeeff@group.ghost-sms.com");
    assert_eq!(sms_standin_name(&group, false).as_deref(), Some(id));
    assert_eq!(sms_number(&group), group);
    assert_eq!(sms_listed(Some(id), "+1 (555) 000-2222", None, vec!["5550002222"]), sms_standin(id, true));
    assert_eq!(sms_listed(Some(id), "@maya", Some("+12345"), vec![]), "+12345");
    assert_eq!(sms_contact("٥٥٥١٢٣٠٠٠١ x42").lookup.as_deref(), Some("1230001"));
    assert_eq!(sms_destination(vec!["123", " 123 "], false, true, false).way, SmsWay::Text);
    assert_eq!(sms_destination(vec!["123"], true, true, false).way, SmsWay::Group);
    assert_eq!(sms_destination(vec!["@name"], false, false, false).way, SmsWay::Username);
}

#[test]
fn data_texts_keep_only_the_newest_sixty_for_a_day() {
    let mut kept = String::new();
    for at in 1..=62 {
        kept = sms_hold(&kept, "from", &[at as u8], at)
    }
    let all = sms_drain(&kept, DAY + 3);
    assert_eq!(all.len(), 60);
    assert_eq!(all[0].at, 3);
    assert!(sms_drain(&kept, DAY + 63).is_empty());
    let mut packet = vec![0; 17];
    packet.extend_from_slice(br#"{"k":"wake"}"#);
    assert!(sms_wake(&packet));
    packet[0] = 1;
    assert!(!sms_wake(&packet));
}

#[test]
fn the_group_keeps_its_conversation_and_resolves_local_addresses_first() {
    use super::people::*;
    let state = r#"{"id":"0123456789abcdef0123456789abcdef","name":" Garden ","members":[{"i":"me"},{"i":"one","a":"@name"},{"i":"two","a":"1234567"}],"admins":["me"]}"#;
    let saved = sms_group_save(state, None, Some(10)).unwrap();
    assert_eq!(sms_group_save(state, Some(&saved), Some(11)).unwrap(), saved);
    let known = sms_group_known(r#"[{"i":"one","u":"Joe","s":"yes"}]"#, vec![SmsAddress { id: "one".into(), address: "5552222".into() }]);
    let view = Json::read(&sms_group_view(&saved, "me", known, vec!["1234567"]).unwrap()).unwrap();
    assert_eq!(view.get_str("name"), Some("Garden"));
    let members = view.get("members").unwrap().list().unwrap();
    assert_eq!(members[0].get_str("shown"), Some(""));
    assert_eq!(members[1].get_str("shown"), Some("5552222"));
    assert_eq!(members[2].get_str("shown"), Some("two@member.ghost-sms.com"));
    assert_eq!(members[2].get_str("address"), Some("1234567"));
}

#[test]
fn a_peer_view_does_not_need_the_phones_own_key() {
    let view = Json::read(&super::people::sms_peer("555", r#"{"state":"on","plain":3,"plainSeen":2}"#, None, true, false)).unwrap();
    assert_eq!(view.get("plain"), Some(&Json::Int(1)));
    assert_eq!(view.get("safety"), Some(&Json::Null));
}

#[test]
fn drafts_and_originals_are_read_only_for_the_chosen_threads() {
    let names = vec!["v1:7:sms:1", "pending:sms:3", "v1:17:sms:2", "v1:-5:mms:4"];
    let selected = sms_entries(names, Some(vec![7, -5]));
    assert_eq!(selected.iter().map(|it| it.row.as_str()).collect::<Vec<_>>(), ["sms:1", "mms:4"]);
    assert_eq!(sms_entries(vec!["v1:-5"], None)[0].row, "-5");
    let draft = sms_draft(-5, " \u{1c}\u{a0}");
    assert_eq!(draft.name, "v1:-5");
    assert!(!draft.keep);
    assert_eq!(sms_reply_draft("earlier", "new"), "earlier\nnew");
    assert_eq!(sms_reply_draft(" ", "new"), "new");
}

#[test]
fn the_carrier_budget_leaves_room_for_headers() {
    assert_eq!(mms_limits(None).maximum, 300 * 1024);
    assert_eq!(mms_limits(Some(-1)).voice, 92 * 1024);
    let large = mms_limits(Some(2048 * 1024));
    assert_eq!(large.sticker, 2040 * 1024);
    assert_eq!(large.voice, 1016 * 1024);
    assert_eq!(mms_budget(large.maximum, 0, 0, 1, false), large.voice);
}

#[test]
fn joined_conversations_keep_the_newest_matching_hidden_time() {
    let kept = r#"{"-4":17,"2":22,"3":8,"7":9}"#;
    assert!(sms_join_hidden(kept, vec![77], 7, false).is_none());
    let fresh = sms_join_hidden(kept, vec![-4, 3], 7, true).unwrap();
    assert_eq!(sms_thread_times(&fresh), [SmsTime { thread: 2, at: 22 }, SmsTime { thread: 7, at: 17 }]);
    let merged = sms_join_hidden(kept, vec![-4, 3], 7, false).unwrap();
    assert_eq!(sms_thread_times(&merged)[1].at, 9);
    assert_eq!(sms_thread_times(&sms_thread_stamp("{}", -4, 10)), [SmsTime { thread: -4, at: 10 }]);
    assert!(sms_thread_extra(true, true, true, false, 0));
    assert!(!sms_thread_extra(false, true, false, true, 1));
    assert!(!sms_thread_back(-1, true));
}

#[test]
fn android_contacts_and_titles_match_the_provider_page() {
    assert_eq!(sms_phone_match("1 415 555 0123", "(415) 555-0123", false), Some(true));
    assert_eq!(sms_phone_match("me@here", "ME@HERE", true), Some(true));
    assert_eq!(sms_phone_match("123", "0123", false), None);
    assert_eq!(sms_phone_label("415", Some(" "), Some("Office")), "Office");
    let direct = sms_head_hints(vec!["415"], None, None, true, false);
    assert!(direct.hear && direct.peer.as_deref() == Some("415"));
    let room = sms_head_hints(vec!["415"], Some("Group"), Some("Old"), true, false);
    assert!(!room.hear && room.peer.is_none());
    assert_eq!(room.name.as_deref(), Some("Group"));
}
