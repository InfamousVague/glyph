//! A host's settings, the other relays it has paired with and the display of their counters.
use super::number;
use crate::json::{Json, Map};
use crate::text::units;
use crate::{calls, json, wire};

pub(super) const EVENTS: usize = 50;

wire! {
    pub struct HostCircleNote {
        pub room: String,
        pub name: String,
        pub members: i64,
        pub owner: String,
        pub mine: bool,
        pub rooms: Vec<String>,
    }
    pub struct HostEvent {
        pub at: i64,
        pub event: String,
        pub circle: Option<String>,
    }
    pub struct RelayPeer {
        pub relay:String,
        pub label:String,
        pub via:String,
    }
    pub struct HostTransfer {
        pub mine:bool,
        pub settings:String,
        pub pass:Option<String>,
        pub at:i64,
    }
    pub struct HostDrive {
        pub mount:String,
        pub path:String,
        pub total:i64,
        pub free:i64,
        pub own:bool,
        pub kept:i64,
    }
    pub struct HostSnapshot {
        pub on:bool,
        pub state:String,
        pub problem:Option<String>,
        pub since:Option<i64>,
        pub via:String,
        pub drives:Vec<HostDrive>,
        pub drive:Option<HostDrive>,
    }
}

fn transfer(raw: &str, side: &str) -> Option<HostTransfer> {
    let j = Json::read(raw)?;
    if !j.get("v")?.is_one() {
        return None;
    }
    let to = j.get_str("to")?;
    if !matches!((j.get_str("from")?, to), ("app", "window") | ("window", "app")) {
        return None;
    }
    let settings = j.get("settings")?;
    if settings.map()?.0.iter().any(|(_, x)| x.text().is_none()) {
        return None;
    }
    let pass = match j.get("pass") {
        None => None,
        Some(p) => Some(p.text().filter(|s| !units::trim(s).is_empty())?.into_owned()),
    };
    let mine = side == to;
    let at = if mine { j.get("at")?.int()? } else { 0 };
    Some(HostTransfer { mine, at, settings: settings.to_string(), pass })
}

fn peers(raw: &str) -> Vec<RelayPeer> {
    let j = Json::read(raw).unwrap_or_default();
    j.list()
        .unwrap_or_default()
        .iter()
        .filter_map(|p| Some(RelayPeer { relay: p.get_text("relay")?, label: p.get_text("label")?, via: p.get_text("via").unwrap_or_default() }))
        .collect()
}

pub(super) fn chosen(raw: &str) -> Vec<String> {
    let j = Json::read(raw).unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    j.list().unwrap_or_default().iter().filter_map(Json::text).filter(|s| seen.insert(s.clone())).map(|s| s.into_owned()).collect()
}

const LATEST: i64 = 8_640_000_000_000_000;

fn stats(j: &Json) -> String {
    let mut m = Map::default();
    for key in [
        "up",
        "down",
        "monthUp",
        "monthDown",
        "monthCap",
        "messages",
        "files",
        "hops",
        "history",
        "given",
        "historyBytes",
        "filesBytes",
        "heldBytes",
        "hopsNow",
        "hopsAll",
        "connections",
    ] {
        m.set(key, j.get(key).and_then(number).unwrap_or(0));
    }
    for key in ["resets", "oldestKept", "driveFree", "driveTotal"] {
        if let Some(n) = j.get(key).filter(|v| v.real().is_some()) {
            let value = number(n).unwrap_or(0);
            if !matches!(key, "resets" | "oldestKept") || value <= LATEST {
                m.set(key, value);
            }
        }
    }
    m.set("month", j.get_str("month").unwrap_or(""));
    for key in ["diskLow", "capped"] {
        m.set(key, j.get(key).and_then(Json::bool).unwrap_or(false));
    }
    for key in ["minute", "hour", "day"] {
        let points = j
            .get(key)
            .and_then(Json::list)
            .unwrap_or_default()
            .iter()
            .take(1000)
            .filter_map(|p| {
                let [x, y] = p.list()? else { return None };
                Some(Json::List(vec![x.whole()?.into(), y.whole()?.into()]))
            })
            .collect::<Vec<_>>();
        m.set(key, points);
    }
    for key in ["diskByRoom", "trafficByRoom"] {
        let entries =
            j.get(key).map(Json::members).unwrap_or_default().iter().take(5000).filter_map(|(k, v)| Some((k.clone(), v.whole()?.into()))).collect();
        m.set(key, Map(entries));
    }
    Json::from(m).to_string()
}

fn drive(j: &Json, local: Option<(&str, i64)>) -> Option<HostDrive> {
    let (mount, path, own, kept) = if let Some((path, kept)) = local {
        (j.get_text("mount").unwrap_or_default(), path.to_owned(), true, kept)
    } else {
        let own = j.get("own").and_then(Json::bool) == Some(true);
        let path = j.get_text("path")?;
        (j.get_text("mount")?, if own { String::new() } else { path }, own, j.get("kept").and_then(Json::whole).unwrap_or(0))
    };
    Some(HostDrive { mount, path, own, kept, total: j.get("total")?.whole()?, free: j.get("free")?.whole()? })
}

fn notes(raw: &str) -> Option<Vec<HostCircleNote>> {
    let record = Json::read(raw)?;
    record
        .get("circles")?
        .list()?
        .iter()
        .map(|c| {
            let note = HostCircleNote {
                room: c.get_text("room")?,
                name: c.get_text("name").unwrap_or_default(),
                owner: c.get_text("owner").unwrap_or_default(),
                members: c.get("members").and_then(Json::whole).unwrap_or(0),
                mine: c.get("mine").and_then(Json::bool) == Some(true),
                rooms: c.get("rooms").and_then(Json::list).unwrap_or_default().iter().filter_map(|r| r.text().map(|s| s.into_owned())).collect(),
            };
            Some(note)
        })
        .collect()
}

fn activity(j: &Json) -> Option<HostEvent> {
    let at = j.get("at")?.int()?;
    let event = j.get_text("e")?;
    if !(-LATEST..=LATEST).contains(&at)
        || !matches!(
            event.as_str(),
            "started"
                | "paused"
                | "capReached"
                | "monthStarted"
                | "diskLow"
                | "diskOk"
                | "limitsChanged"
                | "circleOn"
                | "circleOff"
                | "offNetwork"
                | "backOnNetwork"
        )
    {
        return None;
    }
    Some(HostEvent { at, event, circle: j.get_text("c") })
}

calls! {
    now {
        pub fn hosting_notes(raw:&str)->Vec<HostCircleNote>{notes(raw).unwrap_or_default()}
        pub fn hosting_note(circles:Vec<HostCircleNote>,chosen:Vec<String>)->String{
            let chosen=chosen.into_iter().collect::<std::collections::HashSet<_>>();
            let selected=circles.into_iter().filter(|c|chosen.contains(&c.room)).map(|mut c|{
                c.rooms.sort_by(|a,b|units::order(a,b));
                let rooms=Json::List(c.rooms.into_iter().map(Json::from).collect());
                json!({"room":c.room,"name":c.name,"members":c.members,"owner":c.owner,"mine":c.mine,"rooms":rooms})
            }).collect::<Vec<_>>();
            json!({"v":1,"circles":selected}).to_string()
        }
        pub fn hosting_activity(raw:&str)->Vec<HostEvent>{
            Json::read(raw).unwrap_or_default().list().unwrap_or_default().iter().filter_map(activity).collect()
        }
        pub fn hosting_log_entries(entries:Vec<HostEvent>)->String{
            Json::List(entries.into_iter().take(EVENTS).map(|e|json!({"at":e.at,"e":e.event}).and("c",e.circle)).collect()).to_string()
        }
        pub fn hosting_append_activity(raw:&str,entry:HostEvent)->String{
            let mut entries=hosting_activity(raw);
            entries.insert(0,entry);
            hosting_log_entries(entries)
        }
        pub fn hosting_receive(raw:&str,side:&str,choices_only:bool)->Option<HostTransfer>{
            let mut result=transfer(raw,side)?;
            if result.mine && choices_only {
                let settings=Json::read(&result.settings)?;
                let mut moved=Map::default();
                for key in super::runtime::hosting_moved_keys(){
                    if let Some(value)=settings.get(&key){moved.set(&key,value.clone())}
                }
                result.settings=Json::from(moved).to_string();
            }
            Some(result)
        }
        pub fn hosting_give(side:&str,at:i64,settings:&str,pass:Option<&str>)->Option<String>{
            let to=match side {"app"=>"window","window"=>"app",_=>return None};
            let mut item=json!({"v":1,"from":side,"to":to,"at":at,"settings":Json::read(settings)?}).into_map();
            if let Some(secret)=pass.filter(|s|!s.is_empty()){item.set("pass",secret)}
            Some(Json::from(item).to_string())
        }
        pub fn hosting_peers(raw:&str)->Vec<RelayPeer>{peers(raw)}
        pub fn hosting_peer(raw:&str,relay:&str,label:Option<&str>,via:&str)->String{
            let mut all=peers(raw);
            all.retain(|p|p.relay!=relay);
            if let Some(label)=label {all.push(RelayPeer{relay:relay.to_owned(),label:label.to_owned(),via:via.to_owned()});}
            Json::List(all.into_iter().map(|p|{
                let mut m=json!({"relay":p.relay,"label":p.label}).into_map();
                if !p.via.is_empty(){m.set("via",p.via)}
                Json::from(m)
            }).collect()).to_string()
        }
        pub fn hosting_circles(raw:&str)->Vec<String>{chosen(raw)}
        pub fn hosting_choose(raw:&str,room:&str,on:bool)->String{
            let mut all=chosen(raw);
            if on && !all.iter().any(|r| r==room){all.push(room.to_owned())}
            if !on {all.retain(|r|r!=room)}
            Json::List(all.into_iter().map(Json::from).collect()).to_string()
        }
        pub fn hosting_stats(raw:&str)->String{stats(&Json::read(raw).unwrap_or_default())}
        pub fn hosting_snapshot(raw:&str, path:&str, used:i64)->HostSnapshot{
            let j=Json::read(raw).unwrap_or_default();
            let on=j.get("on").and_then(Json::bool)==Some(true);
            let state=j.get_str("state").filter(|s|matches!(*s,"off"|"starting"|"up"|"failed")).unwrap_or(if on{"up"}else{"off"}).to_owned();
            HostSnapshot {
                on,state,problem:j.get_text("problem"),since:j.get("since").and_then(Json::int).filter(|at|(-LATEST..=LATEST).contains(at)),
                via:j.get_str("via").filter(|s|matches!(*s,"off"|"linking"|"stays"|"linkedOnly"|"refused"|"down")).unwrap_or("off").to_owned(),
                drives:j.get("drives").and_then(Json::list).unwrap_or_default().iter().filter_map(|v|drive(v,None)).collect(),
                drive:j.get("drive").and_then(|v|drive(v,Some((path,used)))),
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unrepresentable_relay_times_do_not_break_the_dashboard() {
        let raw = json!({"since":-LATEST-1,"resets":LATEST+1,"oldestKept":LATEST,"driveTotal":LATEST+1});
        let shown = Json::read(&stats(&raw)).unwrap();
        assert!(shown.get("resets").is_none());
        assert_eq!(shown.get("oldestKept").and_then(Json::int), Some(LATEST));
        assert_eq!(shown.get("driveTotal").and_then(Json::int), Some(LATEST + 1));
        assert!(hosting_snapshot(&raw.to_string(), "", 0).since.is_none());
    }
    #[test]
    fn malformed_transfers_do_not_clear_a_pass() {
        let r = r#"{"v":1,"to":"app","from":"window","at":9,"settings":{"on":"yes"},"pass":"kept"}"#;
        assert!(transfer(r, "app").unwrap().mine);
        assert!(!transfer(r, "window").unwrap().mine);
        assert!(transfer(&r.replace("kept", "   "), "app").is_none());
        assert!(transfer(&r.replace("window", "app"), "app").is_none());
        assert!(transfer(&r.replace("\"yes\"", "1"), "app").is_none());
    }
    #[test]
    fn stats_keep_paired_samples_and_clamp_counts() {
        let r = Json::read(r#"{"up":-3,"minute":[[1,5],[4],false],"driveFree":-1}"#).unwrap();
        let j = Json::read(&stats(&r)).unwrap();
        assert_eq!(j.get("up").and_then(Json::int), Some(0));
        assert_eq!(j.get("minute").unwrap().to_string(), "[[1,5]]");
        assert!(j.get("driveTotal").is_none());
    }
}
