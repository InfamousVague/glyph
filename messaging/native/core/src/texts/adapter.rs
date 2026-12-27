//! Decisions shared by the phone method channel, the paired desktop and the
//! stand-alone provider. Media bytes and their in-flight handles stay on the host.
use crate::files::is_hex;
use crate::helpers::google::threads::gm_placeholder;
use crate::shared_files::engine::file_type;
use crate::text::units;
use crate::{calls, names, wire};

names! {
    pub enum SmsObstacle { Sim, Carrier, Data }
    pub enum SmsEvent {
        Changed, Open, Update, Widgets, Prefs, LeaveCall, RingAction, Desk, Voice,
        VoiceFull, VoiceStopped, NetSms, Wake, ChatAction, SharedFiles
    }
}

wire! {
    pub struct SmsMember {
        pub address: String,
        pub group: Option<String>,
    }
    pub struct SmsMedia {
        pub image: bool,
        pub audio: bool,
        pub video: bool,
        pub sticker: bool,
        pub ending: String,
    }
    pub struct SmsHeld {
        pub id: i64,
        pub bytes: i64,
    }
    pub struct SmsPeerFlags {
        pub on:bool,
        pub warning:bool,
        pub friend:bool,
        pub offerable:bool,
    }
    pub struct SmsDeviceIds {
        pub id:Option<String>,
        pub others:Vec<String>,
    }
    pub struct SmsAccess {
        pub beside:bool,
        pub usable:bool,
    }
    pub struct SmsSource {
        pub remote:bool,
        pub standalone:bool,
        pub phone_texts:bool,
        pub own:bool,
        pub browser:bool,
        pub calls:bool,
        pub files:bool,
        pub wide:bool,
        pub system:String,
        pub native_android:bool,
    }
    pub struct SmsHost {
        pub texts:bool,
        pub paired:bool,
        pub network:bool,
        pub follows:bool,
        pub calls:bool,
        pub files:bool,
        pub computer:bool,
        pub android:bool,
        pub local:bool,
        pub screen:bool,
    }
}

calls! {
    now {
        /// None is a direct SMS. The empty id means a group without a safe destination.
        pub fn sms_google_group(people:Vec<SmsMember>) -> Option<String> {
            if people.iter().any(|p|gm_placeholder(&p.address)) {return Some(String::new())}
            let id=people.iter().find_map(|p|p.group.as_ref())?;
            Some(if people.iter().all(|p|p.group.as_ref()==Some(id)){id.clone()}else{String::new()})
        }
        pub fn sms_direct(addresses:Vec<&str>) -> bool {
            !addresses.into_iter().any(gm_placeholder)
        }
        pub fn sms_group_selected(id:&str) -> bool {
            !units::trim(id).is_empty()
        }
        pub fn sms_media(mime:&str, name:Option<&str>, heic:bool) -> SmsMedia {
            let name=name.unwrap_or_default();
            let untyped=mime.is_empty() || mime.ends_with("/octet-stream");
            let named=name.rsplit_once('.').map(|(_,ending)|ending.to_lowercase()).unwrap_or_default();
            let sound=name.rsplit_once('.').is_some_and(|(before,_)|!before.is_empty()) &&
                matches!(named.as_str(),"ogg"|"oga"|"opus"|"mp3"|"m4a"|"aac"|"wav"|"flac");
            let image=mime.starts_with("image/") || (untyped && file_type(name,"",heic).picture);
            let audio=mime.starts_with("audio/") || matches!(mime,"application/ogg"|"application/x-ogg") || (untyped && sound);
            let ending=if (2..=4).contains(&named.len()) && named.bytes().all(|b|b.is_ascii_alphanumeric()) {
                named
            } else {
                match mime {
                    "video/3gpp"|"audio/3gpp"=>"3gp",
                    "video/quicktime"=>"mov",
                    "video/webm"=>"webm",
                    "audio/amr"=>"amr",
                    _ if mime.starts_with("audio/")=>"m4a",
                    _=>"mp4"
                }.into()
            };
            let sticker=image && name.rsplit('/').next().is_some_and(|s|s.starts_with("ghost-sticker"));
            SmsMedia {image,audio,video:mime.starts_with("video/"),sticker,ending}
        }
        pub fn sms_obstacle(sim:bool, allowed:Option<bool>, data:Option<bool>) -> Option<SmsObstacle> {
            if !sim {Some(SmsObstacle::Sim)} else if allowed==Some(false) {Some(SmsObstacle::Carrier)}
            else if data==Some(false) {Some(SmsObstacle::Data)} else {None}
        }
        pub fn sms_access(default_app:bool, bridge:bool, sms:bool) -> SmsAccess {
            let beside=!default_app && bridge && sms;
            SmsAccess{beside,usable:default_app||beside}
        }
        pub fn sms_device_ids(id:Option<String>, others:Vec<String>) -> SmsDeviceIds {
            SmsDeviceIds {id:id.filter(|s|is_hex(s,32)),others:others.into_iter().filter(|s|is_hex(s,32)).collect()}
        }
        pub fn sms_peer_flags(state:&str,plain:i64,friend:&str,installed:bool,declined:bool) -> SmsPeerFlags {
            let on=state=="on";
            SmsPeerFlags{on,warning:on&&plain>0,friend:on&&friend=="yes",offerable:state=="none"&&installed&&!declined}
        }
        pub fn sms_small_video(width:i64,height:i64) -> bool {
            (1..480).contains(&width.min(height))
        }
        pub fn sms_host(source:SmsSource) -> SmsHost {
            let paired=source.remote && !source.standalone;
            let network=!paired || source.own;
            SmsHost {
                texts:!source.standalone || source.phone_texts,paired,network,follows:paired && !network,
                calls:!source.browser || source.calls,files:!source.browser || source.files,
                computer:source.remote && (source.wide || matches!(source.system.as_str(),"macos"|"windows"|"linux")),
                android:!source.remote && source.system=="android",
                local:!source.remote,screen:!source.remote && source.native_android,
            }
        }
        pub fn sms_record_voice(remote:bool,system:&str,linux:bool) -> bool {
            !remote || matches!(system,"macos"|"windows"|"ios") || (system=="linux" && linux)
        }
        /// The host subscribes once. Ignore incomplete action notifications and store-managed updates.
        pub fn sms_event(kind:&str,store:bool,action:bool,thread:bool) -> Option<SmsEvent> {
            use SmsEvent::*;
            Some(match kind {
                "changed"=>Changed,"open"=>Open,"update" if !store=>Update,"widgets"=>Widgets,"prefs"=>Prefs,
                "leaveCall"=>LeaveCall,"ringAction" if action=>RingAction,"desk"=>Desk,"voice"=>Voice,
                "voiceFull"=>VoiceFull,"voiceStopped"=>VoiceStopped,"netSms"=>NetSms,"wake"=>Wake,
                "chatAction" if action && thread=>ChatAction,"sharedFiles"=>SharedFiles,_=>return None,
            })
        }
        /// Provider-owned handles cannot survive a switch. Locally staged drafts may.
        pub fn sms_drop_handles(ids:Vec<i64>, changing:bool) -> Vec<i64> {
            if changing {return ids.into_iter().filter(|id|*id>0).collect()}
            let excess=ids.len().saturating_sub(40);
            ids.into_iter().take(excess).collect()
        }
        /// Keep the newest resolved part even if it alone exceeds the current budget.
        pub fn sms_trim_parts(parts:Vec<SmsHeld>, remote:bool, constrained:bool) -> Vec<i64> {
            let budget=match (remote,constrained) {(true,false)=>48,(false,true)=>8,_=>16} << 20;
            let mut held=0i64;
            parts.into_iter().rev().filter_map(|part| {
                let next=held.saturating_add(part.bytes);
                if held>0 && next>budget {Some(part.id)} else {held=next;None}
            }).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_or_verified_group() {
        let p = |group: Option<&str>| SmsMember { address: "B".into(), group: group.map(str::to_owned) };
        assert_eq!(sms_google_group(vec![p(None)]), None);
        assert_eq!(sms_google_group(vec![p(None), p(Some("id"))]), Some(String::new()));
        assert_eq!(sms_google_group(vec![p(Some("id")), p(Some("id"))]), Some("id".into()));
        assert!(!sms_direct(vec!["A", " user@RCS.GOOGLE.COM "]));
        assert!(!sms_group_selected("  "));
        assert!(!sms_group_selected("\u{feff} "));
        assert!(!sms_direct(vec!["group@rcs.google.com\u{feff}"]));
    }
    #[test]
    fn recorded_media_and_access() {
        assert!(sms_media("application/octet-stream", Some("a.OPUS"), false).audio);
        assert!(!sms_media("", Some(".ogg"), false).audio);
        assert!(sms_media("", Some("p/ghost-sticker1.png"), false).sticker);
        assert_eq!(sms_media("video/quicktime", Some("a.weird"), true).ending, "mov");
        assert_eq!(sms_media("video/3gpp", Some("a.WAV"), true).ending, "wav");
        assert_eq!(sms_obstacle(false, Some(false), Some(false)), Some(SmsObstacle::Sim));
        assert_eq!(sms_obstacle(true, Some(false), Some(false)), Some(SmsObstacle::Carrier));
        assert!(sms_access(false, true, true).beside);
        assert!(!sms_access(false, false, true).usable);
        assert!(!sms_access(true, true, true).beside);
        let id = "a1".repeat(16);
        assert_eq!(sms_device_ids(Some(id.to_uppercase()), vec![id.clone(), "bad".into(), id.clone()]).others, [id.clone(), id]);
        assert_eq!(sms_event("update", true, false, false), None);
        assert_eq!(sms_event("chatAction", false, true, false), None);
    }
    #[test]
    fn a_recent_file_survives_its_budget() {
        let parts = vec![SmsHeld { id: 1, bytes: 1 << 20 }, SmsHeld { id: 2, bytes: 9 << 20 }, SmsHeld { id: 3, bytes: 9 << 20 }];
        assert_eq!(sms_trim_parts(parts.clone(), false, true), [2, 1]);
        assert_eq!(sms_trim_parts(parts.clone(), false, false), [2]);
        assert!(sms_trim_parts(parts, true, false).is_empty());
        assert_eq!(sms_drop_handles(vec![-1, 0, 1], true), [1]);
        assert_eq!(sms_drop_handles((0..42).collect(), false), [0, 1]);
    }
}
