//! How the app runs a relay on this device. The host opens files, doors, sockets and platform services.
pub(crate) mod adapter;
pub(crate) mod control;
pub(crate) mod device;
pub(crate) mod kept;
pub(crate) mod manage;
pub(crate) mod runtime;
pub(crate) mod screen;

use crate::json::{Json, Map};
use crate::text::units;
use crate::{calls, json, names, wire};

const GB: i64 = 1_000_000_000;
const HISTORY_MOST: i64 = 100 * GB;
const HELD_MOST: i64 = 50 * GB;

wire! {
    pub struct HostWeight {
        pub room: String,
        pub weight: i64,
    }
    pub struct HostingLimits {
        pub disk: i64,
        pub up: i64,
        pub down: i64,
        pub month: i64,
        pub reset_day: i64,
        pub wifi_only: bool,
        pub drive: String,
        pub direct_when_down: bool,
        pub public: bool,
        pub storage_pay: bool,
        pub shares: Vec<HostWeight>,
    }
    pub struct HostingBudget {
        pub history: i64,
        pub held: i64,
        pub files: i64,
        pub shares: Vec<i64>,
    }
    pub struct HostingOptions {
        pub quick: String,
        pub lan: String,
        pub live: Option<String>,
        pub saved: String,
        pub current: String,
        pub shared: bool,
        pub public: bool,
        pub handed_away: bool,
        pub direct_when_down: bool,
        pub built: bool,
        pub direct_on: bool,
        pub route_on: bool,
    }
    pub struct HostingRoutes {
        pub circles_only: bool,
        pub direct: bool,
    }
    pub struct HostCapacity { pub own:bool, pub free:i64, pub total:i64 }
    pub struct HostSetup {
        pub configured:bool, pub elsewhere:bool, pub file:Option<bool>, pub drives:Option<Vec<HostCapacity>>,
        pub enabled:bool, pub id:Option<String>, pub phone:bool,
    }
    pub struct HostPreference { pub key:String, pub value:String }
    pub struct HostLimitsChange { pub change:HostAdjustment, pub event:Option<String> }
    pub struct HostSetupPlan {
        pub stage:HostPreparation,
        pub limits:Option<HostingLimits>,
        pub choices:Vec<HostPreference>,
    }
}

names! {
    pub enum HostPreparation { Configured, Elsewhere, InspectFile, CheckLimits, InspectDrive, NoSpace, Existing, Fresh }
    pub enum HostAdjustment { Same, Traffic, Direct, Restart }
}

fn number(v: &Json) -> Option<i64> {
    if v.real().is_some_and(|n| n.is_finite() && n >= 0.0) { v.whole() } else { None }
}

fn weights(v: &Json) -> Vec<HostWeight> {
    let mut out = v.members().iter().filter_map(|(k, n)| Some(HostWeight { room: k.clone(), weight: number(n)? })).collect::<Vec<_>>();
    out.sort_by(|a, b| units::order(&a.room, &b.room));
    out
}

fn limits(text: &str) -> Option<HostingLimits> {
    let j = Json::read(text)?;
    let read = |key: &str| j.get(key).and_then(number);
    let flag = |key: &str| j.get(key).and_then(Json::bool) == Some(true);
    let disk = read("disk")?;
    let reset_day = read("resetDay")?;
    if !j.get("v")?.is_one() || disk < GB || !(1..=28).contains(&reset_day) {
        return None;
    }
    Some(HostingLimits {
        disk,
        reset_day,
        up: read("up")?,
        down: read("down")?,
        month: read("month")?,
        wifi_only: flag("wifiOnly"),
        drive: j.get_text("drive").unwrap_or_default(),
        direct_when_down: flag("directWhenDown"),
        public: flag("public"),
        storage_pay: flag("storagePay"),
        shares: j.get("shares").map(weights).unwrap_or_default(),
    })
}

fn encode(l: &HostingLimits) -> String {
    let mut shares = Map::default();
    for w in &l.shares {
        shares.set(&w.room, w.weight);
    }
    let mut j = json!({"v":1,"disk":l.disk,"up":l.up,"down":l.down,"month":l.month,"resetDay":l.reset_day,
        "wifiOnly":l.wifi_only,"drive":l.drive.as_str(),"directWhenDown":l.direct_when_down,"public":l.public,
        "shares":Json::from(shares).sorted()})
    .into_map();
    if l.storage_pay {
        j.set("storagePay", true);
    }
    Json::from(j).to_string()
}

fn divide(disk: i64, weights: &[i64]) -> Vec<i64> {
    let sum = weights.iter().map(|n| i128::from((*n).max(0))).sum::<i128>();
    if sum == 0 {
        return vec![0; weights.len()];
    }
    let mut out = weights.iter().map(|w| (i128::from(disk.max(0)) * i128::from((*w).max(0)) / sum) as i64).collect::<Vec<_>>();
    let unclaimed = disk.max(0) - out.iter().sum::<i64>();
    if let Some(i) = weights.iter().position(|w| *w > 0) {
        out[i] += unclaimed;
    }
    out
}

fn budget(disk: i64, weights: &[i64]) -> HostingBudget {
    let disk = disk.max(0);
    let history = (disk / 5).min(HISTORY_MOST);
    let held = (disk / 10).min(HELD_MOST);
    HostingBudget { history, held, files: disk - history - held, shares: divide(disk, weights) }
}

fn public_disk(raw: &Json) -> i64 {
    let total = raw.get("disk").and_then(Json::int).filter(|n| *n > 0).unwrap_or(1 << 30);
    if let Some(shares) = raw.get("shares").and_then(Json::map).filter(|m| !m.0.is_empty()) {
        let weight = |v: &Json| v.real().filter(|w| *w >= 0.0).unwrap_or(1.0);
        let all = shares.0.iter().map(|(_, v)| weight(v)).sum::<f64>();
        let mine = shares.get("public").map(weight);
        let sum = all + if mine.is_none() { 1.0 } else { 0.0 };
        return if sum > 0.0 { (total as f64 * mine.unwrap_or(1.0) / sum).floor() as i64 } else { 0 };
    }
    (i128::from(total) * 70 / 200) as i64
}

fn prepare(s: &HostSetup) -> HostPreparation {
    use HostPreparation::*;
    // Re-check these after every asynchronous operation. A user can configure
    // the relay or transfer it while a drive is being inspected.
    if s.configured {
        return Configured;
    }
    if s.elsewhere {
        return Elsewhere;
    }
    match s.file {
        None => return InspectFile,
        Some(true) => return CheckLimits,
        Some(false) => {}
    }
    let Some(drives) = &s.drives else { return InspectDrive };
    if let Some(d) = drives.iter().find(|d| d.own)
        && (d.free < GB || i128::from(d.free) * 20 <= i128::from(d.total))
    {
        return NoSpace;
    }
    if !s.enabled && s.id.is_none() { Fresh } else { Existing }
}

calls! {
    now {
        pub fn hosting_limits(text:&str) -> Option<HostingLimits> { limits(text) }
        pub fn hosting_write(limits:HostingLimits) -> String { encode(&limits) }
        pub fn hosting_weights(text:&str) -> Vec<HostWeight> { Json::read(text).as_ref().map(weights).unwrap_or_default() }
        pub fn hosting_budget(disk:i64,weights:Vec<i64>) -> HostingBudget { budget(disk,&weights) }
        pub fn hosting_allocation(disk:i64,shares:Vec<HostWeight>,keys:Vec<String>) -> Vec<i64> {
            let by_key=shares.into_iter().map(|s|(s.room,s.weight)).collect::<std::collections::HashMap<_,_>>();
            divide(disk,&keys.iter().map(|k|by_key.get(k).copied().unwrap_or(runtime::DEFAULTS.missing_weight)).collect::<Vec<_>>())
        }
        pub fn hosting_public_disk(text:&str) -> i64 { public_disk(&Json::read(text).unwrap_or(Json::Null)) }
        pub fn hosting_share(text:&str,on:bool) -> String {
            let mut m=Json::read(text).filter(|v|!v.members().is_empty()).unwrap_or_else(||json!({
                "v":1,"disk":1_i64<<30,"up":0,"down":0,"month":0,"resetDay":1,"wifiOnly":false,"drive":""
            })).into_map();
            m.set("public",on);
            Json::from(m).to_string()
        }
        pub fn hosting_routes(state:HostingOptions) -> HostingRoutes {
            let quick=state.quick=="on";
            let lan=control::hosting_enabled(control::HostSetting::Lan,&state.lan);
            let id=state.live.or_else(||control::hosting_saved_id(&state.saved));
            let direct=state.built && (!quick || state.direct_when_down) && (state.direct_on || state.route_on);
            let circles_only=quick && !lan && !state.shared && !state.public && !state.handed_away && !runtime::owns(id.as_deref(),Some(&state.current));
            HostingRoutes{circles_only,direct}
        }
        pub fn hosting_quick(phone:bool)->HostingLimits {
            HostingLimits{
                disk:GB,up:1_000_000,down:1_000_000,month:100*GB,reset_day:1,wifi_only:phone,
                drive:String::new(),direct_when_down:false,public:false,storage_pay:false,shares:vec![],
            }
        }
        pub fn hosting_prepare(input:HostSetup) -> HostSetupPlan {
            use HostPreparation::*;
            let stage=prepare(&input);
            let limits=matches!(stage,Existing|Fresh).then(||hosting_quick(input.phone));
            let choices=if stage==Fresh {
                [("relay_host_quick","on"),("relay_host_lan","off"),("relay_host_place","off")]
                    .into_iter().map(|(key,value)|HostPreference{key:key.into(),value:value.into()}).collect()
            } else { vec![] };
            HostSetupPlan{stage,limits,choices}
        }
        pub fn hosting_adjust(before:Option<HostingLimits>, after:HostingLimits, running:bool, metered:bool, quick:&str) -> HostLimitsChange {
            use HostAdjustment::*;
            let change=match before.as_ref(){
                Some(l) if encode(l)==encode(&after)=>Same,
                old if running && (!metered || old.is_none_or(|l|l.disk!=after.disk || l.drive!=after.drive))=>Restart,
                old if running && quick=="on" && old.is_none_or(|l|l.direct_when_down!=after.direct_when_down)=>Direct,
                _=>Traffic,
            };
            let event=(change!=Same && before.is_some()).then(||"limitsChanged".to_owned());
            HostLimitsChange{change,event}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rounding_goes_to_first_nonzero_share() {
        assert_eq!(divide(10, &[0, 1, 1, 1]), [0, 4, 3, 3]);
        assert_eq!(divide(123, &[0, 0]), [0, 0]);
        assert_eq!(divide(i64::MAX, &[1, 2, 3]).iter().sum::<i64>(), i64::MAX);
        let b = budget(1_000 * GB, &[]);
        assert_eq!((b.history, b.held, b.files), (100 * GB, 50 * GB, 850 * GB));
    }
    #[test]
    fn quick_relays_do_not_make_direct_or_public_offers_without_the_hosts_choice() {
        let data = Json::read(include_str!("../../vectors/host_lifecycle_v1.json")).unwrap();
        for row in data.get("routes").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let saved = "a".repeat(32);
            let routes = hosting_routes(HostingOptions {
                quick: r[0].str().unwrap().to_owned(),
                lan: r[1].str().unwrap().to_owned(),
                live: None,
                current: if r[2].bool() == Some(true) { format!("ghost-relay://{saved}") } else { String::new() },
                saved,
                direct_when_down: r[3].bool().unwrap(),
                shared: r[4].bool().unwrap(),
                public: false,
                handed_away: false,
                built: true,
                direct_on: false,
                route_on: true,
            });
            assert_eq!(json!([routes.circles_only, routes.direct]), Json::List(r[5..].to_vec()));
        }
    }

    #[test]
    fn an_unreadable_record_is_not_a_new_relay() {
        let data = Json::read(include_str!("../../vectors/host_lifecycle_v1.json")).unwrap();
        for row in data.get("setup").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let drives = r[3]
                .bool()
                .unwrap()
                .then(|| r[4].int().map(|free| HostCapacity { own: true, free, total: r[5].int().unwrap() }).into_iter().collect());
            let plan = hosting_prepare(HostSetup {
                configured: r[0].bool().unwrap(),
                elsewhere: r[1].bool().unwrap(),
                file: r[2].bool(),
                drives,
                enabled: r[6].bool().unwrap(),
                id: r[7].str().map(str::to_owned),
                phone: true,
            });
            assert_eq!(Some(plan.stage), HostPreparation::named(r[8].str().unwrap()));
            if plan.stage == HostPreparation::Fresh {
                assert!(plan.limits.unwrap().wifi_only);
                let mut choices = Map::default();
                for choice in plan.choices {
                    choices.set(&choice.key, choice.value);
                }
                assert_eq!(Json::from(choices), *data.get("defaults").unwrap());
            } else {
                assert!(plan.choices.is_empty());
            }
        }
    }
    #[test]
    fn limits_reopen_in_order_with_zero_weights_intact() {
        let text = r#"{"v":1,"disk":1000000000,"up":0,"down":0,"month":0,"resetDay":28,"wifiOnly":true,"drive":"","directWhenDown":false,"public":true,"shares":{"a":0,"b":3},"storagePay":true}"#;
        assert_eq!(encode(&limits(text).unwrap()), text);
        assert!(limits(&text.replace(":28", ":29")).is_none());
    }
}
