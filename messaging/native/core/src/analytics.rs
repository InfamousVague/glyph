//! Usage events waiting to be sent. Keep the order an event was made in, even across a restart.
use crate::files::is_hex;
use crate::json::{Json, Map};
use crate::time::{MINUTE, SECOND};
use crate::{calls, wire};
use std::collections::HashSet;

pub mod host;
use host::UsageEnvironment;

const SCHEMA: i64 = 3;
const BATCH: usize = 40;
const KEEP: usize = 500;
const SAVED: usize = 200;
const EVERY: i64 = 10 * SECOND;
const SOON: i64 = 2 * SECOND;

fn important(event: &Json) -> bool {
    matches!(
        event.get_str("event"),
        Some(
            "app_installed"
                | "app_updated"
                | "username_claimed"
                | "signed_in"
                | "signed_out"
                | "account_created"
                | "onboarding_done"
                | "signup_submitted"
                | "signup_exited"
                | "signup_done"
                | "signup_stopped"
                | "update_restarted"
        )
    ) || event.get("properties").and_then(|p| p.get("$set_once")).is_some_and(|v| !v.is_null())
}

fn trim(events: &mut Vec<Json>, limit: usize) {
    let mut excess = events.len().saturating_sub(limit);
    if excess == 0 {
        return;
    }
    events.retain(|e| {
        if excess == 0 || important(e) {
            return true;
        }
        excess -= 1;
        false
    });
    events.drain(..excess);
}

fn identity(props: &Json, top: bool) -> bool {
    props.map().is_some_and(|m| {
        m.0.iter().any(|(key, value)| match key.as_str() {
            "distinct_id" => !top,
            "username" | "$distinct_id" | "$anon_distinct_id" | "$user_id" | "$device_id" | "alias" => true,
            "$set" | "$set_once" => identity(value, false),
            _ => false,
        })
    })
}

fn can_restore(event: &Json) -> bool {
    let Some(id) = event.get_str("distinct_id").filter(|id| is_hex(id, 32)) else { return false };
    let Some(props) = event.get("properties") else { return false };
    props.get("schema_version").and_then(Json::real) == Some(SCHEMA as f64)
        && props.get_str("distinct_id") == Some(id)
        && event.get_str("event").is_some_and(|name| name == "$screen" || !name.starts_with('$'))
        && !identity(props, true)
}

#[derive(PartialEq, Eq)]
enum Verdict {
    Sent,
    Drop,
    Retry,
}

fn judge(status: i64, passed: Option<&str>) -> Verdict {
    if passed != Some("usage") {
        return Verdict::Retry;
    }
    match status {
        ..300 => Verdict::Sent,
        408 | 429 => Verdict::Retry,
        400..500 => Verdict::Drop,
        _ => Verdict::Retry,
    }
}

fn retry(failures: u32) -> i64 {
    ((15 * SECOND) << failures.saturating_sub(1).min(6)).min(600 * SECOND)
}

struct Queue {
    events: Vec<Json>,
    acknowledged: Map,
    last: Option<i64>,
    session: String,
    limit: usize,
    failures: u32,
    due: Option<i64>,
    generation: u64,
    sending: bool,
}

struct Send {
    generation: u64,
    turns: usize,
    batch: Vec<Json>,
}

impl Default for Queue {
    fn default() -> Self {
        Self {
            events: Vec::new(),
            acknowledged: Map::default(),
            last: None,
            session: String::new(),
            limit: BATCH,
            failures: 0,
            due: None,
            generation: 0,
            sending: false,
        }
    }
}

impl Queue {
    /// Whether to clear the device copy.
    fn restore(&mut self, raw: &str, on: bool) -> bool {
        if !on || raw.is_empty() {
            return true;
        }
        let Some(Json::List(mut was)) = Json::read(raw) else { return true };
        let have: HashSet<_> = self.events.iter().map(|e| e.get_str("uuid")).collect();
        was.retain(|e| can_restore(e) && !have.contains(&e.get_str("uuid")));
        was.append(&mut self.events);
        self.events = was;
        false
    }

    fn saved(&self) -> String {
        if self.events.is_empty() {
            return String::new();
        }
        let mut kept = self.events.clone();
        trim(&mut kept, SAVED);
        Json::List(kept).to_string()
    }

    fn push(&mut self, event: Json, now: i64) {
        let wait = if important(&event) { SOON } else { EVERY };
        self.events.push(event);
        trim(&mut self.events, KEEP);
        if !self.sending && (self.failures == 0 || self.due.is_none()) {
            let at = now.saturating_add(wait);
            self.due = Some(self.due.map_or(at, |due| due.min(at)));
        }
    }

    fn revoke(&mut self) {
        *self = Self { generation: self.generation.wrapping_add(1), acknowledged: std::mem::take(&mut self.acknowledged), ..Self::default() };
    }

    fn flush(&mut self, on: bool) -> Option<Send> {
        self.due = None;
        if self.sending || self.events.is_empty() {
            return None;
        }
        if !on {
            self.events.clear();
            return None;
        }
        self.sending = true;
        Some(Send { generation: self.generation, turns: 1, batch: self.events.iter().take(self.limit).cloned().collect() })
    }

    /// The host keeps the batch until its answer arrives. The oldest event may already have been evicted by then.
    fn answered(&mut self, send: &mut Send, status: i64, passed: Option<&str>, now: i64) -> bool {
        if send.generation != self.generation || !self.sending {
            return false;
        }
        let verdict = judge(status, passed);
        if verdict == Verdict::Retry {
            self.failures = self.failures.saturating_add(1);
            self.due = None;
        } else if verdict == Verdict::Drop && send.batch.len() > 1 && matches!(status, 400 | 413 | 422) {
            self.limit = send.batch.len() / 2;
        } else {
            if verdict == Verdict::Sent {
                for event in &send.batch {
                    self.acknowledge(event);
                }
            }
            let ids: HashSet<_> = send.batch.iter().map(|e| e.get_str("uuid")).collect();
            self.events.retain(|e| !ids.contains(&e.get_str("uuid")));
            self.limit = BATCH;
            self.failures = 0;
        }
        if verdict != Verdict::Retry && send.turns < 5 && !self.events.is_empty() {
            send.turns += 1;
            send.batch = self.events.iter().take(self.limit).cloned().collect();
            return true;
        }
        self.sending = false;
        if !self.events.is_empty() && self.due.is_none() {
            let wait = if self.failures == 0 { EVERY } else { retry(self.failures) };
            self.due = Some(now.saturating_add(wait));
        }
        false
    }
}

const FIRSTS: &[(&str, &str)] = &[
    ("message_sent", "first_message_at"),
    ("friend_established", "first_friend_at"),
    ("friend_requested", "first_friend_request_at"),
    ("call_joined", "first_call_at"),
    ("circle_joined", "first_circle_at"),
    ("circle_created", "first_circle_made_at"),
    ("file_shared", "first_file_at"),
];

fn first(name: &str) -> Option<&'static str> {
    FIRSTS.iter().find(|row| row.0 == name).map(|row| row.1)
}

fn permission_state(props: &Json) -> String {
    format!("{}|{}", props.get("granted").unwrap_or(&Json::Null), props.get("contacts").unwrap_or(&Json::Null))
}

/// Values supplied by the device at capture time. The app collects the platform and build fields once.
struct Capture<'a> {
    now: i64,
    timestamp: &'a str,
    owner: &'a str,
    id: &'a str,
    device: &'a Map,
    pending: &'a [UsagePending],
}

impl Queue {
    fn acknowledge(&mut self, event: &Json) {
        let Some(owner) = event.get_str("distinct_id") else { return };
        let Some(name) = event.get_str("event") else { return };
        let Some(props) = event.get("properties") else { return };
        if name == "notification_permission" {
            self.acknowledged.set("analytics_permissions", permission_state(props));
        }
        if let Some(key) = first(name)
            && props.get("$set_once").is_some_and(|v| !v.is_null())
        {
            self.acknowledged.set(&format!("analytics_ack_{key}"), owner);
        }
    }

    #[cfg(test)]
    fn permission_changed(&self, granted: bool, contacts: bool) -> bool {
        let values: Vec<_> = self.events.iter().filter_map(queued_permission).collect();
        let previous = self.acknowledged.get("analytics_permissions").and_then(Json::str).unwrap_or_default();
        usage_permissions(granted, contacts, values.iter().map(String::as_str).collect(), previous)
    }

    fn capture(&mut self, enabled: bool, name: &str, extra: Json, at: Capture<'_>, new_session: impl FnOnce() -> String) -> bool {
        if !enabled || (name.starts_with('$') && name != "$screen") || identity(&extra, false) {
            return false;
        }
        if self.last.is_none_or(|last| at.now.saturating_sub(last) > 30 * MINUTE) {
            self.session = new_session();
        }
        self.last = Some(at.now);
        let mut properties = crate::json!({"distinct_id": at.owner, "$session_id": self.session.as_str()}).into_map();
        for (key, value) in &at.device.0 {
            properties.set(key, value.clone());
        }
        properties.set("$lib", "uplink");
        properties.set("schema_version", SCHEMA);
        properties.set("$lib_version", at.device.get("app_version").and_then(Json::str).unwrap_or(""));
        properties.set("$geoip_disable", true);
        for (key, value) in extra.into_map().0 {
            properties.set(&key, value);
        }
        if let Some(key) = first(name)
            && self.acknowledged.get(&format!("analytics_ack_{key}")).and_then(Json::str) != Some(at.owner)
            && !at.pending.iter().any(|m| m.is_for(name, at.owner))
            && !self.events.iter().filter_map(queued_first).any(|m| m.is_for(name, at.owner))
        {
            let mut once = properties.get("$set_once").and_then(Json::map).cloned().unwrap_or_default();
            once.set(key, at.timestamp);
            properties.set("$set_once", once);
        }
        self.push(
            crate::json!({
                "event": name, "uuid": at.id, "distinct_id": at.owner, "timestamp": at.timestamp, "properties": properties
            }),
            at.now,
        );
        true
    }
}

// Capture is synchronous, including a save as the app leaves the foreground. The host keeps the encoded
// bodies. A press returns the flags and outstanding first-event markers, never an encoded batch.
wire! {
    pub struct UsageClock {
        pub last: Option<i64>,
        pub session: String,
        pub limit: u32,
        pub failures: u32,
        pub due: Option<i64>,
        pub generation: i64,
        pub sending: bool,
    }
    pub struct UsagePending {
        pub name: String,
        pub owner: String,
    }
    pub struct UsageRow {
        pub pending: Option<UsagePending>,
        pub permission: Option<String>,
        pub body: String,
        pub urgent: bool,
    }
    pub struct UsageEvent<'a> {
        pub clock: UsageClock,
        pub name: &'a str,
        pub props: &'a str,
        pub device: UsageEnvironment<'a>,
        pub now: i64,
        pub timestamp: &'a str,
        pub owner: &'a str,
        pub id: &'a str,
        pub session: &'a str,
        pub acknowledged: &'a str,
        pub pending: Vec<UsagePending>,
        pub priorities: Vec<bool>,
    }
    pub struct UsageAdded {
        pub clock: UsageClock,
        pub row: UsageRow,
        pub remove: Option<u32>,
        pub timers: UsageTimers,
    }
    pub struct UsageTimers {
        pub save: i64,
        pub send: Option<i64>,
        pub flush: bool,
    }
    pub struct UsageFlight {
        pub generation: i64,
        pub turns: u32,
        pub items: Vec<String>,
    }
    pub struct UsageReply {
        pub clock: UsageClock,
        pub flight: Option<UsageFlight>,
        pub waiting: Vec<UsageRow>,
        pub acknowledgements: String,
    }
}

impl Queue {
    fn clock(&self) -> UsageClock {
        UsageClock {
            last: self.last,
            session: self.session.clone(),
            limit: self.limit as u32,
            failures: self.failures,
            due: self.due,
            generation: self.generation as i64,
            sending: self.sending,
        }
    }

    fn resume(state: UsageClock, bodies: Vec<&str>) -> Self {
        Self {
            events: bodies.into_iter().filter_map(Json::read).collect(),
            last: state.last,
            session: state.session,
            limit: (state.limit as usize).clamp(1, BATCH),
            failures: state.failures,
            due: state.due,
            generation: state.generation as u64,
            sending: state.sending,
            acknowledged: Map::default(),
        }
    }
}

fn timers(urgent: bool, flush: bool, due: Option<i64>, now: i64) -> UsageTimers {
    UsageTimers { save: if urgent { 0 } else { host::SAVE_AFTER }, send: if flush { Some(0) } else { due.map(|at| at.saturating_sub(now)) }, flush }
}

impl UsagePending {
    fn is_for(&self, name: &str, owner: &str) -> bool {
        self.name == name && self.owner == owner
    }
}

fn queued_first(event: &Json) -> Option<UsagePending> {
    let name = event.get_str("event")?;
    first(name)?;
    if event.get("properties")?.get("$set_once")?.is_null() {
        return None;
    }
    Some(UsagePending { name: name.into(), owner: event.get_str("distinct_id")?.into() })
}

fn queued_permission(event: &Json) -> Option<String> {
    (event.get_str("event") == Some("notification_permission")).then(|| event.get("properties").map(permission_state).unwrap_or_default())
}

fn row(event: &Json) -> UsageRow {
    UsageRow { pending: queued_first(event), permission: queued_permission(event), urgent: important(event), body: event.to_string() }
}

calls! {
    now {
        pub fn usage_begin() -> UsageClock {
            Queue::default().clock()
        }
        pub fn usage_new_owner(clock: UsageClock) -> UsageClock {
            UsageClock { last: None, session: String::new(), ..clock }
        }
        pub fn usage_revoke(clock: UsageClock) -> UsageClock {
            let mut queue = Queue::resume(clock, vec![]);
            queue.revoke();
            queue.clock()
        }
        pub fn usage_firsts() -> Vec<String> {
            FIRSTS.iter().map(|(_, name)| format!("analytics_ack_{name}")).collect()
        }
        pub fn usage_verdict(status: i64, passed: Option<&str>) -> i32 {
            match judge(status, passed) {
                Verdict::Sent => 0,
                Verdict::Retry => 1,
                Verdict::Drop => 2,
            }
        }
        pub fn usage_retry(failures: u32) -> i64 {
            retry(failures)
        }
        /// The newest queued observation supersedes the last one delivered.
        pub fn usage_permissions(granted: bool, contacts: bool, pending: Vec<&str>, previous: &str) -> bool {
            pending.last().copied().unwrap_or(previous) != format!("{granted}|{contacts}")
        }
        pub fn usage_add(event: UsageEvent) -> Option<UsageAdded> {
            let UsageEvent { clock, name, props, device, now, timestamp, owner, id, session, acknowledged, pending, priorities } = event;
            let mut queue = Queue::resume(clock, vec![]);
            queue.acknowledged = Json::read(acknowledged)?.into_map();
            let device = device.metadata();
            let at = Capture { now, timestamp, owner, id, device: &device, pending: &pending };
            if !queue.capture(true, name, Json::read(props)?, at, || session.into()) { return None; }
            let row = row(queue.events.last()?);
            let remove = (priorities.len() >= KEEP).then(|| {
                priorities.iter().position(|&urgent| !urgent).unwrap_or(if row.urgent { 0 } else { priorities.len() }) as u32
            });
            let flush = !queue.sending && queue.failures == 0 && priorities.len() + 1 >= BATCH;
            let timers = timers(row.urgent, flush, queue.due, now);
            Some(UsageAdded { clock: queue.clock(), row, remove, timers })
        }
        pub fn usage_restore(raw: &str, current: Vec<&str>, enabled: bool) -> Option<Vec<UsageRow>> {
            let mut queue = Queue::resume(Queue::default().clock(), current);
            if queue.restore(raw, enabled) { return None; }
            trim(&mut queue.events, KEEP);
            Some(queue.events.iter().map(row).collect())
        }
        pub fn usage_save(waiting: Vec<&str>) -> String {
            Queue::resume(Queue::default().clock(), waiting).saved()
        }
        /// The caller supplies the flight on replies only. Waiting may have changed while the request was away.
        pub fn usage_send(clock: UsageClock, waiting: Vec<&str>, sent: Option<UsageFlight>, status: i64, now: i64, enabled: bool) -> Option<UsageReply> {
            // A late response can arrive while a different generation is sending.
            // It must not acknowledge the new batch or cancel its timer.
            match sent.as_ref() {
                Some(batch) if batch.generation != clock.generation || !clock.sending => return None,
                None if clock.sending || waiting.is_empty() => return None,
                _ => {}
            }
            let mut queue = Queue::resume(clock, waiting);
            let next = if let Some(done) = sent {
                let mut send = Send {
                    batch: done.items.iter().filter_map(|text| Json::read(text)).collect(),
                    generation: done.generation as u64,
                    turns: done.turns as usize,
                };
                queue.answered(&mut send, status, Some("usage"), now).then_some(send)
            } else {
                queue.flush(enabled)
            };
            Some(UsageReply {
                clock: queue.clock(),
                flight: next.map(|send| UsageFlight {
                    generation: send.generation as i64, turns: send.turns as u32, items: send.batch.iter().map(ToString::to_string).collect()
                }),
                waiting: queue.events.iter().map(row).collect(),
                acknowledgements: Json::Map(queue.acknowledged).to_string(),
            })
        }
    }
}

#[cfg(test)]
mod tests;
