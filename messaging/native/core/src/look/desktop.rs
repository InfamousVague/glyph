//! The snapshot and the two files beside it. The host compares its maps locally so a changed
//! cursor never carries the rest of the account over the wire.
use crate::json::{Json, Map};
use crate::text::units;
use crate::{calls, json, patterns, wire};

patterns! {
    JOURNAL = r"^hangout_[^:]+(?::(?:vs|rs?|n|cx|t))?_v$";
    SUMMARY = r"^summary_[0-9]+$";
}

wire! {
    pub struct DeskChange {
        pub key:String,
        pub base:Option<String>,
        pub value:String,
        pub changed:bool,
    }
    pub struct DeskPatch { pub file:String, pub text:String }
    /// Default roots supplied by the operating system.
    pub struct DeskRoots<'a> {
        pub app_data: Option<&'a str>,
        pub home: Option<&'a str>,
        pub fallback: &'a str,
    }
    pub struct DeskPaths { pub data:String, pub cache:String, pub isolated:bool }
    pub struct PairSlots { pub replacing:bool, pub alternate:bool, pub account:String, pub link:String, pub old_account:String, pub old_link:String }
}

fn file(key: &str) -> Option<&'static str> {
    if matches!(
        key,
        "voice_read"
            | "voice_seen"
            | "read_out"
            | "friends_in"
            | "since_last"
            | "since_by"
            | "since_asks"
            | "since_done"
            | "fs_passed"
            | "relay_host_activity"
            | "analytics_queue"
    ) || key.starts_with("hub_room_at|")
        || JOURNAL.is_in(key)
    {
        return Some("marks");
    }
    if key == "fs_seen"
        || ["seen_env_", "map_summaries_", "tldr_summaries_", "tldr_week_", "summary_outbox_", "summary_inbox_"].iter().any(|s| key.starts_with(s))
        || SUMMARY.is_in(key)
    {
        return Some("activity");
    }
    None
}

fn went_back(key: &str, was: Option<&str>, now: &str) -> bool {
    let Some(was) = was.filter(|s| !s.is_empty() && *s != now) else { return false };
    if key == "since_last" || key.starts_with("hub_room_at|") {
        let cursor = |s: &str| {
            let n = units::trim(s);
            if let Some(hex) = n.strip_prefix("0x").or_else(|| n.strip_prefix("0X")) {
                u64::from_str_radix(hex, 16).unwrap_or(0) as i64
            } else {
                n.parse::<i64>().unwrap_or(0)
            }
        };
        return cursor(now) < cursor(was);
    }
    if key != "friends_in" {
        return false;
    }
    let first = now.split(',').next().unwrap_or_default();
    if first.is_empty() {
        return true;
    }
    let Some(at) = format!(",{was},").find(&format!(",{first},")) else {
        return true;
    };
    !format!("{now},").starts_with(&format!("{},", &was[at..]))
}

calls! {
    now {
        /// A deletion, a setting or an older cursor requires a whole snapshot. Marks always go before activity.
        pub fn desk_beside(revision:&str, removed:bool, changes:Vec<DeskChange>)->Option<Vec<DeskPatch>> {
            if removed {return None;}
            let mut patches=[("marks",false,Map::default()),("activity",false,Map::default())];
            for item in changes {
                let base=item.base.as_deref();
                let same=base==Some(&item.value);
                if !item.changed && same {continue;}
                let name=file(&item.key)?;
                if went_back(&item.key,base,&item.value) {return None;}
                let (_,moved,map)=&mut patches[usize::from(name=="activity")];
                *moved|=item.changed;
                if !same {map.0.push((item.key,item.value.into()));}
            }
            Some(patches.into_iter().filter(|(_,moved,_)|*moved).map(|(name,_,changes)| DeskPatch{
                file:name.into(), text:json!({"base":revision,"changes":changes}).to_string()
            }).collect())
        }
        /// A missing or stale overlay says nothing. A malformed paired activity file must stop the read.
        pub fn desk_overlay(text:&str,revision:&str,name:&str,strict:bool)->Option<String> {
            let item=Json::read(text)?;
            let base=item.get_str("base")?;
            if revision!=base {return strict.then(||"{}".into());}
            let mut valid=Map::default();
            for (k,v) in &item.get("changes")?.map()?.0 {
                if v.text().is_some() && (name.is_empty() || file(k)==Some(name)) {
                    valid.0.push((k.clone(),v.clone()));
                } else if strict {return None;}
            }
            Some(Json::Map(valid).to_string())
        }
        /// Whether the next write must fold the marks into the snapshot.
        pub fn desk_fold(marks:i64,record:i64,quitting:bool,marked:bool,torn:bool)->bool {
            torn || (quitting && (marked || marks>0)) || marks.saturating_mul(4)>record
        }
        /// The profile and cache roots. An explicit profile never shares the default cache.
        pub fn desk_paths(folder:Option<&str>,mac:bool,windows:bool,review:bool,local:bool,roots:DeskRoots<'_>)->DeskPaths {
            let DeskRoots { app_data, home, fallback } = roots;
            if let Some(path)=folder.filter(|s|!s.is_empty()) {
                return DeskPaths{data:path.into(),cache:format!("{path}/cache"),isolated:true};
            }
            let name=if mac && review {"Uplink Review"} else if local {"Ghost Messaging Local"} else {"Ghost Messaging"};
            let data=if let Some(root)=app_data.filter(|_|windows) {format!("{root}\\{name}")} else {
                format!("{}/Library/Application Support/{name}",home.unwrap_or(fallback))
            };
            let cache=super::host::desk_mac_cache(mac,home).unwrap_or_else(||format!("{data}/cache"));
            DeskPaths{data,cache,isolated:false}
        }
        /// Stage a change in the unused slots. Only after the rename may the host discard the old pair.
        pub fn desk_slots(prior:bool,inline:bool,linked:bool,alternate:bool)->PairSlots {
            let replacing=prior && (!inline || linked);
            let other=replacing && !alternate;
            let slot=|alt:bool| if alt { ("pairing-key-next".to_owned(),"pairing-link-next".to_owned()) } else { ("pairing-key".to_owned(),"pairing-link".to_owned()) };
            let (account,link)=slot(other);
            let (old_account,old_link)=slot(!other);
            PairSlots{replacing,alternate:other,account,link,old_account,old_link}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_profiles_never_share_the_default_cache() {
        let roots = DeskRoots { app_data: Some("C:\\Data"), home: None, fallback: "tmp" };
        let default = desk_paths(None, false, true, false, false, roots.clone());
        assert_eq!(default.data, "C:\\Data\\Ghost Messaging");
        assert!(!default.isolated);
        let custom = desk_paths(Some("profile"), false, true, false, false, roots);
        assert_eq!(custom, DeskPaths { data: "profile".into(), cache: "profile/cache".into(), isolated: true });
    }
    #[test]
    fn snapshots_and_overlays() {
        let cases = Json::read(include_str!("../../vectors/desktop_marks_v1.json")).unwrap();
        for case in cases.list().unwrap() {
            let [base, kept, now, want] = case.list().unwrap() else { panic!() };
            let removed = base.members().iter().chain(kept.members()).any(|(key, _)| now.get(key).is_none());
            let changes = now
                .members()
                .iter()
                .map(|(k, v)| DeskChange { key: k.clone(), base: base.get_text(k), value: v.str().unwrap().into(), changed: kept.get(k) != Some(v) })
                .collect();
            let got = desk_beside("abc", removed, changes).map(|files| Json::Map(Map(files.into_iter().map(|f| (f.file, f.text.into())).collect())));
            assert_eq!(&got.unwrap_or_default(), want);
        }
    }
    #[test]
    fn a_partial_write_needs_a_new_snapshot() {
        assert!(desk_fold(0, 100, false, false, true));
        assert!(!desk_fold(25, 100, false, true, false));
        let raw = r#"{"base":"a","changes":{"fs_seen":"x","theme":"a"}}"#;
        assert_eq!(desk_overlay(raw, "a", "activity", true), None);
        assert_eq!(desk_overlay(raw, "b", "activity", true).as_deref(), Some("{}"));
        assert_eq!(desk_overlay(raw, "a", "activity", false).as_deref(), Some(r#"{"fs_seen":"x"}"#));
        assert_eq!(desk_slots(true, false, true, false).account, "pairing-key-next");
        assert_eq!(desk_slots(true, false, true, true).account, "pairing-key");
        assert!(!desk_slots(true, true, false, false).replacing);
    }
}
