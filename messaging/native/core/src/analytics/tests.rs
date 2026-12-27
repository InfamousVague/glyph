//! Replay the app's usage queue recording. Numbers in the recording identify events, including ones no longer waiting.
use super::*;
use crate::json;
use std::sync::LazyLock;

static CASES: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../vectors/analytics_v1.json")).unwrap());

fn rows<'a>(row: &'a Json, key: &str) -> &'a [Json] {
    row.get(key).unwrap().list().unwrap()
}

fn number(row: &Json, key: &str) -> i64 {
    row.get(key).unwrap().int().unwrap()
}

fn flag(row: &Json, key: &str) -> bool {
    row.get(key).unwrap().bool().unwrap()
}

fn event(index: i64, kind: &str) -> Json {
    let name = if kind == "urgent" { "app_installed" } else { "app_opened" };
    let props = if kind == "first" { json!({"$set_once": json!({})}) } else { json!({}) };
    json!({"uuid": index.to_string(), "event": name, "properties": props})
}

fn ids(events: &[Json]) -> Json {
    Json::from(events.iter().map(|e| e.get_str("uuid").unwrap().parse::<i64>().unwrap()).collect::<Vec<_>>())
}

fn stored(q: &Queue) -> Json {
    let saved = q.saved();
    if saved.is_empty() { json!([]) } else { ids(Json::read(&saved).unwrap().list().unwrap()) }
}

#[test]
fn restored_events_precede_those_already_waiting() {
    for case in rows(&CASES, "restore") {
        let mut q = Queue::default();
        for id in rows(case, "waiting") {
            q.push(event(id.int().unwrap(), "ordinary"), 0);
        }
        let cleared = q.restore(case.get_str("raw").unwrap(), flag(case, "on"));
        assert_eq!(cleared, flag(case, "cleared"));
        assert_eq!(&ids(&q.events), case.get("after").unwrap());
    }
}

#[test]
fn response_and_delay() {
    for case in rows(&CASES, "judge") {
        let r = case.list().unwrap();
        let result = match judge(r[0].int().unwrap(), r[1].str()) {
            Verdict::Sent => "sent",
            Verdict::Retry => "retry",
            Verdict::Drop => "drop",
        };
        assert_eq!(r[2].str(), Some(result));
    }
    for case in rows(&CASES, "retry") {
        let r = case.list().unwrap();
        assert_eq!(retry(r[0].int().unwrap() as u32), r[1].int().unwrap() * SECOND);
    }
}

#[test]
fn priority_and_eviction() {
    for case in rows(&CASES, "priority") {
        let r = case.list().unwrap();
        let item = json!({"event": r[0].clone(), "properties": json!({"$set_once": r[1].clone()})});
        assert_eq!(Some(important(&item)), r[2].bool());
    }
    for case in rows(&CASES, "trim") {
        let pattern = rows(case, "pattern");
        let mut events = (0..number(case, "size")).map(|i| event(i, pattern[i as usize % pattern.len()].str().unwrap())).collect();
        trim(&mut events, number(case, "limit") as usize);
        assert_eq!(&ids(&events), case.get("after").unwrap());
    }
}

fn check(q: &Queue, case: &Json) {
    assert_eq!(i64::from(q.failures), number(case, "failures"));
    assert_eq!(q.due.map(|at| at / SECOND), case.get("next").unwrap().int());
}

#[test]
fn removing_a_batch_and_retrying_a_smaller_one() {
    for case in rows(&CASES, "flush") {
        let count = number(case, "count");
        let mut q = Queue::default();
        for i in 0..count {
            q.push(event(i, "ordinary"), 0);
        }
        let mut sent = vec![];
        if let Some(mut send) = q.flush(flag(case, "on")) {
            let mut statuses = rows(case, "status").iter();
            loop {
                sent.push(ids(&send.batch));
                if sent.len() == 1 && flag(case, "swap") {
                    q.events.remove(0);
                    q.push(event(count, "ordinary"), 0);
                }
                if flag(case, "revoke") {
                    q.revoke();
                }
                let status = statuses.next().and_then(Json::int).unwrap_or(200);
                if !q.answered(&mut send, status, (!flag(case, "missing")).then_some("usage"), 0) {
                    break;
                }
            }
        }
        assert_eq!(sent.as_slice(), rows(case, "sent"));
        assert_eq!(&ids(&q.events), case.get("after").unwrap());
        assert_eq!(&stored(&q), case.get("stored").unwrap());
        assert_eq!(q.limit as i64, number(case, "limit"));
        check(&q, case);
    }
}

#[test]
fn new_events_arrive_while_the_first_batch_is_away() {
    for case in rows(&CASES, "capacity") {
        let mut q = Queue::default();
        let mut pending = None;
        let mut kept = json!([]);
        let every = number(case, "urgentEvery");
        for i in 0..number(case, "size") {
            let urgent = every > 0 && i % every == 0;
            q.push(event(i, if urgent { "urgent" } else { "ordinary" }), 0);
            if urgent {
                kept = stored(&q);
            }
            if !q.sending
                && q.events.len() >= BATCH
                && let Some(start) = q.flush(true)
            {
                pending = Some(start);
            }
        }
        assert_eq!(&ids(&q.events), case.get("before").unwrap());
        let mut batches = vec![];
        if let Some(mut send) = pending {
            loop {
                batches.push(ids(&send.batch));
                if !q.answered(&mut send, number(case, "status"), Some("usage"), 0) {
                    break;
                }
            }
            kept = stored(&q);
        }
        assert_eq!(batches.as_slice(), rows(case, "batches"));
        assert_eq!(&ids(&q.events), case.get("pending").unwrap());
        assert_eq!(&kept, case.get("stored").unwrap());
        check(&q, case);
    }
}

const OWNER: &str = "00000000000000000000000000000000";
const AT: &str = "2026-01-02T03:04:05.000Z";

#[test]
fn kept_and_sent_as_the_same_bytes() {
    let envelope = CASES.get("envelope").unwrap();
    let device = json!({
        "platform": "linux", "mode": "own", "app_version": "", "$app_version": "",
        "$os": "Linux", "$device_type": "Desktop", "language": "en", "utc_offset": 0.0
    })
    .into_map();
    let at = Capture { pending: &[], now: 0, timestamp: AT, owner: OWNER, id: "00000000-0000-7000-8000-000000000002", device: &device };
    let mut q = Queue::default();
    q.capture(true, "call_joined", json!({"kind": "group"}), at, || "00000000-0000-7000-8000-000000000001".into());
    assert_eq!(q.saved(), format!("[{}]", envelope.get("saved").unwrap()));
    assert_eq!(q.flush(true).unwrap().batch[0].to_string(), envelope.get("sent").unwrap().to_string());
}

fn summary(events: &[Json]) -> Json {
    Json::List(
        events
            .iter()
            .map(|e| {
                let props = e.get("properties").unwrap();
                let session = props.get_str("$session_id").unwrap().parse::<i64>().unwrap();
                let mut row = json!({"event": e.get_str("event").unwrap(), "session": session, "schema": number(props, "schema_version")}).into_map();
                for (key, field) in [("$set_once", "first"), ("granted", "granted"), ("contacts", "contacts")] {
                    if let Some(v) = props.get(key) {
                        row.set(field, v.clone());
                    }
                }
                Json::Map(row)
            })
            .collect(),
    )
}

#[test]
fn timed_steps() {
    for case in rows(&CASES, "steps") {
        let mut q = Queue::default();
        let mut on = flag(case, "on");
        let mut session = 0;
        let mut now = 0;
        let mut status = 200;
        let mut sends = Vec::new();
        let mut kept = json!([]);
        let mut id = 0;
        let actions = rows(case, "actions");
        let steps = rows(case, "steps");
        assert_eq!(actions.len(), steps.len());
        for (action, step) in actions.iter().zip(steps) {
            let a = action.list().unwrap();
            let mut capture = Vec::new();
            let mut until = now;
            match a[0].str().unwrap() {
                "capture" => capture.push((a[1].str().unwrap(), a.get(2).cloned().unwrap_or_default())),
                "permissions" => {
                    let (granted, contacts) = (a[1].bool().unwrap(), a[2].bool().unwrap());
                    let props = json!({"granted": granted, "contacts": contacts});
                    if a[3].bool().unwrap() {
                        capture.push(("permission_request_result", props.clone()));
                    }
                    if q.permission_changed(granted, contacts) {
                        capture.push(("notification_permission", props));
                    }
                }
                "status" => status = a[1].int().unwrap(),
                "wait" => until += a[1].int().unwrap(),
                "flush" => q.due = Some(now),
                "on" => {
                    on = a[1].bool().unwrap();
                    if !on {
                        q.revoke();
                        kept = json!([]);
                    }
                }
                other => panic!("unhandled step {other}"),
            }
            for (name, props) in capture {
                id += 1;
                let at = Capture { pending: &[], now, timestamp: AT, owner: OWNER, id: &id.to_string(), device: &Map::default() };
                if q.capture(on && flag(case, "opened"), name, props, at, || {
                    session += 1;
                    (session - 1).to_string()
                }) && q.events.last().is_some_and(important)
                {
                    kept = summary(&q.events);
                }
            }
            while let Some(at) = q.due.filter(|at| *at <= until) {
                if let Some(mut send) = q.flush(on) {
                    loop {
                        sends.push(json!({"at": at, "batch": summary(&send.batch)}));
                        if !q.answered(&mut send, status, Some("usage"), at) {
                            break;
                        }
                    }
                    kept = summary(&q.events);
                }
            }
            now = until;
            assert_eq!(&summary(&q.events), step.get("pending").unwrap());
            assert_eq!(&kept, step.get("stored").unwrap());
            assert_eq!(Some(&q.acknowledged), step.get("ack").unwrap().map());
            assert_eq!(q.due, step.get("due").unwrap().int());
            assert_eq!(i64::from(q.failures), number(step, "failures"));
        }
        assert_eq!(sends.as_slice(), rows(case, "sends"));
    }
}

#[test]
fn typed_device_fields_opening_events_and_deadlines_match_the_host() {
    use super::host::*;
    let data = Json::read(include_str!("../../vectors/usage_capture_v7.json")).unwrap();
    for (i, expected) in rows(&data, "metadata").iter().enumerate() {
        let bit = |n: usize| i & (1usize << n) != 0;
        let env = UsageEnvironment {
            hardware: usage_hardware("android", false, false, false, false, false),
            version: "1.2.3",
            language: "en",
            country: bit(0).then_some("AU"),
            screen: if bit(1) { "settings/privacy" } else { "" },
            sheet: bit(2).then_some("help"),
            os_version: if bit(3) { "17.7" } else { "" },
            offset: 5.5,
            build: if bit(4) { 17 } else { 0 },
        };
        assert_eq!(Json::Map(env.metadata()).to_string(), expected.str().unwrap());
        let gate = usage_access(bit(0), bit(1), bit(2), bit(3), !bit(4));
        assert_eq!(Json::from(vec![gate.enabled, gate.recording]), rows(&data, "gates")[i]);
        if i < 16 {
            let launch = UsageLaunch { clear: vec![], version: true, installed: bit(1), updated: bit(2), elapsed: bit(3).then_some(305) };
            let events = usage_opening(launch, env, "0.9", "2026-01-01T00:00:00.000Z");
            let got = events.into_iter().map(|e| json!([e.event, e.props])).collect();
            assert_eq!(Json::List(got), rows(&data, "launch")[i]);
            let plan = timers(bit(0), bit(1), bit(2).then_some(20), if bit(3) { 25 } else { 10 });
            assert_eq!(json!([plan.save, plan.send]), rows(&data, "schedule")[i]);
        }
    }
}

#[test]
fn compact_markers_preserve_firsts_and_latest_permission() {
    let data = Json::read(include_str!("../../vectors/analytics_queue_v7.json")).unwrap();
    let examples = rows(&data, "examples");
    for case in rows(&data, "decisions") {
        let v = case.list().unwrap();
        let queue: Vec<_> = examples[v[0].int().unwrap() as usize].list().unwrap().iter().map(row).collect();
        let pending = queue.iter().filter_map(|r| r.permission.as_deref()).collect();
        let changed = usage_permissions(v[3].bool().unwrap(), v[4].bool().unwrap(), pending, v[5].str().unwrap());
        assert_eq!(Some(changed), v[6].bool());
        let owner = v[1].str().unwrap();
        let name = v[2].str().unwrap();
        let marks: Vec<_> = queue.into_iter().filter_map(|r| r.pending).collect();
        let mut q = Queue::default();
        let at = Capture { now: 0, timestamp: "now", owner, id: "new", device: &Map::default(), pending: &marks };
        assert!(q.capture(true, name, json!({}), at, String::new));
        assert_eq!(Some(row(&q.events[0]).pending.is_none()), v[7].bool());
    }
}

#[test]
fn a_revoked_upload_cannot_settle_a_new_generation() {
    let cases = Json::read(include_str!("../../vectors/usage_callbacks.json")).unwrap();
    let body = event(13, "ordinary").to_string();
    for case in cases.list().unwrap() {
        let [sent, current, busy, empty, allowed] = case.list().unwrap() else { panic!() };
        let clock = UsageClock { sending: busy.bool().unwrap(), generation: if current.bool().unwrap() { 9 } else { 10 }, ..usage_begin() };
        let flight = sent.bool().unwrap().then(|| UsageFlight { generation: 9, turns: 1, items: vec![body.clone()] });
        let waiting = if empty.bool().unwrap() { vec![] } else { vec![body.as_str()] };
        for status in [200, 413, 503] {
            let result = usage_send(clock.clone(), waiting.clone(), flight.clone(), status, 42, true);
            assert_eq!(result.is_some(), allowed.bool().unwrap(), "{case}");
        }
    }
}
