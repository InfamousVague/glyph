//! Commands for a relay hosted by the app. The adapter performs the returned
//! operations in order. In particular, move back while the old hub can still
//! relay the change, and re-read the running state after a credential write.
use super::HostingLimits;
use super::kept::HostDrive;
use super::runtime::{DEFAULTS, TIMINGS, hosting_hub, hosting_port};
use crate::json::Json;
use crate::text::units;
use crate::{calls, json, names, wire};

names! {
    pub enum HostFrame { Text, Binary, Invalid, TooBig }
    pub enum HostDial { Missing, Unavailable, Disabled, Open }

    pub enum HostSetting { Power, Lan, Place, Port, Via, Pass, Shared, SavedPass, SaveFailed, UseHere }
    pub enum HostEffect { Notify, Start, Stop, MoveBack, OpenLan, CloseLan, StorePass, PassChanged, Fail, ReportLan, BadPort, BadHub }
    pub enum HostProbe { Idle, Handover, LookForTransfer, Wait, Start }
    pub enum HostEndpoint { Busy, BusySocket, Hub, Files, Missing, Welcome }
}
wire! {
    pub struct HostBytes {pub key:String,pub bytes:i64}
    pub struct HostStorage {pub local:Vec<HostBytes>,pub copies:Vec<HostBytes>,pub total:i64}
    pub struct HostInspection {pub tick:i64,pub addresses:bool,pub direct:bool,pub handover:bool}
    pub struct HostDoorReply {
        pub endpoint:HostEndpoint,
        pub code:Option<i64>,
        pub reason:Option<String>,
        pub body:Option<String>,
    }
    pub struct HostViaWrite {
        pub waiting:Option<i64>,
        pub code:Option<i64>,
        pub reason:Option<String>,
    }
    pub struct HostSeatRecord {pub home:String,pub at:Option<i64>,pub runner:Option<String>}
    pub struct HostEdit {
        pub setting:HostSetting,
        pub enabled:bool,
        pub number:i64,
        pub text:String,
        pub saved:String,
        pub default_hub:String,
        pub plain:bool,
        pub running:bool,
        pub lan:bool,
        pub in_use:bool,
    }
    pub struct HostCommand {
        pub key:Option<String>,
        pub value:String,
        pub effects:Vec<HostEffect>,
    }
    pub struct HostHelpers {
        pub names:Vec<String>,
        pub save:Option<String>,
    }
    pub struct HostStartPlan {
        pub watch:bool,
        pub data:Option<String>,
        pub held:i64,
        pub history:i64,
        pub files:Option<i64>,
    }
    pub struct HostSharing {
        pub shared:bool,
        pub capacity:i64,
    }
    pub struct HostLinkStatus {
        pub kind:String,
        pub said:Option<String>,
        pub retry:bool,
    }
    pub struct HostVolume {
        pub mount:String,
        pub total:i64,
        pub free:i64,
    }
}

fn start_plan(limits: Option<HostingLimits>, folder: Option<String>, phone: bool) -> HostStartPlan {
    let Some(limits) = limits else {
        return HostStartPlan { watch: false, data: None, held: DEFAULTS.held, history: DEFAULTS.history, files: None };
    };
    let data = if limits.drive.is_empty() { folder } else { Some(limits.drive) };
    let budget = super::budget(limits.disk, &[]);
    HostStartPlan { watch: limits.wifi_only || phone, data, held: budget.held, history: budget.history, files: Some(budget.files) }
}

fn door_reply(endpoint: HostEndpoint, full: &str) -> HostDoorReply {
    use HostEndpoint::*;
    let (code, reason, body) = match endpoint {
        Hub | Files => (None, None, None),
        Busy => (Some(429), None, None),
        BusySocket => (Some(4429), Some("full".into()), Some(hosting_full(full))),
        Welcome | Missing => {
            let status = if endpoint == Missing { 404 } else { 200 };
            (Some(status), None, Some("Ghost Messaging relay, hosted from an app\n".into()))
        }
    };
    HostDoorReply { endpoint, code, reason, body }
}

fn edit(s: HostEdit) -> HostCommand {
    use HostEffect::*;
    use HostSetting::*;
    let mut out = HostCommand { key: None, value: String::new(), effects: vec![] };
    let actions = &mut out.effects;
    let restart = |actions: &mut Vec<_>| {
        if s.running {
            actions.extend([Stop, Start]);
        }
    };
    match s.setting {
        Power => {
            out.key = Some("relay_host_on".into());
            if s.enabled {
                out.value = "on".into();
                actions.extend([Notify, Start]);
            } else {
                if s.in_use {
                    actions.push(MoveBack);
                }
                actions.push(Stop);
            }
        }
        Lan | Place => {
            if matches!(s.setting, Place) {
                if s.enabled == (s.saved != "off") {
                    return out;
                }
                out.key = Some("relay_host_place".into());
                restart(actions);
            } else {
                out.key = Some("relay_host_lan".into());
                if s.running {
                    actions.push(if s.enabled { OpenLan } else { CloseLan });
                }
            }
            if !s.enabled {
                out.value = "off".into();
            }
            actions.push(Notify);
        }
        Port => {
            if !hosting_port(s.number) {
                actions.push(BadPort);
                return out;
            }
            out.key = Some("relay_host_port".into());
            out.value = s.number.to_string();
            if s.running && s.lan {
                actions.extend([CloseLan, OpenLan]);
            }
            actions.extend([Notify, ReportLan]);
        }
        Via => {
            let Some(chosen) = hosting_hub(&s.text, &s.default_hub, s.plain) else {
                actions.push(BadHub);
                return out;
            };
            if chosen == s.saved {
                return out;
            }
            out.key = Some("relay_host_via".into());
            out.value = chosen;
            restart(actions);
            actions.push(Notify);
        }
        Pass => {
            out.value = units::trim(&s.text).into();
            actions.push(StorePass);
        }
        Shared | SavedPass => {
            restart(actions);
            if matches!(s.setting, SavedPass) {
                actions.push(PassChanged);
            }
            actions.push(Notify);
        }
        SaveFailed => actions.extend([Stop, Fail, Notify]),
        UseHere => {
            if !s.in_use {
                out.key = Some("relay_host_before".into());
                if s.text != s.default_hub {
                    out.value = s.text;
                }
            }
        }
    }
    out
}

fn drives(own: &str, here: Option<HostVolume>, others: Vec<HostVolume>, separator: &str) -> Vec<HostDrive> {
    let mut choices = vec![];
    if let Some(d) = &here {
        choices.push(HostDrive { mount: d.mount.clone(), path: own.into(), total: d.total, free: d.free, own: true, kept: 0 });
    }
    for d in others {
        if d.total <= 0 || here.as_ref().is_some_and(|h| d.mount == h.mount || d.mount == "/System/Volumes/Data") {
            continue;
        }
        let slash = if d.mount.ends_with(separator) { "" } else { separator };
        let path = format!("{}{slash}Uplink Relay", d.mount);
        choices.push(HostDrive { mount: d.mount, path, total: d.total, free: d.free, own: false, kept: 0 });
    }
    choices
}

// Local history and uploads use the original room name. Replicas are already
// keyed by room hash and must never be hashed a second time. Preserve first
// occurrence order, since the usage file keeps a bounded number of rooms.
fn merge_bytes(mut base: Vec<HostBytes>, extra: Vec<HostBytes>) -> Vec<HostBytes> {
    if extra.is_empty() {
        return base;
    }
    let mut at = base.iter().enumerate().map(|(i, r)| (r.key.clone(), i)).collect::<std::collections::HashMap<_, _>>();
    for row in extra {
        if let Some(&i) = at.get(&row.key) {
            base[i].bytes = base[i].bytes.wrapping_add(row.bytes);
        } else {
            at.insert(row.key.clone(), base.len());
            base.push(row);
        }
    }
    base
}

calls! {
    now {
        /// The frame body stays in the host's byte view. Only its header and size cross the boundary.
        pub fn hosting_frame(tag:Option<u32>,length:i64,hello:bool)->HostFrame{
            if hello && length>16<<10{return HostFrame::TooBig}
            match tag {Some(0)=>HostFrame::Text,Some(1)=>HostFrame::Binary,_=>HostFrame::Invalid}
        }
        pub fn hosting_tag(text:bool)->u32 {if text{0}else{1}}
        /// Include the tag in the bound before allocating the output frame.
        pub fn hosting_outbound(text:bool,body:i64,limit:Option<i64>)->Option<u32>{
            let size=body.checked_add(1)?;
            limit.is_none_or(|n|size<=n).then(||hosting_tag(text))
        }
        pub fn hosting_enqueue(waiting:i64,size:i64,limit:i64)->Option<i64>{
            waiting.checked_add(size).filter(|n|*n<=limit)
        }
        pub fn hosting_via_write(waiting:i64,size:i64)->HostViaWrite {
            match hosting_enqueue(waiting,size,DEFAULTS.via_queue) {
                Some(next)=>HostViaWrite{waiting:Some(next),code:None,reason:None},
                None=>HostViaWrite{waiting:None,code:Some(1008),reason:Some("backlog".into())},
            }
        }
        /// No reflection to the incoming peer. After dial, a new or revoked grant closes both legs.
        pub fn hosting_bridge_peer(source:&str,resolved:Option<&str>,connected:Option<&str>)->Option<String> {
            let node=resolved?;
            (node!=source && connected.is_none_or(|old|old==node)).then(||node.to_owned())
        }
        pub fn hosting_direct_dial(node:bool,built:bool,on:bool)->HostDial {
            if !node {HostDial::Missing} else if !built{HostDial::Unavailable} else if !on{HostDial::Disabled}else{HostDial::Open}
        }
        pub fn hosting_circle_hop(on:bool,helpers_only:bool,via:&str,target:&str)->bool{on&&!helpers_only&&via!=target}
        pub fn hosting_stored_bytes(rooms:Vec<HostBytes>,files:Vec<HostBytes>,copies:Vec<HostBytes>,shared:i64,uploaded:i64,replicas:i64)->HostStorage {
            let public=if shared>0 {vec![HostBytes{key:"public".into(),bytes:shared}]} else {vec![]};
            HostStorage{local:merge_bytes(rooms,files),copies:merge_bytes(copies,public),total:uploaded.wrapping_add(replicas).wrapping_add(shared)}
        }
        pub fn hosting_inspect(tick:i64,running:bool,direct:bool,handover:bool)->Option<HostInspection>{
            if !running{return None}
            let tick=tick.wrapping_add(1);
            Some(HostInspection{tick,addresses:tick%(TIMINGS.addresses/TIMINGS.look)==0,direct,handover})
        }
        pub fn hosting_seat(raw:&str)->HostSeatRecord{
            let j=Json::read(raw).filter(|j|j.get("v").is_some_and(Json::is_one)).unwrap_or_default();
            let side=|key:&str|j.get_str(key).filter(|s|matches!(*s,"app"|"window")).map(str::to_owned);
            let at=match j.get("at"){None|Some(Json::Null)=>Some(0),Some(n)=>n.whole()};
            HostSeatRecord{home:side("home").unwrap_or_else(||"app".into()),at,runner:side("by")}
        }
        pub fn hosting_write_home(home:&str,at:i64)->String{
            json!({"v":1,"home":home,"at":at}).to_string()
        }
        pub fn hosting_write_runner(side:&str,pid:i64,at:i64)->String{
            json!({"v":1,"by":side,"pid":pid,"at":at}).to_string()
        }
        /// Microseconds. One last whole interval can straddle the deadline.
        pub fn hosting_lock_retry(deadline:i64,at:i64,interval:Option<i64>)->Option<i64>{
            (at<deadline).then_some(interval.unwrap_or(250_000))
        }
        pub fn hosting_edit(input:HostEdit)->HostCommand {edit(input)}
        pub fn hosting_enabled(setting:HostSetting,text:&str)->bool {
            match setting {HostSetting::Lan|HostSetting::Place=>text!="off", _=>text=="on"}
        }
        pub fn hosting_saved_port(text:&str,fallback:i64)->i64 {units::integer(text).unwrap_or(fallback)}
        pub fn hosting_saved_id(text:&str)->Option<String>{(units::length(text)==32).then(||text.to_owned())}
        pub fn hosting_helpers(live:Vec<String>,saved:&str)->HostHelpers {
            if live.is_empty(){
                let raw=Json::read(saved).unwrap_or_default();
                let names=raw.list().unwrap_or_default().iter().filter_map(|j|j.str().map(str::to_owned)).collect();
                return HostHelpers{names,save:None}
            }
            let text=Json::List(live.iter().cloned().map(Json::from).collect()).to_string();
            HostHelpers{names:live,save:(text!=saved).then_some(text)}
        }
        pub fn hosting_start_plan(limits:Option<HostingLimits>,folder:Option<String>,phone:bool)->HostStartPlan {
            start_plan(limits,folder,phone)
        }
        pub fn hosting_public_settings(raw:&str)->HostSharing {
            let j=Json::read(raw).unwrap_or_default();
            HostSharing{shared:j.get("public").and_then(Json::bool)==Some(true),capacity:super::public_disk(&j)}
        }
        pub fn hosting_available(total:i64,used:i64,other:i64,ceiling:Option<i64>)->i64 {
            total.saturating_sub(used).saturating_sub(other).clamp(0,ceiling.unwrap_or(i64::MAX).max(0))
        }
        pub fn hosting_accepting(low:bool,capped:bool,degraded:bool)->bool {
            !(low || capped || degraded)
        }
        pub fn hosting_drives(own:&str,here:Option<HostVolume>,others:Vec<HostVolume>,separator:&str)->Vec<HostDrive>{
            drives(own,here,others,separator)
        }
        pub fn hosting_link_status(linked:Option<bool>,stays:bool,reason:Option<String>)->HostLinkStatus{
            let kind=match linked{
                None=>"off",Some(true) if stays=>"stays",Some(true)=>"linkedOnly",
                Some(false)=>match reason.as_deref(){None|Some("busy")=>"linking",Some("down")=>"down",_=>"refused"}
            };
            HostLinkStatus{kind:kind.into(),said:if kind=="refused"{reason}else{None},retry:linked==Some(false)}
        }
        pub fn hosting_probe(away:bool,enabled:bool,failed:bool,seat:bool,transfer:Option<bool>)->HostProbe {
            use HostProbe::*;
            if away {Handover} else if enabled && failed && seat {match transfer{None=>LookForTransfer,Some(true)=>Start,Some(false)=>Wait}} else {Idle}
        }
        pub fn hosting_endpoint(admitted:bool,upgrade:bool,hub:bool,files:bool,path:&str,first:Option<&str>)->HostEndpoint {
            use HostEndpoint::*;
            match (admitted,upgrade) {
                (false,false)=>Busy,(false,true)=>BusySocket,
                (true,true) if hub && path.ends_with("/hub")=>Hub,
                (true,true)=>Missing,(true,false) if files && first==Some("files")=>Files,_=>Welcome
            }
        }
        pub fn hosting_full(message:&str)->String {json!({"ok":false,"err":message,"door":"full"}).to_string()}
        pub fn hosting_door(admitted:bool,upgrade:bool,hub:bool,files:bool,path:&str,first:Option<&str>,full:&str)->HostDoorReply {
            door_reply(hosting_endpoint(admitted,upgrade,hub,files,path,first),full)
        }
        pub fn hosting_grant_record(grants:&str,keeper:Option<&str>)->String {
            json!({"grants":Json::read(grants).unwrap_or(Json::List(vec![]))}).and("keeper",keeper.and_then(Json::read)).to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::runtime::*;
    use super::*;
    use HostEffect::*;

    fn observations() -> Json {
        Json::read(include_str!("../../vectors/host_runtime_v1.json")).unwrap()
    }

    fn rows<'a>(data: &'a Json, key: &str) -> impl Iterator<Item = &'a [Json]> {
        data.get(key).unwrap().list().unwrap().iter().map(|row| row.list().unwrap())
    }

    #[test]
    fn host_startup_and_inspection_follow_the_device_clock() {
        let data = observations();
        let t = hosting_timings();
        assert_eq!(&json!([t.handover, t.away, t.look, t.addresses, t.door, t.dial, t.hop, t.recheck, t.write]), data.get("timings").unwrap());
        let d = hosting_defaults();
        let all = json!([
            d.port,
            d.connections,
            d.held,
            d.history,
            d.wire_most,
            d.wire_each,
            d.signs,
            d.new_signs,
            d.homes_own,
            d.homes_others,
            d.door_most,
            d.door_each,
            d.door_through,
            d.via_queue,
            d.links,
            d.peers,
            d.addresses
        ]);
        assert_eq!(&all, data.get("limits").unwrap());
        for r in rows(&data, "boot") {
            let limits = r[0].str().map(|drive| {
                let mut l = super::super::limits(r#"{"v":1,"disk":1000000000,"up":0,"down":0,"month":0,"resetDay":1}"#).unwrap();
                l.drive = drive.into();
                l
            });
            let start = hosting_start_plan(limits, r[1].str().map(str::to_owned), r[2].bool().unwrap());
            assert_eq!(json!([start.watch, start.data, start.held, start.history, start.files]), Json::List(r[3..].to_vec()));
        }
        for r in rows(&data, "inspection") {
            let got = hosting_inspect(r[0].int().unwrap(), r[1].bool().unwrap(), r[2].bool().unwrap(), r[3].bool().unwrap());
            assert_eq!(Json::from(got.map(|g| json!([g.tick, g.addresses, g.direct, g.handover]))), r[4]);
        }
    }

    #[test]
    fn host_transfer_waits_and_handover_follow_the_saved_choices() {
        let data = observations();
        assert_eq!(&Json::from(hosting_moved_keys()), data.get("moved").unwrap());
        for r in rows(&data, "locks") {
            assert_eq!(hosting_lock_retry(r[0].int().unwrap(), r[1].int().unwrap(), r[2].int()), r[3].int());
        }
        for r in rows(&data, "restart") {
            assert_eq!(hosting_retry_after(r[0].bool().unwrap(), r[1].bool().unwrap()), r[2].int());
        }
        for r in rows(&data, "handover") {
            let next = hosting_resumed(r[0].bool().unwrap(), r[1].bool().unwrap(), r[2].bool().unwrap());
            assert_eq!(Some(next), HostMove::named(r[3].str().unwrap()));
        }
    }

    #[test]
    fn host_connections_keep_direct_and_lan_distinct() {
        let data = observations();
        for r in rows(&data, "ports") {
            assert_eq!(hosting_port_taken(r[0].int()), r[1].bool().unwrap());
        }
        for r in rows(&data, "channel") {
            let b = |i: usize| r[i].bool().unwrap();
            let next = hosting_channel(b(0), b(1), b(2), b(3));
            assert_eq!(Some(next), HostChannel::named(r[4].str().unwrap()));
        }
        for r in rows(&data, "forward") {
            let b = |i: usize| r[i].bool().unwrap();
            assert_eq!(hosting_can_forward(b(0), b(1), b(2), b(3), b(4)), b(5));
        }
        for r in rows(&data, "door") {
            let b = |i: usize| r[i].bool().unwrap();
            let reply = hosting_door(b(0), b(1), b(2), b(3), r[4].str().unwrap(), r[5].str(), "too many");
            assert_eq!(Some(reply.endpoint), HostEndpoint::named(r[6].str().unwrap()));
            assert_eq!(json!([reply.code, reply.reason, reply.body]), Json::List(r[7..].to_vec()));
        }
        for r in rows(&data, "peer") {
            let peer = hosting_bridge_peer(r[0].str().unwrap(), r[1].str(), r[2].str());
            assert_eq!(peer.as_deref(), r[3].str());
        }
        for r in rows(&data, "via") {
            let next = hosting_via_write(r[0].int().unwrap(), r[1].int().unwrap());
            assert_eq!(json!([next.waiting, next.code, next.reason]), Json::List(r[2..].to_vec()));
        }
    }

    fn input(setting: HostSetting) -> HostEdit {
        HostEdit {
            setting,
            enabled: false,
            number: 0,
            text: String::new(),
            saved: String::new(),
            default_hub: "wss://relay.example.com/hub".into(),
            plain: false,
            running: false,
            lan: false,
            in_use: false,
        }
    }

    #[test]
    fn dart_preferences_are_reopened_and_edited() {
        let data = Json::read(include_str!("../../vectors/host_choices_v1.json")).unwrap();
        let mut place = String::new();
        let mut via = String::new();
        for j in data.list().unwrap() {
            let r = j.list().unwrap();
            let key = r[0].str().unwrap();
            if r.len() == 6 {
                assert_eq!(Some(hosting_enabled(HostSetting::Power, key)), r[1].bool());
                assert_eq!(Some(hosting_saved_port(key, 0)), r[2].int());
                assert_eq!(Some(hosting_enabled(HostSetting::Place, key)), r[3].bool());
                assert_eq!(Some(hosting_enabled(HostSetting::Lan, key)), r[4].bool());
                assert_eq!(hosting_saved_id(key).as_deref(), r[5].str());
                continue;
            }
            let setting = match key {
                "relay_host_place" => HostSetting::Place,
                "relay_host_lan" => HostSetting::Lan,
                "relay_host_port" => HostSetting::Port,
                "relay_host_via" => HostSetting::Via,
                "relay_host_on" => HostSetting::Power,
                "phrase" => {
                    let cmd = edit(HostEdit { text: r[1].str().unwrap_or_default().into(), ..input(HostSetting::Pass) });
                    assert_eq!(cmd.value, r[2].str().unwrap_or_default());
                    assert_eq!(cmd.effects, [StorePass]);
                    continue;
                }
                "grants" => {
                    let raw = r[1].str().unwrap();
                    let value = Json::read(raw).unwrap();
                    assert_eq!(
                        hosting_grant_record(&value.get("grants").unwrap().to_string(), value.get("keeper").map(Json::to_string).as_deref()),
                        raw
                    );
                    continue;
                }
                "home" => {
                    let record = hosting_seat(r[1].str().unwrap());
                    assert_eq!(Some(record.home.as_str()), r[2].str());
                    assert_eq!(record.at, r[3].int());
                    continue;
                }
                "homeBytes" => {
                    assert_eq!(hosting_write_home("window", 123456), r[1].str().unwrap());
                    continue;
                }
                "runner" => {
                    assert_eq!(hosting_write_runner("window", 42, 123456), r[1].str().unwrap());
                    continue;
                }
                "kept" => {
                    let rows = |j: &Json| j.members().iter().map(|(k, v)| HostBytes { key: k.clone(), bytes: v.int().unwrap() }).collect();
                    let got = hosting_stored_bytes(rows(&r[1]), rows(&r[2]), rows(&r[3]), r[4].int().unwrap(), 16, 10);
                    let bytes = |all: Vec<HostBytes>| Json::Map(crate::json::Map(all.into_iter().map(|e| (e.key, e.bytes.into())).collect()));
                    assert_eq!(bytes(got.local), r[5]);
                    assert_eq!(bytes(got.copies), r[6]);
                    assert_eq!(got.total, 26 + r[4].int().unwrap());
                    continue;
                }
                "send" => {
                    assert_eq!(Some(i64::from(hosting_tag(r[1].str().is_some()))), r[2].list().unwrap()[0].int());
                    continue;
                }
                "receive" => {
                    let bytes = r[1].list().unwrap().iter().map(|n| n.int().unwrap() as u8).collect::<Vec<_>>();
                    let content = match hosting_frame(bytes.first().map(|n| u32::from(*n)), bytes.len() as i64, false) {
                        HostFrame::Binary => Json::List(bytes[1..].iter().map(|n| Json::Int(i64::from(*n))).collect()),
                        HostFrame::Text => {
                            std::str::from_utf8(&bytes[1..]).ok().map(|s| Json::from(s.trim_start_matches('\u{feff}'))).unwrap_or_default()
                        }
                        _ => Json::Null,
                    };
                    assert_eq!(content, r[2]);
                    continue;
                }
                other => panic!("unknown preference {other}"),
            };
            let saved = if matches!(setting, HostSetting::Place) { place.clone() } else { via.clone() };
            let cmd = edit(HostEdit {
                saved,
                enabled: r[1].bool().unwrap_or(false),
                text: r[1].str().unwrap_or_default().into(),
                number: r[1].int().unwrap_or_default(),
                ..input(setting)
            });
            assert_eq!(cmd.effects.iter().any(|a| matches!(a, BadPort | BadHub)), r[4].str().is_some());
            if let Some(k) = cmd.key {
                assert_eq!(k, key);
                assert_eq!(Some(cmd.value.as_str()), r[2].str());
                match setting {
                    HostSetting::Place => place = cmd.value,
                    HostSetting::Via => via = cmd.value,
                    _ => {}
                }
            }
            if !matches!(setting, HostSetting::Power) {
                assert_eq!(Some(cmd.effects.iter().filter(|a| matches!(a, Notify)).count() as i64), r[3].int());
            }
        }
    }
    #[test]
    fn direct_frames_and_queues_are_bounded() {
        assert_eq!(hosting_frame(Some(0), 16 << 10, true), HostFrame::Text);
        assert_eq!(hosting_frame(Some(0), (16 << 10) + 1, true), HostFrame::TooBig);
        assert_eq!(hosting_frame(Some(1), (16 << 10) + 1, false), HostFrame::Binary);
        assert_eq!(hosting_enqueue(13, 4, 17), Some(17));
        assert_eq!(hosting_enqueue(13, 5, 17), None);
        assert_eq!(hosting_enqueue(i64::MAX, 1, i64::MAX), None);
        assert!(!hosting_circle_hop(true, false, "same", "same"));
    }

    #[test]
    fn order_while_running() {
        let run = |setting| HostEdit { running: true, in_use: true, lan: true, number: 7787, ..input(setting) };
        assert_eq!(edit(run(HostSetting::Power)).effects, [MoveBack, Stop]);
        assert_eq!(edit(run(HostSetting::Port)).effects, [CloseLan, OpenLan, Notify, ReportLan]);
        assert_eq!(edit(run(HostSetting::SavedPass)).effects, [Stop, Start, PassChanged, Notify]);
        assert_eq!(edit(run(HostSetting::SaveFailed)).effects, [Stop, Fail, Notify]);
        assert_eq!(edit(run(HostSetting::Place)).effects, [Stop, Start, Notify]);
        assert_eq!(hosting_helpers(vec![], r#"["one",0,"two"]"#).names, ["one", "two"]);
        assert_eq!(hosting_available(10, 5, 8, None), 0);
        assert_eq!(hosting_available(10, 1, 1, Some(4)), 4);
        assert!(matches!(hosting_endpoint(true, true, true, true, "/x/hub", Some("x")), HostEndpoint::Hub));
        assert!(matches!(hosting_endpoint(false, true, true, true, "/hub", Some("hub")), HostEndpoint::BusySocket));
        assert!(matches!(hosting_endpoint(true, false, true, true, "/files/a", Some("files")), HostEndpoint::Files));
    }
}
