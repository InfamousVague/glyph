//! The app still speaks v1 to installed helpers. New helpers send commands back over the same
//! private pipes to run here and carry out the resulting socket, timer and file operations.
use super::*;

crate::wire! {
    pub struct OfficeBoot<'a> {
        pub id: &'a str, pub client: &'a str, pub session: &'a str,
        pub secret: Option<&'a str>, pub visible: Option<bool>, pub folder: Option<&'a str>, pub options: Option<&'a str>,
    }
    pub struct OfficeFrame {
        pub action: OfficeAction, pub key: i64, pub data: String,
    }
    pub struct OfficeLetter{
        pub text:String,
        pub ms:u32,
    }
    pub struct OfficePlan {
        pub key:String,
        pub enabled:String,
        pub version:u32,
        pub available:bool,
        pub folder:Option<String>,
        pub reactions:Vec<String>,
        pub hang_ms:u32,
        pub google:bool,
        pub directory:bool,
        pub initial:Option<String>,
    }
}
crate::names! {
    pub enum OfficeAction { Write, Permission, Failed, Complete, View, Lost }
    pub enum OfficeTarget {Existing,Directory,Refused}
}

impl Office {
    pub(super) fn incoming(&mut self, now: i64, packet: Value) -> Vec<String> {
        self.frames(now, packet).into_iter().map(|v| v.to_string()).collect()
    }

    pub(super) fn frames(&mut self, now: i64, packet: Value) -> Vec<Value> {
        let mut events = if packet["office"].is_object() {
            self.turn(now, packet["office"].clone())
        } else if packet.get("io").is_none() && (packet.get("reply").is_some() || packet.get("session").is_some() || packet.get("state").is_some()) {
            vec![packet]
        } else {
            return vec![json!({"malformed":true})];
        };
        for v in &mut events {
            if let Some(state) = v["state"].as_str() {
                let forget = state != READY;
                v["signing"] = json!(state == SIGNING);
                if forget {
                    self.shown.clear();
                }
                if let Some(list) = v["chats"].as_array() {
                    let live: HashSet<String> = list.iter().map(|c| field(c, "id").to_owned()).collect();
                    let mut gone = vec![];
                    self.shown.retain(|id| {
                        if live.contains(id) {
                            true
                        } else {
                            gone.push(id.clone());
                            false
                        }
                    });
                    v["gone"] = json!(gone);
                }
                if let Some(changes) = v["messages"].as_object() {
                    self.shown.extend(changes.keys().cloned());
                }
                v["forget"] = json!(forget);
            }
        }
        events
    }
}

pub(super) fn plan(id: &str, client: &str, temp: &str) -> OfficePlan {
    let ms = id == "teams";
    OfficePlan {
        key: if id == "bluesky" { "bsky_session".into() } else { format!("{id}_session") },
        enabled: format!("inbox_on_{id}"),
        version: VERSION as u32,
        available: !client.is_empty(),
        folder: ms.then(|| format!("{temp}/ghost-teams")),
        reactions: if ms {
            ["👍", "❤️", "😂", "😮", "😢", "😡", "🙏", "🔥", "🎉"].into_iter().map(Into::into).collect()
        } else {
            vec![]
        },
        hang_ms: 20_000,
        google: id == "googlechat",
        directory: ms,
        // Even before the first start these two clients have a sign-in form.
        // Use the same snapshot as a sign-out, without opening a connection.
        initial: social::provider(id).then(|| {
            let mut state = State { config: json!({"provider":id}), state: OUT, ..State::default() };
            state.snapshot(false, None);
            state.out[0].to_string()
        }),
    }
}

pub(super) fn letter(seq: u32, op: &str, args: &str) -> OfficeLetter {
    let mut body = read(args);
    if !body.is_object() {
        body = json!({});
    }
    body["id"] = json!(seq);
    body["op"] = json!(op);
    OfficeLetter { text: body.to_string(), ms: if op == "start" && body["provider"] != "bluesky" { 10000 } else { 120000 } }
}

pub(super) fn boot(q: OfficeBoot) -> String {
    let social = social::provider(q.id);
    let mut body = if social {
        json!({"provider":q.id,"session":q.session,"visible":q.visible.unwrap_or_default()})
    } else {
        json!({"provider":q.id,"clientId":q.client,"session":q.session,"version":VERSION})
    };
    if let Some(options) = q.options {
        if !social {
            body["clean"] = json!(false);
            body["folder"] = json!(q.folder);
        }
        if let (Some(base), Value::Object(overrides)) = (body.as_object_mut(), read(options)) {
            base.extend(overrides);
        }
    } else {
        if q.id == "googlechat" {
            body["clientSecret"] = json!(q.secret.unwrap_or_default());
        }
        if let Some(folder) = q.folder {
            body["folder"] = json!(folder);
        }
        body["visible"] = json!(q.visible.unwrap_or_default());
    }
    body.to_string()
}

pub(super) fn frame(v: Value) -> OfficeFrame {
    use OfficeAction::*;
    let key = v["reply"].as_i64();
    let (action, data) = if v["io"].is_object() {
        (Write, v.to_string())
    } else if key.is_some() {
        if let Some(why) = v["permission"].as_str() {
            (Permission, why.to_owned())
        } else if v["failed"] == true {
            (Failed, String::new())
        } else {
            (Complete, v["result"].to_string())
        }
    } else if v["session"].is_string() || v["state"].is_string() {
        (View, v.to_string())
    } else {
        (Lost, String::new())
    };
    OfficeFrame { action, key: key.unwrap_or_default(), data }
}

/// Leave the original token/form/body fields in the command for existing
/// installed v1 transports. A new transport writes these headers and bytes verbatim.
pub(super) fn http(task: &mut Value) {
    let mut headers = json!({"accept":"application/json"});
    if let Some(token) = task["token"].as_str() {
        headers["authorization"] = json!(format!("Bearer {token}"));
    }
    if let Some(proxy) = task["proxy"].as_str() {
        headers["atproto-proxy"] = json!(proxy);
    }
    if task["form"].is_string() {
        headers["content-type"] = json!("application/x-www-form-urlencoded; charset=utf-8");
        task["content"] = task["form"].clone();
    } else if !task["body"].is_null() {
        headers["content-type"] = json!("application/json; charset=utf-8");
        task["content"] = json!(task["body"].to_string());
    }
    task["headers"] = headers;
}
