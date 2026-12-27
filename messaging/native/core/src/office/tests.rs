//! The original Dart providers against the loopback servers of inbox_teams_test.dart and
//! inbox_google_chat_test.dart, started with the records they read after a restart.
use super::*;
use std::collections::VecDeque;

const NOW: i64 = 1_800_000_000_000;

/// AdapterSession keys recorded with the two v0.16.6 local providers.
#[test]
fn local_office_providers_use_the_saved_session_keys() {
    assert_eq!(office_plan("teams", "", "").key, "teams_session");
    assert_eq!(office_plan("googlechat", "", "").key, "googlechat_session");
}

fn recorded() -> Value {
    read(include_str!("../../vectors/office_v1.json"))
}

fn setup(google: bool) -> (Office, Value) {
    let sample = recorded()[if google { "google_chat" } else { "teams" }].clone();
    let base = field(&sample, "base");
    let mut office = Office::default();
    let start = json!({
        "id":1,"op":"start","version":1,"provider":if google{"googlechat"}else{"teams"},
        "clientId":"client","session":sample["saved"].to_string(),"visible":true,
        "graph":format!("{base}/graph"),"peopleBase":format!("{base}/people"),"chatBase":format!("{base}/v1"),
        "login":format!("{base}/login"),"tokenUrl":format!("{base}/token"),
    });
    let events = office.turn(NOW, start);
    assert!(events.iter().any(|e| e["state"] == "ready"));
    assert!(events.iter().any(|e| e["reply"] == 1 && e["result"] == 1));
    (office, sample)
}
fn replay(office: &mut Office, sample: &Value, q: Value) -> Vec<Value> {
    let mut events = vec![];
    let mut next: VecDeque<_> = office.turn(NOW, q).into();
    while let Some(event) = next.pop_front() {
        let io = &event["io"];
        if io["what"] != "http" {
            events.push(event);
            continue;
        }
        let url = field(io, "url").strip_prefix(field(sample, "base")).unwrap();
        let (path, query) = url.split_once('?').unwrap_or((url, ""));
        let mut answer = json!({"access_token":"new","expires_in":3600,"refresh_token":"r2"});
        if path != "/login/oauth2/v2.0/token" {
            let suffix = query.split('&').find_map(|it| it.strip_prefix("pageSize=").or_else(|| it.strip_prefix("page="))).unwrap_or("");
            let key = format!("{} {path}{suffix}", field(io, "method"));
            answer = sample["sample"][&key].clone();
            assert!(!answer.is_null(), "{key}");
        }
        next.extend(office.turn(NOW, json!({"ticket":io["ticket"],"status":200,"body":answer.to_string()})));
    }
    events
}

#[test]
fn old_sessions_contacts_chats_and_threads() {
    for google in [false, true] {
        let (mut office, old) = setup(google);
        let events = replay(&mut office, &old, json!({"op":"refresh","id":2}));
        assert_eq!(events.iter().find(|v| v["chats"].is_array()).unwrap()["chats"], old["chats"]);
        if !google {
            assert_eq!(read(field(events.iter().find(|v| v["session"].is_string()).unwrap(), "session")), old["saved"]);
        }
        let query = if google { "Nia" } else { "O'Neil" };
        let events = replay(&mut office, &old, json!({"op":"lookup","query":query,"id":3}));
        assert_eq!(events.last().unwrap()["result"], json!([old["colleague"]]));
        let events = replay(&mut office, &old, json!({"op":"lookup","query":query,"hidden":[old["colleague"]["id"]],"id":4}));
        assert_eq!(events.last().unwrap()["result"], json!([]));
        let chat = if google { "spaces/G" } else { "19:me-1_u-2@unq.gbl.spaces" };
        let events = replay(&mut office, &old, json!({"op":"load","id":5,"chat":chat}));
        assert_eq!(events.iter().find(|v| v["messages"].is_object()).unwrap()["messages"][chat], old["lines"]);
        assert!(replay(&mut office, &old, json!({"op":"refresh","id":6})).iter().all(|v| v["chats"].is_null()));
    }
}

#[test]
fn one_retry_then_the_service_wait_and_no_late_session_after_sign_out() {
    let (mut office, old) = setup(false);
    replay(&mut office, &old, json!({"op":"refresh"}));
    let ticket = |events: Vec<Value>| events.into_iter().find(|v| v["io"]["what"] == "http").unwrap()["io"]["ticket"].clone();
    let first = ticket(office.turn(NOW, json!({"op":"refresh","id":5})));
    let renewal = ticket(office.turn(NOW, json!({"ticket":first,"status":401})));
    let again = ticket(office.turn(NOW, json!({"ticket":renewal,"status":200,"body":r#"{"access_token":"new"}"#})));
    office.turn(NOW, json!({"ticket":again,"status":429,"retry":"120"}));
    assert!(office.turn(NOW + 119_999, json!({"op":"refresh"})).is_empty());
    let late = ticket(office.turn(NOW + 120_000, json!({"op":"refresh"})));
    office.turn(NOW + 120_001, json!({"op":"signOut"}));
    assert!(office.turn(NOW + 120_002, json!({"ticket":late,"status":200,"body":"{}"})).is_empty());
    assert!(office.client.state().chats.is_empty());
}

#[test]
fn time_and_text_are_preserved() {
    assert_eq!(stamp(&json!("2026-11-17T11:30:00.123456789+01:30")), Some(1_794_909_600_123_456));
    assert_eq!(stamp(&json!(text::iso(NOW))), Some(NOW * 1000));
    assert_eq!(text::plain("<p>one &amp; two</p><br><li>&#65;</li>"), "one & two\n• A");
    assert_eq!(text::formatted("<users/3> _hi_ <https://example.org|here>"), "@someone hi here");
    assert_eq!(auth::challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
}

#[test]
fn installed_v1_frames_and_private_io_are_separate() {
    let mut office = Office::default();
    let state = json!({"state":"ready","step":"none","chats":[{"id":"chat"}],"messages":{"chat":[{"id":"line"}]}});
    let display = |v: Vec<String>| read(&v[0]);
    let first = display(office.incoming(NOW, state));
    assert_eq!(first["messages"]["chat"][0]["id"], "line");
    let gone = display(office.incoming(NOW, json!({"state":"ready","step":"none","chats":[]})));
    assert_eq!(gone["gone"], json!(["chat"]));
    let out = display(office.incoming(NOW, json!({"state":"signedOut","step":"none"})));
    assert_eq!(out["forget"], true);
    for reply in [json!({"reply":7,"result":"ok"}), json!({"session":"old"})] {
        assert_eq!(display(office.incoming(NOW, reply.clone())), reply);
    }
    let start = read(&office_letter(1, "start", r#"{"provider":"teams","version":1,"clientId":"id","session":""}"#).text);
    let frames = office.incoming(NOW, json!({"office":start}));
    assert_eq!(read(&frames[0])["state"], "signedOut");
    assert_eq!(read(frames.last().unwrap())["result"], 1);
    let bad = display(office.incoming(NOW, json!({"io":{"what":"clear","folder":"ignored"}})));
    assert_eq!(bad["malformed"], true);
    assert_eq!(office_file(Some("/tmp/teams"), 5, Some("/tmp/teams/5.img")), Some("/tmp/teams/5.img".into()));
    assert_eq!(office_file(Some("/tmp/teams"), 5, Some("/tmp/teams/../5.img")), None);
}

#[test]
fn directory_requires_grants_and_hidden_contacts_stay_hidden() {
    for google in [false, true] {
        let (mut office, _) = setup(google);
        {
            let mut state = office.client.state();
            state.signed.directory = false;
            state.signed.scopes.clear();
        }
        let answer = office.turn(NOW, json!({"id":3,"op":"lookup","query":"Jo"}));
        assert_eq!(answer.len(), 1);
        assert!(answer[0]["permission"].is_string());
        let answer = office.turn(NOW, json!({"id":4,"op":"chat","contact":{"id":"users/4"},"hidden":["users/4"]}));
        assert_eq!(answer.len(), 1);
        assert!(answer[0]["result"].is_null());
    }
}

#[test]
fn cancelling_a_sign_in_invalidates_the_code_or_loopback_socket() {
    for provider in ["teams", "googlechat"] {
        let mut office = Office::default();
        office.turn(NOW, json!({"id":1,"op":"start","version":1,"provider":provider,"clientId":"cid"}));
        let login = office.turn(NOW, json!({"id":2,"op":"begin"}));
        let ticket = login.iter().find_map(|v| v["io"]["ticket"].as_u64()).unwrap();
        let cancelled = office.turn(NOW, json!({"id":3,"op":"cancel"}));
        assert!(cancelled.iter().any(|v| v["state"] == "signedOut"));
        assert!(cancelled.iter().any(|v| v["reply"] == 2 && v["failed"] == true));
        assert!(office.turn(NOW, json!({"ticket":ticket,"port":31415,"body":"{}","status":200})).is_empty());
    }
}

#[test]
fn the_open_chat_has_its_own_clock_and_visibility_probes_do_not_wait_on_the_service() {
    let (mut office, _) = setup(false);
    let watch = office.turn(NOW, json!({"op":"watch","chat":"test"}));
    assert_eq!(watch.len(), 1);
    assert_eq!(watch[0]["io"]["ms"], 6000);
    let away = office.turn(NOW, json!({"op":"visible","visible":false}));
    assert_eq!(away[0]["io"]["ms"], 180000);
    assert!(away[1]["io"]["ms"].is_null());
    let back = office.turn(NOW, json!({"op":"visible","visible":true,"id":6}));
    assert_eq!(back.iter().filter(|ev| ev["io"]["what"] == "wake").count(), 2);
    assert_eq!(back.last().unwrap()["reply"], 6);
}

#[test]
fn public_settings_and_legacy_frames_have_the_same_protocol() {
    let start = read(&office_boot(OfficeBoot {
        id: "teams",
        client: "app",
        session: "saved",
        secret: Some("other"),
        visible: Some(true),
        folder: Some("/tmp"),
        options: None,
    }));
    assert!(start.get("clientSecret").is_none());
    assert!(office_compatible(&start["version"].to_string()));
    assert_eq!(start["session"], "saved");
    let reply = bridge::frame(json!({"reply":3, "permission":"needs permission"}));
    assert_eq!(reply.action, bridge::OfficeAction::Permission);
    assert_eq!(reply.key, 3);
    let mut office = Office::default();
    let bad = office.frames(NOW, json!({"reply":2,"io":{"what":"delete"}})).pop().unwrap();
    assert_eq!(bridge::frame(bad).action, bridge::OfficeAction::Lost);
    let mut http = json!({"token":"access","body":{"value":4},"proxy":"did:abc"});
    bridge::http(&mut http);
    assert_eq!(http["headers"]["authorization"], "Bearer access");
    assert_eq!(http["headers"]["atproto-proxy"], "did:abc");
    assert_eq!(read(field(&http, "content")), http["body"]);
}

// The initial projection and the private, in-process request in
// inbox_bluesky_test.dart:118 and inbox_mastodon_test.dart:87.
#[test]
fn social_clients_start_with_the_credential_form_and_visible_setting() {
    assert!(office_plan("teams", "", "").initial.is_none());
    for id in ["bluesky", "mastodon"] {
        let view = read(&office_plan(id, "", "").initial.unwrap());
        assert_eq!(view["state"], "signedOut");
        assert_eq!(view["step"], "credentials");
        let boot = office_boot(OfficeBoot {
            id,
            client: "",
            session: "saved",
            secret: None,
            visible: Some(true),
            folder: None,
            options: Some(r#"{"site":"loopback"}"#),
        });
        assert_eq!(read(&boot), json!({"provider":id,"session":"saved","visible":true,"site":"loopback"}));
    }
}
