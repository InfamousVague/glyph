//! The Google helper's view of people and messages as the desktop presents it alongside the phone's.
use super::business::gm_business;
use super::messages::gm_content;
use super::threads::{GmNumber, gm_number, gm_people_key, gm_placeholder, normalized};
use crate::json::{Json, Map};
use crate::linked::said;
use crate::linked::{flag, whole, word};
use crate::{calls, json, names, wire};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

fn objects<'a>(value: &'a Json, key: &str) -> &'a [Json] {
    value.get(key).and_then(Json::list).unwrap_or_default()
}

fn others(c: &Json) -> Vec<&Json> {
    let outgoing = word(c.get("outgoing"));
    let mut used = HashSet::new();
    objects(c, "people")
        .iter()
        .filter(|p| !flag(p.get("me")) && (outgoing.is_empty() || outgoing != word(p.get("id"))) && used.insert(normalized(&word(p.get("number")))))
        .collect()
}

fn key(c: &Json) -> String {
    gm_people_key(others(c).into_iter().map(|p| p.get_str("number").unwrap_or_default()).collect())
}

fn row(c: &Json) -> Json {
    let group = flag(c.get("group"));
    let id = word(c.get("id"));
    let binding = format!("desktop:{id}");
    let title = c.get_str("name").filter(|s| !s.is_empty());
    let mut people: Vec<_> = others(c)
        .into_iter()
        .map(|p| {
            let address = word(p.get("number"));
            let name = p.get_str("name").filter(|s| !s.is_empty());
            if group {
                json!({"address":address,"name":p.get_str("name"),"gmGroup":binding.as_str()})
            } else if gm_business(&address).key.is_some() {
                json!({"address":address,"name":Json::Null,"business":name.or(title)})
            } else {
                json!({"address":address,"name":name})
            }
        })
        .collect();
    if group && people.is_empty() {
        people.push(json!({"address":"","gmGroup":binding}));
    }
    json!({
        "id":gm_number(GmNumber::Desktop,&id,None),
        "date":whole(c.get("time")).unwrap_or_default(),
        "count":1i64,
        "people":people,
        "snippet":word(c.get("snippet")),
        "unread":flag(c.get("unread")),
        "archived":flag(c.get("archived")),
        "pinned":flag(c.get("pinned")),
        "muted":false,
        "name":title.filter(|_|group),
        "draft":Json::Null,
        "blocked":false,
        "group":Json::Null,
        "encrypted":false,
        "error":false,
        "heard":Json::Null,
        "gm":true,
        "rcs":flag(c.get("rcs"))
    })
}

fn newest(rows: &mut [Json]) {
    rows.sort_by_key(|it| Reverse(whole(it.get("date")).unwrap_or_default()))
}

wire! {
    pub struct GmRcs {
        pub web_paired: bool,
        pub web_connected: bool,
        pub set_up: bool,
        pub rcs_on: bool,
        pub phone: String,
    }

    pub struct GmDesktopSession {
        pub restarts: i32,
        pub paired: bool,
        pub connected: bool,
        pub inactive: bool,
        pub qr: Option<String>,
        pub emoji: Option<String>,
        pub problem: Option<String>,
    }
    pub struct GmDesktopLine {
        pub id: Option<i64>,
        pub error: Option<String>,
        pub answer: Option<String>,
        pub session: GmDesktopSession,
        pub clear: bool,
        pub conversation: Option<String>,
        pub data: Option<String>,
        pub message: Option<String>,
        pub changed: bool,
        pub refresh: bool,
        pub watch: bool,
    }
    pub struct GmTimeouts {
        pub stop: u32,
        pub ask: u32,
    }
    pub struct GmRetry {
        pub restarts: i32,
        pub delay: i32,
    }
    pub struct GmSidecar {
        pub fetched: bool,
        pub spawn: bool,
    }
    pub struct GmDesktopSource {
        pub key: String,
        pub id: Option<String>,
        pub group: bool,
    }
    pub struct GmPairing { pub op:String,pub clear_emoji:bool }
    pub struct GmRegistered { pub conversation:String,pub thread:i64 }
    pub struct GmMediaHandle {
        pub cache:i64,
        pub id:i64,
        pub media:String,
        pub key:String,
    }
    pub struct GmDesktopRows {
        pub rows:String,
        pub handles:Vec<GmMediaHandle>,
    }
    pub struct GmDesktopStatus {
        pub refresh:Option<i32>,
        pub forget:bool,
        pub paired:bool,
        pub connected:bool,
        pub phone:String,
    }
    pub struct GmRouteFacts {
        pub paired:bool,
        pub inactive:bool,
        pub owns:bool,
        pub part:bool,
        pub direct:bool,
        pub group:bool,
        pub cached:Option<String>,
        pub files:bool,
        pub selected:Option<String>,
        pub offset:i64,
        pub local:bool,
    }
}

names! {
    pub enum GmRoute {
        Phone, PhoneGroup, DesktopGroup, Unverified, GroupFiles, DirectFiles, Direct, ListAll, Page, PageEnd, Row,
        Messages, Empty, People, Read, Part, Ignore, PhonePictures
    }
}

fn messages(conversation: &str, items: &str, source: bool) -> Option<GmDesktopRows> {
    let c = Json::read(conversation)?;
    let mut handles = Vec::new();
    let people: HashMap<_, _> = objects(&c, "people").iter().map(|p| (word(p.get("id")), word(p.get("number")))).collect();
    let reply = Json::read(items)?;
    // The helper sends a reply object. Keep reading raw row lists from
    // existing callers too. No re-serialization of the message history.
    let empty = Json::List(vec![]);
    let items = if !source && reply.map().is_some() { reply.get("items").filter(|v| !v.is_null()).unwrap_or(&empty) } else { &reply };
    let mut rows = Vec::new();
    for (i, m) in items.list()?.iter().enumerate() {
        let outgoing = flag(m.get("me"));
        let media = objects(m, "media");
        let Some(show) = gm_content(&word(m.get("status")), &word(m.get("text")), !media.is_empty(), outgoing, None, None) else { continue };
        let parts: Vec<_> = media
            .iter()
            .map(|part| {
                let media = word(part.get("id"));
                let id = gm_number(GmNumber::Picture, &media, None);
                if !source {
                    handles.push(GmMediaHandle { id, cache: gm_number(GmNumber::Cache, &media, None), media, key: word(part.get("key")) })
                }
                json!({"id":id,"type":word(part.get("mime")),"name":part.get_str("name")})
            })
            .collect();
        let reactions: Vec<_> = objects(m, "reactions").iter().filter_map(|r| r.get_str("emoji").filter(|s| !s.is_empty())).collect();
        rows.push(json!({
            "source":i as i64,
            "id":gm_number(GmNumber::Message,&word(m.get("id")),None),
            "kind":"gm",
            "address":people.get(&word(m.get("from"))).map(String::as_str).unwrap_or_default(),
            "body":show.text,
            "reactions":reactions,
            "date":whole(m.get("time")).unwrap_or_default(),
            "outgoing":outgoing,
            "state":show.state,
            "read":true,
            "via":"gm",
            "parts":parts
        }));
    }
    newest(&mut rows);
    if !source {
        for row in &mut rows {
            if let Json::Map(map) = row {
                map.remove("source");
            }
        }
    }
    Some(GmDesktopRows { rows: Json::List(rows).to_string(), handles })
}

fn desktop_line(line: &str, mut session: GmDesktopSession) -> Option<GmDesktopLine> {
    let action = super::incoming(line, false)?;
    if flag(action.get("reset")) {
        session.restarts = 0
    }
    let update = |key: &str, previous: Option<String>| match action.get(key) {
        None => previous,
        Some(value) => value.text().map(|text| text.into_owned()),
    };
    session.qr = update("qr", session.qr);
    session.emoji = update("emoji", session.emoji);
    session.problem = update("problem", session.problem);
    session.paired = action.get("paired").and_then(Json::bool).unwrap_or(session.paired);
    session.connected = action.get("connected").and_then(Json::bool).unwrap_or(session.connected);
    session.inactive = action.get("inactive").and_then(Json::bool).unwrap_or(session.inactive);
    let data = action.get("data");
    Some(GmDesktopLine {
        id: whole(action.get("id")),
        error: action.get_text("error"),
        answer: action.get("ok").map(Json::to_string),
        session,
        clear: flag(action.get("clear")),
        conversation: data.filter(|_| action.get_str("ev") == Some("conversation")).and_then(|v| v.get("id")).map(said),
        message: data.filter(|_| action.get_str("ev") == Some("message")).and_then(|v| v.get("conv")).map(said),
        data: data.map(Json::to_string),
        changed: flag(action.get("changed")),
        refresh: flag(action.get("refresh")),
        watch: flag(action.get("watch")),
    })
}

calls! {
    now {
        /// Only signing in with Google replaces the emoji challenge.
        pub fn gm_pairing(google:bool)->GmPairing {
            GmPairing{op:if google {"pair_google"} else {"pair"}.into(),clear_emoji:google}
        }
        /// Absent means the original phone list is to be returned intact,
        /// including row identity and its order. Keep every thread binding
        /// even when an archive filter hides a particular conversation.
        pub fn gm_desktop_bindings(paired:bool,present:bool,missing:Vec<String>)->Option<Vec<GmRegistered>>{
            if !paired || !present{return None}
            Some(missing.into_iter().map(|conversation|GmRegistered{
                thread:gm_number(GmNumber::Desktop,&conversation,None),conversation,
            }).collect())
        }
        pub fn gm_timeouts() -> GmTimeouts {GmTimeouts {stop:3,ask:70}}
        /// A missing binary is retried only for an existing restart chain.
        pub fn gm_retry(restarts:i32,missing:bool,current:bool) -> Option<GmRetry> {
            if missing && (restarts==0 || !current) {return None}
            Some(GmRetry {restarts:restarts.saturating_add(1),delay:super::restart_ms(restarts)})
        }
        /// Download only for an existing session or an explicit pairing. A
        /// previously downloaded helper must be checked on every restart.
        pub fn gm_sidecar(binary: bool, fetched: bool, saved: bool, requested: bool) -> GmSidecar {
            let fetched=fetched || (!binary && (saved || requested));
            GmSidecar{fetched,spawn:binary || fetched}
        }
        pub fn gm_desktop_line(line:&str, session:GmDesktopSession) -> Option<GmDesktopLine> {
            desktop_line(line,session)
        }
        /// Conversation ids are keys. A later duplicate replaces the value at
        /// the original position. An invalid row fails the whole refresh.
        pub fn gm_desktop_chats(reply:&str) -> Option<String> {
            let answer=Json::read(reply)?;
            let mut chats=Map::default();
            if let Some(items)=answer.get("items").filter(|v|!v.is_null()) {
                for chat in items.list()? {
                    chat.map()?;
                    let id=said(chat.get("id").unwrap_or(&Json::Null));
                    chats.set(&id,chat.clone());
                }
            }
            Some(Json::Map(chats).to_string())
        }
        pub fn gm_desktop_send_group(thread:i64,selected:&str,current:Option<&str>,chats:Vec<GmDesktopSource>,paired:bool,connected:bool,inactive:bool) -> Option<String> {
            let sources=chats.into_iter().map(|chat|super::threads::GmSource {
                group:chat.group && chat.id.as_ref()==Some(&chat.key),conversation:chat.key,
            }).collect();
            super::threads::gm_desktop_group(thread,selected,current,sources,paired,connected,inactive)
        }
        /// The key for comparing a conversation to a phone thread. Own addresses are left out.
        pub fn gm_conversation_key(conversation: &str) -> Option<String> {
            Some(key(&Json::read(conversation)?))
        }
        /// The conversation as one of the phone's text chats.
        pub fn gm_row(conversation: &str) -> Option<String> {
            let c = Json::read(conversation)?;
            c.get("id")?;
            Some(row(&c).to_string())
        }
        /// Direct chats may be found by address, only where there is a single match.
        pub fn gm_direct(addresses: Vec<&str>, conversations: &str) -> Option<String> {
            let [one] = addresses.as_slice() else { return None };
            if gm_placeholder(one) {
                return None;
            }
            let wanted = normalized(one);
            let chats = Json::read(conversations)?;
            let mut matches = chats.list()?.iter().filter(|c| !flag(c.get("group")) && key(c) == wanted);
            let id = matches.next()?.get_text("id")?;
            (matches.next().is_none() && !id.is_empty()).then_some(id)
        }
        /// Fold only direct chats. Two groups may have exactly the same people.
        pub fn gm_fold(phone: &str, conversations: &str, archived: bool) -> Option<String> {
            let Json::List(mut rows) = Json::read(phone)? else { return None };
            let chats = Json::read(conversations)?;
            let mine: Vec<_> = chats.list()?.iter().filter(|c| c.get("id").is_some() && (!archived || flag(c.get("archived")))).collect();
            let keys: HashSet<_> = mine.iter().filter(|c| !flag(c.get("group"))).map(|c| key(c)).collect();
            rows.retain(|one| {
                let [person] = objects(one, "people") else { return true };
                let address = word(person.get("address"));
                one.get("group").is_some_and(|s| !s.is_null())
                    || person.get("gmGroup").is_some_and(|s| !s.is_null())
                    || gm_placeholder(&address)
                    || !keys.contains(&normalized(&address))
            });
            rows.extend(mine.into_iter().map(row));
            newest(&mut rows);
            Some(Json::List(rows).to_string())
        }
        /// The rows, newest first, each with its original index under source. The host uses it for media keys and message handles.
        pub fn gm_messages(conversation: &str, items: &str) -> Option<String> {
            Some(messages(conversation,items,true)?.rows)
        }
        /// The desktop keeps only media handles. Exclude helper bookkeeping from the visible rows.
        pub fn gm_desktop_rows(conversation:&str, items:&str) -> Option<GmDesktopRows> {
            messages(conversation,items,false)
        }
        pub fn gm_desktop_owns(thread:i64,known:bool) -> bool {
            known || thread <= super::threads::DESKTOP
        }
        /// A revoked pairing also invalidates outstanding reads and handles.
        pub fn gm_desktop_status(answer:&str,previous:bool) -> Option<GmDesktopStatus> {
            let status=Json::read(answer)?;
            let paired=flag(status.get("paired"));
            let connected=flag(status.get("connected"));
            let refresh=super::gm_read_plan(false,0,0,0,paired,connected).refresh;
            Some(GmDesktopStatus {paired,connected,phone:word(status.get("phone")),refresh,forget:previous&&!paired})
        }
        pub fn gm_read_to(answer:&str) -> Option<String> {
            let reply=Json::read(answer)?;
            let newest = objects(&reply,"items").first()?;
            Some(word(newest.get("id")))
        }
        /// A direct send cannot fall through to SMS for a group or unresolved notification reply.
        pub fn gm_route(method:&str, request:GmRouteFacts) -> GmRoute {
            use GmRoute::*;
            if method=="sendGmGroup" {
                if request.files {return GroupFiles}
                return if request.selected.as_deref().is_some_and(|s|s.starts_with("desktop:")) {DesktopGroup} else {PhoneGroup}
            }
            if method=="send" && (request.group || request.cached.as_deref().and_then(Json::read).is_some_and(|row|
                objects(&row,"people").iter().any(|p|p.get("gmGroup").is_some_and(|v|!v.is_null())))) {
                return Unverified
            }
            let phone=if method=="send" && request.files {PhonePictures} else {Phone};
            if !request.paired || request.inactive {return phone}
            match method {
                "conversations"=>ListAll,
                "conversationsPage" if request.offset>0=>PageEnd,
                "conversationsPage"=>Page,
                "conversation" if request.owns=>Row,
                "messages" if request.owns && request.local=>Empty,
                "messages" if request.owns=>Messages,
                "people" if request.owns=>People,
                "markRead" if request.owns=>Read,
                "part" if request.part=>Part,
                "send" if request.direct && request.files=>DirectFiles,
                "send" if request.direct=>Direct,
                "threadFlag"|"threadName"|"archive"|"draft"|"setDraft"|"deleteThread" if request.owns=>Ignore,
                _=>phone,
            }
        }
        /// The RCS state returned to a linked desktop. Only a paired web session carries the phone's RCS here.
        pub fn gm_rcs_state(web:&str, setup:bool, chosen:bool) -> String {
            let status=Json::read(web).unwrap_or_default();
            gm_rcs_record(GmRcs {
                web_paired:flag(status.get("paired")),web_connected:flag(status.get("connected")),
                set_up:setup,rcs_on:chosen,phone:status.get_str("phone").unwrap_or_default().to_owned(),
            })
        }
        pub fn gm_rcs_record(status:GmRcs) -> String {
            json!({"webPaired":status.web_paired,"webConnected":status.web_connected,
                "setUp":status.set_up,"rcsOn":status.rcs_on,"phone":status.phone}).to_string()
        }
        pub fn gm_rcs_reply(reply:&str) -> GmRcs {
            let status=Json::read(reply).unwrap_or_default();
            GmRcs {
                web_paired:flag(status.get("webPaired")),web_connected:flag(status.get("webConnected")),
                set_up:flag(status.get("setUp")),rcs_on:flag(status.get("rcsOn")),
                phone:status.get_str("phone").unwrap_or_default().to_owned(),
            }
        }
    }
}

#[cfg(test)]
mod desktop_tests {
    use super::*;

    #[test]
    fn desktop_pairing_refresh_and_fold_follow_the_same_session() {
        let lines = include_str!("../../../vectors/gm_refresh_v2.txt");
        assert_eq!(gm_desktop_bindings(true, true, vec![]), Some(vec![]));
        assert_eq!(lines.lines().count(), 16);
        for (mask, line) in lines.lines().enumerate() {
            let expected = Json::read(line).unwrap();
            let row = expected.list().unwrap();
            let paired = mask & 1 != 0;
            let request = gm_pairing(mask & 2 != 0);
            let mut steps = vec!["problem"];
            if request.clear_emoji {
                steps.push("emoji")
            }
            steps.extend(["notify", "ready", request.op.as_str()]);
            assert_eq!(row[0], Json::from(steps));
            let plan = super::super::gm_read_plan(false, 50, 0, 0, paired, false);
            assert_eq!(row[1].int(), plan.refresh.map(i64::from));
            let ids: Vec<String> =
                ["c1", "c2"].into_iter().enumerate().filter(|(i, _)| mask & (4usize << i) != 0).map(|(_, s)| s.to_owned()).collect();
            let bindings = gm_desktop_bindings(paired, !ids.is_empty(), ids);
            assert_eq!(row[2].bool(), Some(bindings.is_none()));
            assert_eq!(row[3], Json::from(bindings.unwrap_or_default().into_iter().map(|v| v.conversation).collect::<Vec<_>>()));
        }
    }
    #[test]
    fn desktop_helper_events_update_only_the_fields_they_name() {
        let session = GmDesktopSession {
            restarts: 4,
            paired: false,
            connected: false,
            inactive: false,
            qr: Some("q".into()),
            emoji: Some("e".into()),
            problem: Some("p".into()),
        };
        let ready = gm_desktop_line(r#"{"ev":"ready"}"#, session).unwrap();
        assert!(ready.refresh && ready.session.restarts == 0 && ready.session.qr.as_deref() == Some("q"));
        let paired = gm_desktop_line(r#"{"ev":"paired"}"#, ready.session).unwrap();
        assert!(
            paired.watch
                && paired.session.paired
                && paired.session.qr.is_none()
                && paired.session.problem.is_none()
                && paired.session.emoji.is_none()
        );
        let inactive = gm_desktop_line(r#"{"ev":"inactive"}"#, paired.session).unwrap();
        assert!(inactive.changed && inactive.session.inactive);
        let connected = gm_desktop_line(r#"{"ev":"connected"}"#, inactive.session).unwrap();
        assert!(connected.session.connected && connected.session.inactive && connected.refresh);
        let removed = gm_desktop_line(r#"{"ev":"unpaired","why":"offline"}"#, connected.session).unwrap();
        assert!(removed.clear && removed.changed && !removed.session.paired && !removed.session.connected && removed.session.inactive);
        assert_eq!(removed.session.problem.as_deref(), Some("offline"));
        let reply = gm_desktop_line(r#"{"id":4,"ok":{"items":[]}}"#, removed.session).unwrap();
        assert_eq!(reply.answer.as_deref(), Some(r#"{"items":[]}"#));
        let message = gm_desktop_line(r#"{"ev":"message","data":{"conv":"c"}}"#, reply.session).unwrap();
        assert_eq!(message.message.as_deref(), Some("c"));
        assert!(message.changed && message.conversation.is_none());
    }

    #[test]
    fn refresh_and_disconnect() {
        for (mask, answer) in include_str!("../../../vectors/gm_status_v1.txt").lines().enumerate() {
            let phone = if mask & 4 != 0 { "+15550100" } else { "" };
            let input = json!({"paired":mask&1!=0,"connected":mask&2!=0,"phone":phone}).to_string();
            let state = gm_desktop_status(&input, true).unwrap();
            let count = state.refresh.map_or_else(|| "null".to_owned(), |n| n.to_string());
            assert_eq!(answer, format!("{}|{}|{}|{count}", state.paired, state.connected, state.phone));
            assert_eq!(state.forget, !state.paired);
            assert!(!gm_desktop_status(&input, false).unwrap().forget);
        }
        let items = r#"[{"id":"a","time":10,"text":"a"}]"#;
        let expected = gm_desktop_rows("{}", items).unwrap();
        let reply = format!(r#"{{"items":{items}}}"#);
        assert_eq!(gm_desktop_rows("{}", &reply).unwrap().rows, expected.rows);
        assert_eq!(gm_desktop_rows("{}", r#"{"items":null}"#).unwrap().rows, "[]");
    }

    #[test]
    fn sidecar_stop_and_retry() {
        assert_eq!(gm_timeouts(), GmTimeouts { stop: 3, ask: 70 });
        assert!(gm_retry(0, true, true).is_none());
        assert!(gm_retry(3, true, false).is_none());
        assert_eq!(gm_retry(1, true, true).unwrap(), GmRetry { restarts: 2, delay: 2000 });
        assert_eq!(gm_retry(0, false, true).unwrap().delay, 1000);
        assert_eq!(gm_retry(7, false, true).unwrap().delay, 60_000);
    }

    #[test]
    fn startup_and_conversation_replacement() {
        assert_eq!(gm_sidecar(true, false, false, false), GmSidecar { fetched: false, spawn: true });
        assert_eq!(gm_sidecar(false, false, false, false), GmSidecar { fetched: false, spawn: false });
        assert!(gm_sidecar(false, false, true, false).fetched);
        assert!(gm_sidecar(false, false, false, true).fetched);
        assert!(gm_sidecar(true, true, false, false).fetched);
        let chats = gm_desktop_chats(r#"{"items":[{"id":"1","time":2},{"id":"2","time":3},{"id":"1","time":5},{}]}"#).unwrap();
        assert_eq!(chats, r#"{"1":{"id":"1","time":5},"2":{"id":"2","time":3},"null":{}}"#);
        assert!(gm_desktop_chats(r#"{"items":[false]}"#).is_none());
        let source = GmDesktopSource { key: "group".into(), id: Some("wrong".into()), group: true };
        let thread = gm_number(GmNumber::Desktop, "group", None);
        assert!(gm_desktop_send_group(thread, "desktop:group", Some("group"), vec![source], true, true, false).is_none());
    }
}
