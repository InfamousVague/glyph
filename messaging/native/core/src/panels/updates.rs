//! Polling intervals, pending requests and the results each page still accepts.
use crate::{calls, text::units, wire};
use std::collections::HashSet;

wire! {
    pub struct PanelTiming {
        pub team:u32,
        pub review:u32,
        pub paired:u32,
        pub connection:u32,
        pub status:u32,
    }
    pub struct PanelPair {
        pub poll:bool,
        pub pair:bool,
        pub unpair:bool,
        pub paired:bool,
        pub finish:bool,
        pub qr:Option<String>,
    }
    pub struct PanelTrial {
        pub text:String,
        pub sender:String,
    }
    pub struct PanelReportRows {
        pub open:Vec<u32>,
        pub done:Vec<u32>,
    }
    pub struct PanelConnections {
        pub shown:Vec<u32>,
        pub visible:u32,
    }
    pub struct PanelConnection {
        pub hidden:bool,
        pub forgotten:bool,
    }
    pub struct PanelFileTime {
        pub room:Option<String>,
        pub files:bool,
        pub time:i64,
    }
    pub struct PanelReference {
        pub provider:String,
        pub chat:String,
        pub message:String,
        pub at:i64,
    }
    pub struct PanelCall {
        pub id:String,
        pub room:String,
    }
    pub struct PanelChangePlan {
        pub listen:bool,
        pub selected:Vec<u32>,
    }
}

calls! {
    now {
        pub fn panel_timing()->PanelTiming{
            PanelTiming{team:45_000,review:40_000,paired:1000,connection:30_000,status:200}
        }
        pub fn panel_sync_tick(tick:u32)->Option<u32>{
            (tick<=5||tick.is_multiple_of(5)).then_some(tick/5)
        }
        pub fn panel_home_delay(immediate:bool)->u32{if immediate{0}else{650}}
        pub fn panel_story_delay(reading:bool,waited:bool)->Option<u32>{(reading&&!waited).then_some(900)}
        pub fn panel_music_tick(playing:bool)->Option<u32>{playing.then_some(1000)}
        pub fn panel_pair(paired:bool,qr:Option<&str>,room:bool,opening:bool,signing:bool,unpairing:bool)->PanelPair{
            PanelPair{
                poll:!opening&&!signing&&!unpairing,pair:!opening&&!signing&&!paired,unpair:!unpairing&&paired,
                paired,finish:room&&paired,qr:qr.filter(|_|room&&!paired).map(str::to_owned),
            }
        }
        pub fn panel_reports(flags:Vec<bool>)->PanelReportRows{
            let mut out=PanelReportRows{open:Vec::new(),done:Vec::new()};
            for (i,done) in flags.into_iter().enumerate(){
                if done {out.done.push(i as u32)}else{out.open.push(i as u32)}
            }
            out
        }
        pub fn panel_trial(input:&str,from:&str)->Option<PanelTrial>{
            let text=units::trim(input);
            let from=units::trim(from);
            (!text.is_empty()).then(||PanelTrial{text:text.into(),sender:if from.is_empty(){"72975"}else{from}.into()})
        }
        pub fn panel_connections(rows:Vec<PanelConnection>,hidden:bool)->PanelConnections{
            let mut out=PanelConnections{shown:Vec::new(),visible:0};
            for (i,r) in rows.into_iter().enumerate(){
                let visible=!r.hidden&&!r.forgotten;
                if visible{out.visible+=1;}
                if visible||hidden{out.shown.push(i as u32);}
            }
            out
        }
        /// The recording window includes the first instant and excludes its end.
        pub fn panel_during(files:Vec<PanelFileTime>,room:&str,start:i64,seconds:i64)->Vec<u32>{
            let end=start.saturating_add(seconds.saturating_mul(1_000_000));
            files.into_iter().enumerate().filter_map(|(i,f)|{
                (f.files&&f.room.as_deref()==Some(room)&&f.time>=start&&f.time<end).then_some(i as u32)
            }).collect()
        }
        pub fn panel_reference_plan(
            allowed:Vec<PanelReference>, references:Vec<PanelReference>, spaces:Vec<&str>, recordings:Vec<PanelCall>,
            supported:bool, now:i64, hours:i64
        )->PanelChangePlan{
            let listen=!spaces.is_empty()&&supported&&references.iter().any(|r|r.provider=="call");
            let calls:HashSet<_>=recordings.into_iter().filter(|r|listen&&spaces.contains(&r.room.as_str())).map(|r|r.id).collect();
            let allowed:HashSet<_>=allowed.into_iter().map(|r|(r.provider,r.chat,r.message)).collect();
            let hours=if hours==0{24}else{hours};
            let since=now.saturating_sub(hours.saturating_mul(3_600_000));
            let selected=references.into_iter().enumerate().filter_map(|(i,r)|{
                let saved=r.provider=="call"&&calls.contains(&r.chat)&&r.at>=since;
                (saved||allowed.contains(&(r.provider,r.chat,r.message))).then_some(i as u32)
            }).collect();
            PanelChangePlan{listen,selected}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        json,
        json::Json,
        packs::browse::{ShelfShot, plugin_shots, plugin_support_mail},
    };
    fn indexes(v: Vec<u32>) -> Json {
        Json::from(v.into_iter().map(i64::from).collect::<Vec<_>>())
    }

    #[test]
    fn filters_and_timers() {
        let cases = Json::read(include_str!("../../vectors/panel_updates_v1.json")).unwrap();
        for case in cases.list().unwrap() {
            let r = case.list().unwrap();
            let bit = |n: i64| r[1].int().unwrap() & n != 0;
            let got = match r[0].str().unwrap() {
                "trial" => Json::from(panel_trial(r[1].str().unwrap(), r[2].str().unwrap()).map(|p| json!([p.text, p.sender]))),
                "pair" => {
                    let plan = panel_pair(bit(8), Some("abc"), bit(16), bit(1), bit(2), bit(4));
                    json!([plan.poll, plan.pair, plan.unpair, plan.finish, plan.qr.is_some()])
                }
                "visible" => {
                    let rows = (0..4).map(|i| PanelConnection { hidden: i & 1 != 0, forgotten: i & 2 != 0 }).collect();
                    indexes(panel_connections(rows, r[1].bool().unwrap()).shown)
                }
                "pictures" => {
                    let names = r[1].list().unwrap().iter().map(|v| v.str().unwrap().to_owned()).collect();
                    let asked =
                        ["first", "bad", "r"].into_iter().map(|id| ShelfShot { key: id.into(), done: id != "first", available: id == "r" }).collect();
                    let out = plugin_shots(names, asked);
                    json!([out.shown, out.request, i64::from(out.pending)])
                }
                "mail" => Json::from(plugin_support_mail(r[1].str().unwrap())),
                "reports" => {
                    let p = panel_reports(r[1].list().unwrap().iter().map(|v| v.bool().unwrap()).collect());
                    json!([indexes(p.open), indexes(p.done)])
                }
                "tick" => Json::from(panel_sync_tick(r[1].int().unwrap() as u32).map(i64::from)),
                "during" => {
                    let files = [("a", 0), ("b", 1), ("a", 2), ("b", 3), ("a", 4), ("a", 6)]
                        .into_iter()
                        .map(|(id, at)| PanelFileTime { room: Some(id.into()), time: at * 1_000_000, files: true })
                        .collect();
                    indexes(panel_during(files, "a", r[1].int().unwrap() * 1_000_000, 2))
                }
                _ => panic!("{case}"),
            };
            assert_eq!(&got, r.last().unwrap(), "{case}");
        }
    }
}
