use super::inbox::*;
use super::menu::*;
use super::phone::*;
use super::*;
use crate::linked::LinkedChat;
use crate::running::tests::Device;

#[test]
fn delayed_lines_are_current_and_bounded() {
    let mut d = Device::new([]);
    d.turn(|core| notices_begin(core, 9));
    d.now = 10;
    for i in 0..10 {
        let row = d.turn(|core| chats::chat_in(core, "@friend", &format!("note {i}"), i + 1, true, None));
        d.turn(|core| notice_soon(core, 9, row.thread, None, 300, 1200));
        d.now += 100;
    }
    assert_eq!(d.wake, Some(1210));
    d.now = 1210;
    d.core.now = d.now;
    deliver(&mut d.core);
    let fresh = friend_notices(&d.core, false).unwrap();
    assert_eq!(fresh.len(), 1);
    assert_eq!(fresh[0].unread, 10);
    assert_eq!(fresh[0].lines.len(), 8);
    assert_eq!(fresh[0].lines[0].body, "note 2");
    let thread = fresh[0].thread;
    d.turn(|core| notice_soon(core, 9, thread, None, 300, 1200));
    d.turn(|core| chats::chat_read(core, thread));
    d.core.now += 300;
    deliver(&mut d.core);
    assert!(friend_notices(&d.core, false).is_none());
    d.turn(|core| notice_soon(core, 9, thread, None, 300, 1200));
    d.turn(|core| notices_begin(core, 10));
    assert!(!d.core.is_later(TIMER));
}

#[test]
fn previews_and_sound() {
    assert!(!notice_preview(true, "open", false, false, 0));
    assert!(!notice_preview(true, "400", true, true, 300));
    assert!(notice_preview(true, "400", false, false, 399));
    assert!(!notice_preview(true, "400", false, false, 400));
    assert_eq!(desktop_lines(vec!["text", "two"], false), [""]);
    assert_eq!(desktop_lines(vec!["**note**"], true), ["note"]);
    assert_eq!(desktop_lines(vec!["one", " two   words", "3", "4", "5"], true), ["two words", "3", "4", "5"]);
    assert_eq!(notice_chime(5, None, false, false, true), Chime::Message);
    assert_eq!(notice_chime(5, None, true, true, true), Chime::Activity);
    assert_eq!(notice_chime(100, Some(105), false, true, true), Chime::Silent);
    assert_eq!(notice_chime(2005, Some(5), false, true, true), Chime::Callsign);
    assert_eq!(inbox_tone("space:1"), NoticeTone::Activity);
    assert_eq!(inbox_tone("account:devices"), NoticeTone::Problem);
    assert_eq!(notice_words("I sent you 50 Stardust\nStardust receipt: abcd"), "I sent you 50 Stardust");
    assert!(quiet_text(true, true, true, false, 22, "helpful"));
    assert!(!quiet_text(true, true, true, false, 6, "CALL ME!"));
    assert!(quiet_text(true, true, false, true, 3, "help"));
    assert!(!quiet_text(true, true, true, true, 7, "ordinary"));
}

#[test]
fn phones_and_codes() {
    let now = 1_000_000;
    let row = |code: &str, at| NoticeLine { body: format!("Your verification code is {code}"), at };
    let texts = vec![row("482913", now - 100), row("482913", now), row("653482", now - 600_000), row("561843", now + 60_001)];
    let shown = phone_lines("", texts.clone(), false, now);
    assert_eq!(shown.len(), 1);
    assert!(shown[0].body.is_empty());
    assert_eq!(recent_codes(texts, now), [RecentCode { code: "482913".into(), at: now }]);
    assert!(peek_friends(r#"[{"s":"invited"}]"#));
    assert_eq!(peek_action(0, 3, true, true, Some(true)), PeekAction::Reset);
    assert_eq!(peek_action(2, 1, true, true, Some(true)), PeekAction::Settle);
    assert_eq!(peek_action(2, 1, false, true, Some(true)), PeekAction::Fetch);
    assert_eq!(
        text_notice(TextAlert { thread: 1, open: false, muted: false, bubble: true, latest: Some("ok"), hush: "", senders: vec![], stranger: false }),
        TextNotice::Bubble
    );
    assert_eq!(
        text_notice(TextAlert { thread: 1, open: false, muted: false, bubble: false, latest: None, hush: "", senders: vec![], stranger: false }),
        TextNotice::Clear
    );
}

#[test]
fn a_gathering_is_consumed_once() {
    let first = gathering_notice(GatheringAlert {
        kept: r#"{"old":50}"#,
        id: "new",
        until: 200,
        now: 100,
        mine: true,
        ready: true,
        on: false,
        snoozed: false,
        in_call: false,
        showing: false,
    });
    assert!(!first.tell);
    assert_eq!(first.kept, r#"{"new":200}"#);
    assert!(
        !gathering_notice(GatheringAlert {
            kept: &first.kept,
            id: "new",
            until: 200,
            now: 101,
            mine: true,
            ready: true,
            on: true,
            snoozed: false,
            in_call: false,
            showing: false
        })
        .tell
    );
    let m = |at| NoticeMention { at, mine: false, names_me: true };
    assert_eq!(mention_to_tell(true, false, 1, vec![m(1), m(5), m(5), m(3)]), Some(1));
}

fn row(unread: u32, at: i64) -> LinkedChat {
    LinkedChat {
        id: "one".into(),
        title: "May".into(),
        at,
        said: "hello".into(),
        kind: None,
        unread,
        group: false,
        picture: None,
        from_me: false,
        muted: false,
        pinned: false,
        archived: false,
        invite: false,
        service: false,
        stranger: false,
        cold: false,
        flag: None,
        listed: true,
    }
}

#[test]
fn watching_a_network_resets_the_baseline_and_keeps_microsecond_precision() {
    let first = inbox_watch(true, None, 1000, vec![], vec!["Signal"]);
    assert_eq!(first, InboxWatch { since: Some(1000), compare: false, keep_alive: true });
    let next = inbox_watch(true, first.since, 1100, vec!["Signal"], vec!["Signal"]);
    assert_eq!(next, InboxWatch { since: Some(1000), compare: true, keep_alive: false });
    let tells = [999, 1000, 1001].map(|at| {
        inbox_change(IncomingAlert {
            network: "signal",
            chat: row(1, at),
            was: 0,
            since: next.since.unwrap(),
            event: None,
            quiet: false,
            prior: None,
            screen: NoticeScreen { front: false, chat: None, thread: None, links: "" },
        })
        .tell
        .is_some()
    });
    assert_eq!(tells, [false, false, true]);
    let off = inbox_watch(false, next.since, 1200, vec!["Signal"], vec![]);
    assert!(off.since.is_none() && off.keep_alive);
    assert!(!inbox_watch(true, off.since, 1300, vec![], vec!["Signal"]).compare);
}

#[test]
fn counts_before_start_are_not_news() {
    let mut d = Device::new([]);
    let screen = NoticeScreen { front: true, chat: None, thread: None, links: "" };
    let mut check = |chat, unread| {
        d.turn(|core| inbox_notices(core, "signal", Some(vec![row(unread, 10)]), NoticeScreen { chat, ..screen.clone() }, vec![], vec![], vec![]))
    };
    assert!(check(None, 2).tell.is_empty());
    assert!(check(Some("signal:one"), 3).tell.is_empty());
    assert_eq!(check(None, 4).tell[0].key, "signal:one");
    assert_eq!(check(None, 0).clear, ["signal:one"]);
}

#[test]
fn thread_roots_follow_the_first_reply_and_keep_precise_times() {
    // v0.16.6 InboxThreads.roots and lineOf, including a service summary with no held replies.
    let row = |id, at, root, replies| ThreadItem { id, at, root, replies, sender: "", broadcast: false, latest: None, who: None };
    let view = thread_positions(vec![
        row("summary", 1000, None, 4),
        row("a", 1001, None, 0),
        row("b", 1002, None, 0),
        row("second", 1005, Some("b"), 0),
        row("first", 1004, Some("b"), 0),
        row("last", 1006, Some("a"), 0),
    ]);
    assert_eq!(view.threads.iter().map(|t| (t.root, t.at)).collect::<Vec<_>>(), [(2, 1005), (1, 1006), (0, 1000)]);
    assert_eq!(view.threads[0].replies, [4, 3]);
    assert_eq!(view.threads[2].count, 4);
}

#[test]
fn each_reply_is_somewhere() {
    let item = |id, root, broadcast| ThreadItem { id, at: 1, sender: "", root, broadcast, replies: 0, latest: None, who: None };
    let view = thread_positions(vec![
        item("one", None, false),
        item("a", Some("one"), false),
        item("b", Some("a"), false),
        item("c", Some("gone"), false),
        item("d", Some("one"), true),
    ]);
    assert_eq!(view.timeline, [0, 3, 4]);
    assert_eq!(view.strays, [3]);
    assert_eq!(view.threads[0].replies, [1, 2, 4]);
    assert_eq!(inbox_list_with("a\u{1f}b", "a", false), "b");
}

#[test]
fn addresses_as_typed() {
    let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/compose_v1.json")).unwrap();
    for row in cases.as_array().unwrap() {
        assert_eq!(compose_plan(row[0].as_str().unwrap()).typed.is_some(), row[1].as_bool().unwrap());
    }
}

#[test]
fn a_new_conversation_can_become_a_contact_during_the_check() {
    let mut d = Device::new([]);
    d.now = 100;
    d.turn(|core| guard_network(core, "signal", true));
    let mut policy = GuardPolicy { groups: false, marks_strangers: true, contacts: vec![], non_personal: vec![], gone: vec![] };
    d.turn(|core| guard_review(core, "signal", vec![], policy.clone()));
    d.now += 300;
    let chat = row(1, 200);
    let work = d.turn(|core| guard_review(core, "signal", vec![chat.clone()], policy.clone()));
    assert!(work.fetch.is_empty());
    policy.marks_strangers = false;
    let work = d.turn(|core| guard_review(core, "signal", vec![chat.clone()], policy.clone()));
    assert_eq!(work.fetch, ["one"]);
    assert_eq!(guarded_chats(&d.core, "signal").len(), 1);
    policy.contacts.push("one");
    let lines = vec![GuardLine { mine: false, text: "hello" }];
    assert_eq!(d.turn(|core| guard_fetched(core, "signal", chat, policy, Some(lines))), None);
    assert!(guarded_chats(&d.core, "signal").is_empty());
    assert!(!d.core.kept("humancheck_signal").is_empty());
}

#[test]
fn a_review_that_remembered_an_older_chat_expires_immediately() {
    use super::guard::*;
    let review = |kept: &str, chats| {
        let policy = GuardPolicy { groups: false, marks_strangers: false, contacts: vec![], non_personal: vec![], gone: vec![] };
        guard_step(GuardRequest { network: "signal", kept, pending: vec![], now: 10, step: GuardStep::Review, chat: "", chats, policy, lines: None })
    };
    let initial = review("", vec![]);
    let changed = review(&initial.kept.unwrap(), vec![row(1, 5)]);
    assert_eq!(changed.wake, Some(10));
    assert!(changed.fetch.is_empty());
    let unchanged = review(&changed.kept.unwrap(), vec![row(1, 5)]);
    assert!(unchanged.kept.is_none());
    assert!(unchanged.wake.is_none());
}

#[test]
fn a_synchronous_list_holds_a_new_chat_before_asking_and_drops_late_answers() {
    use super::guard::*;
    let policy = GuardPolicy { groups: false, marks_strangers: false, contacts: vec![], non_personal: vec![], gone: vec![] };
    let old = guard_step(GuardRequest {
        network: "signal",
        kept: "",
        pending: vec![],
        now: 1,
        step: GuardStep::Review,
        chat: "",
        chats: vec![],
        policy: policy.clone(),
        lines: None,
    });
    let new = guard_step(GuardRequest {
        network: "signal",
        kept: &old.kept.unwrap(),
        pending: vec![],
        now: 5,
        step: GuardStep::Review,
        chat: "",
        chats: vec![row(1, 4)],
        policy: policy.clone(),
        lines: None,
    });
    assert_eq!(new.wake, Some(5));
    assert_eq!(new.fetch, ["one"]);
    assert_eq!(new.pending.len(), 1);
    let held = new.kept.unwrap();
    let saved = guard_snapshot("signal", &held);
    assert!(saved.chats[0].held);
    assert_eq!(saved.chats[0].id, "one");
    assert_eq!(guard_order(vec![4, 7, 4, 5]), [1, 3, 0, 2]);
    let released = guard_step(GuardRequest {
        network: "signal",
        kept: &held,
        pending: new.pending,
        now: 6,
        step: GuardStep::Release,
        chat: "one",
        chats: vec![],
        policy: policy.clone(),
        lines: None,
    });
    let later = guard_step(GuardRequest {
        network: "signal",
        kept: &released.kept.unwrap(),
        pending: released.pending,
        now: 7,
        step: GuardStep::Fetched,
        chat: "one",
        chats: vec![row(1, 4)],
        policy,
        lines: Some(vec![]),
    });
    assert!(later.say.is_none());
    assert!(later.pending.is_empty());
    let question = guard_question("signal", "one", 0);
    assert!(guard_accepts(question.clone(), &question.answers[0]));
    assert!(guard_prompt(question, false).starts_with("Automatic check"));
}

#[test]
fn the_directory_has_separate_lists_for_routes_and_faces() {
    let people = ["blocked", "asked", "yes", "invited"].map(|state| DirectoryPerson { state, username: "al", name: "Alex" });
    let shown = directory_rows(people.to_vec(), "@AL");
    assert_eq!(shown.peers, [1, 2, 3]);
    assert_eq!(shown.friends, [2]);
    assert!(directory_rows(people.to_vec(), "Betty").friends.is_empty());
}

#[test]
fn a_thread_target_replaces_the_previous_message_only_once() {
    let event = AlertLine { id: "new", thread: Some("root"), mine: false, at: 3, text: "text", broadcast: false, blocked: false, visible: true };
    let screen = NoticeScreen { front: true, chat: Some("signal:one"), thread: None, links: "" };
    let change = inbox_change(IncomingAlert {
        network: "signal",
        chat: row(2, 2),
        was: 1,
        since: 1,
        event: Some(event.clone()),
        quiet: false,
        prior: Some("previous".into()),
        screen: screen.clone(),
    });
    let target = change.tell.unwrap().key;
    assert_eq!(target, "signal:one\u{1e}new\u{1f}root");
    assert_eq!(change.clear.as_deref(), Some("previous"));
    assert!(
        inbox_change(IncomingAlert {
            network: "signal",
            chat: row(3, 2),
            was: 2,
            since: 1,
            event: Some(event),
            quiet: false,
            prior: Some(target),
            screen
        })
        .tell
        .is_none()
    );
}

#[test]
fn routes_and_actions_on_a_waking_phone() {
    assert_eq!(outgoing_route(vec!["@bee"], true, true), OutgoingRoute::Username);
    assert_eq!(outgoing_route(vec!["+1", "@bee"], true, false), OutgoingRoute::UsernameAlone);
    assert_eq!(outgoing_route(vec!["+1"], true, true), OutgoingRoute::TextsOff);
    assert_eq!(outgoing_route(vec!["+1"], false, false), OutgoingRoute::Text);
    assert_eq!(notice_button("reply", "  ").action, ButtonAction::Nothing);
    assert_eq!(notice_button("reply", " yes ").reply, "yes");
    assert_eq!(notice_button("read", "").action, ButtonAction::MarkRead);
    assert_eq!(notice_button("mute", "").action, ButtonAction::Mute);
}

#[test]
fn android_changes_and_buttons_keep_their_context() {
    assert_eq!(phone_lock_change("app_lock_hide", Some("open")), PhoneLockChange::Open);
    assert_eq!(phone_lock_change("notif_preview", Some("on")), PhoneLockChange::Refresh);
    assert!(!phone_previews(None, "open", false, false, 0));
    assert!(phone_previews(None, "open", true, false, 0));
    assert!(!phone_previews(Some("off"), "", false, false, 0));
    assert!(phone_button("ghost.REPLY", -1, Some("hello"), None, false).is_none());
    assert!(phone_button("ghost.CHAT_READ", -3, None, None, false).is_none());
    assert!(phone_button("ghost.CHAT_REPLY", 1, Some(" "), None, false).is_none());
    let tap = phone_button("ghost.CHAT_REPLY", 1, Some(" yes "), None, false).unwrap();
    assert!(tap.wake);
    assert_eq!(tap.words.as_deref(), Some("yes"));
    assert_eq!(phone_body("**hi**", None, false, false, false, false), "New message");
    assert_eq!(phone_body("", None, false, true, true, false), "📷 Picture");
}

#[test]
fn android_buttons_wait_in_order_with_the_oldest_fifty_kept() {
    let mut queue = r#"[{"type":"chatAction","do":"read","thread":8}]"#.to_string();
    for n in 0..51 {
        queue = phone_queue(&queue, "reply", n, Some("yes"));
    }
    let items = phone_queued(&queue);
    assert_eq!(items.len(), 50);
    assert_eq!(items[0].words, None);
    assert_eq!(items[49].thread, 48);
    assert_eq!(items[49].words.as_deref(), Some("yes"));
}

#[test]
fn phone_conversations_keep_bridge_groups_out_of_the_carrier_reply_path() {
    let person = PhoneRecipient { address: "415".into(), name: Some("Maya".into()), business: None, group: None, stand_in: false, known: true };
    let one = phone_conversation(3, vec![person.clone()], None, false, None);
    assert!(one.reply && !one.strangers);
    assert_eq!(one.title, "Maya");
    let bridge = phone_conversation(-3, vec![person], None, true, Some("Study"));
    assert!(bridge.group && bridge.google_group && !bridge.reply);
    assert_eq!(bridge.title, "Study");
    assert_eq!(phone_notice_route(1 << 40, true).tag.as_deref(), Some("chat"));
    assert!(!phone_notice_route(1 << 40, true).bubble);
    assert!(phone_notice_route(3, true).redraw);
    assert!(!phone_chime(true, true, true, false).sound);
    assert!(phone_chime(true, false, true, false).sound);
    let line = |outgoing, read| PhoneLineState { outgoing, read };
    assert_eq!(phone_unread(vec![line(false, false), line(true, false), line(false, true), line(false, false)]), [3, 0]);
}

#[test]
fn an_android_wake_with_unavailable_chats_still_needs_a_generic_notice() {
    // The phone has signed in but its chats failed to open. A packet is still held,
    // and the user has not been told of it. Do not just settle the connection.
    let (held, told, here, running) = (1, 0, true, true);
    assert_eq!(peek_action(held, told, here, running, Some(false)), PeekAction::Fetch);
    assert_eq!(peek_action(held, held, here, running, Some(false)), PeekAction::Wait, "the same count is not announced again");
    assert_eq!(peek_action(held, told, here, false, None), PeekAction::Wait, "a computer alone is still quiet");
    assert_eq!(peek_action(held, told, here, running, None), PeekAction::Fetch, "the phone is still opening");
    assert_eq!(peek_action(0, held, here, running, Some(false)), PeekAction::Reset);
    assert_eq!(peek_action(held, told, here, running, Some(true)), PeekAction::Settle, "the retry succeeded");
}
