//! System memory readings and the lifetime of pictures while the host is hidden.
//! The host owns the timers and the cache. Timestamps and delays use microseconds.
use crate::text::{is_gap, units};
use crate::{calls, wire};

wire! {
    pub struct RamSnapshot {pub available:i64,pub total:Option<i64>}
    pub struct PictureBudget {pub decoded:i64,pub effects:i64,pub after:i64,pub keep:i64}
    pub struct PictureLimits {
        pub normal: PictureBudget,
        pub saving: PictureBudget,
        pub critical: PictureBudget,
    }
    pub struct PictureSampling {pub sampler:bool,pub fallback:bool}
    pub struct PictureWatch {
        pub visible:bool, pub hidden:Option<i64>, pub epoch:i64, pub request:Option<i64>,
        pub sampled:Option<i64>,pub missed:u32,pub external:i64,pub limit:i64,pub tier:u32,
    }
    pub struct PictureSignal {
        pub action:String,pub now:i64,pub visible:bool,pub epoch:i64,pub current:i64,pub held:i64,pub tier:u32,
        pub budget:PictureBudget,pub sampler:bool,pub fallback:bool,pub gap:i64,pub armed:bool,
        pub pressure:bool,pub recovery:Option<i64>,
    }
    pub struct PicturePlan {
        pub watch:PictureWatch,pub schedule:bool,pub sample:bool,pub record:bool,pub recover:bool,
        pub delay:Option<i64>,pub recovery:Option<i64>,pub clear:bool,pub effects:String,pub trim:Option<i64>,pub frame:bool,
        pub update:bool,pub cancel:bool,pub apply:bool,
    }
}

fn bytes(field: &str) -> Option<i64> {
    if !field.starts_with(is_gap) {
        return None;
    }
    let mut words = field.split(is_gap).filter(|s| !s.is_empty());
    let word = words.next()?;
    if !word.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: i64 = word.parse().ok()?;
    let multiplier = match words.next().unwrap_or("kb").to_ascii_lowercase().as_str() {
        "b" => 1,
        "kb" | "kib" => 1024,
        "mb" | "mib" => 1024 * 1024,
        _ => return None,
    };
    words.next().is_none().then(|| n.wrapping_mul(multiplier))
}

fn pictures(prior: Option<PictureWatch>, s: PictureSignal) -> PicturePlan {
    let w = prior.unwrap_or(PictureWatch {
        visible: s.visible,
        hidden: None,
        epoch: 0,
        request: None,
        sampled: None,
        missed: 0,
        external: s.current,
        limit: s.current,
        tier: s.tier,
    });
    let mut plan = PicturePlan {
        watch: w,
        schedule: false,
        sample: false,
        record: false,
        recover: false,
        delay: None,
        recovery: None,
        clear: false,
        effects: String::new(),
        trim: None,
        frame: false,
        update: false,
        cancel: false,
        apply: false,
    };
    let w = &mut plan.watch;
    let action = s.action.as_str();
    let mut sample = false;
    let mut trim = false;
    let mut apply = false;
    let mut shorten = false;
    match action {
        "start" => {
            apply = true;
            plan.update = true;
            sample = w.visible;
        }
        "stop" => {
            plan.cancel = true;
            plan.apply = true;
            w.epoch += 1;
            w.visible = false;
            w.hidden = None;
            plan.update = true;
            if s.current == w.limit {
                w.limit = w.external;
            } else {
                w.limit = s.current;
            }
            return plan;
        }
        "visibility" => {
            if s.visible == w.visible {
                if !s.visible && !s.armed {
                    plan.delay = Some(s.budget.after);
                }
                return plan;
            }
            w.visible = s.visible;
            plan.update = true;
            if s.visible {
                w.hidden = None;
                sample = true;
            } else {
                w.hidden = Some(s.now);
                w.epoch += 1;
                plan.delay = Some(s.budget.after);
            }
        }
        "policy" | "pressure" => {
            let tightened = s.tier > w.tier;
            w.tier = s.tier;
            apply = true;
            plan.update = true;
            if action == "pressure" {
                plan.clear = true;
                plan.frame = true;
                shorten = true;
            } else if tightened && !s.pressure {
                plan.clear = s.tier == 2;
                plan.effects = if plan.clear { "clear" } else { "trim" }.into();
                shorten = true;
            }
        }
        "timer" => sample = true,
        "read" | "miss" => {
            if w.request != Some(s.epoch) {
                return plan;
            }
            w.request = None;
            if !w.visible || s.epoch != w.epoch {
                return plan;
            }
            if action == "read" {
                w.missed = 0;
                plan.record = true;
            } else {
                w.missed = w.missed.saturating_add(1);
                plan.recover = w.missed >= 3;
            }
        }
        "recover" => {
            plan.recover = w.visible && s.fallback && !s.sampler;
        }
        "retry" => plan.update = true,
        "trim" => trim = !w.visible,
        _ => return plan,
    }
    if shorten
        && s.armed
        && !w.visible
        && let Some(at) = w.hidden
    {
        let left = s.budget.after.saturating_sub(s.now.saturating_sub(at));
        if left <= 0 {
            trim = true;
        } else {
            plan.delay = Some(left);
        }
    }
    plan.cancel = trim || plan.delay.is_some() || (action == "visibility" && w.visible);
    plan.schedule = w.visible && s.sampler;
    if w.visible && s.fallback && !s.sampler {
        plan.recovery = s.recovery;
    }
    if sample && plan.schedule && w.request != Some(w.epoch) && (action == "timer" || w.sampled.is_none_or(|t| s.now.saturating_sub(t) >= s.gap)) {
        w.sampled = Some(s.now);
        w.request = Some(w.epoch);
        plan.sample = true;
    }
    if apply || trim {
        if s.current != w.limit {
            w.external = s.current;
        }
        let limit = w.external.min(s.budget.decoded);
        if apply {
            w.limit = limit;
        }
        if trim {
            let keep = s.budget.keep.min(limit);
            plan.clear = true;
            if s.held > keep {
                w.limit = limit;
                plan.trim = Some(keep);
                plan.frame = true;
            } else {
                plan.effects = "clear".into();
            }
        }
    }
    plan.apply = apply || plan.trim.is_some();
    plan
}

calls! {
    now {
        pub fn picture_sampling(testing:bool,linux:bool)->PictureSampling {
            PictureSampling{sampler:!testing&&linux,fallback:!testing&&!linux}
        }
        pub fn picture_watch(prior:Option<PictureWatch>,signal:PictureSignal)->PicturePlan {
            pictures(prior,signal)
        }
        pub fn picture_budget(limits:PictureLimits,tier:u32)->PictureBudget{
            match tier{0=>limits.normal,1=>limits.saving,_=>limits.critical}
        }
        pub fn memory_snapshot(text:&str)->Option<RamSnapshot>{
            let (mut available,mut total,mut free,mut buffers,mut cached)=(None,None,None,0,0);
            for line in text.split('\n'){
                let Some((name,field))=units::trim(line).split_once(':') else {continue};
                let Some(n)=bytes(field) else{continue};
                match name {
                    "MemAvailable"=>available=Some(n),"MemTotal"=>total=Some(n),"MemFree"=>free=Some(n),
                    "Cached"=>cached=n,"Buffers"=>buffers=n,_=>{}
                }
            }
            let available=available.or_else(|| free.map(|n|n.wrapping_add(buffers).wrapping_add(cached)))?;
            Some(RamSnapshot{available,total})
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;
    #[test]
    fn procfs_recordings() {
        let cases = Json::read(include_str!("../../vectors/memory_sample_v1.json")).unwrap();
        for example in cases.get("memory").unwrap().list().unwrap() {
            let [text, available, total] = example.list().unwrap() else { panic!() };
            let got = memory_snapshot(text.str().unwrap());
            assert_eq!(got.as_ref().map(|m| m.available), available.int());
            assert_eq!(got.and_then(|m| m.total), total.int());
        }
    }
    fn input(action: &str) -> PictureSignal {
        PictureSignal {
            action: action.into(),
            now: 0,
            visible: true,
            epoch: 0,
            current: 70,
            held: 40,
            tier: 0,
            budget: PictureBudget { decoded: 100, effects: 30, after: 100, keep: 10 },
            sampler: true,
            fallback: false,
            gap: 10,
            armed: false,
            pressure: false,
            recovery: None,
        }
    }
    #[test]
    fn returning_rejects_an_old_sample() {
        let start = pictures(None, input("start"));
        assert!(start.sample);
        let away = pictures(Some(start.watch), PictureSignal { visible: false, ..input("visibility") });
        assert_eq!(away.delay, Some(100));
        let back = pictures(Some(away.watch), PictureSignal { now: 20, ..input("visibility") });
        assert!(back.sample);
        let late = pictures(Some(back.watch), input("read"));
        assert!(!late.record);
        assert!(pictures(Some(late.watch), PictureSignal { epoch: 1, ..input("read") }).record);
    }
    #[test]
    fn an_external_ceiling_outlives_pressure() {
        let start = pictures(None, input("start"));
        let away = pictures(Some(start.watch), PictureSignal { visible: false, ..input("visibility") });
        let pressure = pictures(Some(away.watch), PictureSignal { now: 130, tier: 2, armed: true, current: 14, ..input("pressure") });
        assert_eq!(pressure.watch.limit, 14);
        assert_eq!(pressure.trim, Some(10));
        assert!(pressure.frame);
    }
}

#[cfg(test)]
mod sampling_tests {
    use super::*;
    #[test]
    fn procfs_is_the_only_linux_sampler_and_test_hosts_are_manual() {
        let data = crate::json::Json::read(include_str!("../../vectors/usage_minute_v3.json")).unwrap();
        for (i, row) in data.get("platforms").unwrap().list().unwrap().iter().enumerate() {
            let plan = picture_sampling(i & 2 != 0, i & 1 != 0);
            assert_eq!(crate::json::Json::from(vec![plan.sampler, plan.fallback]), *row);
        }
    }
}
