//! Service request scheduling. Handles for timers, HTTP and pending futures
//! live on the device. A grant passes directly to the oldest waiting handle.
mod flow;

use crate::text::units;
use crate::time::{MINUTE, SECOND};
use crate::{calls, wire};
use flow::{WorkCursor, WorkPlan, WorkReceived, WorkTarget};

const JSON_TYPE: &str = "application/json";

wire! {
    pub struct WorkHeader {pub name:String,pub value:String}
    pub struct WorkEndpoint {pub host:String,pub header:String,pub prefix:String,pub version:Option<WorkHeader>}
    pub struct WorkGate {pub occupied:u32,pub first:u32,pub next:u32}
    pub struct WorkPermit {pub gate:WorkGate,pub wait:Option<u32>,pub wake:Option<u32>}
    pub struct WorkMemo {pub reuse:bool,pub discard:Option<String>,pub until:i64}
    pub struct WorkNetwork {pub timeout:i64,pub socket:i64,pub maximum:i64,pub accept:String,pub agent:String,pub refresh:i64,pub services:Vec<String>}
}

fn permit(gate: Option<WorkGate>, limit: u32, finished: bool) -> WorkPermit {
    let mut gate = gate.unwrap_or(WorkGate { occupied: 0, first: 0, next: 0 });
    let mut wait = None;
    let mut wake = None;
    if finished {
        if gate.first != gate.next {
            wake = Some(gate.first);
            gate.first = gate.first.wrapping_add(1);
        } else {
            gate.occupied = gate.occupied.saturating_sub(1);
        }
    } else if gate.occupied >= limit {
        wait = Some(gate.next);
        gate.next = gate.next.wrapping_add(1);
    } else {
        gate.occupied += 1;
    }
    WorkPermit { gate, wait, wake }
}

fn memo(at: i64, until: Option<i64>, size: u32, first: Option<String>) -> WorkMemo {
    if let Some(until) = until.filter(|u| at < *u) {
        return WorkMemo { reuse: true, discard: None, until };
    }
    WorkMemo { reuse: false, discard: if size >= 40 { first } else { None }, until: at.saturating_add(10 * MINUTE * 1000) }
}

wire! {
    pub struct WorkDuration {pub hours:i64,pub minutes:i64,pub seconds:i64}
}

calls! {
    now {
        pub fn work_duration(seconds: i64) -> WorkDuration {
            let hours = (seconds / 3600).max(0);
            let minutes = (seconds / 60 % 60).max(0);
            WorkDuration { hours, minutes, seconds: if seconds < 60 { seconds.max(1) } else { 0 } }
        }
        pub fn work_graph_body(words: &str, variables: &str) -> String {
            let values = crate::json::Json::read(variables).unwrap_or_default();
            crate::json!({"query":words,"variables":values}).to_string()
        }

        pub fn work_permit(state:Option<WorkGate>,limit:u32,finished:bool)->WorkPermit {permit(state,limit,finished)}
        /// Times are in microseconds, matching the native clock of the original requests.
        pub fn work_memo(at:i64,until:Option<i64>,size:u32,first:Option<String>)->WorkMemo {memo(at,until,size,first)}
        /// Only the request shape crosses here. The credential stays with the device.
        pub fn work_endpoint(service:&str)->Option<WorkEndpoint>{
            let host=match service{
                "sentry"=>"sentry.io","expo"=>"api.expo.dev","notion"=>"api.notion.com",
                "linear"=>"api.linear.app","figma"=>"api.figma.com","vercel"=>"api.vercel.com",_=>return None
            };
            let header=if service=="figma"{"X-Figma-Token"}else{"Authorization"};
            let prefix=if matches!(service,"figma"|"linear"){""}else{"Bearer "};
            let version=(service=="notion").then(||WorkHeader{name:"Notion-Version".into(),value:"2025-09-03".into()});
            Some(WorkEndpoint{host:host.into(),header:header.into(),prefix:prefix.into(),version})
        }
        pub fn work_headers(with_body:bool)->Vec<WorkHeader> {
            let mut headers = vec![WorkHeader{name:"Accept".into(),value:JSON_TYPE.into()}];
            if with_body {
                headers.push(WorkHeader{name:"Content-Type".into(),value:JSON_TYPE.into()});
            }
            headers
        }
        pub fn work_network()->WorkNetwork {
            WorkNetwork{
                timeout:20*SECOND,socket:15*SECOND,maximum:4<<20,accept:JSON_TYPE.into(),agent:"Uplink".into(),
                refresh:20*SECOND,services:["notion","sentry","vercel","expo","linear","figma"].into_iter().map(str::to_owned).collect(),
            }
        }
        /// One service operation. Run each batch together, returning the answers in request order.
        pub fn work_request_plan(target: WorkTarget, cursor: Option<WorkCursor>, received: Vec<WorkReceived>) -> WorkPlan {
            flow::plan(target, cursor, &received)
        }
        pub fn work_retry_seconds(value:&str)->Option<i64>{
            units::integer(value)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;
    #[test]
    fn dart_permits_transfer_in_order() {
        let recorded = Json::read(include_str!("../../vectors/work_device_v1.json")).unwrap();
        let mut schedule = Vec::new();
        let mut gate = None;
        let mut queue = std::collections::HashMap::new();
        for i in 0..5 {
            let p = permit(gate, 2, false);
            gate = Some(p.gate);
            if let Some(t) = p.wait {
                queue.insert(t, i);
            } else {
                schedule.push(crate::json!(["enter", i]));
            }
        }
        for i in [1, 0, 3, 2, 4] {
            schedule.push(crate::json!(["leave", i]));
            let p = permit(gate, 2, true);
            gate = Some(p.gate);
            if let Some(t) = p.wake {
                schedule.push(crate::json!(["enter", queue.remove(&t).unwrap()]));
            }
        }
        assert_eq!(schedule, &recorded.list().unwrap()[..10]);
        assert_eq!(gate.unwrap().occupied, 0);
        assert!(queue.is_empty());
    }
    #[test]
    fn recorded_service_requests() {
        let recorded = Json::read(include_str!("../../vectors/work_device_v1.json")).unwrap();
        let rows = recorded.list().unwrap();
        for entry in &rows[rows.len() - 6..] {
            let r = entry.list().unwrap();
            let endpoint = work_endpoint(r[0].str().unwrap()).unwrap();
            assert_eq!(Some(endpoint.host.as_str()), r[1].str());
            let mut headers = crate::json::Map::default();
            headers.set(&endpoint.header, format!("{}sample", endpoint.prefix));
            if let Some(v) = endpoint.version {
                headers.set(&v.name, v.value);
            }
            assert_eq!(Json::Map(headers), r[2]);
        }
        assert!(work_endpoint("unknown").is_none());
    }
    #[test]
    fn request_headers_for_get_and_body() {
        let before = Json::read(include_str!("../../vectors/work_status_v1.json")).unwrap();
        let headers = before.get("headers").unwrap().list().unwrap();
        for (i, with_body) in [false, true].into_iter().enumerate() {
            let mut out = crate::json::Map::default();
            for h in work_headers(with_body) {
                out.set(&h.name, h.value);
            }
            assert_eq!(Json::Map(out), headers[i]);
        }
    }
    #[test]
    fn memo_boundary_and_expiry() {
        let choice = memo(10, None, 40, Some("oldest".into()));
        assert_eq!(choice.discard.as_deref(), Some("oldest"));
        assert_eq!(choice.until, 600_000_010);
        assert!(memo(choice.until - 1, Some(choice.until), 40, None).reuse);
        assert!(!memo(choice.until, Some(choice.until), 40, None).reuse);
        assert_eq!(work_retry_seconds("  +12 "), Some(12));
        assert_eq!(work_retry_seconds("none"), None);
    }
}

#[cfg(test)]
mod request_examples {
    use super::*;
    #[test]
    fn duration_and_query() {
        let span = |seconds| {
            let d = work_duration(seconds);
            (d.hours, d.minutes, d.seconds)
        };
        assert_eq!(span(-1), (0, 0, 1));
        assert_eq!(span(59), (0, 0, 59));
        assert_eq!(span(60), (0, 1, 0));
        assert_eq!(span(3600), (1, 0, 0));
        assert_eq!(span(3661), (1, 1, 0));
        assert_eq!(work_graph_body("query", r#"{"k":1}"#), r#"{"query":"query","variables":{"k":1}}"#);
    }
}
