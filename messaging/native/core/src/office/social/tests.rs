//! Recorded with the original Dart clients and the fake servers in inbox_bluesky_test.dart
//! and inbox_mastodon_test.dart. Tokens in this fixture are the tests' synthetic strings.
use super::*;
use std::collections::VecDeque;

const BASE: &str = "http://127.0.0.1:43829";
const NOW: i64 = 1800000000000;

fn start(sky: bool, session: &str) -> Value {
    json!({"op":"start","provider":if sky{"bluesky"}else{"mastodon"},"visible":true,"entryway":BASE,"plc":BASE,
           "site":"https://uplinkmessenger.com","session":session})
}

fn run(office: &mut Office, remaining: &mut VecDeque<Value>, command: Value) -> Vec<Value> {
    let mut queue: VecDeque<Value> = office.turn(NOW, command).into();
    let mut views = vec![];
    while let Some(event) = queue.pop_front() {
        let io = &event["io"];
        let next = match field(io, "what") {
            "http" => {
                let expected = remaining.pop_front().expect("unexpected HTTP call");
                for name in ["method", "url", "body", "token", "proxy"] {
                    assert_eq!(io[name], expected[name], "{name} for {}", expected["url"]);
                }
                assert_eq!(io["seconds"], 20);
                assert_eq!(io["connect"], 10000);
                json!({"ticket":io["ticket"],"status":expected["status"],"body":expected["answer"].to_string()})
            }
            "wake" => json!({"op":io["name"]}),
            _ => {
                views.push(event);
                continue;
            }
        };
        queue.extend(office.turn(NOW, next));
    }
    views
}

#[test]
fn original_http_sessions_errors_and_direct_messages() {
    let data = read(include_str!("../../../vectors/social_v1.json"));
    for sky in [true, false] {
        let original = &data[if sky { "sky" } else { "mastodon" }];
        let mut pending: VecDeque<_> = items(original, "requests").iter().cloned().collect();
        let mut office = Office::default();
        let mut replay = |q| run(&mut office, &mut pending, q);
        let events = replay(start(sky, ""));
        assert!(events.iter().any(|e| e["step"] == "credentials"));
        let events = if sky {
            replay(json!({"op":"begin","handle":"@matt","password":"abcd-efgh-ijkl-mnop"}))
        } else {
            for pair in items(original, "server") {
                assert_eq!(mastodon_server(pair[0].as_str().unwrap()), pair[1]);
            }
            let begin = replay(json!({"id":1,"op":"begin","server":BASE}));
            assert!(begin.iter().any(|e| e["step"] == "code"));
            assert!(begin.iter().any(|e| e["result"] == original["url"]));
            let failed = replay(json!({"op":"code","code":"wrong"}));
            assert!(failed.iter().any(|e| e["step"] == "code" && e["error"] == original["error"]));
            replay(json!({"op":"code","code":" good-code "}))
        };
        assert!(events.iter().any(|e| e["state"] == READY && e["account"] == original["account"]));
        assert!(events.iter().any(|e| read(field(e, "session")) == original["saved"]));
        assert!(events.iter().any(|e| e["chats"] == original["chats"]));
        let chat = if sky { "c1" } else { "77" };
        let page = replay(json!({"op":"load","chat":chat}));
        assert!(page.iter().any(|e| e["messages"][chat] == original["lines"]));
        let sent = replay(json!({"op":"send","chat":chat,"text":" on my way "}));
        assert!(sent.iter().any(|e| e["messages"][chat][2]["state"] == "sending"));
        assert!(sent.iter().any(|e| e["messages"][chat][2] == original["sent"] && e["chats"][0]["mine"] == true));
        let read_all = replay(json!({"op":"read","chat":chat}));
        assert!(read_all.iter().any(|e| e["chats"][0]["unread"] == 0));
        if !sky {
            let local = replay(json!({"op":"delete","chat":chat,"message":"103","id":2}));
            assert!(local.iter().any(|e| e["result"] == "local"));
        }
        let deleted = replay(json!({"op":"delete","chat":chat,"message":original["sent"]["id"]}));
        assert!(deleted.iter().any(|e| e["messages"][chat] == original["lines"]));
        let left = replay(json!({"op":"delete","chat":chat}));
        assert!(left.iter().any(|e| e["chats"] == json!([])));
        if sky {
            let renewal = replay(json!({"op":"refresh"}));
            assert!(renewal.iter().any(|e| read(field(e, "session")) == original["renewed"]));
        }
        let out = replay(json!({"op":"signOut"}));
        assert!(out.iter().any(|e| e["session"] == ""));
        if sky {
            let failed = replay(json!({"op":"begin","handle":"matt","password":"wrong"}));
            assert!(failed.iter().any(|e| e["error"] == original["error"]));
            let denied = replay(json!({"op":"begin","handle":"matt","password":"abcd-efgh-ijkl-mnop"}));
            assert!(denied.iter().any(|e| e["state"] == OUT && e["error"] == original["scope"]));
        }
        assert!(pending.is_empty());
    }
}

fn http(office: &mut Office, command: Value) -> Value {
    office.turn(NOW, command).into_iter().find(|e| e["io"]["what"] == "http").unwrap()["io"].clone()
}

#[test]
fn saved_session_restarts_cursors_failures_and_sign_out_in_flight() {
    let data = read(include_str!("../../../vectors/social_v1.json"));
    let mut office = Office::default();
    let renew = http(&mut office, start(true, &data["sky"]["saved"].to_string()));
    assert_eq!(renew["token"], "refresh-1");
    let events = office.turn(NOW, json!({"ticket":renew["ticket"],"status":200,"body":r#"{"accessJwt":"new"}"#}));
    assert!(events.iter().any(|e| e["state"] == READY && e["account"] == "matt.bsky.social"));
    let watch = office.turn(NOW, json!({"op":"watch","chat":"c1"}));
    assert!(watch.iter().any(|e| e["io"]["ms"] == 4000));
    let initial = http(&mut office, json!({"op":"load","chat":"c1"}));
    assert_eq!(initial["token"], "new");
    let page = office.turn(NOW, json!({"ticket":initial["ticket"],"status":200,"body":r#"{"cursor":"next/?","messages":[]}"#}));
    assert!(page.iter().any(|e| e["older"] == json!(["c1"])));
    let older = http(&mut office, json!({"op":"load","chat":"c1","older":true}));
    assert!(field(&older, "url").ends_with("cursor=next%2F%3F"));
    let send = http(&mut office, json!({"op":"send","chat":"c1","text":"no connection"}));
    let failed = office.turn(NOW, json!({"ticket":send["ticket"],"error":"offline"}));
    assert!(failed.iter().any(|e| e["messages"]["c1"][0]["state"] == "failed" && e["error"] == "Bluesky can't be reached just now."));
    office.turn(NOW, json!({"op":"signOut"}));
    assert!(office.turn(NOW, json!({"ticket":older["ticket"],"status":200,"body":"{}"})).is_empty());
    let events = office.turn(NOW, start(false, &data["mastodon"]["saved"].to_string()));
    assert!(events.iter().any(|e| e["state"] == READY && e["account"] == data["mastodon"]["account"]));
    let refresh = http(&mut office, json!({"op":"refresh"}));
    assert_eq!(refresh["token"], "tok");
    assert_eq!(refresh["proxy"], Value::Null);
    let denied = office.turn(NOW, json!({"ticket":refresh["ticket"],"status":429}));
    assert!(denied.iter().any(|e| e["error"] == "Mastodon asks to slow down. Try again in a minute."));
}

#[test]
fn direct_post_words_and_pictures() {
    assert_eq!(text::post(&json!({"content":"<p>@x@abc.org @z Hello<br />here</p><p>&lt;a&gt; &amp; 🎈</p>"})), "Hello\nhere\n\n<a> & 🎈");
    assert_eq!(text::post(&json!({"content":"@z","media_attachments":[{}]})), "Picture");
    assert_eq!(text::post(&json!({"media_attachments":[{},{}]})), "2 pictures");
}
