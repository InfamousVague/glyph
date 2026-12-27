//! Replies from Android and older linked phones. A missing or null
//! optional field uses its historical default. A wrong type on a required
//! cast must not turn a damaged reply into a successful empty one.
use super::adapter::{SmsEvent, sms_device_ids, sms_event};
use super::channel::{sms_heard, sms_record_seconds};
use crate::json::Json;
use crate::open_chat::words::message_line;
use crate::{calls, wire};

wire! {
    pub struct SmsEventPayload {
        pub event: SmsEvent,
        pub thread: i64,
        pub action: String,
        pub text: String,
        pub uris: Vec<String>,
        pub open: Option<SmsOpenReply>,
        pub update: Option<SmsUpdateReply>,
        pub voice: Option<SmsVoiceReply>,
    }
    pub struct SmsScanReply {
        pub text: Option<String>,
        pub denied: bool,
    }
    pub struct SmsKeptFileReply {
        pub path: String,
        pub name: String,
        pub size: i64,
    }
    pub struct SmsLogReply {
        pub lines: Vec<String>,
        pub report: String,
    }
    pub struct SmsPersonReply {
        pub address: String,
        pub name: Option<String>,
        pub photo: Option<String>,
        pub business: Option<String>,
        pub gm_group: Option<String>,
    }
    pub struct SmsChatReply {
        pub id: i64,
        pub date: i64,
        pub people: Vec<SmsPersonReply>,
        pub snippet: String,
        pub unread: bool,
        pub error: bool,
        pub archived: bool,
        pub pinned: bool,
        pub name: Option<String>,
        pub group_id: Option<String>,
        pub muted: bool,
        pub blocked: bool,
        pub draft: Option<String>,
        pub encrypted: bool,
        pub heard: Option<String>,
    }
    pub struct SmsPageReply {
        pub items: Vec<SmsChatReply>,
        pub next: Option<i64>,
        pub floor: Option<i64>,
    }
    pub struct SmsAttachmentReply {
        pub id: i64,
        pub mime: String,
        pub name: Option<String>,
    }
    pub struct SmsMessageReply {
        pub id: i64,
        pub kind: String,
        pub address: String,
        pub body: String,
        pub date: i64,
        pub outgoing: bool,
        pub state: String,
        pub parts: Vec<SmsAttachmentReply>,
        pub edited: bool,
        pub original: Option<String>,
        pub encrypted: bool,
        pub notice: Option<String>,
        pub why: Option<String>,
        pub missing: Option<String>,
        pub via: Option<String>,
        pub read: bool,
        pub reactions: Vec<String>,
    }
    pub struct SmsPeerReply {
        pub address: String,
        pub state: String,
        pub verified: bool,
        pub changed: bool,
        pub safety: Option<String>,
        pub person: Option<SmsPersonReply>,
        pub has_ghost: bool,
        pub declined: bool,
        pub plain: i64,
        pub friend: String,
        pub id: Option<String>,
        pub others: Vec<String>,
    }
    pub struct SmsOpenReply {
        pub home_widget: Option<String>,
        pub thread: Option<i64>,
        pub addresses: Vec<String>,
        pub body: Option<String>,
        pub computers: bool,
        pub pairing: Option<String>,
        pub inbox: Option<String>,
        pub circle: Option<String>,
        pub add: Option<String>,
        pub relay: Option<String>,
    }
    pub struct SmsChannelReply {
        pub id: String,
        pub name: String,
        pub loud: bool,
        pub popup: bool,
        pub conversation: Option<String>,
        pub title: Option<String>,
    }
    pub struct SmsDescribeReply {
        pub uri: String,
        pub name: String,
        pub size: i64,
        pub mime: String,
    }
    pub struct SmsVideoReply {
        pub millis: i64,
        pub width: i64,
        pub height: i64,
        pub video_width: i64,
        pub video_height: i64,
    }
    pub struct SmsRecordingReply {
        pub seconds: Option<i64>,
    }

    pub struct SmsPermissionReply {
        pub is_default: bool,
        pub contacts: bool,
        pub notifications: bool,
        pub phone: bool,
        pub gm_installed: bool,
        pub bridge: bool,
        pub sms: bool,
        pub gm_default: bool,
        pub bubbles: Option<String>,
        pub battery: Option<bool>,
    }
    pub struct SmsAttemptReply {
        pub at: i64,
        pub ok: bool,
        pub detail: String,
    }
    pub struct SmsMmsReply {
        pub data_on: Option<bool>,
        pub carrier: Option<String>,
        pub sim: bool,
        pub allowed: Option<bool>,
        pub max_bytes: Option<i64>,
        pub last_send: Option<SmsAttemptReply>,
        pub last_download: Option<SmsAttemptReply>,
        pub waiting: i64,
    }
    pub struct SmsArrivalReply {
        pub old: Option<String>,
        pub old_label: Option<String>,
        pub old_installed: bool,
        pub old_has_rcs: bool,
        pub texts: Option<i64>,
        pub recent_texts: Option<i64>,
        pub pictures: Option<i64>,
        pub last_received: Option<i64>,
        pub samsung_chats: Option<i64>,
        pub sideloaded: bool,
        pub android: i64,
    }
    pub struct SmsUpdateReply {
        pub phase: String,
        pub current: String,
        pub available: Option<String>,
        pub progress: Option<f64>,
        pub error: Option<String>,
        pub auto: bool,
        pub can_install: bool,
        pub source: String,
        pub minimum: Option<String>,
    }
    pub struct SmsComputerReply {
        pub id: String,
        pub name: String,
        pub mode: String,
        pub relay: String,
        pub since: Option<i64>,
        pub seen: Option<i64>,
        pub via: Option<String>,
    }
    pub struct SmsPairReply {
        pub phase: String,
        pub name: String,
        pub mode: String,
        pub offered: String,
        pub relay: String,
        pub code: Option<String>,
        pub mine: bool,
        pub theirs: bool,
        pub error: Option<String>,
    }
    pub struct SmsVoiceReply {
        pub part: i64,
        pub position: i64,
        pub length: i64,
        pub playing: bool,
    }
}

fn object(reply: &str) -> Option<Json> {
    let row = Json::read(reply)?;
    row.map()?;
    Some(row)
}

fn field<T>(row: &Json, key: &str, read: impl FnOnce(&Json) -> Option<T>) -> Option<Option<T>> {
    match row.get(key) {
        None | Some(Json::Null) => Some(None),
        Some(value) => read(value).map(Some),
    }
}

fn text(row: &Json, key: &str) -> Option<Option<String>> {
    field(row, key, |value| Some(value.text()?.into_owned()))
}

fn yes(row: &Json, key: &str) -> bool {
    row.get(key).and_then(Json::bool) == Some(true)
}

fn unless_off(row: &Json, key: &str) -> bool {
    row.get(key).and_then(Json::bool) != Some(false)
}

fn attempt(row: &Json) -> Option<SmsAttemptReply> {
    Some(SmsAttemptReply { at: row.get("at")?.whole()?, ok: yes(row, "ok"), detail: text(row, "detail")?.unwrap_or_default() })
}

fn when(row: &Json, key: &str) -> Option<Option<i64>> {
    match row.get(key) {
        // Only paired computers use the numeric zero as a missing date.
        Some(v) if v.real() == Some(0.) => Some(None),
        _ => field(row, key, Json::whole),
    }
}

// A provider may omit a list or send null. A damaged row must fail the read,
// including at the end of a page, so a partial list cannot look complete.
fn rows<T>(value: Option<&Json>, read: impl Fn(&Json) -> Option<T>) -> Option<Vec<T>> {
    match value {
        None | Some(Json::Null) => Some(Vec::new()),
        Some(value) => value.list()?.iter().map(read).collect(),
    }
}

fn person(row: &Json) -> Option<SmsPersonReply> {
    row.map()?;
    Some(SmsPersonReply {
        address: text(row, "address")?.unwrap_or_default(),
        name: text(row, "name")?,
        photo: text(row, "photo")?,
        business: text(row, "business")?,
        gm_group: text(row, "gmGroup")?,
    })
}

fn chat(row: &Json) -> Option<SmsChatReply> {
    Some(SmsChatReply {
        id: row.get("id")?.whole()?,
        date: row.get("date")?.whole()?,
        people: rows(row.get("people"), person)?,
        snippet: message_line(&text(row, "snippet")?.unwrap_or_default()).into(),
        unread: yes(row, "unread"),
        error: yes(row, "error"),
        archived: yes(row, "archived"),
        pinned: yes(row, "pinned"),
        name: text(row, "name")?,
        group_id: text(row, "group")?,
        muted: yes(row, "muted"),
        blocked: yes(row, "blocked"),
        draft: text(row, "draft")?,
        encrypted: yes(row, "encrypted"),
        heard: sms_heard(text(row, "heard")?),
    })
}

fn message(row: &Json) -> Option<SmsMessageReply> {
    Some(SmsMessageReply {
        id: row.get("id")?.whole()?,
        kind: text(row, "kind")??,
        address: text(row, "address")?.unwrap_or_default(),
        body: text(row, "body")?.unwrap_or_default(),
        date: row.get("date")?.whole()?,
        outgoing: yes(row, "outgoing"),
        state: text(row, "state")?.unwrap_or_else(|| "sent".into()),
        parts: rows(row.get("parts"), |part| {
            Some(SmsAttachmentReply { id: part.get("id")?.whole()?, mime: text(part, "type")?.unwrap_or_default(), name: text(part, "name")? })
        })?,
        edited: yes(row, "edited"),
        original: text(row, "original")?,
        encrypted: yes(row, "encrypted"),
        notice: text(row, "notice")?,
        why: text(row, "why")?,
        missing: text(row, "missing")?,
        via: text(row, "via")?,
        read: unless_off(row, "read"),
        reactions: rows(row.get("reactions"), |it| Some(it.displayed()))?,
    })
}

fn peer(row: &Json) -> Option<SmsPeerReply> {
    row.map()?;
    let others = row.get("others").and_then(Json::list).unwrap_or_default().iter().filter_map(Json::str).map(String::from).collect();
    let ids = sms_device_ids(row.get_text("id"), others);
    Some(SmsPeerReply {
        address: text(row, "address")?.unwrap_or_default(),
        state: text(row, "state")?.unwrap_or_else(|| "none".into()),
        verified: yes(row, "verified"),
        changed: yes(row, "changed"),
        safety: text(row, "safety")?,
        person: field(row, "person", person)?,
        has_ghost: yes(row, "hasGhost"),
        declined: yes(row, "declined"),
        plain: field(row, "plain", Json::whole)?.unwrap_or_default(),
        friend: text(row, "friend")?.unwrap_or_default(),
        id: ids.id,
        others: ids.others,
    })
}

fn channel(row: &Json) -> Option<SmsChannelReply> {
    row.map()?;
    let id = row.get("id").unwrap_or(&Json::Null).displayed();
    let name = row.get("name").filter(|it| !it.is_null()).map(Json::displayed).unwrap_or_else(|| id.clone());
    Some(SmsChannelReply {
        id,
        name,
        loud: yes(row, "loud"),
        popup: yes(row, "popup"),
        conversation: text(row, "conversation")?,
        title: text(row, "title")?,
    })
}

fn open_reply(row: &Json) -> Option<SmsOpenReply> {
    Some(SmsOpenReply {
        home_widget: text(row, "homeWidget")?,
        thread: field(row, "thread", Json::whole)?,
        addresses: rows(row.get("addresses"), |v| Some(v.text()?.into_owned()))?,
        body: text(row, "body")?,
        computers: yes(row, "desk"),
        pairing: text(row, "pair")?,
        inbox: text(row, "inbox")?,
        circle: text(row, "circle")?,
        add: text(row, "add")?,
        relay: text(row, "relay")?,
    })
}

fn update_reply(row: &Json) -> Option<SmsUpdateReply> {
    Some(SmsUpdateReply {
        phase: text(row, "phase")?.unwrap_or_else(|| "idle".into()),
        current: text(row, "current")?.unwrap_or_default(),
        available: text(row, "available")?,
        progress: field(row, "progress", Json::real)?,
        error: text(row, "error")?,
        auto: unless_off(row, "auto"),
        can_install: unless_off(row, "canInstall"),
        source: text(row, "source")?.unwrap_or_default(),
        minimum: text(row, "required")?,
    })
}

fn voice_reply(row: &Json) -> Option<SmsVoiceReply> {
    Some(SmsVoiceReply {
        part: field(row, "part", Json::whole)?.unwrap_or(-1),
        position: field(row, "position", Json::whole)?.unwrap_or_default(),
        length: field(row, "duration", Json::whole)?.unwrap_or_default(),
        playing: yes(row, "playing"),
    })
}

calls! {
    now {
        /// Dispatch before decoding any method-specific body. Voice, open
        /// and update share the request decoders. The host retains binaries.
        pub fn sms_event_payload(metadata: &str, store: bool) -> Option<SmsEventPayload> {
            let row=object(metadata)?;
            let action=row.get_text("do");
            let id=row.get("thread").and_then(Json::whole);
            let event=sms_event(row.get_str("type")?,store,action.is_some(),id.is_some())?;
            let uris=if event==SmsEvent::SharedFiles {
                rows(row.get("uris"),|u|Some(u.text()?.into_owned()))?
            } else {vec![]};
            let (open, update, voice) = match event {
                SmsEvent::Open => (open_reply(&row), None, None),
                SmsEvent::Update => (None, update_reply(&row), None),
                SmsEvent::Voice => (None, None, voice_reply(&row)),
                _ => (None, None, None),
            };
            Some(SmsEventPayload {
                event, thread:id.unwrap_or(-1), action:action.unwrap_or_default(),
                text:row.get_text("text").unwrap_or_default(), uris, open, update, voice,
            })
        }
        pub fn sms_log_reply(reply:&str) -> Option<SmsLogReply> {
            let row=object(reply)?;
            Some(SmsLogReply{lines:rows(row.get("lines"),|line|Some(line.text()?.into_owned()))?,report:text(&row,"report")?.unwrap_or_default()})
        }
        /// A receipt is a number, never a string or a structured answer.
        /// Keep full-width thread IDs intact. Casting a floating-point reply
        /// without both bounds would saturate it to a different thread ID.
        pub fn sms_group_ack(thread: i64, integer: Option<i64>, decimal: Option<f64>) -> bool {
            match (integer, decimal) {
                (Some(id), None) => id == thread,
                (None, Some(id)) => {
                    const LIMIT: f64 = 9_223_372_036_854_775_808.;
                    (-LIMIT..LIMIT).contains(&id) && id.fract() == 0. && id as i64 == thread
                }
                _ => false,
            }
        }
        pub fn sms_group_receipt(thread: i64, reply: &str) -> bool {
            match Json::read(reply) {
                Some(Json::Int(id)) => sms_group_ack(thread, Some(id), None),
                Some(Json::Real(id)) => sms_group_ack(thread, None, Some(id)),
                _ => false,
            }
        }
        /// A kept file must have a real path, name and size. Unlike a
        /// picker description, a partial reply cannot start an upload.
        pub fn sms_kept_file_reply(reply: &str) -> Option<SmsKeptFileReply> {
            let row = object(reply)?;
            Some(SmsKeptFileReply {
                path: text(&row, "path")??, name: text(&row, "name")??, size: row.get("size")?.whole()?,
            })
        }
        /// Peeking at a code does not require a paired computer record.
        pub fn sms_code_name(name: Option<String>) -> String {
            name.unwrap_or_else(|| "A computer".into())
        }
        pub fn sms_scan_reply(reply: &str) -> Option<SmsScanReply> {
            let row = object(reply)?;
            Some(SmsScanReply { text: text(&row, "text")?, denied: yes(&row, "denied") })
        }
        pub fn sms_phone_addresses(reply: &str) -> Option<Vec<String>> {
            rows(Some(&Json::read(reply)?), |value| Some(value.displayed()))
        }
        pub fn sms_people_reply(reply: &str) -> Option<Vec<SmsPersonReply>> {
            rows(Some(&Json::read(reply)?),person)
        }
        pub fn sms_chats_reply(reply: &str) -> Option<Vec<SmsChatReply>> {
            rows(Some(&Json::read(reply)?),chat)
        }
        pub fn sms_page_reply(reply: &str) -> Option<SmsPageReply> {
            let row=object(reply)?;
            Some(SmsPageReply {
                items: rows(row.get("items"),chat)?, next: field(&row,"next",Json::whole)?, floor: field(&row,"floor",Json::whole)?,
            })
        }
        pub fn sms_messages_reply(reply: &str) -> Option<Vec<SmsMessageReply>> {
            rows(Some(&Json::read(reply)?),message)
        }
        pub fn sms_peers_reply(reply: &str) -> Option<Vec<SmsPeerReply>> {
            rows(Some(&Json::read(reply)?),peer)
        }
        pub fn sms_channels_reply(reply: &str) -> Option<Vec<SmsChannelReply>> {
            rows(Some(&Json::read(reply)?),channel)
        }
        pub fn sms_open_reply(reply: &str) -> Option<SmsOpenReply> {
            open_reply(&object(reply)?)
        }
        pub fn sms_describe_reply(reply: &str) -> Option<Vec<SmsDescribeReply>> {
            let list=Json::read(reply)?;
            if list.is_null(){return Some(Vec::new())}
            list.list()?.iter().filter(|row| row.map().is_some()).map(|row| {
                let named=|key:&str, fallback:&str| row.get(key).filter(|v|!v.is_null()).map(Json::displayed).unwrap_or_else(||fallback.into());
                Some(SmsDescribeReply {
                    uri:named("uri","null"),name:named("name","file"),size:field(row,"size",Json::whole)?.unwrap_or(-1),
                    mime:named("mime","application/octet-stream"),
                })
            }).collect()
        }
        pub fn sms_video_reply(reply: &str) -> Option<SmsVideoReply> {
            let row=object(reply)?;
            let dimension=|key:&str|Some(field(&row,key,Json::whole)?.unwrap_or_default());
            Some(SmsVideoReply {
                millis:dimension("millis")?, width:dimension("width")?, height:dimension("height")?,
                video_width:dimension("videoWidth")?,video_height:dimension("videoHeight")?,
            })
        }
        pub fn sms_recording_reply(reply: &str) -> Option<SmsRecordingReply> {
            let row=object(reply)?;
            let accepted=yes(&row,"ok");
            let limit=if accepted {field(&row,"seconds",Json::whole)?} else {None};
            Some(SmsRecordingReply {seconds:sms_record_seconds(accepted,limit)})
        }
        /// Bubble preferences and battery exemptions were added later and may have older types.
        pub fn sms_permission_reply(reply: &str) -> Option<SmsPermissionReply> {
            let row = object(reply)?;
            Some(SmsPermissionReply {
                is_default: yes(&row,"isDefault"), contacts: yes(&row,"contacts"),
                notifications: yes(&row,"notifications"), phone: yes(&row,"phone"),
                gm_installed: yes(&row,"gmInstalled"), bridge: yes(&row,"bridge"),
                sms: yes(&row,"sms"), gm_default: yes(&row,"gmDefault"),
                bubbles: row.get_text("bubbles"), battery: row.get("battery").and_then(Json::bool),
            })
        }
        pub fn sms_attempt_reply(reply: &str) -> Option<SmsAttemptReply> {
            attempt(&object(reply)?)
        }
        pub fn sms_mms_reply(reply: &str) -> Option<SmsMmsReply> {
            let row = object(reply)?;
            Some(SmsMmsReply {
                data_on: field(&row,"dataOn",Json::bool)?, carrier: text(&row,"carrier")?,
                sim: unless_off(&row,"sim"), allowed: field(&row,"allowed",Json::bool)?,
                max_bytes: field(&row,"maxBytes",Json::whole)?,
                last_send: field(&row,"lastSend",attempt)?, last_download: field(&row,"lastDownload",attempt)?,
                waiting: field(&row,"waiting",Json::whole)?.unwrap_or_default(),
            })
        }
        pub fn sms_arrival_reply(reply: &str) -> Option<SmsArrivalReply> {
            let row = object(reply)?;
            Some(SmsArrivalReply {
                old: text(&row,"old")?, old_label: text(&row,"oldLabel")?,
                old_installed: yes(&row,"oldInstalled"), old_has_rcs: yes(&row,"oldHasRcs"),
                texts: field(&row,"texts",Json::whole)?, recent_texts: field(&row,"recentTexts",Json::whole)?,
                pictures: field(&row,"pictures",Json::whole)?, last_received: field(&row,"lastReceived",Json::whole)?,
                samsung_chats: field(&row,"samsungChats",Json::whole)?, sideloaded: yes(&row,"sideloaded"),
                android: field(&row,"android",Json::whole)?.unwrap_or_default(),
            })
        }
        pub fn sms_update_reply(reply: &str) -> Option<SmsUpdateReply> {
            update_reply(&object(reply)?)
        }
        pub fn sms_computer_reply(reply: &str) -> Option<SmsComputerReply> {
            let row = object(reply)?;
            Some(SmsComputerReply {
                id: text(&row,"id")?.unwrap_or_default(),
                name: sms_code_name(text(&row, "name")?),
                mode: text(&row,"mode")?.unwrap_or_else(|| "both".into()),
                relay: text(&row,"relay")?.unwrap_or_default(), since: when(&row,"since")?,
                seen: when(&row,"seen")?, via: text(&row,"via")?,
            })
        }
        pub fn sms_pair_reply(reply: &str) -> Option<SmsPairReply> {
            let row = object(reply)?;
            Some(SmsPairReply {
                phase: text(&row,"phase")?.unwrap_or_else(|| "none".into()),
                name: text(&row,"name")?.unwrap_or_default(), mode: text(&row,"mode")?.unwrap_or_else(|| "both".into()),
                offered: text(&row,"offered")?.unwrap_or_else(|| "both".into()),
                relay: text(&row,"relay")?.unwrap_or_default(), code: text(&row,"code")?,
                mine: yes(&row,"mine"), theirs: yes(&row,"theirs"), error: text(&row,"error")?,
            })
        }
        pub fn sms_voice_reply(reply: &str) -> Option<SmsVoiceReply> {
            voice_reply(&object(reply)?)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_phone_channel_replies() {
        use super::super::channel::{sms_model_action, sms_open_thread, sms_suggestions};
        use serde_json::{Value, json};
        let old: Value = serde_json::from_str(include_str!("../../vectors/sms_channel_v1.json")).unwrap();
        for row in old["receipts"].as_array().unwrap() {
            let thread = row[0].as_i64().unwrap();
            let value = row[2].as_str().unwrap();
            let integer = (row[1] == "int").then(|| value.parse().unwrap());
            let decimal = (row[1] == "double").then(|| value.parse().unwrap());
            // Dart 0.16.6 rounded the thread when comparing doubles,
            // accepting two mismatched destinations above 2^53. Require
            // an exact destination even on those two recorded receipts.
            let rounded = thread == 9_007_199_254_740_993 || thread == i64::MAX;
            assert_eq!(sms_group_ack(thread, integer, decimal), row[3] == "ok" && !rounded, "{row}");
        }
        assert!(sms_group_ack(i64::MAX, Some(i64::MAX), None));
        assert!(!sms_group_receipt(i64::MIN, "-1e50"));
        assert_eq!(sms_open_thread(None), old["calls"][2][1]["thread"].as_i64().unwrap());
        assert_eq!(sms_open_thread(Some(0)), old["calls"][3][1]["thread"].as_i64().unwrap());
        assert_eq!(sms_model_action(false), old["calls"][4][1]["action"]);
        assert_eq!(sms_model_action(true), old["calls"][5][1]["action"]);
        let answers = json!(["a", 2, null, true, 1.8, "", "a"]);
        let words = answers.as_array().unwrap().iter().map(|v| v.as_str().map(str::to_owned)).collect();
        assert_eq!(json!(sms_suggestions(words)), old["suggestions"]);
        assert_eq!(json!(sms_phone_addresses(&answers.to_string()).unwrap()), old["addresses"]);
        assert_eq!(sms_code_name(Some("phone".into())), old["peek"]);
        assert_eq!(sms_code_name(None), old["unnamed"]);
        for row in old["scans"].as_array().unwrap() {
            let scan = sms_scan_reply(&row[0].to_string()).unwrap();
            assert_eq!(json!(scan.text), row[1]);
            assert_eq!(json!(scan.denied), row[2]);
        }
        assert!(sms_scan_reply(r#"{"text":7}"#).is_none());
        let kept = sms_kept_file_reply(r#"{"name":"f","path":"/local","size":4.8}"#).unwrap();
        assert_eq!(json!([kept.name, kept.path, kept.size]), old["file"]);
        assert!(sms_kept_file_reply(r#"{"name":"f","path":"/local"}"#).is_none());
        assert!(sms_kept_file_reply(r#"{"name":"f","path":"/local","size":"4"}"#).is_none());
    }

    #[test]
    fn event_payloads_and_group_send_receipts() {
        assert!(sms_event_payload(r#"{"type":"chatAction","do":"x"}"#, false).is_none());
        assert!(sms_event_payload(r#"{"type":"update"}"#, true).is_none());
        let changed = sms_event_payload(r#"{"type":"changed"}"#, false).unwrap();
        assert_eq!(changed.thread, -1);
        let action = sms_event_payload(r#"{"type":"chatAction","thread":3.9,"do":"x","text":false}"#, false).unwrap();
        assert_eq!((action.thread, action.action.as_str(), action.text.as_str()), (3, "x", ""));
        let sent = sms_event_payload(r#"{"type":"sharedFiles","uris":["a"]}"#, false).unwrap();
        assert_eq!(sent.uris, ["a"]);
        assert_eq!(sms_log_reply("{}").unwrap(), SmsLogReply { lines: vec![], report: String::new() });
        assert_eq!(["1", "1.0", "1.2", r#""1""#, "null"].map(|s| sms_group_receipt(1, s)), [true, true, false, false, false]);
    }

    #[test]
    fn old_provider_rows_keep_shapes_and_defaults() {
        let p=sms_page_reply(r#"{"items":[{"id":-12.2,"date":0.8,"heard":" ","error":"true","muted":true,"people":[{},{"address":"a","name":"N","gmGroup":"g"}]}],"floor":0,"next":4.3}"#).unwrap();
        let chat = &p.items[0];
        assert_eq!((p.floor, p.next, chat.id, chat.date), (Some(0), Some(4), -12, 0));
        assert!(chat.heard.is_none() && !chat.error && chat.muted && chat.people[0].address.is_empty());
        assert_eq!(chat.people[1].gm_group.as_deref(), Some("g"));
        let list =
            sms_messages_reply(r#"[{"id":1.9,"date":-32.1,"kind":"mms","parts":[{"id":12}],"reactions":["🎄",3,true,null,{"a":"b"}]}]"#).unwrap();
        let sent = &list[0];
        assert_eq!((sent.id, sent.date, sent.state.as_str(), sent.read, sent.parts[0].mime.as_str()), (1, -32, "sent", true, ""));
        assert_eq!(sent.reactions, ["🎄", "3", "true", "null", "{a: b}"]);
        assert!(sms_messages_reply(r#"[{"id":1,"date":1,"kind":"sms"},{}]"#).is_none());
        assert!(sms_page_reply(r#"{"next":"4"}"#).is_none());
        assert!(sms_people_reply(r#"[false]"#).is_none());
        assert!(sms_people_reply("null").unwrap().is_empty());
        let p = sms_peers_reply(r#"[{"plain":3.6,"id":5,"others":[4,null],"hasGhost":true,"person":{"address":"x"}}]"#).unwrap().pop().unwrap();
        assert!(p.id.is_none() && p.others.is_empty() && p.has_ghost && p.friend.is_empty());
        assert_eq!((p.plain, p.state.as_str(), p.person.as_ref().unwrap().address.as_str()), (3, "none", "x"));
        let open = sms_open_reply(r#"{"thread":-0.8,"desk":true,"pair":"p"}"#).unwrap();
        assert!(open.computers && open.thread == Some(0) && open.addresses.is_empty() && open.pairing.as_deref() == Some("p"));
        let c = sms_channels_reply(r#"[{"id":42,"popup":true}]"#).unwrap().pop().unwrap();
        assert!(c.id == "42" && c.name == "42" && c.popup && !c.loud);
    }

    #[test]
    fn no_recording_limit_on_refusal_and_file_metadata_defaults() {
        assert_eq!(sms_recording_reply(r#"{"seconds":"bad"}"#).unwrap().seconds, None);
        assert!(sms_recording_reply(r#"{"ok":true,"seconds":"bad"}"#).is_none());
        assert_eq!(sms_recording_reply(r#"{"ok":true}"#).unwrap().seconds, Some(60));
        let v = sms_video_reply(r#"{"videoWidth":325.9,"height":null}"#).unwrap();
        assert_eq!((v.video_width, v.height, v.millis), (325, 0, 0));
        let files = sms_describe_reply(r#"[null,1,{"uri":"x"}]"#).unwrap();
        assert_eq!(files, [SmsDescribeReply { uri: "x".into(), name: "file".into(), size: -1, mime: "application/octet-stream".into() }]);
    }

    #[test]
    fn recorded_provider_maps_and_malformed_attempts() {
        let empty = sms_mms_reply("{}").unwrap();
        assert!(empty.sim && empty.data_on.is_none() && empty.waiting == 0);
        let said = r#"{"sim":false,"dataOn":false,"allowed":true,"waiting":4.8,"maxBytes":256001,"lastSend":{"at":-10,"ok":true},"lastDownload":{"at":12,"detail":"d"},"isDefault":false,"contacts":true,"battery":true,"bubbles":"on","sms":true}"#;
        let picture = sms_mms_reply(said).unwrap();
        assert_eq!(
            (picture.sim, picture.data_on, picture.allowed, picture.waiting, picture.max_bytes),
            (false, Some(false), Some(true), 4, Some(256001))
        );
        assert_eq!(picture.last_send, Some(SmsAttemptReply { at: -10, ok: true, detail: String::new() }));
        assert_eq!(picture.last_download, sms_attempt_reply(r#"{"at":12,"detail":"d"}"#));
        let p = sms_permission_reply(said).unwrap();
        assert!(p.contacts && p.sms && !p.is_default && p.battery == Some(true) && p.bubbles.as_deref() == Some("on"));
        let p = sms_permission_reply(r#"{"battery":"on","bubbles":true,"isDefault":"true"}"#).unwrap();
        assert!(!p.is_default && p.battery.is_none() && p.bubbles.is_none());
        assert!(sms_mms_reply(r#"{"lastSend":{"ok":true}}"#).is_none());
        assert!(sms_mms_reply(r#"{"waiting":"2"}"#).is_none());
    }

    #[test]
    fn old_phone_defaults_and_zero_dates() {
        let p = sms_computer_reply("{}").unwrap();
        assert_eq!((p.name.as_str(), p.mode.as_str(), p.seen), ("A computer", "both", None));
        let p = sms_computer_reply(r#"{"id":"P","name":"","mode":"","since":0,"seen":-33}"#).unwrap();
        assert_eq!((p.name.as_str(), p.mode.as_str(), p.since, p.seen), ("", "", None, Some(-33)));
        let state = sms_pair_reply("{}").unwrap();
        assert_eq!((state.phase.as_str(), state.mode.as_str(), state.offered.as_str()), ("none", "both", "both"));
        let update = sms_update_reply("{}").unwrap();
        assert!(update.auto && update.can_install && update.phase == "idle");
        let update = sms_update_reply(r#"{"auto":false,"canInstall":false,"progress":0.5,"required":"3"}"#).unwrap();
        assert!(!update.auto && !update.can_install && update.progress == Some(0.5) && update.minimum.as_deref() == Some("3"));
        let previous = sms_arrival_reply(r#"{"lastReceived":0,"oldInstalled":true,"oldHasRcs":true}"#).unwrap();
        assert!(previous.old_installed && previous.old_has_rcs && previous.last_received == Some(0));
        assert_eq!(sms_voice_reply("{}").unwrap(), SmsVoiceReply { part: -1, position: 0, length: 0, playing: false });
        assert_eq!(sms_voice_reply(r#"{"part":12,"duration":2.4}"#).unwrap().length, 2);
    }

    #[test]
    fn event_and_request_decoders_agree_without_reparsing() {
        let open = r#"{"type":"open","thread":7,"addresses":["a"],"desk":true,"pair":"q"}"#;
        let update = r#"{"type":"update","required":"2","phase":"available"}"#;
        let voice = r#"{"type":"voice","part":45,"duration":42,"position":1}"#;
        for store in [false, true] {
            let opened = sms_event_payload(open, store).unwrap();
            assert_eq!(opened.open, sms_open_reply(open));
            assert!(opened.voice.is_none() && opened.update.is_none());
            assert_eq!(sms_event_payload(update, store).and_then(|m| m.update), if store { None } else { sms_update_reply(update) });
            for data in [voice, r#"{"type":"voice"}"#] {
                assert_eq!(sms_event_payload(data, store).unwrap().voice, sms_voice_reply(data));
            }
            let net = sms_event_payload(r#"{"type":"netSms"}"#, store).unwrap();
            assert_eq!(net.event, SmsEvent::NetSms);
            assert!(net.voice.is_none() && net.open.is_none() && net.update.is_none());
        }
    }
}
