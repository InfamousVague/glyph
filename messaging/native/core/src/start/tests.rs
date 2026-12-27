use super::choices::*;
use super::handover::*;
use super::*;
use crate::net::start::former_hub;
use crate::running::{QUESTIONS, tests::Device};

fn page() -> StartDevice<'static> {
    let chats = StartChats { file: None, old_form: None, base: 0, record: None, record_file: None, again: false, blocks: true };
    StartDevice { on: StartOn::Page, linked: false, adopted: false, taken: false, offline: false, chats: Some(chats), network: None }
}

#[test]
fn begins_together_as_separately() {
    let kept = [("rail_order", r#"["c:book"]"#), ("scheduled_messages", "[]"), ("net_relays", "[]")];
    let (mut old, mut new) = (Device::new(kept), Device::new(kept));
    old.turn(|core| {
        rail::rail_begin(core);
        using::relays_begin(core, false);
        fallback::fallback_begin(core);
        moves::moves_begin(core);
        assert!(chats::chats_begin(core, None, None, 0, None, None, false).unwrap().read);
        room::rooms_begin(core, None).unwrap();
        assistant::assistants_store(core);
        later::later_begin(core);
    });
    assert!(new.turn(|core| start(core, page())).unwrap().read);
    assert_eq!(old.kept, new.kept);
    assert_eq!(old.written, new.written);
    assert_eq!(old.wake, new.wake);
    assert_eq!(old.asked, new.asked);
    assert_eq!(rail::rail(&old.core), rail::rail(&new.core));
    assert_eq!(chats::chats(&old.core, true), chats::chats(&new.core, true));
    assert_eq!(old.blocks(), new.blocks());
    assert_eq!(footing(&new.core), Footing::Nobody);
    assert!(new.turn(|core| start(core, page())).is_err());
}

fn signed<'a>(id: &'a str, key: &'a [u8]) -> StartDevice<'a> {
    let hub = LinkAbout { link: 1, url: "wss://example.org/hub", id, key, device: "00112233445566778899aabbccddeeff", keeps: true, pace: None };
    let network = StartNetwork {
        hub,
        buddies: "[]",
        peers: vec![],
        routes: vec![],
        off: vec![],
        numbers: false,
        quantum: false,
        wanted: true,
        device_id: None,
    };
    StartDevice { network: Some(network), ..page() }
}

#[test]
fn opening_the_network_and_waiting_for_the_store() {
    let key = [2; 33];
    let id = crate::crypto::name_of(&key).unwrap();
    let mut d = Device::new([]);
    d.turn(|core| start(core, signed(&id, &key))).unwrap();
    assert_eq!(footing(&d.core), Footing::Waiting);
    assert!(d.asked.iter().all(|it| QUESTIONS[it.question as usize].name != "link_dial"));
    let secrets = start_read(&d.core).unwrap();
    assert_eq!(secrets.name, SECRETS);
    d.turn(|core| start_read_back(core, secrets.number, None));
    assert!(d.core.is_later(RETRY));
    let circles = start_read(&d.core).unwrap();
    assert_eq!(circles.name, "circle_keys");
    d.turn(|core| start_read_back(core, circles.number, Some(String::new())));
    assert_eq!(footing(&d.core), Footing::SignedIn);
    d.wait(30 * SECOND, |_| {});
    let again = start_read(&d.core).unwrap();
    d.turn(|core| running::signed_in(core, ""));
    d.turn(|core| start_read_back(core, again.number, None));
    assert_eq!(footing(&d.core), Footing::Nobody);
    assert!(!d.core.is_later(RETRY));
}

#[test]
fn a_tab_finishes_in_order_or_stops_writing_now() {
    use TabStep::*;
    let mut core = Core::default();
    start(&mut core, page()).unwrap();
    for step in [StopRoutes, WritePrefs, Flush, Close, Finished, Finished] {
        assert_eq!(tab_hand_over(&mut core, false), step);
    }
    assert_eq!(footing(&core), Footing::Elsewhere);
    assert_eq!(tab_next(None, true), Close);
    assert_eq!(tab_next(Some(WritePrefs), true), Close);
    let mut core = Core::default();
    start(&mut core, StartDevice { taken: true, ..page() }).unwrap();
    assert_eq!(footing(&core), Footing::Elsewhere);
    assert_eq!(store_failed(StoreProblem::Lost, false, 1, 3), StoreAction::Refuse);
    assert_eq!(store_failed(StoreProblem::Lost, true, 1, 3), StoreAction::WipePage);
    assert_eq!(store_failed(StoreProblem::Keychain, false, 1, 3), StoreAction::Refuse);
    assert_eq!(store_failed(StoreProblem::Unavailable, false, 2, 3), StoreAction::Retry);
    assert_eq!(store_failed(StoreProblem::Unavailable, false, 3, 3), StoreAction::Refuse);
}

#[test]
fn a_restored_installation_and_a_locked_store() {
    let old = "ab".repeat(16);
    let fresh = "cd".repeat(16);
    for node in [None, Some(true)] {
        let it = installation(&old, "", "node", node, &fresh, 400);
        assert_eq!(it.device, old);
        assert!(it.changes.is_empty());
    }
    let it = installation(&old, "", "node", Some(false), &fresh, 400);
    assert_eq!(it.device, fresh);
    assert_eq!(it.changes[0].value, format!("{old}:400"));
    assert_eq!(it.changes.iter().map(|it| &*it.name).collect::<Vec<_>>(), ["hub_device_was", "p2p_id", "p2p_card", "p2p_told", "hub_device"]);
    assert_eq!(it.replaced, replaced_device(&it.changes[0].value));
    assert!(former_hub("wss://satellite.im/hub"));
    assert!(!former_hub("wss://satellite.im:1234/hub"));
    assert!(!former_hub("wss://satellite.im/HUB"));
    assert!(!former_hub("wss://satellite.im/hub?other"));
    assert!(former_hub("WSS://www.GOGHO.st/hub#here"));
    assert!(!former_hub(crate::relays::choice::HOME));
    assert_eq!(page_hub("", true, "example.org:8443", "/x/app/"), "wss://example.org:8443/x/hub");
}

#[test]
fn texts_and_first_launch() {
    let open = first_screen(OpeningChoices {
        usable: false,
        skipped: false,
        setting_up: false,
        onboarded: false,
        pass: false,
        started: false,
        store: false,
        alpha: "",
        seen: "",
        version: "0.16.6",
    });
    assert!(open.opens && open.first);
    assert_eq!(
        open.changes.iter().map(|it| &*it.name).collect::<Vec<_>>(),
        ["texts_skipped", "account_due", "alpha_invite", "onboarded", "changelog_seen"]
    );
    let wait = first_screen(OpeningChoices {
        usable: false,
        skipped: false,
        setting_up: true,
        onboarded: false,
        pass: false,
        started: false,
        store: false,
        alpha: "",
        seen: "",
        version: "0.16.6",
    });
    assert!(!wait.opens && wait.changes.is_empty());
    assert!(username_due(true, false));
    assert!(!username_due(true, true));
}

#[test]
fn wakes_as_the_computers_clock_did() {
    let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/start_v1.json")).unwrap();
    let mut clock = None;
    let mut now = 0;
    for row in cases["looks"].as_array().unwrap() {
        now += row[0].as_i64().unwrap();
        let it = wake_look(clock, now, 10 * SECOND, WakeLink::named(row[1].as_str().unwrap()).unwrap());
        assert_eq!(it.resume, row[2].as_i64());
        clock = Some(it);
    }
}

#[test]
fn a_phone_hands_over_only_what_is_missing() {
    assert!(computer_alone(true, false, true));
    assert!(!computer_alone(true, true, true));
    assert_eq!(
        handover_step(PhoneHandover {
            busy: false,
            online: true,
            supported: true,
            adopted: true,
            asked: false,
            since: Some(1000),
            marked: true,
            same: true
        }),
        HandoverStep::Idle
    );
    assert_eq!(
        handover_step(PhoneHandover {
            busy: false,
            online: true,
            supported: true,
            adopted: true,
            asked: true,
            since: Some(1000),
            marked: true,
            same: true
        }),
        HandoverStep::Check
    );
    let changes = handover_profile(r#"{"me_username":"july"}"#, vec![], r#"{"u":"july","n":"July","b":"Hello"}"#, true);
    assert_eq!(changes.len(), 3);
    assert_eq!(changes[2].value, r#"{"me_username":"july","me_display":"July","me_bio":"Hello"}"#);
    assert_eq!(handover_key(false, true, false, false, false, false), CopyKey::Keep);
    assert_eq!(handover_catch_up(true, true, "[]", r#"[{"i":"friend"}]"#), CatchUpWith::Friends);
}

#[test]
fn an_adopted_computer_uses_the_phones_rooms() {
    use StartService::*;
    assert_eq!(start_services(false), [OwnMove, Routes, Friends, CheckRelay, Groups, Voice, Circles, Strangers, Offers]);
    assert_eq!(start_services(true), [OwnMove, Routes, Friends, CheckRelay, Strangers]);
    let mut core = Core::default();
    let device = StartDevice { on: StartOn::Computer, linked: true, offline: true, ..page() };
    start(&mut core, device).unwrap();
    assert_eq!(footing(&core), Footing::Waiting);
}

#[test]
fn host_pairing_matches_the_previous_start() {
    let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/device_adapters_v1.json")).unwrap();
    for row in cases["startup"].as_array().unwrap() {
        let b = |i: usize| row[i].as_bool().unwrap();
        let host = startup_host(false, true, b(0), b(1), b(2));
        assert_eq!((host.on, host.linked, host.adopted), (StartOn::Computer, b(3), b(4)));
    }
}

#[test]
fn retry_load_matches_released_attempts_and_waits() {
    use super::choices::StoreProblem::*;
    let recorded = crate::json::Json::read(include_str!("../../vectors/standalone_store_v0166.json")).unwrap();
    let cases = recorded.get("retries").unwrap().list().unwrap();
    let mut rows = cases.chunks_exact(5);
    for problem in [Unavailable, Lost, Keychain] {
        for case in rows.next().unwrap() {
            let [tries, expected] = case.list().unwrap() else { panic!() };
            let mut attempt = 1;
            while let Some(wait) = store_retry(problem, attempt, tries.int(), None) {
                assert_eq!(Some(wait), recorded.get("wait").unwrap().int());
                assert_eq!(store_retry(problem, attempt, tries.int(), Some(0)), Some(0));
                attempt += 1;
                assert!(attempt <= 4);
            }
            assert_eq!(Some(attempt), expected.int());
        }
    }
}

#[test]
fn released_installation_replacement_dates() {
    // Net.start used int.tryParse, followed by int.parse, on the saved replacement time.
    let device = "1f".repeat(16);
    for (stamp, expected) in [(" +24 ", Some(24)), ("0x1a", Some(26)), ("-7", Some(-7)), ("24:1", None), ("", None)] {
        let previous = format!("{device}:{stamp}");
        let read = installation(&device, &previous, "", None, "", 0);
        assert_eq!(read.replaced.map(|was| was.at), expected);
    }
}
