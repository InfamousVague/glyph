use super::*;
use crate::time::MINUTE;
use business::*;
use messages::*;
use threads::*;
use views::*;

const BANK: &str = "acme_bank_4x7k2m9q_agent@rbm.goog";
const BOT: &str = "mfrw2zk7mjqw4227gr4do2zsnu4xcx3bm5sw45caojrg2lthn5xwo@bot.rcs.google.com";

#[test]
fn two_addresses_one_business() {
    assert_eq!(gm_business(BOT).id.as_deref(), Some(BANK));
    let key = gm_business(BANK).key.unwrap();
    assert_eq!(gm_business(&BOT.to_uppercase()).key.as_deref(), Some(key.as_str()));
    assert!(gm_business("!@bot.rcs.google.com").name.is_none());
    assert!(!gm_is_name(&key, Some(BOT)));
    let one = |name: &str, group| GmKept { title: Some(name.into()), group, addresses: vec![BOT.into()] };
    let chart = gm_names(vec![one("Bank", false), one("New Bank", false), one("Older", true), one(BANK, false)]);
    assert_eq!(Json::read(&chart).unwrap().get_str(&key), Some("New Bank"));
    assert!(gm_same_business(&key, "New Bank", GmKept { title: Some("New Bank".into()), group: false, addresses: vec![] }));
}

#[test]
fn archive_only_carries_from_all_onto_a_new_thread() {
    let joined = |fresh, every| gm_join_flags(vec!["-2".into(), "4".into()], vec!["-2".into(), "-3".into()], 5, fresh, every);
    assert_eq!(joined(true, true), ["4"]);
    assert_eq!(joined(true, false), ["4", "5"]);
    assert_eq!(joined(false, false), ["4"]);
}

#[test]
fn numbers_serve_as_hints_only() {
    let group = |id| gm_number(GmNumber::Group, id, None);
    let source = |id: &str| GmSource { conversation: id.into(), group: true };
    assert_eq!(group("Aa"), group("BB"));
    assert_eq!(gm_binding(group("Aa"), vec![source("Aa"), source("BB")]).as_deref(), Some(""));
    assert!(gm_group_target(group("Aa"), "Aa", Some("BB"), true).is_none());
    assert!(gm_group_target(group("Aa"), "Aa", Some("Aa"), true).is_some());
    assert_eq!(gm_number(GmNumber::Direct, "", Some(-2_100_000_000)), -2_100_000_000);
    assert_eq!(gm_number(GmNumber::Direct, "", None), -2);
    assert_eq!(gm_number(GmNumber::Media, "a", None), 1_000_000_000_097);
    assert_eq!(gm_pending(vec![" a ", "b"]), gm_pending(vec!["b", "a"]));
    let id = gm_notice_id(None, "x");
    assert_eq!(gm_binding(group(&id), vec![source(&id)]).as_deref(), Some(""));
}

#[test]
fn reply_action_must_be_exclusive_and_current() {
    let action = GmAction { shortcut: Some("a".into()), posted: 1, group: true, reply: Some(3), tokens: vec!["3".into()] };
    assert_eq!(gm_reply("a", 1, vec![action.clone()]), Some(0));
    assert_eq!(gm_reply("a", 2 + 15 * MINUTE, vec![action.clone()]), None);
    assert_eq!(gm_reply("a", 1, vec![action.clone(), GmAction { shortcut: None, ..action }]), None);
}

#[test]
fn merge_nearest_once_with_strict_cutoffs() {
    let copy = |time, media| GmCopy { outgoing: false, text: "Hi".into(), time, media };
    let matches = gm_android_copies(
        vec![copy(0, false), copy(100, false), copy(2, true)],
        vec![copy(90, false), copy(3 * MINUTE + 2, false), copy(15 * MINUTE + 2, true), copy(15 * MINUTE, true), copy(2, false)],
    );
    assert_eq!(matches.into_iter().map(|m| m.provider).collect::<Vec<_>>(), [Some(1), None, None, Some(2), Some(0)]);
}

#[test]
fn pictures_and_stand_ins() {
    assert!(gm_same_message("📷 Photo.", false, "caption", true));
    assert!(!gm_same_message("Jade sent a photo", false, "", true));
    assert_eq!(gm_summary("MMS message from Jade", vec!["audio/mp4", "image/webp"]), "Picture");
    assert_eq!(gm_summary("Sent an image", vec!["image/svg+xml"]), "Attachment");
    assert!(gm_content("incoming_downloading", "Photo", true, false, None, None).is_none());
    assert!(gm_content("incoming_expired_or_not_available", "", false, false, None, None).unwrap().text.contains("expired"));
    assert_eq!(gm_content("sending_failed", "ab", false, true, None, None).unwrap().state, "failed");
    let was = GmStored { status: None, media: Some("part".into()), reactions: Some("❤️".into()), read: true, text: Some("caption".into()) };
    let next = GmStored { status: None, media: None, reactions: None, read: false, text: Some(" ".into()) };
    let changed = gm_told_again(was.clone(), next.clone()).unwrap();
    assert_eq!(changed, GmStored { reactions: None, ..was });
    assert_eq!(gm_told_again(changed, next), None);
}

#[test]
fn androids_flat_google_fields_still_decode_in_order() {
    use super::bridge::GmNoticeHeader;
    use crate::wire::{In, Out, Put, Take};

    let mut out = Out::default();
    Some("shortcut").put(&mut out);
    "tag".put(&mut out);
    "id".put(&mut out);
    Some("Kim").put(&mut out);
    out.0.extend([1, 0, 1]);
    7_i64.put(&mut out);
    let mut input = In::new(&out.0);
    let header = GmNoticeHeader::take(&mut input).unwrap();
    assert!(input.finished());
    assert_eq!((header.shortcut, header.fallback, header.key, header.title), (Some("shortcut"), "tag", "id", Some("Kim")));
    assert_eq!((header.flagged, header.known_group, header.redacted, header.posted), (true, false, true, 7));

    let mut out = Out(vec![1, 0, 0, 1]);
    for time in [3_i64, 4, 5, 6] {
        time.put(&mut out);
    }
    out.0.push(1);
    let mut input = In::new(&out.0);
    let news = GmNewsInput::take(&mut input).unwrap();
    assert!(input.finished());
    assert_eq!((news.fresh, news.outgoing, news.read, news.live), (true, false, false, true));
    assert_eq!((news.time, news.before, news.read_here, news.now, news.changed), (3, 4, 5, 6, true));
}

#[test]
fn old_history_does_not_unarchive() {
    let history = GmNewsInput { fresh: true, outgoing: false, read: false, live: false, time: 1, before: 0, read_here: 0, now: 2, changed: false };
    let sync = |before, read_here| gm_news(GmNewsInput { before, read_here, ..history });
    assert!(!sync(0, 0).unarchive);
    assert!(!sync(1, 1).unarchive);
    assert!(sync(1, 0).unarchive);
    assert!(gm_news(GmNewsInput { read: true, live: true, now: 5 * MINUTE, changed: true, ..history }).alert);
}

#[test]
fn fold_only_direct_chats() {
    let direct = r#"{"id":"one","outgoing":"me","time":6,"people":[{"id":"me","number":"999"},{"number":"+1 555 123 4567"}]}"#;
    let group = r#"{"id":"two","group":true,"time":4,"people":[{"number":"5551234567"}]}"#;
    let chats = format!("[{direct},{group}]");
    let phone = r#"[{"id":1,"date":1,"people":[{"address":"5551234567"}]},{"id":2,"date":5,"people":[{"address":"5551234567","gmGroup":"g"}]}]"#;
    let rows = Json::read(&gm_fold(phone, &chats, false).unwrap()).unwrap();
    let rows = rows.list().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1].get("id"), Some(&Json::Int(2)));
    assert_eq!(gm_direct(vec!["(555)123-4567"], &chats).as_deref(), Some("one"));
    assert_eq!(gm_direct(vec!["5551234567"], &format!("[{direct},{direct}]")), None);
    assert_eq!(gm_direct(vec!["a@rcs.google.com"], &chats), None);
}

#[test]
fn desktop_keeps_the_original_handle_after_sorting() {
    let messages = r#"[{"id":"a","time":1,"text":"first"},{"id":"b","time":3,"status":"tombstone","text":"deleted"},{"id":"c","time":2,"media":[{"id":"p","key":"private","mime":"image/jpeg"}]}]"#;
    let shown = gm_messages("{}", messages).unwrap();
    assert!(!shown.contains("private"));
    let rows = Json::read(&shown).unwrap();
    let rows = rows.list().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].get("source"), Some(&Json::Int(2)));
}

#[test]
fn helper_replies_pairing_and_polls() {
    let line = gm_request(3, "status", r#"{"op":"other","id":7}"#).unwrap();
    assert_eq!(Json::read(&line).unwrap().get_str("op"), Some("status"));
    assert_eq!(gm_line(r#"{"id":3}"#, true).as_deref(), Some(r#"{"id":3,"ok":{}}"#));
    assert_eq!(gm_line(r#"{"ev":"message","data":{}}"#, true), None);
    let event = Json::read(&gm_line(r#"{"ev":"paired"}"#, false).unwrap()).unwrap();
    assert_eq!(event.get("qr"), Some(&Json::Null));
    assert!(flag(event.get("refresh")));
    let plan = gm_read_plan(true, 999, 7, 8, true, false);
    assert_eq!((plan.messages, plan.newest, plan.restart_ms, plan.watch_ms), (30, 25, 60_000, 0));
    assert_eq!(gm_cookies("Cookie: SID=abc; unknown=def"), r#"{"SID":"abc"}"#);
    assert_eq!(gm_missing("Cookie: SID=abc").len(), 5);
}

#[test]
fn a_retry_before_the_first_answer_covers_subsequent_requests() {
    let reading = gm_begin(1, 2, 2).unwrap();
    let mut next = gm_question(reading, 3);
    next.answered = true;
    let end = gm_question(next, 4);
    assert_eq!(gm_finished(end.clone(), false), 1);
    assert_eq!(gm_finished(end, true), 3);
    assert!(gm_begin(3, 3, 4).is_none());
    assert_eq!(gm_changed(vec![4, 4, 3, 4]), vec![4, 3]);
}

#[test]
fn a_single_visible_member_does_not_make_a_known_group_direct() {
    use super::bridge::*;
    let m = GmNoticeLine {
        text: "Photo".into(),
        time: 0,
        sender: Some("Alice".into()),
        address: Some("5555555".into()),
        outgoing: false,
        mime: Some("IMAGE/PNG".into()),
        uri: None,
    };
    let header = GmNoticeHeader {
        shortcut: Some("shortcut"),
        fallback: "tag",
        key: "id",
        title: None,
        flagged: false,
        known_group: true,
        redacted: false,
        posted: 7,
    };
    let note = gm_notification(vec![m.clone()], header.clone()).unwrap();
    assert!(note.group && note.lines[0].text.is_empty());
    assert_eq!(note.conversation, "gm:unverified:id");
    let redacted = gm_notification(vec![m], GmNoticeHeader { shortcut: None, known_group: false, redacted: true, ..header }).unwrap();
    assert!(redacted.lines.is_empty() && redacted.addresses.is_empty());
    assert_eq!(gm_beside(vec!["5555555"], false, false, false, false, true), GmDelivery::Unavailable);
}

#[test]
fn the_bridge_recognizes_a_web_picture_and_its_preview() {
    use super::bridge::*;
    let copy = |text: &str, media| GmCopy { text: text.into(), outgoing: false, time: 17, media };
    assert!(!gm_insert_notice(copy("Photo", false), vec![], vec![copy("", true)]).insert);
    assert_eq!(gm_insert_notice(copy("", true), vec![copy("Photo", false)], vec![]).update, Some(0));
    let first = gm_media("m", 0, true, "").unwrap();
    assert_eq!(gm_media("m", 0, true, "id").unwrap().adopt, Some(first.id));
    assert_eq!(gm_media("m", 0, false, ""), None);
    assert_eq!(gm_claim_sent(vec![0, 1, 2], 5 * MINUTE + 1, false), GmClaim { expired: vec![0], take: Some(1) });
}

#[test]
fn desktop_routes_keep_live_group_replies_away_from_sms() {
    let mut request = GmRouteFacts {
        paired: false,
        inactive: false,
        owns: false,
        part: false,
        direct: false,
        group: false,
        cached: Some(r#"{"people":[{"gmGroup":"id"}]}"#.into()),
        files: false,
        selected: None,
        offset: 0,
        local: false,
    };
    assert_eq!(gm_route("send", request.clone()), GmRoute::Unverified);
    assert_eq!(gm_route("sendGmGroup", request.clone()), GmRoute::PhoneGroup);
    request.selected = Some("desktop:id".into());
    assert_eq!(gm_route("sendGmGroup", request.clone()), GmRoute::DesktopGroup);
    request.files = true;
    assert_eq!(gm_route("sendGmGroup", request.clone()), GmRoute::GroupFiles);
    assert_eq!(gm_route("send", request.clone()), GmRoute::Unverified);
    request.cached = None;
    assert_eq!(gm_route("send", request.clone()), GmRoute::PhonePictures);
    request.owns = true;
    request.paired = true;
    request.local = true;
    assert_eq!(gm_route("messages", request.clone()), GmRoute::Empty);
    request.inactive = true;
    assert_eq!(gm_route("messages", request), GmRoute::Phone);
}

#[test]
fn desktop_rows_keep_media_keys_out_of_the_display() {
    let rows = gm_desktop_rows("{}", r#"[{"id":"a","time":10,"text":"a","media":[{"id":"part","mime":"image/png","key":"private"}]}]"#).unwrap();
    assert_eq!(rows.handles.len(), 1);
    assert_eq!(rows.handles[0].key, "private");
    assert_eq!(rows.handles[0].cache, gm_number(GmNumber::Cache, "part", None));
    assert!(!rows.rows.contains("private"));
    assert!(!rows.rows.contains("source"));
    assert_eq!(gm_read_to(r#"{"items":[{"id":"a"},{"id":"b"}]}"#), Some("a".into()));
    assert_eq!(gm_read_to(r#"{"items":[]}"#), None);
}

#[test]
fn login_requirements_and_rcs_replies() {
    assert!(gm_login("").empty);
    assert_eq!(gm_login("SID=s").missing, ["HSID", "SSID", "OSID", "APISID", "SAPISID"]);
    let all = gm_cookie_names(false).into_iter().map(|name| format!("{name}=s")).collect::<Vec<_>>().join("; ");
    assert!(gm_login(&all).ready);
    assert_eq!(gm_cookie_names(true).last().unwrap(), "__Secure-1PSIDTS");
    let shown = gm_rcs_state(r#"{"paired":true,"phone":"+15550100"}"#, true, true);
    let status = gm_rcs_reply(&shown);
    assert!(status.web_paired && !status.web_connected && status.rcs_on && status.set_up);
    assert_eq!(status.phone, "+15550100");
    assert_eq!(gm_rcs_record(status), shown);
    let missing = gm_rcs_reply(r#"{"webPaired":"true","webConnected":1,"setUp":true,"phone":4}"#);
    assert!(!missing.web_paired && !missing.web_connected && !missing.rcs_on && missing.set_up && missing.phone.is_empty());
}

#[test]
fn a_named_business_replaces_a_notification_only_thread() {
    // 0.16.6 GmBridge.threadFor and syntheticThread. The same sender first
    // arrived under two notification shortcuts, before it had an address.
    let chat = |address: &str| GmKept { title: Some("Acme Bank".into()), group: false, addresses: vec![address.into()] };
    let expected = -1_290_419_722;
    for (conversation, previous, address) in [("gm:shortcut:afternoon", -1_425_602_589, BANK), ("gm:shortcut:morning", -1_808_171_173, BOT)] {
        let plan = bridge::gm_thread(conversation, chat(address), vec![], Some(previous));
        assert_eq!(plan.fallback, expected);
        assert_eq!(plan.business.as_deref(), Some("acme_bank_4x7k2m9q_agent"));
        assert!(plan.provider.is_empty());
    }
    let found = bridge::gm_thread("web", chat(BANK), vec![BANK, BOT], Some(expected));
    assert_eq!(found.provider, [BOT]);
    assert_eq!(found.fallback, expected);
    assert_eq!(bridge::gm_thread("other", chat("+15550001"), vec![], Some(42)).fallback, 42);
}
