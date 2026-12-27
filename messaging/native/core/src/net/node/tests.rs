//! Recorded from the Dart bridge before its replacement. Inputs are synthetic.
//! There is no node, relay, signer, tunnel, WebCrypto key or wallet here.
use super::*;
use crate::money::vpn::*;
use crate::start::browser::*;
use crate::text::base64;
use serde_json::{Value, json};

fn answers() -> Value {
    serde_json::from_str(include_str!("../../../vectors/node_bridge_v1.json")).unwrap()
}
fn strings(v: &Value) -> Vec<String> {
    serde_json::from_value(v.clone()).unwrap()
}

#[test]
fn commands_match_dart() {
    let dart = answers();
    let node = "01".repeat(32);
    let secret: Vec<u8> = (0..32).collect();
    for row in dart["starts"].as_array().unwrap() {
        let plan = node_start(NodeStartInput {
            secret: &secret,
            helpers: strings(&row[0]),
            only: row[1].as_bool().unwrap(),
            problem: None,
            gone: false,
            wanted: false,
            up: false,
            starting: false,
            waiting: false,
            configured: false,
            same: false,
            last: false,
        });
        assert_eq!(plan.wrong.as_deref(), row[2].as_str());
        assert_eq!(plan.wrong.is_none().then(|| base64::encode(&plan.command)).as_deref(), row[3].as_str());
    }
    for row in dart["places"].as_array().unwrap() {
        let places = node_libraries(row[1].as_bool().unwrap(), row[0].as_str().unwrap(), "/bin/tools/page", "/tmp", Some("named".into()));
        assert_eq!(places, strings(&row[2]));
    }
    let mut addresses = vec![String::new(), "0".repeat(65), "127.0.0.1:1".into()];
    addresses.extend(vec!["[::1]:1".into(); 10]);
    let mut request = 1;
    for row in dart["open"].as_array().unwrap() {
        let dial = node_dial(&node, 3, request, row[0].as_i64().unwrap(), Some("https://peer.invalid".into()), addresses.clone(), true);
        assert_eq!(row[1], base64::encode(&dial.command));
        request = dial.next;
    }
    assert_eq!(node_dial(&node, 3, u32::MAX, 100, None, vec![], true).next, 1);
    let access = NodeAccess { grants: vec![], public_channels: vec![] };
    let grant = node_change(access, NodeChange::Allow, &node, vec![260, 255, 1, -1, 0], vec![]).unwrap();
    assert_eq!(dart["allow"], base64::encode(&grant.command));
    let all = node_change(grant.access, NodeChange::Public, "", vec![1, 2], vec![]).unwrap();
    assert_eq!(dart["all"], base64::encode(&all.command));
    assert_eq!(node_restore(all.access), [grant.command, all.command]);
    let taken = node_taken(vec![
        NodeCredit { id: 1, frames: 1, bytes: 1 },
        NodeCredit { id: 12345678, frames: 0x100000001, bytes: 0xffffffff },
        NodeCredit { id: 1, frames: 1, bytes: 2 },
    ]);
    assert_eq!(dart["acks"][0], base64::encode(&taken[0]));
    assert_eq!(dart["acks"][1], base64::encode(&node_done(vec![1, 2, 5678])[0]));
    let split = node_done((0..4097).collect());
    assert_eq!(&split[0][..3], &[10, 16, 0]);
    assert_eq!(&split[1][..3], &[10, 0, 1]);
    for row in dart["hints"].as_array().unwrap() {
        let hint = node_hint(&row[0].to_string());
        let parsed = hint.map(|h| serde_json::from_str::<Value>(&node_hint_text(h)).unwrap()).unwrap_or(Value::Null);
        assert_eq!(parsed, row[1]);
    }
}

#[test]
fn only_current_answers_publish_and_revocation_cancels_both_directions() {
    let mut access = NodeAccess { grants: vec![], public_channels: vec![1] };
    let node = "ab".repeat(32);
    let lines = vec![
        NodeLine { id: 1, node: node.clone(), channel: 1, incoming: true },
        NodeLine { id: 2, node: node.clone(), channel: 2, incoming: true },
        NodeLine { id: 3, node: node.clone(), channel: 2, incoming: false },
    ];
    let allowed = node_change(access, NodeChange::Allow, &node, vec![3], lines.clone()).unwrap();
    assert_eq!(allowed.close, [2]);
    access = allowed.access;
    assert!(node_permits(access.clone(), &node, 3, true));
    assert!(!node_permits(access.clone(), &node, 3, false));
    let denied = node_change(access, NodeChange::Disallow, &node, vec![], lines).unwrap();
    assert_eq!(denied.close, [1, 2, 3]);
    assert_eq!(denied.cancel, Some(node));
    use NodeEventKind::*;
    assert!(!node_answer(Up, 2, true, true, true).publish);
    assert!(node_answer(Up, 1, true, true, true).publish);
    assert!(!node_answer(Off, 1, true, true, true).pop);
    assert!(node_answer(Down, 0, false, true, false).lost);
    assert!(!node_answer(Down, 0, false, false, false).lost);
    assert!(node_start_room(7));
    assert!(!node_start_room(8));
}

#[test]
fn port_rejects_truncated_events_and_does_not_copy_frame_data() {
    let incoming = [vec![8], 123i64.to_be_bytes().to_vec(), vec![17; 32], vec![42]].concat();
    for end in 0..incoming.len() {
        assert!(node_event(&incoming[..end], true).is_none());
    }
    let event = node_event(&incoming, true).unwrap();
    assert_eq!((event.node, event.channel, event.id), ("11".repeat(32), 42, 123));
    let path = [vec![5], vec![17; 32], vec![2, 255, 255, 255, 255]].concat();
    assert!(node_event(&path, false).is_none());
    let event = node_event(&path, true).unwrap();
    assert_eq!((event.path, event.rtt), (NodePathKind::Direct, None));
    assert!(node_event(&[4, 0, 3, 65, 66, 67, 1, 2, 65], true).is_none());
    assert_eq!(node_event(&[4, 0, 3, 65, 66, 67, 1, 2, 65, 66], true).unwrap().addresses, ["AB"]);
    assert!(node_event(&[9], true).unwrap().why.is_some());
    assert_eq!(node_event(&stream_command(9, -1), true).unwrap().id, -1);
    assert_eq!(node_send_header(17, FRAME).unwrap().len(), 9);
    assert!(node_send_header(17, FRAME + 1).is_none());
    assert_eq!(node_acknowledge(7, 100, 2), 2);
    let flow = node_flow(1, 17, None, false, false, false);
    let flow = node_flow(1, 23, flow.held, false, true, true);
    assert!(flow.taken.is_none());
    assert_eq!(flow.held, Some(NodeCredit { id: 1, frames: 2, bytes: 40 }));
    let flow = node_flow(1, 7, flow.held, true, true, true);
    assert!(!flow.deliver);
    assert_eq!(flow.taken, Some(NodeCredit { id: 1, frames: 1, bytes: 7 }));
}

#[test]
fn page_and_vpn_answers_match_dart() {
    let clear = page_clear();
    assert_eq!((clear.database_ms, clear.site_ms), (15_000, 10_000));
    let dart = answers();
    for row in dart["browsers"].as_array().unwrap() {
        assert_eq!(row[1], browser_name(row[0].as_str().unwrap()));
    }
    for row in dart["notes"].as_array().unwrap() {
        assert_eq!(row[1].as_str(), page_note(row[0].as_str().unwrap()).as_deref());
    }
    for row in dart["keys"].as_array().unwrap() {
        let name = row[0].as_str().unwrap();
        assert_eq!(row[1], page_block(name));
        assert_eq!(row[2], page_secret(name));
    }
    for row in dart["urls"].as_array().unwrap() {
        let url = row[0].as_str().unwrap();
        let (scheme, host) = url.trim().split_once("://").unwrap_or(("", ""));
        assert_eq!(row[1], page_open_link(url, scheme, host.split('/').next().unwrap()));
    }
    for row in dart["vpn"].as_array().unwrap() {
        let code = vpn_device_state(row[0].as_i64(), None);
        assert_eq!(row[1], format!("{code:?}").to_lowercase());
        assert_eq!(code, vpn_device_state(None, Some(row[1].as_str().unwrap().to_string())));
    }
    for row in dart["headers"].as_array().unwrap() {
        let signature: Vec<u8> = serde_json::from_value(row[1].clone()).unwrap();
        let request = vpn_request(row[0].as_str().map(String::from), 123, &signature, &[1, 2, 3]);
        let mut headers = json!({});
        for h in request.headers {
            headers[h.key] = json!(h.value);
        }
        assert_eq!(row[2], headers);
    }
}

#[test]
fn page_ownership_watch_and_storage() {
    use PageLock::*;
    assert_eq!(page_lock(None, false, false).action, Free);
    assert_eq!(page_lock(Some(Free), false, false).action, Failed);
    assert_eq!(page_lock(Some(Free), false, true).action, Ask);
    assert_eq!(page_lock(Some(Ask), true, true).action, Wait);
    assert_eq!(page_lock(Some(Wait), false, true).action, Steal);
    assert_eq!(page_lock(Some(Steal), false, true).action, Failed);
    let state = page_watch(None, 1, Some(true), true);
    assert!(!state.check);
    let state = page_watch(Some(state), 2, Some(true), true);
    assert!(state.check);
    let state = page_watch(Some(state), 30_001, None, false);
    assert!(!state.check);
    assert!(page_watch(Some(state), 30_002, None, false).check);
    assert!(page_blocks(vec![], false).history);
    assert_eq!(page_blocks(vec!["chats:one".into()], false).names, ["one"]);
    assert!(page_identity_lost(true, false));
    assert!(!page_record("state", Some(27)).valid);
    assert_eq!(page_record("state", Some(28)).prefix, b"ghost-messaging kept v1|state");
}

#[test]
fn direct_settings_and_page_devices_match_dart() {
    use crate::net::direct::*;
    let dart = answers();
    let card = DirectCard {
        account: "a".into(),
        device: "d".into(),
        node: "n".into(),
        key: vec![1, 2, 3],
        signature: vec![4, 5, 6],
        made: 123,
        until: 123 + direct_rules().card_ms,
    };
    let wire: Value = serde_json::from_str(&direct_card_text(card.clone())).unwrap();
    assert_eq!(wire, dart["wire"]);
    for row in dart["due"].as_array().unwrap() {
        let now = row[0].as_i64().unwrap();
        assert_eq!(row[1], direct_card_expired(card.until, now));
        assert_eq!(row[2], direct_card_due(card.clone(), now, "n", None, None));
    }
    for row in dart["sink"].as_array().unwrap() {
        assert_eq!(row[1], page_sound(false, false, row[0].as_str().unwrap()).sink);
    }
    for row in dart["http"].as_array().unwrap() {
        assert_eq!(row[1], page_http_accept(row[0].as_str().unwrap(), 5));
    }
}

#[test]
fn host_decisions_match_the_dart_bridge() {
    use crate::net::direct::{DirectLink, direct_handle, direct_incoming, direct_mode, direct_now, direct_redraw};
    let dart: Value = serde_json::from_str(include_str!("../../../vectors/direct_adapter_v1.json")).unwrap();
    for row in dart["serial"].as_array().unwrap() {
        assert_eq!(direct_handle(row[0].as_u64().unwrap() as u32), row[1]);
    }
    for row in dart["receive"].as_array().unwrap() {
        let action = direct_incoming(row[0].as_i64().unwrap(), row[1].as_bool().unwrap() && !row[2].as_bool().unwrap());
        assert_eq!(format!("{action:?}").to_lowercase(), row[3]);
    }
    for row in dart["cancel"].as_array().unwrap() {
        let opens = ["a", "b", "a"].into_iter().zip(1..).map(|(id, request)| NodeOpening { node: id.into(), request }).collect();
        assert_eq!(json!(node_withdraw(row[0].as_str().unwrap(), opens)), row[1]);
    }
    let mut mode = None;
    for row in dart["mode"].as_array().unwrap() {
        let m = direct_mode(mode, row[1].as_bool(), row[2].as_bool(), row[0].as_str());
        assert_eq!(json!([m.invisible, m.wanted, m.away]), json!([row[3], row[4], row[5]]));
        mode = Some(m);
    }
    let was = direct_now(&crate::running::Core::default());
    for (i, expected) in dart["draw"].as_array().unwrap().iter().enumerate() {
        let mut now = was.clone();
        match i {
            2 => now.loaded = !now.loaded,
            3 => now.on = !now.on,
            4 => now.up = !now.up,
            5 => now.failed = !now.failed,
            6 => now.node.push('a'),
            7 => now.helpers_only = !now.helpers_only,
            8 => now.friend_devices += 1,
            9 => now.own_devices += 1,
            10 => now.helpers.push("a".into()),
            11 => now.links.push(DirectLink { node: "n".into(), account: "a".into(), line: 1 }),
            12 => now.dropped += 1,
            _ => {}
        }
        assert_eq!(direct_redraw((i != 0).then(|| was.clone()), now), expected.as_bool().unwrap());
    }
}

#[test]
fn only_headers_are_interpreted_and_only_listened_streams_are_accepted() {
    use crate::net::direct::{DirectStep::*, direct_erase, direct_now, direct_step};
    let bad = node_packet(&[9], true, true);
    assert!(bad.consume && bad.event.is_none());
    let good = node_packet(&[9, 0, 0, 0, 0, 0, 0, 0, 1], true, true);
    assert!(good.consume && good.event.unwrap().id == 1);
    assert!(node_packet(&[9, 0, 0, 0, 0, 0, 0, 0, 1], true, false).event.is_none());
    assert!(!node_packet(&[3], true, true).consume);
    let access = NodeAccess { grants: vec![], public_channels: vec![1] };
    assert!(!node_accept(access.clone(), "n", 1, true, false));
    assert!(node_accept(access, "n", 1, true, true));
    assert_eq!(node_install(0, false, None), NodeInstall::Install);
    assert_eq!(node_install(0, true, Some(true)), NodeInstall::Another);
    assert_eq!(node_install(1, true, None), NodeInstall::Ready);
    assert_eq!(node_install(0, true, None), NodeInstall::Failed);
    assert!(!direct_erase(Some(true)) && direct_erase(Some(false)) && direct_erase(None));
    assert_eq!(direct_step(None, None), Read);
    assert_eq!(direct_step(None, Some(Read)), Off);
    let mut d = direct_now(&crate::running::Core::default());
    d.loaded = true;
    d.on = true;
    assert_eq!(direct_step(Some(d.clone()), None), Need);
    assert_eq!(direct_step(Some(d.clone()), Some(Need)), Waiting);
    assert_eq!(direct_step(Some(d.clone()), Some(Waiting)), Failed);
    d.up = true;
    assert_eq!(direct_step(Some(d), Some(Waiting)), Ready);
}

#[test]
fn repeated_close_cancel_and_native_end() {
    let dart: Value = serde_json::from_str(include_str!("../../../vectors/direct_stream_choices_v1.json")).unwrap();
    for history in dart["stream"].as_array().unwrap() {
        let mut state = node_stream(NodeStreamMode::Open, NodeStreamEvent::Begin);
        for row in history.as_array().unwrap() {
            let event = match row[0].as_str().unwrap() {
                "close" => NodeStreamEvent::Close,
                "cancel" => NodeStreamEvent::Cancel,
                "end" => NodeStreamEvent::End,
                _ => unreachable!(),
            };
            state = node_stream(state.mode, event);
            assert_eq!(
                json!([state.close, state.finish, state.take_reason, state.discard, state.send, state.over]),
                json!([row[1], row[2], row[3], row[4], row[5], row[6]])
            );
        }
    }
    use crate::net::direct::{DirectLoad, direct_down_event, direct_load, direct_rules};
    assert_eq!(dart["defaults"], json!([direct_rules().wait_ms, node_stop(false, true, false).wait_ms]));
    for r in dart["load"].as_array().unwrap() {
        let read = direct_load(r[0].as_bool().unwrap(), r[1].as_bool().unwrap());
        assert_eq!(
            r[2],
            match read {
                DirectLoad::Stop => "stop",
                DirectLoad::Ready => "ready",
                DirectLoad::Read => "read",
            }
        );
    }
    for r in dart["direct"].as_array().unwrap() {
        let gone = r[0].as_bool().unwrap();
        let state = r[1].as_str().unwrap();
        assert_eq!(r[3], node_dial_ready(gone, state, r[2].as_bool().unwrap()));
        assert_eq!(r[4], direct_down_event(!gone, state));
    }
    for r in dart["vpn"].as_array().unwrap() {
        let plan = vpn_transport_plan(r[0].as_str().unwrap());
        assert_eq!(r[1], plan.body);
        assert_eq!(r[2], plan.tunnel);
    }
    assert!(vpn_device_up(VpnDeviceState::On));
    assert!(!vpn_device_up(VpnDeviceState::Connecting));
}
