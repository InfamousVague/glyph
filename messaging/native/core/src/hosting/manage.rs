//! Remote relay management. The relay host owns the files and signing key.
use crate::crypto::{name_of, sha256, verify};
use crate::files::{hex, is_hex, unhex};
use crate::json::Json;
use crate::relays::address::{escaped, read_query};
use crate::text::{base64, is_gap, units};
use crate::{calls, json, names, wire};

const LETTERS: &str = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const CODE_LENGTH: usize = 12;
const ROUTE: &str = "relay-manage";
const REQUEST: &str = "manage";
pub(super) const WINDOW: u64 = 300_000;
pub(super) const NONCES: usize = 4096;
pub(super) const PAIR_LIFETIME: i64 = 1_800_000;
pub(super) const TRIES: i64 = 5;
pub(super) const DEVICES: usize = 8;
pub(super) const OPS: [&str; 7] = ["pair", "get-limits", "set-limits", "stats", "pause", "resume", "set-grants"];

names! {
    pub enum HostLeaseEvent { Acquire, Release, Failed, Idle }
    pub enum HostManageOp { Reject, Pair, Limits, WriteLimits, Stats, Pause, Resume, Grants }
}
wire! {
    pub struct HostManageTimes {pub wait:i64,pub connect:i64,pub idle:i64}
    pub struct HostManageRules {
        pub times:HostManageTimes,pub direction:String,pub request:String,pub draws:u32,pub symbols:u32,
    }
    pub struct HostLease {pub active:i64,pub dispose:bool,pub idle:Option<i64>}
    pub struct HostPairRoute {pub via:Option<String>,pub pair:Option<HostingPair>}
    pub struct HostForwarded {pub handle:String,pub request:String}
    pub struct HostManagerEdit {pub kept:String,pub removed:i64}
    pub struct HostManagePlan {
        pub op:HostManageOp,
        pub seen:String,
        pub manager:Option<HostingDevice>,
        pub payload:Option<String>,
        pub error:Option<String>,
    }
    pub struct HostingPair {
        pub relay: String,
        pub code: String,
    }
    pub struct HostingAttempt {
        pub accepted: bool,
        pub keep: Option<String>,
    }
    pub struct HostingCommand {
        pub relay:String,
        pub op:String,
        pub body:String,
        pub by:String,
        pub key:String,
        pub at:i64,
        pub nonce:String,
    }
    pub struct HostingReply {
        pub relay:String,
        pub op:String,
        pub body:String,
        pub ok:bool,
        pub error:Option<String>,
        pub key:String,
        pub at:i64,
        pub nonce:String,
    }
    pub struct HostingMessage {
        pub unsigned:String,
        pub words:Vec<u8>,
    }
    pub struct HostResponse {
        pub ok:bool,
        pub body:String,
        pub error:Option<String>,
    }
    pub struct HostingDevice {
        pub id:String,
        pub key:String,
        pub name:String,
        pub since:i64,
    }
}

fn normal(typed: &str) -> String {
    typed
        .to_uppercase()
        .chars()
        .filter(|c| *c != '-' && !is_gap(*c))
        .map(|c| match c {
            'O' => '0',
            'I' | 'L' => '1',
            _ => c,
        })
        .collect()
}

fn query(link: &str) -> Option<std::collections::HashMap<String, String>> {
    let (where_, parameters) = units::trim(link).split_once('?')?;
    if !where_.trim_end_matches('/').eq_ignore_ascii_case("ghostmsg://relay-pair") {
        return None;
    }
    read_query(parameters.split('#').next()?)
}

fn pairing(link: &str) -> Option<HostingPair> {
    let (relay, code) = if let Some(mut q) = query(link) {
        (q.remove("r")?.to_lowercase(), normal(&q.remove("c")?))
    } else {
        let (id, code) = units::trim(link).split_once(is_gap)?;
        (id.to_lowercase(), normal(code))
    };
    if !is_hex(&relay, 32) || code.len() != CODE_LENGTH || !code.chars().all(|c| LETTERS.contains(c)) {
        return None;
    }
    Some(HostingPair { relay, code })
}

fn digest(salt: &str, code: &str) -> String {
    hex(&sha256(format!("{salt}|{}", normal(code)).as_bytes()))
}

fn attempt(record: &str, code: Option<&str>, now: i64) -> Option<HostingAttempt> {
    let item = Json::read(record)?;
    if !item.get("v")?.is_one() {
        return None;
    }
    let salt = item.get_str("salt")?;
    let hash = item.get_str("hash")?;
    let used = item.get("tries")?.whole()?;
    let until = item.get("until")?.whole()?;
    if now > until || used >= TRIES {
        return Some(HostingAttempt { accepted: false, keep: None });
    }
    let Some(code) = code else { return Some(HostingAttempt { accepted: false, keep: Some(record.to_owned()) }) };
    let accepted = digest(salt, code) == hash;
    let keep = if accepted || used >= TRIES - 1 {
        None
    } else {
        let mut m = item.into_map();
        m.set("tries", used + 1);
        Some(Json::from(m).to_string())
    };
    Some(HostingAttempt { accepted, keep })
}

fn device(j: &Json) -> Option<HostingDevice> {
    let id = j.get_text("id")?;
    let key = j.get_text("key")?;
    if name_of(&unhex(&key)?)? != id {
        return None;
    }
    Some(HostingDevice { id, key, name: j.get_text("name").unwrap_or_default(), since: j.get("at").and_then(Json::whole).unwrap_or(0) })
}

fn devices(raw: &str) -> Option<Vec<HostingDevice>> {
    let item = Json::read(raw)?;
    if !item.get("v")?.is_one() {
        return None;
    }
    Some(item.get("managers")?.list()?.iter().take(DEVICES).filter_map(device).collect())
}

fn book(entries: Vec<HostingDevice>) -> String {
    let all = entries.into_iter().map(|d| json!({"id":d.id,"key":d.key,"name":d.name,"at":d.since})).collect::<Vec<_>>();
    json!({"v":1,"managers":all}).to_string()
}

fn message(j: Json) -> HostingMessage {
    HostingMessage { unsigned: j.to_string(), words: j.sorted().to_string().into_bytes() }
}

fn object(s: &str) -> Option<Json> {
    Json::read(s).filter(|j| j.map().is_some())
}

fn check(raw: &str, relay: &str, nonce: Option<&str>, now: i64) -> Result<Json, &'static str> {
    let j = Json::read(raw).unwrap_or(Json::Null);
    let tag = j.get_str("t").unwrap_or_default();
    let version = j.get("v").is_some_and(Json::is_one);
    let key = j.get_str("key").and_then(unhex);
    let signer = key.as_deref().and_then(name_of);
    if let Some(nonce) = nonce {
        if tag != "manage-said" || !version {
            return Err("not an answer");
        }
        if j.get_str("relay") != Some(relay) || j.get_str("n") != Some(nonce) {
            return Err("not this answer");
        }
        if signer.as_deref() != Some(relay) {
            return Err("not the relay's key");
        }
    } else {
        if tag != REQUEST || !version {
            return Err("not a request");
        }
        if j.get_str("relay") != Some(relay) {
            return Err("for another relay");
        }
        if !j.get_str("op").is_some_and(|op| OPS.contains(&op)) {
            return Err("unknown op");
        }
        if j.get("body").and_then(Json::map).is_none() {
            return Err("no body");
        }
        let by = j.get_str("by").ok_or("not a request")?;
        let at = j.get("at").and_then(Json::real).ok_or("not a request")?;
        if j.get_str("key").is_none() || j.get_str("n").is_none_or(|n| n.is_empty() || n.encode_utf16().count() > 64) {
            return Err("not a request");
        }
        if signer.as_deref() != Some(by) {
            return Err("key is not by");
        }
        if (now as f64 - at).abs() > WINDOW as f64 {
            return Err("stale");
        }
    }
    let sig = base64::decode(j.get_str("sig").ok_or("unsigned")?).ok_or("bad signature")?;
    let mut data = j.into_map();
    data.remove("sig");
    let unsigned = Json::from(data);
    if verify(&key.ok_or("unsigned")?, unsigned.sorted().to_string().as_bytes(), &sig) { Ok(unsigned) } else { Err("bad signature") }
}

const TIMES: HostManageTimes = HostManageTimes { wait: 20_000, connect: 10_000, idle: 120_000 };

fn release(event: HostLeaseEvent, active: i64, present: bool) -> HostLease {
    use HostLeaseEvent::*;
    let active = match event {
        Acquire => active.saturating_add(1),
        Release | Failed => active.saturating_sub(1).max(0),
        Idle => active,
    };
    let dispose = active == 0 && (event == Failed || (event == Idle && present));
    let idle = (active == 0 && present && event == Release).then_some(TIMES.idle);
    HostLease { active, dispose, idle }
}

// Consume the nonce before any asynchronous read of the managers book. Payload
// errors are reported only after the host checked that the manager is paired.
fn dispatch(raw: &str, relay: &str, seen: &str, now: i64) -> Result<HostManagePlan, &'static str> {
    use HostManageOp::*;
    let request = check(raw, relay, None, now)?;
    let nonce = request.get_str("n").ok_or("not a request")?;
    let seen = super::runtime::hosting_seen(seen, nonce, now).ok_or("replayed")?;
    let body = request.get("body").ok_or("no body")?;
    let mut device = HostingDevice {
        id: request.get_text("by").ok_or("not a request")?,
        key: request.get_text("key").ok_or("not a request")?,
        since: now,
        name: String::new(),
    };
    let (op, payload) = match request.get_str("op") {
        Some("pair") => {
            device.name = super::runtime::hosting_device_name(body.get_str("name").unwrap_or_default());
            (Pair, body.get_text("code"))
        }
        Some("get-limits") => (Limits, None),
        Some("set-limits") => (WriteLimits, body.get("limits").filter(|l| l.map().is_some()).map(ToString::to_string)),
        Some("stats") => (Stats, None),
        Some("pause") => (Pause, None),
        Some("resume") => (Resume, None),
        Some("set-grants") => (Grants, hosting_grants(&body.to_string())),
        _ => return Err("unknown op"),
    };
    let error = match op {
        WriteLimits if payload.is_none() => Some("no limits".into()),
        Grants if payload.is_none() => Some("no grants".into()),
        _ => None,
    };
    Ok(HostManagePlan { op, seen, manager: Some(device), payload, error })
}

calls! {
    now {
        pub fn hosting_manage_rules()->HostManageRules {
            HostManageRules{times:TIMES,direction:ROUTE.into(),request:REQUEST.into(),draws:CODE_LENGTH as u32,symbols:LETTERS.len() as u32}
        }
        pub fn hosting_forwarded(raw:&str)->Option<HostForwarded>{
            let j=object(raw)?;
            if j.get_str("t")!=Some(REQUEST){return None}
            let body=j.get("m").filter(|m|m.map().is_some())?;
            Some(HostForwarded{handle:j.get("h").unwrap_or(&Json::Null).to_string(),request:body.to_string()})
        }
        pub fn hosting_returned(handle:&str,answer:&str)->String{
            json!({"t":"manage-said","h":Json::read(handle),"m":object(answer)}).to_string()
        }
        pub fn hosting_lease(event:HostLeaseEvent,active:i64,present:bool)->HostLease {release(event,active,present)}
        pub fn hosting_pair_route(link:&str,default_via:&str)->HostPairRoute {
            let pair=pairing(link);
            let via=hosting_via(link).or_else(||pair.as_ref().map(|_|default_via.to_owned()));
            HostPairRoute{pair,via}
        }
        pub fn hosting_new_code(draws:Vec<u8>)->Option<String>{
            if draws.len()!=CODE_LENGTH{return None}
            let mut code=String::with_capacity(14);
            for (i,index) in draws.into_iter().enumerate(){
                if matches!(i,4|8){code.push('-')}
                code.push(char::from(*LETTERS.as_bytes().get(usize::from(index))?));
            }
            Some(code)
        }
        pub fn hosting_dispatch(raw:&str,relay:&str,seen:&str,now:i64)->HostManagePlan{
            dispatch(raw,relay,seen,now).unwrap_or_else(|error|HostManagePlan{
                op:HostManageOp::Reject,seen:seen.into(),manager:None,payload:None,error:Some(error.into())
            })
        }
        pub fn hosting_has_manager(raw:&str,id:&str,key:&str)->bool{
            devices(raw).is_some_and(|all|all.iter().any(|d|d.id==id && d.key==key))
        }
        pub fn hosting_remove_manager(raw:&str,prefix:&str)->HostManagerEdit{
            let mut all=devices(raw).unwrap_or_default();
            let before=all.len();
            if prefix.len()>=6 {
                let prefix=prefix.to_lowercase();
                all.retain(|d|!d.id.starts_with(&prefix));
            }
            HostManagerEdit{removed:(before-all.len()) as i64,kept:book(all)}
        }
        pub fn hosting_dashboard_body(stats:&str,paused:bool,drives:&str)->String{
            json!({"stats":Json::read(stats),"paused":paused,"on":!paused,"state":if paused{"off"}else{"up"},
              "via":"stays","drives":Json::read(drives)}).to_string()
        }
        pub fn hosting_code(typed:&str)->String {normal(typed)}
        pub fn hosting_pair(link:&str)->Option<HostingPair>{pairing(link)}
        pub fn hosting_via(link:&str)->Option<String>{
            query(link)?.remove("v").filter(|v|v.strip_prefix("ws://").or_else(||v.strip_prefix("wss://")).is_some_and(|s|!s.is_empty()&&!s.contains(is_gap)))
        }
        pub fn hosting_link(relay:&str,code:&str,via:&str)->String {
            let mut link=format!("ghostmsg://relay-pair?r={relay}&c={}",normal(code));
            if !via.is_empty() {link.push_str("&v=");link.push_str(&escaped(via));}
            link
        }
        pub fn hosting_pair_record(salt:&str,code:&str,now:i64)->String {
            json!({"v":1,"salt":salt,"hash":digest(salt,code),"until":now.saturating_add(PAIR_LIFETIME),"tries":0}).to_string()
        }
        pub fn hosting_attempt(record:&str,code:Option<&str>,now:i64)->Option<HostingAttempt>{ attempt(record,code,now) }
        pub fn hosting_devices(record:&str)->Vec<HostingDevice>{devices(record).unwrap_or_default()}
        pub fn hosting_add_manager(record:&str,dev:HostingDevice)->Option<String>{
            let mut entries=devices(record).unwrap_or_default();
            if name_of(&unhex(&dev.key)?)?!=dev.id {return None}
            entries.retain(|d|d.id!=dev.id);
            if entries.len()>=DEVICES {return None}
            entries.push(dev);
            Some(book(entries))
        }
        /// The signer's public details go in the packet. Only the bytes to sign leave the device core.
        pub fn hosting_request(input:HostingCommand)->Option<HostingMessage> {
            let body=object(&input.body)?;
            Some(message(json!({"t":REQUEST,"v":1,"relay":input.relay,"op":input.op,"body":body,
                "by":input.by,"key":input.key,"at":input.at,"n":input.nonce})))
        }
        pub fn hosting_answer(input:HostingReply)->Option<HostingMessage> {
            let body=object(&input.body)?;
            let mut j=json!({"t":"manage-said","v":1,"relay":input.relay,"op":input.op,"n":input.nonce,"ok":input.ok,"body":body}).into_map();
            if let Some(why)=input.error{j.set("err",why);}
            j.set("at",input.at);
            j.set("key",input.key);
            Some(message(Json::from(j)))
        }
        pub fn hosting_check(text:&str, relay:&str, nonce:Option<&str>, now:i64)->Option<String>{
            check(text,relay,nonce,now).err().map(String::from)
        }
        pub fn hosting_canonical(text:&str)->Option<Vec<u8>>{Some(Json::read(text)?.sorted().to_string().into_bytes())}
        pub fn hosting_other_hub(via:&str,own:Option<&str>)->Option<String>{
            if via.is_empty(){return None}
            let key=|s:&str|crate::relays::address::canonical(s).unwrap_or_else(||s.to_owned());
            let target=key(via);
            if own.map(key).as_ref()==Some(&target){None}else{Some(target)}
        }
        pub fn hosting_envelope(relay:&str,request:&str)->Option<String>{
            let request=object(request)?;
            Some(json!({"dir":ROUTE,"relay":relay,"m":request}).to_string())
        }
        /// Ignore other requests. A matching but unverifiable response ends the wait as unreachable.
        pub fn hosting_answered(text:&str,relay:&str,nonce:&str,op:&str,unreached:&str)->Option<HostResponse>{
            let m=object(text)?;
            if m.get_str("dir")!=Some(ROUTE)||m.get_str("relay")!=Some(relay){return None}
            let missing=||HostResponse{ok:false,body:"{}".into(),error:Some(unreached.into())};
            let Some(answer)=m.get("a").filter(|a|!a.is_null()) else{
                return (m.get("ok").and_then(Json::bool)==Some(false)).then(missing)
            };
            if answer.get_str("n")!=Some(nonce){return None}
            if check(&answer.to_string(),relay,Some(nonce),0).is_err(){return Some(missing())}
            let ok=answer.get("ok").and_then(Json::bool)==Some(true);
            let error=answer.get_text("err");
            if !ok && op=="set-limits" {
                return Some(HostResponse{ok:true,body:json!({"problem":error.as_deref().unwrap_or(unreached)}).to_string(),error:None})
            }
            let body=answer.get("body").filter(|b|b.map().is_some()).map(ToString::to_string).unwrap_or_else(||"{}".to_owned());
            Some(HostResponse{ok,body,error})
        }
        pub fn hosting_grants(text:&str)->Option<String>{
            let j=object(text)?;
            let grants=j.get("grants")?.list()?;
            if grants.len()>32{return None}
            let valid=grants.iter().filter(|g|g.map().is_some()).cloned().collect::<Vec<_>>();
            let keeper=j.get("keeper").filter(|k|k.get_str("t")==Some("relay-keeper") && k.to_string().encode_utf16().count()<=1024);
            Some(json!({"grants":valid}).and("keeper",keeper.cloned()).to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn management_leases_routes_and_codes_match_the_device() {
        let data = Json::read(include_str!("../../vectors/host_management_v1.json")).unwrap();
        assert_eq!(&json!([TIMES.wait, TIMES.connect, TIMES.idle]), data.get("durations").unwrap());
        let rules = hosting_manage_rules();
        assert_eq!(&json!([rules.direction, rules.request, i64::from(rules.draws), i64::from(rules.symbols)]), data.get("routing").unwrap());
        assert_eq!(hosting_new_code((0..12).collect()).as_deref(), data.get_str("code"));
        for row in data.get("lease").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let event = HostLeaseEvent::named(r[0].str().unwrap()).unwrap();
            let p = hosting_lease(event, r[1].int().unwrap(), r[2].bool().unwrap());
            assert_eq!(json!([p.active, p.dispose, p.idle]), Json::List(r[3..].to_vec()));
        }
        for row in data.get("pairing").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let target = hosting_pair_route(r[0].str().unwrap(), "wss://deepspaceshipping.co/hub");
            assert_eq!(target.via.as_deref(), r[1].str());
            assert_eq!(target.pair.as_ref().map(|p| p.code.as_str()), r[2].str());
        }
    }

    #[test]
    fn management_handles_and_rejections_stay_distinct() {
        let forwarded = hosting_forwarded(r#"{"t":"manage","h":77,"m":{"by":"device"}}"#).unwrap();
        assert_eq!(hosting_returned(&forwarded.handle, "{}"), r#"{"t":"manage-said","h":77,"m":{}}"#);
        assert!(hosting_forwarded(r#"{"t":"manage","m":[]}"#).is_none());
        let unknown = hosting_dispatch("{}", "relay", "{}", 0);
        assert_eq!(unknown.op, HostManageOp::Reject);
        assert_eq!(unknown.seen, "{}");
        let failed = r#"{"dir":"relay-manage","relay":"relay","ok":false}"#;
        assert!(hosting_answered(failed, "other", "nonce", "set-limits", "gone").is_none());
        let reply = hosting_answered(failed, "relay", "nonce", "set-limits", "gone").unwrap();
        assert!(!reply.ok);
        assert_eq!(reply.error.as_deref(), Some("gone"));
    }
    #[test]
    fn typed_and_linked_pairs_agree() {
        let id = "ab".repeat(16);
        let code = "O1IL-2345-abcd";
        let a = pairing(&format!("{id} {code}")).unwrap();
        let b = pairing(&format!("ghostmsg://relay-pair?r={id}&c={code}")).unwrap();
        assert_eq!(a.code, "01112345ABCD");
        assert_eq!(b.code, a.code);
        assert!(pairing(&format!("{id} 0000-0000-000U")).is_none());
    }
    #[test]
    fn correct_code_spends_the_record_and_expiry_is_inclusive() {
        let j = json!({"v":1,"salt":"s","hash":digest("s","TEST"),"until":100,"tries":0}).to_string();
        let good = attempt(&j, Some("TEST"), 100).unwrap();
        assert!(good.accepted && good.keep.is_none());
        let late = attempt(&j, Some("TEST"), 101).unwrap();
        assert!(!late.accepted && late.keep.is_none());
        assert!(attempt(&j, None, 100).unwrap().keep.is_some());
    }
}
