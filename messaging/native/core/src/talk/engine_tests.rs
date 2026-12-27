//! Calls seen from the host.
use super::phones::*;
use super::*;
use crate::running::{QUESTIONS, tests::Device};

fn begin(core: &mut Core) {
    let seat = CallSeat {
        me: "discord:10".into(),
        key: vec![],
        name: "Ann".into(),
        username: None,
        relay: false,
        able: false,
        live_mic: false,
        kbps: 64,
        stereo: false,
        times: None,
    };
    call_begin(core, 1, Channel::of_group("discord", "Voice"), seat);
}

fn asked(device: &Device, name: &str) -> usize {
    device.asked.iter().filter(|it| QUESTIONS[it.question as usize].name == name).count()
}

#[test]
fn the_discord_helper_has_one_link_per_person_and_a_wait_of_its_own() {
    let mut d = Device::new([]);
    d.turn(begin);
    let wait = |stage, way| call_wait(stage, false, true, None, vec![WaitingOn { id: "discord:11".into(), way }]);
    assert_eq!(wait(CallStage::Before, None).unwrap().what, WaitFor::Discord);
    d.turn(|c| call_enter(c, 1, false, false));
    d.turn(|c| call_started(c, 1));
    d.turn(|c| call_entered(c, 1, vec!["discord:10".into(), "discord:11".into(), "discord:12".into()]));
    let all = call_news(&d.core, true, 1).unwrap();
    assert_eq!(all.changed.len(), 2);
    assert_eq!(all.state.unwrap().stage, CallStage::Joined);
    assert_eq!(asked(&d, "call_peer"), 4);
    assert_eq!(wait(CallStage::Joined, None).unwrap().what, WaitFor::DiscordAudio);
    assert!(wait(CallStage::Joined, Some(WaitLink::Failed)).unwrap().again);
    assert_eq!(wait(CallStage::Joined, Some(WaitLink::Connected)), None);
    let gone = d.turn(|c| {
        call_event(c, 1, CallEvent::Went, "discord:11", vec![]);
        call_news(c, false, 1).unwrap()
    });
    assert_eq!(gone.gone, ["discord:11"]);
    assert!(gone.changed.is_empty());
    assert_eq!(asked(&d, "call_peer"), 5);
    d.turn(|c| call_leave(c, 1, false));
    d.asked.clear();
    d.turn(|c| call_described(c, 1, 1, "late"));
    d.wait(60_000, |_| {});
    assert_eq!(asked(&d, "call_peer") + asked(&d, "call_media") + asked(&d, "call_send"), 0);
    assert!(call_news(&d.core, true, 1).is_none());
}

#[test]
fn mending_uses_the_current_check_even_when_a_link_recovers_at_the_deadline() {
    // From the first failed reading at 2 s, the lower id waits 3 s and the higher 10 s.
    // With a check every 2 s, their first eligible checks are at 6 s and 12 s respectively.
    for (other, due) in [("discord:11", 6_000usize), ("discord:09", 12_000)] {
        for recovered in [false, true] {
            let mut d = Device::new([]);
            d.turn(begin);
            d.turn(|c| call_enter(c, 1, false, false));
            d.turn(|c| call_started(c, 1));
            d.turn(|c| call_entered(c, 1, vec![other.into()]));
            let through = || CallPath { line: 1, way: CallLink::Through };
            d.turn(|c| call_paths(c, 1, vec![through()], false));
            d.asked.clear();
            d.wait(2_000, |_| {});
            assert_eq!(asked(&d, "call_media"), 1);
            // The host's answer may arrive a moment after the check.
            d.wait(1, |_| {});
            d.turn(|c| call_paths(c, 1, vec![CallPath { line: 1, way: CallLink::Failed }], true));
            d.wait(1_999, |_| {});
            for _ in (4_000..due).step_by(2_000) {
                d.turn(|c| call_paths(c, 1, vec![], true));
                d.wait(2_000, |_| {});
            }
            assert_eq!(asked(&d, "call_media"), due / 2_000);
            assert_eq!(asked(&d, "call_peer"), 0);
            d.turn(|c| call_paths(c, 1, vec![], false));
            assert_eq!(asked(&d, "call_peer"), 0, "an unsolicited update cannot complete the check");
            d.turn(|c| call_paths(c, 1, if recovered { vec![through()] } else { vec![] }, true));
            assert_eq!(asked(&d, "call_peer"), if recovered { 0 } else { 3 }, "close, connect and offer only for a broken path");
        }
    }
}

#[test]
fn when_the_ring_did_not_reach_a_friend_the_host_leaves_the_call() {
    let mut d = Device::new([]);
    d.turn(|c| rings_begin(c, "ann", vec![]));
    let friend = CallFriend { id: "bob".into(), name: "Bob".into(), reachable: true, apart: false };
    let channel = d.turn(|c| ring_friend(c, "ann", friend, true)).channel.unwrap();
    let room = channel.room();
    d.turn(|c| ring_joining(c, channel));
    let sent = d.turn(|c| ring_came_in(c, &room, "Ann")).unwrap();
    let packet = Json::read(&sent.body).unwrap();
    let number = packet.get("i").unwrap().str().unwrap();
    d.turn(|c| ring_sent(c, "older", false));
    assert_eq!(asked(&d, "ring_leave"), 0);
    d.turn(|c| ring_sent(c, number, false));
    assert_eq!(asked(&d, "ring_leave"), 1);
    assert!(call_rings(&d.core).waiting.is_none());
}

#[test]
fn offers_are_read_after_a_restart_until_taken() {
    let mut d = Device::new([]);
    d.turn(|c| rings_begin(c, "ann", vec![]));
    let channel = Channel::new("Quiet", "", crate::circles::SpaceKind::Voice);
    d.turn(|c| ring_offer(c, channel.clone(), "Bob"));
    let kept = d.kept("voice_offers").to_owned();
    assert!(kept.contains(&channel.seed));
    d.turn(|c| ring_dismiss(c, &channel.seed));
    assert!(call_rings(&d.core).top.is_none());
    let mut again = Device::new([("voice_offers", kept.as_str())]);
    again.turn(|c| rings_begin(c, "ann", vec![]));
    assert_eq!(call_rings(&again.core).top.unwrap().channel.seed, channel.seed);
    again.turn(|c| ring_taken(c, &channel.seed));
    assert_eq!(again.kept("voice_offers"), "[]");
}

#[test]
fn one_turn_reports_both_a_departure_and_a_change_to_the_microphone() {
    let mut d = Device::new([]);
    d.turn(begin);
    d.turn(|c| call_enter(c, 1, false, false));
    d.turn(|c| call_started(c, 1));
    d.turn(|c| call_entered(c, 1, vec!["discord:11".into(), "discord:12".into()]));
    let news = d.turn(|c| {
        call_event(c, 1, CallEvent::Went, "discord:11", vec![]);
        call_change(c, 1, CallAction::Mute, true);
        call_news(c, false, 1).unwrap()
    });
    assert!(news.state.unwrap().mine.muted);
    assert_eq!(news.gone, ["discord:11"]);
    assert!(news.changed.is_empty());
    assert!(call_news(&d.core, false, 1).is_none());
}
