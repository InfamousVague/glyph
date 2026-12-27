//! The original Dart driver with a synthetic page and protocol replies. Compare both
//! the exact arguments sent to Chrome and the content returned to the model.
use super::plan::{DriverOp as Op, DriverPhase as Phase, DriverRequest, driver_plan};
use super::registry::*;
use crate::json;
use crate::json::Json;

fn page() -> BrowserRegistry {
    driver_attach(driver_reset(0), BrowserSource { target: "p1".into(), url: "https://example.test/".into(), title: "Synthetic".into() }, "s1", false)
}
fn command(sent: &mut Vec<Json>, row: &Json, method: &str, args: &str, session: Option<&str>) -> Json {
    sent.push(json!([method, Json::read(args).unwrap(), session]));
    row.part("answers").get(method).cloned().unwrap_or_else(|| json!({}))
}

fn replay(row: &Json, sent: &mut Vec<Json>) -> Result<Json, String> {
    let name = row.get_str("name").unwrap();
    let input = row.part("input").to_string();
    let mut registry = page();
    let choice = driver_choose(registry.clone(), &input);
    if let Some(error) = choice.error {
        return Err(error);
    }
    let page = choice.page.unwrap();
    let mut request = DriverRequest { name: name.into(), input, carry: String::new(), tab: page.id, target: page.target, url: page.url, mac: true };
    let mut phase = Phase::Begin;
    let mut reply = Json::Null;
    for _ in 0..10 {
        let plan = driver_plan(request.clone(), phase, &reply.to_string());
        for op in plan.commands {
            reply = match op.op {
                Op::Send | Op::Optional => command(sent, row, &op.method, &op.data, Some(&page.session)),
                Op::Root => command(sent, row, &op.method, &op.data, None),
                Op::Evaluate => row.part("page").clone(),
                Op::Normalize => op.data.into(),
                Op::Keep => format!("task/screenshot.{}", op.method).into(),
                Op::Until => true.into(),
                Op::Create => {
                    let target = command(sent, row, "Target.createTarget", r#"{"url":"about:blank"}"#, None).get_text("targetId").unwrap();
                    let session = command(sent, row, "Target.attachToTarget", &json!({"targetId":target.as_str(),"flatten":true}).to_string(), None)
                        .get_text("sessionId")
                        .unwrap();
                    registry = driver_attach(registry, BrowserSource { target, title: String::new(), url: "about:blank".into() }, &session, false);
                    for c in driver_enable() {
                        command(sent, row, &c.method, &c.params, Some(&session));
                    }
                    json!({"id":registry.pages.last().unwrap().id.as_str()})
                }
                Op::Activate | Op::Forget => {
                    registry = driver_change(registry, &op.data, op.op == Op::Forget);
                    Json::Null
                }
                Op::Pause | Op::RepeatKey | Op::Settle | Op::Sync => Json::Null,
            }
        }
        if let Some(error) = plan.error {
            return Err(error);
        }
        if plan.next == Phase::Complete {
            let content = driver_finish(registry, plan.blocks.as_deref(), plan.opened, plan.changes).content;
            return Ok(Json::read(&content).unwrap());
        }
        request.carry = plan.carry;
        phase = plan.next;
    }
    panic!("no final answer for {row}")
}

#[test]
fn recorded_members_and_protocol() {
    let fixtures = Json::read(include_str!("../../../../vectors/assistant_browser_v2.json")).unwrap();
    for row in fixtures.rows() {
        let mut sent = vec![];
        let result = replay(row, &mut sent);
        assert_eq!(Json::List(sent), *row.part("sent"), "{row}");
        assert_eq!(result.is_err(), row.part("error").bool().unwrap(), "{row}: {result:?}");
        let content = result.unwrap_or_else(|error| json!([json!({"type":"text","text":error})]));
        assert_eq!(content, *row.part("content"), "{row}");
    }
}

#[test]
fn session_navigation_and_dialogs() {
    let registry = driver_world(page(), "s1", Some(8));
    let event = |registry, method, params| driver_signal(registry, &json!({"method":method,"params":params,"sessionId":"s1"}).to_string());
    let sub = event(registry, "Page.frameNavigated", json!({"frame":json!({"parentId":"p1","url":"other"})}));
    assert_eq!(sub.registry.pages[0].world, Some(8));
    let main = event(sub.registry, "Page.frameNavigated", json!({"frame":json!({"url":"new"})}));
    assert_eq!(main.registry.pages[0].world, None);
    assert_eq!(main.registry.pages[0].url, "new");
    let load = event(main.registry, "Page.lifecycleEvent", json!({"frameId":"p1","name":"load","loaderId":"x"}));
    assert_eq!(load.saw.as_deref(), Some("x:load"));
    let alert = event(load.registry, "Page.javascriptDialogOpening", json!({"message":"hi","defaultPrompt":"yes"}));
    assert_eq!(alert.accept.as_deref(), Some(r#"{"accept":true,"promptText":"yes"}"#));
    let list = driver_finish(alert.registry, None, None, false);
    assert!(!list.content.contains("alert"));
    let result = driver_finish(list.registry, Some(r#"[{"type":"text","text":"ok"}]"#), None, true);
    assert!(result.content.contains("an alert"));
    assert!(result.registry.notes.is_empty());
    assert!(driver_evaluation("", Some("context lost"), 0).retry);
    assert!(!driver_evaluation("", Some("context lost"), 1).retry);
}

#[test]
fn screenshots_history_waits_and_limits() {
    let mut request = DriverRequest {
        name: "navigate".into(),
        input: r#"{"url":"example.test/"}"#.into(),
        tab: "tab-1".into(),
        target: "p1".into(),
        url: String::new(),
        carry: "https://example.test/".into(),
        mac: false,
    };
    let navigating = driver_plan(request.clone(), Phase::Navigated, r#"{"loaderId":"l1"}"#);
    assert_eq!(navigating.commands[0].data, "l1:DOMContentLoaded");
    assert_eq!(navigating.commands[0].delay, 30_000);
    request.carry = navigating.carry;
    assert!(driver_plan(request.clone(), Phase::Loaded, "false").error.unwrap().contains("timed out after 30 seconds"));
    let loaded = driver_plan(request.clone(), Phase::Loaded, "true");
    assert_eq!(loaded.commands[0].data, "l1:load");
    assert_eq!(loaded.commands[0].delay, 5_000);

    request.name = "zoom".into();
    request.input = r#"{"region":[0,0,100,200]}"#.into();
    request.carry = driver_plan(request.clone(), Phase::Metrics, r#"{"visualViewport":{"pageX":7}}"#).carry;
    let big = json!({"data":"a".repeat(1_000_001)});
    let jpeg = driver_plan(request.clone(), Phase::Picture, &big.to_string());
    assert_eq!(jpeg.next, Phase::Jpeg);
    let params = Json::read(&jpeg.commands[0].data).unwrap();
    assert_eq!(params.get_str("format"), Some("jpeg"));
    assert_eq!(params.part("quality").int(), Some(85));
    assert_eq!(params.part("clip").part("x").real(), Some(7.0));
    request.name = "screenshot".into();
    request.carry = "null".into();
    let jpeg = driver_plan(request.clone(), Phase::Picture, &big.to_string());
    assert_eq!(jpeg.commands[0].data, r#"{"format":"jpeg","quality":80}"#);

    let mut files: Vec<_> = (0..41).rev().map(|i| BrowserFile { path: format!("/task/screenshot-{i}.png"), modified: i }).collect();
    files.push(BrowserFile { path: "/task/original.png".into(), modified: -1 });
    assert_eq!(driver_discard(files, "/"), ["/task/screenshot-0.png"]);
    request.name = "key".into();
    request.input = r#"{"text":"Tab","repeat":100}"#.into();
    let keys = driver_plan(request.clone(), Phase::Begin, "null");
    assert_eq!(keys.commands.len(), 128);
    request.carry = keys.carry;
    let more = driver_plan(request, keys.next, "null");
    assert_eq!(more.commands.len(), 73);
    assert_eq!(more.next, Phase::Complete);
}

#[test]
fn page_inventory_and_launch() {
    let inventory = driver_inventory(
        page(),
        r#"{"targetInfos":[
        {"type":"page","targetId":"p1","url":"https://one.test","title":"First"},
        {"type":"page","targetId":"p2","url":"devtools://app"},
        {"type":"page","targetId":"p3","url":"chrome-extension://ext"},
        {"type":"page","targetId":"p4","url":"https://two.test"},
        {"type":"service_worker","targetId":"p5"}]}"#,
    );
    assert_eq!(inventory.missing.len(), 1);
    assert_eq!(inventory.registry.pages[0].title, "First");
    let registry = driver_attach(inventory.registry, inventory.missing[0].clone(), "s2", true);
    assert_eq!(registry.active.as_deref(), Some("tab-2"));
    assert_eq!(registry.opened, ["tab-2"]);
    let detached = driver_signal(registry, r#"{"method":"Target.detachedFromTarget","params":{"sessionId":"s2"}}"#);
    assert_eq!(detached.registry.active.as_deref(), Some("tab-1"));
    assert_eq!(driver_endpoint("4141\n/devtools/browser/example\n").as_deref(), Some("ws://127.0.0.1:4141/devtools/browser/example"));
    assert_eq!(driver_endpoint("4141"), None);
    let settings = driver_settings("macos", r#"{"HOME":"/home"}"#);
    assert_eq!(settings.places[0], "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome");
    assert_eq!(settings.cache.as_deref(), Some("/home/Library/Caches/ms-playwright"));
    assert!(driver_args("/p", "linux", Some("root")).contains(&"--no-sandbox".to_string()));
    assert!(!driver_args("/p", "linux", None).contains(&"--no-sandbox".to_string()));
}
