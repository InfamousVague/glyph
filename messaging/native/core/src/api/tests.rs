use super::export::*;
use super::link::*;
use super::*;
use crate::agents::reports::*;
use crate::files::unhex;
use crate::running::tests::Device;

#[test]
fn calls_of_version_one() {
    // Recorded by Api.answer with a stand-in for each device operation, before switching Dart.
    let vectors = Json::read(include_str!("../../vectors/api_v1.json")).unwrap();
    let mut names = std::collections::HashSet::new();
    let mut device = Device::new([]);
    for case in vectors.list().unwrap() {
        let request = case.get("request").unwrap();
        let method = request.get_str("method").unwrap();
        names.insert(method);
        let job = device.turn(|core| api_start(core, "POST", "/api", &request.to_string(), "", false, "here"));
        let actual = match job.request.answer {
            Some(body) => body,
            None => {
                assert_eq!(job.request.method, method);
                let raw = match method {
                    "app.log" => r#"["first","second"]"#,
                    "app.prefs.get" => r#"{"sound":"on"}"#,
                    "networks.chats" => r#"[{"network":"telegram","chat":"example"}]"#,
                    "agent.spaces.poll" => r#"[{"id":"example","at":5}]"#,
                    _ => r#"{"device":true}"#,
                };
                device.turn(|core| api_finish(core, job.number, raw, None, "")).answer.unwrap()
            }
        };
        assert_eq!(Json::read(&actual).as_ref(), case.get("answer"), "{method}");
    }
    assert_eq!(names.len(), 55);
    assert_eq!(Json::read(&api_methods(true)).unwrap().list().unwrap().len(), 53);
}

#[test]
fn calls_over_http() {
    assert_eq!(api_access("Bearer abc", "abc", true, true, false), ApiAccess::Master);
    assert_eq!(api_access("Bearer abc", "abc", false, true, false), ApiAccess::LocalOnly);
    assert_eq!(api_access("Bearer agt_id", "abc", true, true, true), ApiAccess::Agent);
    assert_eq!(api_access("", "", true, true, true), ApiAccess::Denied);
    assert_eq!(api_route("GET", "/api/agents.list", "", "", true).status, 403);
    assert_eq!(api_route("GET", "/api/agent.me", "", "", true).status, 200);
    assert_eq!(api_route("POST", "/api/agents.list", "", "", true).status, 403);
    assert_eq!(api_route("POST", "/api/agent.me", "", "[]", true).status, 404);
    let route = api_route("POST", "/api/agent.spaces.poll", r#"{"limit":999,"__uplink_authenticated_agent__":"client"}"#, "", true);
    assert_eq!(route.status, 0);
    let params = Json::read(&route.params).unwrap();
    assert_eq!(params.get("limit").unwrap().int(), Some(200));
    assert!(params.get(INTERNAL).is_none());
    assert_eq!(api_route("POST", "/api/agent.spaces.poll", r#"{"limit":1.2}"#, "", true).status, 400);
}

#[test]
fn cursor_across_spaces() {
    let messages = r#"[{"at":3,"id":"c"},{"at":2,"id":"b"},{"at":2,"id":"a"}]"#;
    let first = api_poll(messages, 0, None, 1);
    assert_eq!(first, r#"{"cursor":2,"cursorId":"a","hasMore":true,"messages":[{"at":2,"id":"a"}]}"#);
    let next = api_poll(messages, 2, Some("a"), 2);
    assert_eq!(next, r#"{"cursor":3,"cursorId":"c","hasMore":false,"messages":[{"at":2,"id":"b"},{"at":3,"id":"c"}]}"#);
    let last = api_poll(messages, 3, Some("c"), 2);
    assert_eq!(last, r#"{"cursor":3,"cursorId":"c","hasMore":false,"messages":[]}"#);
}

#[test]
fn matches_the_cli_and_skips_old_lines() {
    let connection = "ghostapi1:000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    let secret = api_secret(connection).unwrap();
    assert_eq!(api_channel(&secret), "c61c9d31febcacdc66c7b4e951cddf19");
    assert_eq!(api_relay_token(&secret), "9243964e551feec2ab698dacc09a4197db9ea015f2ac68bc7e3b4b5a5ea0cacd");
    let frame = unhex("0707070707070707070707073a6ed9d5153728c596c1954f3648a55a96cbcff21fb67d794e438d185f81bb7b7560aba2c4").unwrap();
    let mut it = Device::new([]);
    it.turn(|core| api_remote(core, "ws://localhost/relay", Some(connection)));
    let line = api_link(&it.core).line;
    assert_eq!(it.turn(|core| api_received(core, line, &frame)).as_deref(), Some(r#"{"method":"api.ping"}"#));
    for seconds in [4, 8, 16, 32, 60, 60] {
        let before = api_link(&it.core).line;
        it.turn(|core| api_lost(core, before, "closed"));
        assert_eq!(api_link(&it.core).seconds, seconds);
        it.wait(seconds * 1000, |_| {});
        assert_ne!(api_link(&it.core).line, before);
        assert!(it.turn(|core| api_reply(core, before, "late")).is_none());
    }
    let current = api_link(&it.core).line;
    it.turn(|core| api_control(core, current, r#"{"peer":true}"#));
    assert_eq!(api_link(&it.core).phase, ApiPhase::Connected);
    it.turn(|core| api_lost(core, current, "closed"));
    assert_eq!(api_link(&it.core).seconds, 4);
    it.turn(|core| api_remote(core, "", None));
    it.wait(60000, |_| {});
    assert_eq!(api_link(&it.core).phase, ApiPhase::Off);
}

#[test]
fn export_is_stable_and_bounded() {
    assert_eq!(export_file("a.png", vec!["A.png".into(), "a (2).png".into()]), "a (3).png");
    assert_eq!(export_name(" a/b   c ", "2026-12-26", "md"), "a b c 2026-12-26.md");
    let plan = export_plan(1, 1, false, true);
    assert!(plan.with_files && plan.can_save);
    assert!(export_fits(plan.bytes - 1, 1, plan.bytes));
    assert!(!export_fits(plan.bytes, 1, plan.bytes));
    let msg = |time, text: &str| ExportMessage {
        time,
        at: "2026-12-26T14:12:32".into(),
        who: "A*".into(),
        text: text.into(),
        reply_to: None,
        edited: false,
        files: vec![],
    };
    let lines = vec![msg(2, "last"), msg(1, "first"), msg(1, "next")];
    let md = export_chat("Here", "2026-12-26T21:50", None, lines.clone(), false);
    assert!(md.contains(r"**A\*** 14:12"));
    assert!(md.find("first") < md.find("next") && md.find("next") < md.find("last"));
    let data = export_chat("Here", "2026-12-26T21:50", None, lines, true);
    assert_eq!(Json::read(&data).unwrap().get("messages").unwrap().list().unwrap()[1].get_str("text"), Some("next"));
}

#[test]
fn reports_and_feedback() {
    let made =
        ReportMade { id: "new".into(), kind: "chat".into(), reason: "spam".into(), who: "A".into(), place: "Here".into(), at: 123, blocked: true };
    let kept = report_add("[]", made);
    let read = reports_made(&kept);
    assert_eq!(read[0].id, "new");
    assert!(read[0].blocked);
    let form =
        FeedbackForm { kind: "bug", title: "Scrolling", text: "On the last page", username: None, platform: "linux", version: "1", shots: vec![] };
    let request = feedback_request("wss://example.test/hub", 123, form);
    assert!(request.problem.is_none());
    assert!(request.url.ends_with("/feedback"));
    assert_eq!(Json::read(std::str::from_utf8(&request.body).unwrap()).unwrap().get_str("title"), Some("Scrolling"));
}

#[test]
fn concurrent_device_answers_keep_their_own_arguments() {
    let mut it = Device::new([]);
    let ask =
        |it: &mut Device, amount| it.turn(|core| api_start(core, "POST", "/api/app.log", &format!(r#"{{"limit":{amount}}}"#), "", false, "here"));
    let a = ask(&mut it, 1);
    let b = ask(&mut it, 2);
    let end = |it: &mut Device, order: u32| it.turn(|core| api_finish(core, order, "[1,2,3]", None, ""));
    assert_eq!(end(&mut it, b.number).answer.as_deref(), Some(r#"{"ok":true,"result":[3,2]}"#));
    assert_eq!(end(&mut it, a.number).answer.as_deref(), Some(r#"{"ok":true,"result":[3]}"#));
    assert_eq!(end(&mut it, a.number).status, 500);
    assert_eq!(api_log(&it.core).len(), 2);
}

#[test]
fn prepare_device_parameters() {
    let route = api_route("POST", "/api/conversations.threadFor", r#"{"addresses":["+15555550100",15555550101]}"#, "", false);
    assert_eq!(Json::read(&route.params).unwrap().get("addresses"), Some(&json!(["+15555550100", "15555550101"])));
    let route = api_route("POST", "/api/networks.react", r#"{"network":"telegram","chat":"a","message":"b","emoji":"c"}"#, "", false);
    assert_eq!(Json::read(&route.params).unwrap().get("remove"), Some(&Json::Bool(false)));
}

#[test]
fn released_list_limits_and_relay_envelopes() {
    let file = Json::read(include_str!("../../vectors/api_limits_v9.json")).unwrap();
    let values = ["one", "two", "three", "four"];
    for row in file.get("lists").unwrap().list().unwrap() {
        let row = row.list().unwrap();
        let method = row[0].str().unwrap();
        let limit = row[1].int().unwrap();
        let page = device::api_window(method, values.len() as u32, limit);
        if let Some(no) = page.refusal {
            let actual = Json::read(&no.answer.unwrap()).unwrap();
            assert_eq!(actual.get("error"), Some(&row[2]));
        } else {
            let items = Json::from(values[page.start as usize..page.end as usize].to_vec());
            let actual = api_result(method, &json!({"limit":limit}).to_string(), &items.to_string());
            assert_eq!(Json::read(&actual).as_ref(), Some(&row[2]));
        }
    }
    let mut it = Device::new([]);
    for row in file.get("relay").unwrap().list().unwrap() {
        let row = row.list().unwrap();
        let job = it.turn(|core| api_start(core, "POST", "/api", row[0].str().unwrap(), "", false, "relay"));
        let actual = Json::read(&job.request.answer.unwrap()).unwrap();
        if row[1].get_str("method") == Some("api.ping") {
            assert_eq!(actual.get("result").unwrap().get("pong"), Some(&Json::Bool(true)));
        } else {
            assert_eq!(actual, row[1]);
        }
    }
    assert_eq!(api_route("POST", "/api", "[]", "", false).answer, error(None, "bad_params", "The body should be a JSON object.").answer);
}
