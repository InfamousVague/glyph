//! Device lists, protection summaries and desktop onboarding. All wording
//! stays on the device, including names of months and connection modes.
use crate::text::units;
use crate::time::{DAY, HOUR, MINUTE};
use crate::{calls, names, wire};

names! {
    pub enum PhoneAccessStep {Ask, Stop, Bridge, Permissions}
    pub enum PhoneSetupPane {Ready, Rcs, Choose}
    pub enum KeyExchangePane {Verify, Accept, Resend, Offer}
}
wire! {
    pub struct PhoneSetupFacts {
        pub default_app:bool,pub bridge:bool,pub sms:bool,pub installed:bool,
        pub asked:bool,pub rcs:bool,pub sideloaded:bool,pub declined:bool,
    }
    pub struct PhoneSetupView {
        pub next:PhoneAccessStep,pub beside:bool,pub pane:PhoneSetupPane,
        pub bridge_help:bool,pub default_help:bool,
    }
    pub struct ShieldState {
        pub tunnel:bool, pub ready:bool, pub problem:bool, pub failed:bool,
        pub quantum:bool, pub masked:bool, pub relay:bool, pub lock:Option<bool>,
    }
    pub struct ShieldSummary {
        pub through:bool, pub protections:Vec<bool>, pub enabled:u32,pub complete:bool,
    }
    pub struct DeviceDay { pub days:i64,pub year:u32,pub month:u32,pub day:u32 }
    pub struct DeviceAge {pub minutes:Option<i64>, pub hours:Option<i64>,pub recent:bool}
    pub struct SetupJourney { pub visited:Vec<u32>, pub next:Option<u32> }
    pub struct SetupChoices<'a>{
        pub apps:Vec<&'a str>,pub picked:Vec<&'a str>,pub ready:Vec<&'a str>,pub phone:bool,
    }
    pub struct SetupSelection {pub active:Vec<u32>, pub chosen:Vec<u32>, pub connected:Vec<String>}
}

fn relay(text: &str) -> Option<String> {
    let (scheme, rest) = text.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let (host, port) = crate::relays::address::read_place(authority)?;
    let host = host.trim_matches(['[', ']']);
    match (scheme.to_ascii_lowercase().as_str(), port) {
        ("https", Some(443)) | ("http", Some(80)) | (_, None) => Some(host.to_owned()),
        (_, Some(port)) => Some(format!("{host}:{port}")),
    }
}

calls! {
    now {
        pub fn phone_setup_view(view:PhoneSetupFacts)->PhoneSetupView{
            let access=crate::texts::adapter::sms_access(view.default_app,view.bridge,view.sms);
            let next=match (view.sms,view.asked,view.bridge){
                (false,false,_)=>PhoneAccessStep::Ask,(false,true,_)=>PhoneAccessStep::Stop,
                (true,_,false)=>PhoneAccessStep::Bridge,(true,_,true)=>PhoneAccessStep::Permissions,
            };
            let pane=if access.usable{PhoneSetupPane::Ready}else if view.rcs{PhoneSetupPane::Rcs}else{PhoneSetupPane::Choose};
            PhoneSetupView{next,beside:access.beside,pane,bridge_help:view.installed&&view.sideloaded&&!view.bridge,default_help:view.declined&&view.sideloaded}
        }
        pub fn account_safety_camera(web:bool,android:bool,scan:bool)->bool{!web&&android&&scan}
        pub fn key_exchange_pane(state:&str)->KeyExchangePane{
            match state{"on"=>KeyExchangePane::Verify,"pending"=>KeyExchangePane::Accept,"offered"=>KeyExchangePane::Resend,_=>KeyExchangePane::Offer}
        }
        pub fn account_shield(input:ShieldState)->ShieldSummary{
            let through=input.tunnel&&input.ready&&!input.problem&&!input.failed;
            let mut protections=vec![input.quantum,input.masked||through];
            if input.relay{protections.push(through);}
            protections.extend(input.lock);
            let enabled=protections.iter().filter(|&&on|on).count();
            ShieldSummary{through,enabled:enabled as u32,complete:enabled==protections.len(),protections}
        }
        pub fn account_device_order(here:Vec<bool>)->Vec<u32>{
            let mut order:Vec<_>=(0..here.len() as u32).collect();
            order.sort_by_key(|i| !here[*i as usize]);
            order
        }
        pub fn account_device_day(ymd:&str,now:i64)->Option<DeviceDay>{
            if ymd.len()!=10 {return None;}
            let at=super::profile::proof::read_time(&format!("{ymd}T00:00:00Z"))?;
            Some(DeviceDay{days:now.div_euclid(DAY)-at.div_euclid(DAY),year:ymd[..4].parse().ok()?,month:ymd[5..7].parse().ok()?,day:ymd[8..].parse().ok()?})
        }
        pub fn account_device_age(seen:i64,now:i64)->DeviceAge{
            let elapsed=now.saturating_sub(seen);
            DeviceAge{recent:elapsed<2*MINUTE,minutes:(2*MINUTE..HOUR).contains(&elapsed).then_some(elapsed/MINUTE),hours:(HOUR..DAY).contains(&elapsed).then_some(elapsed/HOUR)}
        }
        pub fn account_relay_label(address:&str,trim:bool)->String{
            let text=if trim{units::trim(address)}else{address};
            relay(text).unwrap_or_else(||text.to_owned())
        }
        pub fn account_mode_index(modes:Vec<&str>,mode:&str)->u32{
            modes.into_iter().position(|id|id==mode).unwrap_or_default() as u32
        }
        pub fn account_lock_interval(raw:&str)->i64{
            units::trim(raw).parse().unwrap_or(60)
        }
        pub fn account_lock_refresh(wait:i64)->Option<u32>{(wait>0).then_some(1000)}
        pub fn account_key_name(raw:&str)->Option<String>{
            let name=units::trim(raw);
            (!name.is_empty()).then(||name.to_owned())
        }
        pub fn account_setup_walk(at:u32,to:u32,count:u32)->SetupJourney{
            SetupJourney{visited:(at..to.min(count)).collect(),next:at.checked_add(1).filter(|&n|n<count)}
        }
        pub fn account_setup_apps(input:SetupChoices)->SetupSelection{
            let ready=|id:&str|if id=="texts"{input.phone}else{input.ready.contains(&id)};
            let mut active=Vec::new();
            let mut chosen=Vec::new();
            for (i,id) in input.apps.iter().enumerate(){
                let open=ready(id);
                if open{active.push(i as u32);}
                if open||input.picked.contains(id){chosen.push(i as u32);}
            }
            let connected=input.picked.into_iter().filter(|id|ready(id)).map(str::to_owned).collect();
            SetupSelection{active,chosen,connected}
        }
        pub fn account_setup_index(networks:Vec<&str>,app:&str)->Option<u32>{
            networks.into_iter().position(|id|id==app).map(|i|i as u32)
        }
        pub fn account_profile_blank(name:&str,username:&str,status:&str,bio:&str,picture:bool)->bool{
            !picture&&[name,username,status,bio].iter().all(|s|s.is_empty())
        }
        pub fn account_photo_accept(status:u32,bytes:i64)->bool{
            super::screens::entry_photo("https").is_some_and(|photo|photo.status==status && bytes<=i64::from(photo.most))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    #[test]
    fn android_steps_match_device_prompt() {
        let cases: Value = serde_json::from_str(include_str!("../../vectors/setup_access_dart.json")).unwrap();
        for row in cases.as_array().unwrap() {
            let i = row[0].as_u64().unwrap();
            let bit = |b: u64| i & b != 0;
            let view = phone_setup_view(PhoneSetupFacts {
                default_app: bit(16),
                bridge: bit(2),
                sms: bit(1),
                installed: bit(4),
                asked: bit(32),
                rcs: bit(64),
                sideloaded: bit(8),
                declined: bit(128),
            });
            assert_eq!(row[1], format!("{:?}", view.next).to_ascii_lowercase());
            assert_eq!(row[2], view.beside);
            assert_eq!(row[3], format!("{:?}", view.pane).to_ascii_lowercase());
            assert_eq!(row[4], view.bridge_help);
            assert_eq!(row[5], view.default_help);
        }
    }
    #[test]
    fn device_and_setup_views_match_dart() {
        let old: Value = serde_json::from_str(include_str!("../../vectors/account_surface_dart.json")).unwrap();
        for v in old["shield"].as_array().unwrap() {
            let b = |n: usize| v[0][n].as_bool().unwrap();
            let view = account_shield(ShieldState {
                tunnel: b(0),
                ready: b(1),
                problem: b(2),
                failed: b(3),
                quantum: b(4),
                masked: b(5),
                relay: b(6),
                lock: b(7).then_some(true),
            });
            assert_eq!(v[1], json!(view.protections));
            assert_eq!(v[2], view.enabled);
        }
        for v in old["day"].as_array().unwrap() {
            assert_eq!(v[1], json!(account_device_day(v[0].as_str().unwrap(), 1709251200000).map(|a| a.days)));
        }
        for v in old["steps"].as_array().unwrap() {
            assert_eq!(v[2], json!(account_setup_walk(v[0].as_u64().unwrap() as u32, v[1].as_u64().unwrap() as u32, 5).visited));
        }
        for v in old["relay"].as_array().unwrap() {
            assert_eq!(v[1], account_relay_label(v[0].as_str().unwrap(), true));
        }
        assert_eq!(account_device_order(vec![false, true, false, true]), [1, 3, 0, 2]);
        let setup = account_setup_apps(SetupChoices { apps: vec!["texts", "x", "y"], picked: vec!["x", "z"], ready: vec!["z", "y"], phone: true });
        assert_eq!(setup.active, [0, 2]);
        assert_eq!(setup.chosen, [0, 1, 2]);
        assert_eq!(setup.connected, ["z"]);
        assert!(account_device_age(0, MINUTE).recent);
        assert_eq!(account_device_age(0, HOUR).hours, Some(1));
        assert_eq!(account_device_age(0, DAY).hours, None);
    }
}
