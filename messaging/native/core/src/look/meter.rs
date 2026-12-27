//! Local performance sampling. Measurements supplied by the platform are in
//! microseconds. The profiler groups frames by the end of rasterization.
use super::profile::{bounded, profile_distribution};
use super::usage::{ThreadReading, usage_thread};
use crate::json;
use crate::json::{Json, Map};
use crate::{calls, wire};
use std::collections::HashMap;
wire! {
    pub struct MeterEvent {pub name:String,pub count:i64,}
    pub struct MeterWork {pub name:String,pub row:Vec<i64>,}
    pub struct MeterReading {
        pub at:i64,pub area:String,pub cpu:Option<i64>,pub memory:Option<i64>,pub lag:i64,pub slow:i64,pub summary:i64,
    }
    pub struct MeterReport {
        pub version:String,pub platform:String,pub release:bool,pub profile:bool,pub cores:i64,pub benchmark:bool,
        pub duration:i64,pub end:String,pub model:Option<String>,pub paced:bool,pub ollama:bool,
        pub average:Option<i64>,pub peak:Option<i64>,pub during:Option<i64>,pub outside:Option<i64>,
        pub start_memory:Option<i64>,pub peak_memory:Option<i64>,pub refresh:i64,pub over:i64,
        pub build:Vec<i64>,pub raster:Vec<i64>,pub span:Vec<i64>,pub stalls:i64,pub lag:i64,
        pub hits:i64,pub events:Vec<MeterEvent>,pub busy:i64,pub switches:i64,pub loads:Vec<MeterWork>,
        pub started:Option<String>,pub finished:Option<String>,pub trials:Vec<Option<i64>>,pub work:Vec<MeterWork>,
    }
    pub struct MeterTiming {
        pub build:i64,pub paint:i64,pub finish:i64,
    }
    pub struct MeterBatch {
        pub worst:i64,pub slow:u32,pub spike:Option<u32>,
    }
    pub struct MeterFrame {
        pub index:u32,pub lag:Option<i64>,
    }
    pub struct MeterPolicy {
        pub seen:i64,pub away:i64,pub summary:i64,pub spike:f64,pub slow:i64,pub stall:i64,
        pub asleep:i64,pub history:u32,pub log:u32,pub beat:u32,pub trials:u32,
    }
    pub struct MeterTimes {
        pub busy:i64,pub total:i64,
    }
    pub struct MeterTask {
        pub stat:String,pub helpers:Vec<String>,
    }
}
const SLOW_FRAME: i64 = 100_000;
pub(super) const HERE: i64 = 2_000_000;
pub(super) const AWAY: i64 = 10_000_000;
pub(super) const SUMMARY: i64 = 60_000_000;
pub(super) const SPIKE: f64 = 50.0;
pub(super) const STALL: i64 = 300_000;
pub(super) const ASLEEP: i64 = 30_000_000;

fn fields(r: MeterReport, last: Option<i64>) -> Json {
    let work = |rows: Vec<MeterWork>| Map(rows.into_iter().map(|item| (item.name, Json::from(item.row))).collect());
    let build = if r.release {
        "release"
    } else if r.profile {
        "profile"
    } else {
        "debug"
    };
    let counts = (!r.events.is_empty()).then(|| Map(r.events.into_iter().map(|e| (e.name, Json::Int(e.count))).collect()));
    let frames = r.span.len() as i64;
    let distribution = (frames > 0).then(|| {
        json!({
            "build":profile_distribution(r.build),"raster":profile_distribution(r.raster),"span":profile_distribution(r.span)
        })
    });
    json!({
        "schema":1i64,"test":if r.benchmark{"summary-v1"}else{"app"},"version":r.version,
        "platform":r.platform,"build":build,"cores":r.cores,"durationMs":r.duration,"end":r.end,
        "summaryModelAtStart":r.model.as_deref().unwrap_or("system"),"pacedAtStart":r.paced,"ollamaAtStart":r.ollama,
        "cpuPctOfOneCore":json!({"mean":r.average,"peak":r.peak}),
        "appCpuPctDuringSummaries":r.during,"appCpuPctOutsideSummaries":r.outside,
        "rssMiB":json!({"start":r.start_memory,"peak":r.peak_memory,"end":last}),
        "refreshHz":r.refresh,"frames":frames,"overBudget":r.over,
    })
    .and("frameMs_p50_p95_p99_max", distribution)
    .and("timerLag", Some(json!({"over50ms":r.stalls,"maxMs":r.lag})))
    .and("summaryCacheHits", Some(r.hits))
    .and("summaryEvents", counts)
    .and("summaryBusyMs", Some(r.busy))
    .and("modelSwitches", Some(r.switches))
    .and("loads_count_totalMs_maxMs_failed", (!r.loads.is_empty()).then(|| work(r.loads)))
    .and("summaryInProgressAtStart", r.started)
    .and("summaryInProgressAtEnd", r.finished)
    .and("trialMs", r.benchmark.then_some(r.trials))
    .and("work_count_totalMs_maxMs_empty", Some(work(r.work)))
}

fn meter_limit(benchmark: bool) -> u32 {
    if benchmark { 120 } else { 60 }
}

calls! {
    now {
        pub fn meter_report(report:MeterReport,samples:Vec<MeterReading>,limit:u32)->String{
            let header=fields(report,samples.last().and_then(|s|s.memory));
            let rows=samples.into_iter().map(|s|json!([s.at,s.area,s.cpu,s.memory,s.lag,s.slow,s.summary])).collect();
            bounded(header,rows,limit)
        }
        pub fn meter_policy()->MeterPolicy {
            MeterPolicy{seen:HERE,away:AWAY,summary:SUMMARY,spike:SPIKE,slow:SLOW_FRAME,stall:STALL,
                asleep:ASLEEP,history:90,log:500,beat:100,trials:3}
        }
        pub fn meter_heartbeat(benchmark:bool,tick:i64)->Option<String>{
            (tick.saturating_mul(meter_policy().beat as i64)>=meter_limit(benchmark) as i64*1000)
                .then(||if benchmark{"timeout"}else{"completed"}.to_owned())
        }
        pub fn meter_record(running:bool,recording:bool,seen:bool,rate:i64)->Option<i64>{
            (running && !recording && seen).then_some(if rate>0{rate}else{60})
        }
        pub fn meter_drawn(frames:Vec<MeterTiming>,now:i64,said:Option<i64>)->MeterBatch{
            let mut batch=MeterBatch{worst:0,slow:0,spike:None};
            let report=said.is_none_or(|at|now.saturating_sub(at)>=1_000_000);
            for (i,frame) in frames.iter().enumerate(){
                let took=frame.build.saturating_add(frame.paint);
                batch.worst=batch.worst.max(took);
                batch.slow+=u32::from(took>=34_000);
                if report && took>=SLOW_FRAME && batch.spike.is_none(){batch.spike=Some(i as u32);}
            }
            batch
        }
        pub fn meter_frames(frames:Vec<MeterTiming>,count:u32,start:i64,elapsed:i64,benchmark:bool,rate:i64)->Vec<MeterFrame>{
            let end=meter_limit(benchmark) as i64 * 1000;
            frames.into_iter().enumerate().filter_map(|(index,f)|{
                let at=if f.finish==0{elapsed}else{f.finish.saturating_sub(start)/1000};
                let late=f.build.max(f.paint).saturating_mul(rate)>1_000_000;
                (0..=end).contains(&at).then_some(MeterFrame{index:index as u32,lag:late.then_some(at)})
            }).take(24_000usize.saturating_sub(count as usize)).collect()
        }
        /// Linux includes guest time in the first counters already. Exclude idle and I/O wait.
        pub fn meter_linux(stat:&str)->Option<MeterTimes>{
            let fields=stat.lines().next()?.split_whitespace().skip(1).take(8).map(str::parse::<i64>).collect::<Result<Vec<_>,_>>().ok()?;
            let total=fields.iter().try_fold(0i64,|a,&b|a.checked_add(b))?;
            Some(MeterTimes{busy:total.checked_sub(*fields.get(3)?)?.checked_sub(*fields.get(4)?)?,total})
        }
        pub fn meter_children(line:&str)->Vec<String>{
            line.split_whitespace().filter(|s|s.bytes().all(|b|b.is_ascii_digit())).map(str::to_owned).collect()
        }
        /// Combine threads sharing a name in first-seen order, and keep helper totals separate.
        pub fn meter_tasks(tasks:Vec<MeterTask>)->Vec<ThreadReading>{
            let mut totals=Vec::<ThreadReading>::new();
            let mut slot=HashMap::new();
            let mut add=|r:ThreadReading|{
                let i=*slot.entry(r.name.clone()).or_insert(totals.len());
                if i==totals.len(){totals.push(r);}else{totals[i].micros=totals[i].micros.saturating_add(r.micros);}
            };
            for t in tasks{
                let Some(main)=usage_thread(&t.stat) else {continue;};
                add(main);
                for stat in t.helpers {
                    if let Some(mut h)=usage_thread(&stat){ h.name.insert_str(0,"helper ");add(h);}
                }
            }
            totals
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;
    #[test]
    fn released_profile_headers() {
        let input = Json::read(include_str!("../../vectors/performance_profile_v1.json")).unwrap();
        for (i, expected) in input.list().unwrap().iter().enumerate() {
            let benchmark = i == 1;
            let item = |name: &str| MeterWork { name: name.into(), row: vec![7, 11, 4, 2] };
            let report = MeterReport {
                version: "0.16.6".into(),
                platform: "linux".into(),
                release: false,
                profile: true,
                cores: 4,
                benchmark,
                duration: 1234,
                end: "stopped".into(),
                model: benchmark.then(|| "Sample".into()),
                paced: true,
                ollama: false,
                average: Some(60),
                peak: Some(81),
                during: Some(77),
                outside: Some(34),
                start_memory: Some(9),
                peak_memory: Some(45),
                refresh: 90,
                over: 1,
                build: vec![1000],
                raster: vec![2000],
                span: vec![3000],
                stalls: 1,
                lag: 150,
                hits: 1,
                events: if benchmark { vec![MeterEvent { name: "savedMap".into(), count: 3 }] } else { vec![] },
                busy: 209,
                switches: 2,
                loads: if benchmark { vec![item("Sample")] } else { vec![] },
                started: benchmark.then(|| "unread".into()),
                finished: benchmark.then(|| "manual".into()),
                trials: vec![Some(13), None, Some(100)],
                work: vec![item("generate"), item("manual")],
            };
            assert_eq!(fields(report, Some(34)).to_string(), expected.to_string());
        }
    }
    #[test]
    fn recorded_frames_and_ticks() {
        let input = Json::read(include_str!("../../vectors/performance_frames_v1.json")).unwrap();
        let list = |key: &str| input.get(key).unwrap().list().unwrap();
        let numbers = |key: &str| list(key).iter().map(|it| it.int().unwrap()).collect::<Vec<_>>();
        let (mut spikes, mut lag, mut kept) = (vec![], vec![], vec![]);
        let (mut worst, mut slow) = (0, 0);
        for row in list("frames") {
            let at = |i: usize| row.list().unwrap()[i].int().unwrap();
            let f = MeterTiming { build: at(1), paint: at(2), finish: at(3) };
            let batch = meter_drawn(vec![f.clone()], at(0), spikes.last().copied());
            if batch.spike.is_some() {
                spikes.push(at(0));
            }
            worst = worst.max(batch.worst);
            slow += batch.slow as i64;
            for r in meter_frames(vec![f], kept.len() as u32, 1_000_000, 70, false, 60) {
                kept.push(at(1));
                lag.extend(r.lag);
            }
        }
        assert_eq!(spikes, numbers("spikes"));
        assert_eq!(lag, numbers("lag"));
        assert_eq!(kept, numbers("kept"));
        assert_eq!(input.get("worst").unwrap().int(), Some(worst));
        assert_eq!(input.get("slow").unwrap().int(), Some(slow));
        for row in list("linux") {
            let [line, busy, total] = row.list().unwrap() else { panic!() };
            let t = meter_linux(line.str().unwrap()).unwrap();
            assert_eq!((Some(t.busy), Some(t.total)), (busy.int(), total.int()));
        }
        assert!(meter_linux("cpu 1").is_none());
        assert_eq!(meter_children(" 2  789\n"), ["2", "789"]);
        assert_eq!(meter_heartbeat(false, 600).as_deref(), Some("completed"));
        assert_eq!(meter_heartbeat(true, 1200).as_deref(), Some("timeout"));
    }
}
