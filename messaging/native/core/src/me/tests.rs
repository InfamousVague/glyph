use super::*;
use crate::json;
use crate::running::tests::Device;
use crate::wire::{In, Put, Take};
use outside::{handle_request, heard};

fn start(core: &mut Core) {
    profile_begin(core, &[], 1, 2, false);
    let dir = &mut core.own_profile.directory;
    dir.link = Some(7);
    dir.up = true;
    dir.sent = Some(vec![]);
}
fn sent(device: &mut Device) -> Vec<String> {
    std::mem::take(device.core.own_profile.directory.sent.as_mut().unwrap())
}
fn observe(d: &mut Device) {
    d.feed(91, |core, first, _, out| {
        if let Some(tasks) = profile_tasks(core, first) {
            tasks.put(out)
        }
        crate::calls::Outcome::Done
    });
}
fn effects(d: &Device) -> Vec<tasks::ProfileTask> {
    d.seen.iter().filter(|seen| seen.watch == 91).flat_map(|it| Vec::take(&mut In::new(&it.what)).unwrap()).collect()
}
fn results(device: &Device) -> Vec<(u32, Option<String>)> {
    effects(device).into_iter().filter(|one| one.kind == "done").map(|one| (one.number, one.other)).collect()
}

#[test]
fn numbers_handles_and_the_marks_a_relay_knows() {
    let all = Json::read(include_str!("../../vectors/handles_v1.json")).unwrap();
    for row in all.list().unwrap() {
        let [typed, number, whole, shown, split, networks @ ..] = row.list().unwrap() else { panic!() };
        let typed = typed.str().unwrap();
        let got = rules::handle_number(typed);
        assert_eq!((got.number.as_str(), got.whole, got.shown.as_str()), (number.str().unwrap(), whole.bool().unwrap(), shown.str().unwrap()));
        assert_eq!(Json::from(rules::handle_split(typed)), *split);
        for network in networks {
            let [network, fits, hash] = network.list().unwrap() else { panic!() };
            let network = network.str().unwrap();
            assert_eq!(rules::handle_fits(network, &rules::handle_tidy(typed)), fits.bool().unwrap());
            assert_eq!(rules::handle_key(network, typed), hash.str().unwrap())
        }
    }
    assert_eq!(rules::handle_text_code("Your Ghost Messaging verification code is: 482913").as_deref(), Some("482913"));
    assert_eq!(rules::handle_text_code("Your other verification code is: 482913"), None);
}

#[test]
fn contacts_reopen_and_agree_after_the_shared_record() {
    let mut d = Device::new([
        ("me_links", r#"{"phone":"+15550100199","x":"old"}"#),
        ("me_dropped", "x,telegram"),
        ("me_watch", r#"["github:maya","x:jo"]"#),
        ("me_username", "sam"),
        ("me_listed_chosen", "on"),
    ]);
    observe(&mut d);
    d.turn(start);
    d.turn(profile_wake);
    let phone = rules::handle_key("phone", "+15550100199");
    let maya = rules::handle_key("github", "maya");
    let jo = rules::handle_key("x", "jo");
    let words = json!({"dir":"hello","needPhoneRoute":true,"links":json!([json!({"p":"phone","k":phone})]),"listed":true}).to_string();
    assert!(!d.turn(|c| heard(c, 7, &words)));
    assert_eq!(
        sent(&mut d),
        vec![
            r#"{"dir":"hello","sync":2,"name":"sam"}"#.to_owned(),
            r#"{"dir":"phone-route","number":"+15550100199"}"#.into(),
            r#"{"dir":"unlink","p":"x"}"#.into(),
            r#"{"dir":"unlink","p":"telegram"}"#.into(),
            json!({"dir":"watch","add":vec![maya.clone(),jo]}).to_string()
        ]
    );
    let ticket = effects(&d).iter().find(|q| q.kind == "shared").unwrap().ticket;
    d.turn(|core| profile_answer(core, ticket, Some(true), None, None));
    assert_eq!(sent(&mut d), [r#"{"dir":"listed","on":false}"#]);
    let joined = json!({"dir":"joined","list":vec![maya]}).to_string();
    d.turn(|c| heard(c, 7, &joined));
    d.turn(|c| heard(c, 7, &joined));
    d.turn(handle_seen);
    d.open_again();
    observe(&mut d);
    d.turn(start);
    assert_eq!(d.kept("me_joined"), r#"[{"p":"github","h":"maya","at":0,"seen":true}]"#);
    assert_eq!(d.kept("me_links"), r#"{"phone":"+15550100199"}"#);
    assert_eq!(handle_changes(&d.core, true).unwrap().unseen, 0);
    d.turn(|c| handle_remove(c, WatchedHandle { network: "github".into(), handle: "maya".into() }));
    assert_eq!(d.kept("me_joined"), "[]");
}

#[test]
fn watch_only_fresh_handles_in_batches() {
    let mut d = Device::new([("me_links", r#"{"github":"me"}"#)]);
    observe(&mut d);
    d.turn(start);
    let all: Vec<_> = (0..5100).map(|i| format!("name{i}")).collect();
    let count =
        d.turn(|c| handle_watch(c, "github", ["ME", "bad input", "@@NAME1", "name1"].into_iter().chain(all.iter().map(String::as_str)).collect()));
    assert_eq!(count, 5000);
    let sent = sent(&mut d);
    assert_eq!(sent.len(), 13);
    for (i, words) in sent.iter().enumerate() {
        let message = Json::read(words).unwrap();
        assert_eq!(message.get("add").unwrap().list().unwrap().len(), if i == 12 { 200 } else { 400 });
    }
    let one = d.turn(|c| {
        handle_remove(c, WatchedHandle { network: "github".into(), handle: "name2500".into() });
        handle_rows(c, false).unwrap().watch.unwrap()
    });
    assert!(one.front.is_empty());
    assert_eq!(one.keep, [handles::HandleSpan { start: 0, end: 2500 }, handles::HandleSpan { start: 2501, end: 5000 }]);
}

#[test]
fn pending_answers_are_by_network_and_end_when_the_link_changes() {
    let mut d = Device::new([]);
    observe(&mut d);
    d.turn(start);
    for (n, op, net) in [(1, "check", "github"), (2, "check", "github"), (3, "code", "phone"), (4, "unlink", "telegram")] {
        d.turn(|c| handle_request(c, n, op, net, "maya", ""));
    }
    assert_eq!(results(&d), [(2, Some("busy".into()))]);
    d.turn(|c| heard(c, 7, r#"{"dir":"err","about":"code","p":"phone","err":"again"}"#));
    d.wait(8_000, |_| {});
    assert_eq!(d.kept("me_dropped"), "telegram");
    d.turn(outside::reset);
    assert_eq!(results(&d), [(2, Some("busy".into())), (3, Some("relay".into())), (4, None), (1, Some("connection".into()))]);
}

#[test]
fn explicit_username_errors_reach_the_editor_and_leave_the_name_retryable() {
    let mut d = Device::new([]);
    observe(&mut d);
    d.turn(start);
    d.turn(|c| outside::profile_greeted(c, crate::relays::choice::HOME, true));
    d.turn(|c| handle_request(c, 1, "claim", "", "maya", ""));
    let failed = r#"{"dir":"err","about":"claim","err":"Connection lost"}"#;
    d.turn(|c| heard(c, 7, failed));
    assert_eq!(d.kept("me_username"), "");
    d.turn(|c| handle_request(c, 2, "claim", "", "maya", ""));
    d.turn(|c| heard(c, 7, r#"{"dir":"claim","ok":true}"#));
    assert_eq!(d.kept("me_username"), "maya");
    d.turn(|c| handle_request(c, 3, "release", "", "", ""));
    d.turn(|c| heard(c, 7, r#"{"dir":"name"}"#));
    let offline = r#"{"dir":"err","about":"release","err":"Offline, try later"}"#;
    d.turn(|c| heard(c, 7, offline));
    assert_eq!(d.kept("me_username"), "maya");
    assert_eq!(results(&d), [(1, Some("relay".into())), (2, None), (3, Some("relay".into()))]);
    let replies: Vec<_> = effects(&d).into_iter().filter(|it| it.kind == "done").map(|it| it.value).collect();
    assert_eq!(replies, [failed, "", offline]);
}

#[test]
fn holdings_subscribed_before_profile_begin_follow_kept_and_incoming_badges() {
    let mut d = Device::new([]);
    d.feed(92, |core, first, _, out| {
        if let Some(held) = profile_held(core, first) {
            held.put(out)
        }
        crate::calls::Outcome::Done
    });
    d.turn(|c| c.keep("me_special", "founder,alpha".into()));
    d.turn(start);
    d.turn(|c| profile_holdings(c, r#"{"special":["alpha","founder"],"show":"alpha"}"#));
    let held: Vec<_> = d.seen.iter().filter(|it| it.watch == 92).map(|it| badges::ProfileHeld::take(&mut In::new(&it.what)).unwrap()).collect();
    assert_eq!(held.len(), 3);
    assert!(held[0].special.is_empty());
    assert_eq!(held[1].special, ["founder", "alpha"]);
    assert_eq!(held[1].shown.as_deref(), Some("founder"));
    assert_eq!(held[2].shown.as_deref(), Some("alpha"));
}

#[test]
fn the_wardrobe_subscribed_before_start_gets_kept_purchases_and_later_badges() {
    let mut d = Device::new([]);
    d.feed(92, |core, first, _, out| {
        if let Some(held) = profile_held(core, first) {
            held.put(out);
        }
        crate::calls::Outcome::Done
    });
    d.turn(|core| {
        core.keep("me_owned", "np:crystal-valley".into());
        start(core);
    });
    d.turn(|core| profile_presence(core, "busy"));
    d.turn(|core| profile_holdings(core, r#"{"special":["alpha","bughunter"],"show":"alpha"}"#));
    let changes: Vec<_> = d.seen.iter().map(|it| badges::ProfileHeld::take(&mut In::new(&it.what)).unwrap()).collect();
    assert_eq!(changes.len(), 3);
    assert!(changes[0].held.is_empty());
    assert_eq!(changes[1].held, ["np:crystal-valley"]);
    assert_eq!(changes[2].owned, changes[1].owned);
    assert_eq!(changes[2].special, ["bughunter", "alpha"]);
    assert_eq!(changes[2].shown.as_deref(), Some("alpha"));
}

#[test]
fn shop_ownership_reaches_the_profile_after_the_initial_snapshot() {
    let mut d = Device::new([]);
    d.feed(92, |core, first, _, out| {
        if let Some(held) = profile_held(core, first) {
            held.put(out);
        }
        crate::calls::Outcome::Done
    });
    d.turn(start);
    d.turn(|c| profile_holdings(c, r#"{"owned":["d:orbit"]}"#));
    d.turn(|_| {});
    d.turn(|c| profile_holdings(c, r#"{"owned":[]}"#));
    let seen: Vec<_> = d.seen.iter().map(|it| badges::ProfileHeld::take(&mut In::new(&it.what)).unwrap().owned).collect();
    assert_eq!(seen, [vec![], vec![], vec!["d:orbit".to_owned()], vec![]]);
}

#[test]
fn badges_and_items_have_their_own_orders() {
    let mut d = Device::new([("me_packs", "wings"), ("me_owned", "old")]);
    observe(&mut d);
    d.turn(start);
    d.turn(|c| profile_holdings(c, r#"{"packs":["extra","wings","-","UP"],"owned":["next"],"special":["helper","team"],"show":"helper"}"#));
    assert_eq!(d.kept("me_packs"), "wings,extra,-");
    assert_eq!(d.kept("me_owned"), "next");
    let held = profile_held(&d.core, true).unwrap();
    assert_eq!(held.shown.as_deref(), Some("helper"));
    d.turn(|c| profile_badges(c, vec![BadgeFace { id: "a".into(), username: "Maya".into() }]));
    d.turn(|c|heard(c,7,r#"{"dir":"badges","special":{"a":["helper"]},"specialNames":{"maya":["founder","alpha"]},"showNames":{"maya":"alpha"},"names":["MAYA"]}"#));
    let rows = face_badges(&d.core, true).unwrap().rows;
    assert_eq!(rows[0].badges, ["founder", "alpha", "helper"]);
    assert_eq!(rows[0].shown.as_deref(), Some("alpha"));
    assert_eq!(rows[0].verified, Some(true));
}

#[test]
fn newer_words_and_pictures_stay_after_reopening() {
    let mut d = Device::new([("acct_address", "OWN"), ("me_callsign_own", "orbit-15"), ("me_username", "old")]);
    observe(&mut d);
    d.turn(start);
    d.now = 200;
    d.turn(|c| profile_words(c, Some(" Sam  "), None, Some(" here \n now "), None));
    d.turn(|c| profile_picture(c, "sharp", "small", "large"));
    assert!(!d.turn(|c| profile_take(c, "words", 150, r#"{"n":"too old"}"#)));
    assert!(d.turn(|c| profile_take(c, "words", 300, r#"{"n":"New"}"#)));
    d.open_again();
    observe(&mut d);
    d.turn(start);
    let view = profile_now(&d.core).unwrap();
    assert_eq!((view.name.as_str(), view.notes.as_str(), view.status.as_str()), ("New", "orbit-15", "here now"));
    assert_eq!(d.kept("me_picture_full"), "large");
    assert_eq!(pieces(&d.core, "picture").unwrap(), [r#"{"p":"small"}"#, r#"{"pp":"sharp"}"#]);
}

#[test]
fn numbered_questions_do_not_take_one_anothers_reply() {
    let mut d = Device::new([]);
    observe(&mut d);
    d.turn(start);
    for n in [15, 16, 16] {
        d.turn(|c| outside::profile_ask(c, n, &json!({"rid":n as i64,"dir":"curl-kept"}).to_string(), None, Some(10)));
    }
    assert_eq!(results(&d), vec![(16, Some("busy".into()))]);
    assert_eq!(sent(&mut d).len(), 2);
    d.seen.clear();
    d.turn(|c| assert!(!heard(c, 7, r#"{"dir":"curl-kept","rid":99}"#)));
    d.turn(|c| {
        heard(c, 7, r##"{"dir":"sync","p":"#15"}"##);
    });
    d.turn(|c| assert!(heard(c, 7, r#"{"dir":"err","code":"conflict","rid":16}"#)));
    assert_eq!(results(&d), vec![(16, Some("relay".into()))]);
    d.seen.clear();
    d.wait(10, |_| {});
    assert_eq!(results(&d), vec![(15, Some("timeout".into()))]);
}

#[test]
fn account_hints_coalesce_once_and_end_with_the_connection() {
    let mut d = Device::new([]);
    observe(&mut d);
    d.turn(start);
    for index in [-1, 8, 2, 2, 7] {
        d.turn(|c| {
            heard(c, 7, &json!({"dir":"sync-changed","index":index}).to_string());
        });
    }
    d.wait(299, |_| {});
    assert!(effects(&d).is_empty());
    d.wait(1, |_| {});
    assert_eq!(effects(&d).iter().map(|it| it.kind.as_str()).collect::<Vec<_>>(), ["portable", "choices"]);
    d.turn(|c| {
        heard(c, 7, r#"{"dir":"sync-changed","index":0}"#);
    });
    d.turn(profile_afresh);
    d.seen.clear();
    d.wait(500, |_| {});
    assert!(effects(&d).is_empty());
}

#[test]
fn a_paired_computer_can_only_ask_about_phone_links_and_invites() {
    use rules::handle_computer;
    let text = handle_computer(r#"{"what":{"dir":"text","handle":"555 010 0199"}}"#).unwrap();
    assert_eq!(text.handle, "+15550100199");
    assert!(handle_computer(r#"{"dir":"unlink","p":"phone"}"#).is_some());
    assert!(handle_computer(r#"{"dir":"unlink","p":"github"}"#).is_none());
    assert!(handle_computer(r#"{"what":{"dir":"forget"},"dir":"state"}"#).is_none());
    assert!(handle_computer(r#"{"dir":"invite-leave","who":[]}"#).unwrap().invite.is_none());
}

#[test]
fn mixed_badge_lists_keep_string_values_only() {
    let badges = rules::handle_badge_reply(r#"{"ids":["M",7],"names":["MAYA"],"special":{"M":["alpha",4]},"showNames":{"MAYA":"alpha"}}"#);
    assert_eq!(badges.ids, ["M"]);
    assert_eq!(badges.names, ["maya"]);
    assert_eq!(badges.special[0].badges, ["alpha"]);
    assert_eq!(badges.shown_by_name[0].key, "maya");
}

#[test]
fn the_introduction_follows_the_new_account_across_reopening() {
    let mut d = Device::new([("me_username", "maya"), ("me_callsign_seen_maya", "on"), ("me_callsign_account-one", "orbit-55")]);
    d.turn(start);
    assert!(profile_now(&d.core).unwrap().seen);
    d.turn(|core| {
        core.keep("acct_address", "Account-One".into());
        profile_refresh_owner(core);
    });
    let now = profile_now(&d.core).unwrap();
    assert_eq!(now.owner, "account-one");
    assert_eq!(now.notes, "orbit-55");
    assert!(!now.seen);
    d.turn(|core| profile_notes_seen(core, &now.owner));
    assert_eq!(d.kept("me_callsign_seen_account-one"), "on");
    d.open_again();
    d.turn(start);
    assert!(profile_now(&d.core).unwrap().seen);
}

#[test]
fn an_open_notes_editor_cannot_change_accounts() {
    let mut d = Device::new([("acct_address", "ACCOUNT-one"), ("me_callsign_account-one", "orbit-55")]);
    d.turn(start);
    d.turn(|core| {
        core.keep("acct_address", "account-two".into());
        profile_set_notes(core, "account-one", "orbit-100");
    });
    assert_eq!(d.kept("me_callsign_account-one"), "orbit-55");
    let now = profile_now(&d.core).unwrap();
    assert_eq!(now.owner, "account-two");
    assert_eq!(now.notes, now.owner);
}

#[test]
fn opening_sync_waits_for_the_first_group_including_telegram() {
    let recorded = Json::read(include_str!("../../vectors/profile_open_v1.json")).unwrap();
    let mut d = Device::new([]);
    observe(&mut d);
    d.turn(start);
    d.turn(|core| profile_message(core, r#"{"dir":"hello","sync":2}"#));
    let first = effects(&d);
    assert_eq!(first.len(), 7);
    let answer = |d: &mut Device, ticket, success| d.turn(|c| profile_answer(c, ticket, Some(success), None, None));
    answer(&mut d, first[6].ticket, true);
    let jobs = effects(&d);
    let order = jobs.iter().map(|it| it.kind.as_str()).collect::<Vec<_>>();
    // The recording calls onSharedChoices "shared". Its task is "choices".
    // The distinct "shared" task asks the host for an awaited readShared.
    let expected = recorded
        .get("hello")
        .unwrap()
        .list()
        .unwrap()
        .iter()
        .map(|s| match s.str().unwrap() {
            "shared" => "choices",
            other => other,
        })
        .collect::<Vec<_>>();
    assert_eq!(order, expected);
    d.seen.clear();
    for request in &first[3..6] {
        answer(&mut d, request.ticket, request.kind != "curl");
    }
    assert!(effects(&d).is_empty());
    answer(&mut d, jobs[7].ticket, true);
    assert_eq!(effects(&d)[0].kind, "initial");
    d.seen.clear();
    d.turn(|core| profile_message(core, r#"{"dir":"hello"}"#));
    let jobs = effects(&d);
    assert_eq!(jobs.iter().map(|it| it.kind.as_str()).collect::<Vec<_>>(), ["shop", "links", "lists", "curl", "plugins"]);
    d.seen.clear();
    answer(&mut d, jobs[4].ticket, false);
    assert!(effects(&d).is_empty());
}

#[test]
fn a_picture_named_by_its_small_copy_can_become_a_friend_picture() {
    use rules::{PhotoChange::*, profile_photo_change};
    assert_eq!(profile_photo_change("friend", false, false, false, true, false), Small);
    assert_eq!(profile_photo_change("friend", false, true, true, false, false), Own);
    assert_eq!(profile_photo_change("friend", false, true, false, false, false), Skip);
    assert_eq!(profile_photo_change("friend", false, true, false, true, true), Skip);
    assert_eq!(profile_photo_change("friend", true, false, false, false, false), Forget);
    assert_eq!(profile_photo_change("", false, false, false, false, false), Skip);
}

#[test]
fn isolated_username_changes_without_a_signer_go_straight_to_the_directory() {
    let mut d = Device::new([("me_username", "maya")]);
    observe(&mut d);
    d.turn(|c| profile_begin(c, &[], 0, 1, false));
    d.turn(|c| handle_request(c, 1, "state", "", "", ""));
    let last = |d: &Device| effects(d).into_iter().rev().find(|t| t.kind == "phone").unwrap();
    let state = last(&d);
    d.turn(|c| profile_answer(c, state.ticket, None, Some(r#"{"ready":true}"#.into()), None));
    for (n, reply) in [(2, r#"{"dir":"err","err":"Connection lost"}"#), (3, r#"{"ok":false,"err":"taken"}"#), (4, r#"{"ok":true}"#)] {
        d.turn(|c| outside::profile_stand_in(c, &[], 20, 2));
        d.turn(|c| handle_request(c, n, "claim", "", "@Maya.Chen", ""));
        let claim = last(&d);
        assert_eq!(claim.value, r#"{"dir":"claim","name":"maya.chen"}"#);
        assert_eq!(d.kept("me_username"), "maya");
        d.turn(|c| profile_answer(c, claim.ticket, None, Some(reply.into()), None));
    }
    let failure = effects(&d).into_iter().find(|t| t.kind == "done" && t.number == 2).unwrap();
    assert_eq!(Json::read(&failure.value).unwrap().get_str("err"), Some("Connection lost"));
    assert_eq!(d.kept("me_username"), "maya.chen");
    d.turn(|c| handle_request(c, 5, "release", "", "", ""));
    let release = last(&d);
    assert_eq!(release.value, r#"{"dir":"release"}"#);
    d.turn(|c| profile_answer(c, release.ticket, None, Some(r#"{"dir":"released"}"#.into()), None));
    assert_eq!(d.kept("me_username"), "");
    assert_eq!(results(&d), [(1, None), (2, Some("relay".into())), (3, Some("taken".into())), (4, None), (5, None)]);
    assert!(!effects(&d).iter().any(|t| matches!(t.kind.as_str(), "sign" | "rpc")));
}

#[test]
fn isolated_chain_checks_wait_for_the_directory_answer() {
    let mut d = Device::new([("me_username", "matt")]);
    observe(&mut d);
    d.turn(|c| profile_begin(c, &[], 0, 1, true));
    let state = effects(&d).into_iter().find(|t| t.kind == "phone").unwrap();
    d.turn(|c| profile_answer(c, state.ticket, None, Some(r#"{"ready":true}"#.into()), None));
    let key = crate::crypto::public_key(&[7; 32]).unwrap();
    d.turn(|c| outside::profile_stand_in(c, &key, 20, 2));
    d.turn(|c| outside::profile_chain(c, 7));
    assert!(results(&d).is_empty());
    let name = effects(&d).into_iter().rev().find(|t| t.kind == "phone").unwrap();
    assert_eq!(name.value, r#"{"dir":"name"}"#);
    let chain = json!({"chainId":crate::money::chain::OWN.id,"contract":crate::money::names::CONTRACT.to_lowercase(),"on":true});
    let reply = json!({"dir":"name","k":usernames::name_key("matt"),"chain":chain});
    d.turn(|c| profile_answer(c, name.ticket, None, Some(reply.to_string()), None));
    assert_eq!(results(&d), [(7, None)]);
    assert_eq!(profile_now(&d.core).unwrap().chain.as_deref(), Some("on"));
}

#[test]
fn profile_transport_problems_keep_the_phone_and_sync_answers_distinct() {
    use rules::{profile_kept_code, profile_phone_error, profile_phone_words, profile_problem};
    // The pre-port _result and _askKept with the same reply and each reason.
    let said = r#"{"err":"Too late","code":"later"}"#;
    for (reason, code, unheard, kept) in [
        ("connection", None, true, ""),
        ("timeout", None, true, ""),
        ("unreachable", None, true, ""),
        ("busy", Some("busy"), false, ""),
        ("login_timeout", None, false, "refused"),
        ("lookup", None, false, "refused"),
        ("taken", Some("taken"), false, "taken"),
        ("relay", Some("later"), false, "later"),
        ("odd", Some("odd"), false, "odd"),
    ] {
        let problem = profile_problem(reason, said);
        assert_eq!((problem.code.as_deref(), problem.unheard), (code, unheard));
        assert_eq!(profile_kept_code(unheard, code), kept);
    }
    assert_eq!(profile_problem("relay", said).detail.as_deref(), Some("Too late"));
    assert_eq!(profile_problem("lookup", said).detail.as_deref(), Some(said));
    assert_eq!(profile_problem("relay", "broken"), profile_problem("relay", "{}"));
    assert_eq!(profile_phone_words("PlatformException(failed, first, second, null)"), "first");
    assert_eq!(profile_phone_words("PlatformException(b, one\ntwo, three)"), "one\ntwo");
    assert_eq!(profile_phone_error("bad", false, None), r#"{"dir":"err","err":"bad"}"#);
    assert_eq!(profile_phone_error("bad", true, None), r#"{"dir":"err","err":"bad","code":null}"#);
    assert_eq!(profile_phone_error("bad", true, Some("taken")), r#"{"dir":"err","err":"bad","code":"taken"}"#);
}

#[test]
fn paired_computer_answers_keep_the_released_field_order() {
    let ways = r#"{"phone":"text"}"#;
    let links = r#"{"phone":"+12345","github":"git"}"#;
    let reply = |action, handle| rules::handle_computer_reply(action, true, ways, links, action != "state", handle, 3);
    assert_eq!(reply("state", ""), r#"{"ready":true,"ways":{"phone":"text"},"links":{"phone":"+12345","github":"git"},"listed":false}"#);
    assert_eq!(reply("listed", ""), r#"{"dir":"listed","on":true}"#);
    assert_eq!(reply("text", "+54321"), r#"{"dir":"text","p":"phone","handle":"+54321"}"#);
    assert_eq!(reply("code", "+12345"), r#"{"dir":"linked","p":"phone","handle":"+12345"}"#);
    assert_eq!(reply("unlink", ""), r#"{"dir":"unlinked","p":"phone"}"#);
    assert_eq!(reply("invite-leave", ""), r#"{"left":3}"#);
    assert_eq!(rules::handle_accounts(links), r#"{"github":"git"}"#);
    assert_eq!(rules::handle_open_networks(), [0, 1, 2]);
    assert!(rules::handle_can_follow(false, false));
    assert!(!rules::handle_can_follow(false, true));
    let login = json!({"handle":"h","about":json!({"z":"z","a":1i64,"b":true,"c":"c"})});
    assert_eq!(rules::login(&login).to_string(), r#"{"handle":"h","about":{"z":"z","c":"c"}}"#);
    assert_eq!(rules::profile_choice_ids(), ["galaxy", "lotus", "orbit", "star-spine"]);
    let saved = ["wings", "blue", "with", "", "silver"].map(String::from).to_vec();
    assert_eq!(rules::profile_choice_text(saved), r#"{"galaxy":"wings","lotus":"blue","orbit":"with"}"#);
}

#[test]
fn a_local_border_survives_a_preview_but_never_goes_in_a_greeting() {
    use rules::{WardrobeLook, wardrobe_read, wardrobe_wear, wardrobe_write};
    let look = WardrobeLook {
        decoration: "dec".into(),
        border: "old".into(),
        banner: "bnr".into(),
        name: "name".into(),
        effect: "eff".into(),
        frame: "fr".into(),
        nameplate: "plate".into(),
    };
    let text = wardrobe_write(look.clone());
    assert_eq!(text, r#"{"d":"dec","fr":"fr","bn":"bnr","ne":"name","pe":"eff","np":"plate"}"#);
    let read_back = wardrobe_read(&text).unwrap();
    assert_eq!(read_back, wardrobe_wear(look.clone(), "r", ""));
    let changed = wardrobe_wear(look, "fr", "");
    assert_eq!(changed.border, "old");
    assert_eq!(wardrobe_write(changed), r#"{"d":"dec","bn":"bnr","ne":"name","pe":"eff","np":"plate"}"#);
    assert_eq!(rules::wardrobe_kinds(), ["d", "fr", "bn", "ne", "pe", "np"]);
    assert!(wardrobe_read("[]").is_none());
    let newer = wardrobe_read(r#"{"d":"future-art","r":"neon","ne":"?"}"#).unwrap();
    assert_eq!(wardrobe_write(newer), r#"{"d":"future-art"}"#);
}

#[test]
fn an_exact_cosmetic_wins_over_a_levelled_prefix_in_any_build() {
    use rules::{WardrobePiece, wardrobe_find};
    let piece = |kind: &str, id: &str| WardrobePiece {
        kind: kind.into(),
        id: id.into(),
        pack: None,
        price: None,
        levels: vec![],
        defaults: vec![],
        retired: false,
    };
    let fixture = vec![
        WardrobePiece { levels: vec![500], ..piece("np", "orbit") },
        piece("np", "orbit-two"),
        WardrobePiece { defaults: vec!["prismatic".into()], ..piece("np", "galaxy") },
        piece("ne", "galaxy"),
    ];
    let find = |kind, id| wardrobe_find(kind, id, Some(fixture.clone()));
    assert_eq!(find("np", "orbit-two").as_deref(), Some("orbit-two"));
    assert_eq!(find("np", "orbit-2").as_deref(), Some("orbit"));
    assert_eq!(find("np", "galaxy-3").as_deref(), Some("galaxy"));
    assert!(find("ne", "galaxy-3").is_none());
    assert!(find("np", "").is_none());
    assert!(find("np", "unknown").is_none());
    assert_eq!(wardrobe_find("np", "galaxy-3", None).as_deref(), Some("galaxy"));
    assert!(wardrobe_find("ne", "galaxy-3", None).is_none());
}

#[test]
fn startup_uses_the_empty_profile_and_the_real_edit_limits() {
    let blanks = profile_defaults();
    assert_eq!(blanks.now.mode, "online");
    assert_eq!(blanks.now.owner, "");
    assert_eq!(blanks.now.worn, "{}");
    assert_eq!(blanks.now.own, "[]");
    assert!(!blanks.now.seen && !blanks.now.shares);
    assert!(blanks.photos.small.is_empty() && blanks.photos.past.is_empty());
    assert_eq!(blanks.modes, ["online", "away", "busy", "invisible"]);
    assert_eq!((blanks.past_most, blanks.status_most), (6, 80));
}

#[test]
fn handle_rows_reuse_the_shown_slices_and_mark_only_old_arrivals_seen() {
    use handles::HandleSpan;
    let mut d = Device::new([
        ("me_watch", r#"["github:amy","github:bob","github:cyd"]"#),
        ("me_joined", r#"[{"p":"github","h":"bob","at":100},{"p":"github","h":"amy","at":100}]"#),
    ]);
    d.turn(start);
    let who = |name: &str| WatchedHandle { network: "github".into(), handle: name.into() };
    let join = |c: &mut Core, name| handles::arrived(c, &json!({"list":vec![rules::handle_key("github", name)]}));
    let first = handle_rows(&d.core, true).unwrap();
    assert_eq!(first.unseen, 2);
    assert_eq!(first.watch.unwrap().front, [who("amy"), who("bob"), who("cyd")]);
    let add = d.turn(|c| {
        handle_watch(c, "github", vec!["dan"]);
        join(c, "cyd");
        handle_rows(c, false).unwrap()
    });
    let watch = add.watch.unwrap();
    assert_eq!(watch.front, [who("dan")]);
    assert_eq!(watch.keep, [HandleSpan { start: 0, end: 3 }]);
    let arrived = add.joined.unwrap();
    assert_eq!(arrived.front[0].who, who("cyd"));
    assert_eq!(arrived.keep, [HandleSpan { start: 0, end: 2 }]);
    assert_eq!(add.unseen, 3);
    let remove = d.turn(|c| {
        handle_remove(c, who("bob"));
        handle_rows(c, false).unwrap()
    });
    assert_eq!(remove.watch.unwrap().keep, [HandleSpan { start: 0, end: 2 }, HandleSpan { start: 3, end: 4 }]);
    assert_eq!(remove.joined.unwrap().keep, [HandleSpan { start: 0, end: 1 }, HandleSpan { start: 2, end: 3 }]);
    assert_eq!(remove.unseen, 2);
    let seen = d.turn(|c| {
        handle_seen(c);
        join(c, "dan");
        handle_rows(c, false).unwrap()
    });
    assert!(seen.watch.is_none());
    let arrivals = seen.joined.unwrap();
    assert!(arrivals.mark_seen);
    assert_eq!(arrivals.keep, [HandleSpan { start: 0, end: 2 }]);
    assert_eq!(arrivals.front[0].who, who("dan"));
    assert!(!arrivals.front[0].seen);
    assert_eq!(seen.unseen, 1);
    let mixed = d.turn(|c| {
        handle_watch(c, "github", vec!["eve"]);
        handle_remove(c, who("dan"));
        handle_remove(c, who("eve"));
        handle_remove(c, who("cyd"));
        handle_rows(c, false).unwrap()
    });
    let last = mixed.watch.unwrap();
    assert!(last.front.is_empty());
    assert_eq!(last.keep, [HandleSpan { start: 1, end: 2 }]);
    assert_eq!(mixed.joined.unwrap().keep, [HandleSpan { start: 2, end: 3 }]);
    let empty = d.turn(|c| {
        handles::clear(c);
        handle_rows(c, false).unwrap()
    });
    assert!(empty.watch.unwrap().keep.is_empty());
    assert!(empty.joined.unwrap().keep.is_empty());
    assert_eq!(empty.unseen, 0);
    assert!(handle_rows(&d.core, false).is_none());
}

#[test]
fn silence_only_the_cancelled_operation_and_ignore_repeated_vpn_balances() {
    use rules::{profile_balance_change, profile_cancelled};
    for (unheard, code, sync, login) in [(true, None, true, false), (false, Some("browser"), false, true), (false, Some("busy"), false, false)] {
        assert_eq!(profile_cancelled("sync", unheard, code), sync);
        assert_eq!(profile_cancelled("signin", unheard, code), login);
        assert!(!profile_cancelled("proof", unheard, code));
    }
    assert_eq!(profile_balance_change(3, 3), None);
    assert_eq!(profile_balance_change(3, 0).as_deref(), Some(r#"{"dir":"hello","n":0}"#));
    assert_eq!(profile_balance_change(0, 42).as_deref(), Some(r#"{"dir":"hello","n":42}"#));
    assert_eq!(profile_balance_change(42, 42), None);
    assert!(rules::handle_texts(Some("text")));
    assert!(!rules::handle_texts(Some("proof")));
    assert!(!rules::handle_texts(None));
    assert_eq!(rules::handle_limit(), 5000);
    assert!(rules::profile_intro_seen("me", "me", true));
    assert!(!rules::profile_intro_seen("you", "me", true));
    assert!(!rules::profile_intro_seen("me", "me", false));
}

#[test]
fn released_preview_fields_do_not_make_an_incomplete_proof_valid() {
    let cases = crate::json::Json::read(include_str!("../../vectors/profile_preview_v0166.json")).unwrap();
    for case in cases.list().unwrap() {
        let [text, good, did, key_length, words, time, message] = case.list().unwrap() else { panic!() };
        let got = rules::profile_check(text.str().unwrap());
        assert_eq!(Some(got.problem.is_none()), good.bool());
        assert!(got.problem.is_some());
        assert_eq!(got.did, did.str().unwrap());
        assert_eq!(got.key.map(|k| k.len() as i64), key_length.int());
        assert_eq!(got.words, words.str().unwrap());
        assert_eq!(got.at, time.int());
        if let Some(line) = got.bad_line {
            assert!(message.str().unwrap().contains(&line));
        }
    }
}

fn open_browser(device: &mut Device) -> u32 {
    observe(device);
    device.turn(start);
    device.turn(|c| handle_request(c, 1, "signin", "discord", "", ""));
    device.turn(|c| heard(c, 7, r#"{"dir":"link","p":"discord","url":"https://example.org/signin"}"#));
    effects(device).into_iter().find(|t| t.kind == "open").unwrap().ticket
}

#[test]
fn released_sign_in_wait_begins_after_the_browser_opens() {
    let mut device = Device::new([]);
    let ticket = open_browser(&mut device);
    device.wait(2_000, |_| {});
    device.turn(|c| profile_answer(c, ticket, Some(true), None, None));
    device.wait(599_999, |_| {});
    assert!(results(&device).is_empty());
    device.wait(1, |_| {});
    assert_eq!(results(&device), [(1, Some("login_timeout".into()))]);
}

#[test]
fn released_sign_in_waits_for_the_browser_before_returning_the_profile() {
    for opened in [true, false] {
        let mut device = Device::new([]);
        let ticket = open_browser(&mut device);
        device.turn(|c| heard(c, 7, r#"{"dir":"linked","p":"discord","handle":"maya","about":{"name":"Maya"}}"#));
        assert!(results(&device).is_empty());
        device.turn(|c| profile_answer(c, ticket, Some(opened), None, None));
        assert_eq!(results(&device), [(1, (!opened).then(|| "browser".into()))]);
        if opened {
            let result = effects(&device).into_iter().find(|it| it.kind == "done").unwrap();
            assert_eq!(result.value, r#"{"handle":"maya","about":{"name":"Maya"}}"#);
        }
    }
}

#[test]
fn released_sign_in_profile_has_a_string_handle() {
    let answer = json!({"about":json!({"name":"Maya"})});
    assert_eq!(rules::login(&answer).to_string(), r#"{"handle":"","about":{"name":"Maya"}}"#);
}

#[test]
fn sign_in_honors_an_explicit_wait() {
    let mut device = Device::new([]);
    observe(&mut device);
    device.turn(start);
    device.turn(|c| outside::handle_sign_in(c, 3, "discord", 700));
    device.turn(|c| heard(c, 7, r#"{"dir":"link","p":"discord","url":"https://example.org/signin"}"#));
    let open = effects(&device).into_iter().find(|t| t.kind == "open").unwrap();
    device.wait(800, |_| {});
    device.turn(|c| profile_answer(c, open.ticket, Some(true), None, None));
    device.wait(699, |_| {});
    assert!(results(&device).is_empty());
    device.wait(1, |_| {});
    assert_eq!(results(&device), [(3, Some("login_timeout".into()))]);
}

#[test]
fn an_account_whose_username_is_not_kept_has_it_back_from_the_relay() {
    let held = json!({"dir":"name","k":crate::account::profile::usernames::name_key("maya"),"n":"maya"}).to_string();
    let after = |kept: &[(&'static str, &'static str)], answer: &str| {
        let home = ("me_relay", crate::relays::choice::HOME);
        let mut d = Device::new(kept.iter().copied().chain([home]));
        observe(&mut d);
        d.turn(start);
        d.turn(|c| outside::profile_greeted(c, crate::relays::choice::HOME, true));
        d.turn(|c| heard(c, 7, answer));
        d.kept("me_username").to_owned()
    };
    let account = ("acct_address", "0x1111111111111111111111111111111111111111");
    assert_eq!(after(&[account], &held), "maya");
    assert_eq!(after(&[account], r#"{"dir":"name"}"#), "", "one given up stays so");
    assert_eq!(after(&[account], r#"{"dir":"err","about":"name","err":"Offline"}"#), "");
    assert_eq!(after(&[], &held), "", "no account, nothing asked");
}
