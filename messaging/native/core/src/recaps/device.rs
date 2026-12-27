//! Decisions for the adapter that owns the device engine, pending callbacks
//! and the account feed. No model data, paths or private handles are kept here.
use crate::assistant::models::{self, ModelChange, ModelManagement};
use crate::{calls, names, wire};

names! {
    pub enum RecapConnection {Same, Choose, Open}
    pub enum RecapIncoming {Ignore, Batch, Hello}
}
wire! {
    pub struct RecapWeight {pub model:String,pub file:String,pub bytes:i64}
    pub struct RecapChoiceFile {pub path:String,pub temp:String}

    pub struct RecapRead {
        pub current:bool,pub model:bool,pub receiving:bool,pub remote:bool,pub received:bool,
        pub kind:Option<String>,pub expected:String,
    }
    pub struct RecapWaiters {pub cancelled:Vec<u32>,pub selected:Option<u32>}

    pub struct RecapInstall {
        pub change:ModelChange,pub announce:bool,pub switch_model:bool,
    }
    pub struct RecapProbe {
        pub manage:bool,pub directory:Option<String>,
    }
    pub struct RecapLoadWait {pub cooling:bool,pub clear:bool,}
    pub struct RecapAvailability {pub prepare:bool,pub status:String,}
    pub struct RecapProducer {
        pub old:Option<String>,pub owner:Option<String>,pub attached:bool,pub model:Option<String>,pub next:String,pub same:bool,
    }
}
fn transitions(request: &str, action: &str, same: bool) -> (bool, bool) {
    (request == "use" || action == "delete", !same || action != "delete")
}
calls! {
    now{
        pub fn recap_weights(folder:&str,os:&str)->Vec<RecapWeight>{
            models::model_table(os).models.into_iter().filter(|m|m.supported)
                .map(|m|RecapWeight{model:m.name,file:recap_weight_file(folder,&m.file),bytes:m.bytes}).collect()
        }
        pub fn recap_weight_file(folder:&str,name:&str)->String{format!("{folder}/{name}")}
        pub fn recap_part(path:&str)->String{format!("{path}.part")}
        pub fn recap_choice_file(folder:&str,summaries:bool)->RecapChoiceFile{
            let path=recap_weight_file(folder,if summaries {"summaries"}else{"selected"});
            RecapChoiceFile{temp:format!("{path}.tmp"),path}
        }
        pub fn recap_complete(size:Option<i64>,expected:i64)->bool{size==Some(expected)}
        pub fn recap_end_transfer(done:i64,most:Option<i64>,stopped:bool)->bool{
            stopped || most.is_some_and(|max|done>max)
        }
        pub fn recap_progress_due(micros:i64)->bool{
            micros>super::local::PROGRESS_MICROS.into()
        }
        pub fn recap_visible(row:RecapRead)->bool{
            row.current && row.model && (!row.remote || row.receiving) && row.remote==row.received
                && row.kind.as_deref()==Some(row.expected.as_str())
        }
        pub fn recap_waiters(live:Vec<bool>)->RecapWaiters{
            RecapWaiters{
                selected:live.iter().position(|v|*v).map(|i|i as u32),
                cancelled:live.iter().enumerate().filter_map(|(i,v)|(!*v).then_some(i as u32)).collect(),
            }
        }
        pub fn recap_model_probe(inference:bool,manage:bool,native:bool,files:bool,folder:Option<&str>)->RecapProbe{
            let manage=inference||manage&&!native;
            let directory=folder.filter(|_|files&&manage).map(|base|format!("{base}/models"));
            RecapProbe{manage,directory}
        }
        pub fn recap_model_probe_ollama(action:&str,inference:bool,supported:bool)->bool{
            action=="ollama" && inference && supported
        }
        pub fn recap_install(request:ModelManagement)->Option<RecapInstall>{
            let selection=request.selected.clone();
            let action=request.action.clone();
            let change=models::model_manage(request)?;
            let (announce,switch_model)=transitions(&action,&change.action,selection==change.next);
            Some(RecapInstall{change,announce,switch_model})
        }
        pub fn recap_load_wait(model:&str,failed:Option<&str>,until:Option<i64>,now:i64)->RecapLoadWait{
            let held=failed==Some(model)&&until.is_some();
            let cooling=held&&until.is_some_and(|at|now<at);
            RecapLoadWait{cooling,clear:held&&!cooling}
        }
        pub fn recap_availability(status:&str,enabled:bool,remote:bool,ready:bool)->RecapAvailability{
            RecapAvailability{prepare:status=="downloadable"&&enabled&&!remote,status:if ready{"available"}else{status}.into()}
        }
        pub fn recap_connection(input:RecapProducer)->RecapConnection{
            if !input.attached || input.owner!=input.old || input.model.as_ref()!=Some(&input.next){ RecapConnection::Open }
            else if input.same{RecapConnection::Same}else{RecapConnection::Choose}
        }
        pub fn recap_incoming(kind:&str,hello:&str,sealed:bool,sender:&str,account:Option<&str>)->RecapIncoming{
            if !sealed || account!=Some(sender){return RecapIncoming::Ignore}
            if kind==BATCH{RecapIncoming::Batch}else if kind==hello{RecapIncoming::Hello}else{RecapIncoming::Ignore}
        }
        pub fn recap_compatible(actions:bool,same_language:bool)->bool{actions||same_language}
        pub fn recap_trim_cache(count:u32,digests:bool)->u32{
            count.saturating_sub(if digests {super::history::KEYS}else{super::local::CACHE})
        }
        pub fn recap_trial_message(trial:u32)->String{
            let n=u64::from(trial);
            format!("Alex: Is the train to the coast still leaving from platform {}?\nYou: The departure board just changed.\nAlex: It now says platform {} at 10:30.\nYou: I can bring the tickets.\nAlex: Can you meet me by the ticket office ten minutes before departure?",n+1,n+4)
        }
    }
}
pub(super) const BATCH: &str = "summary-batch";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;
    #[test]
    fn local_model_and_mailbox_match_the_recorded_host() {
        let cases = Json::read(include_str!("../../vectors/recap_device_v1.json")).unwrap();
        let rows = |key: &str| cases.get(key).unwrap().list().unwrap().iter().map(|v| v.list().unwrap());
        let b = |v: &Json| v.bool().unwrap();
        let bit = |v: &Json, i: u32| v.int().unwrap() & (1_i64 << i) != 0;
        for v in rows("scan") {
            let m = |i| bit(&v[0], i);
            let p = recap_model_probe(m(0), m(1), m(2), m(3), m(4).then_some("app"));
            assert_eq!((p.manage, p.directory.is_some()), (b(&v[1]), b(&v[2])));
        }
        for v in rows("cool") {
            let p = recap_load_wait("a", v[0].str(), v[1].int(), 5);
            assert_eq!((p.cooling, p.clear), (b(&v[2]), b(&v[3])));
        }
        for v in rows("change") {
            assert_eq!(transitions(v[0].str().unwrap(), v[1].str().unwrap(), b(&v[2])), (b(&v[3]), b(&v[4])));
        }
        for v in rows("keep") {
            let len = v[0].int().unwrap() as u32;
            for i in [1, 2] {
                assert_eq!(i64::from(recap_trim_cache(len, i == 2)), v[i].int().unwrap());
            }
        }
        for v in rows("sync") {
            let m = |i| bit(&v[0], i);
            let next = recap_connection(RecapProducer {
                attached: m(0),
                old: None,
                owner: (!m(1)).then(|| "me".into()),
                model: m(2).then(|| "local".into()),
                next: "local".into(),
                same: m(3),
            });
            assert_eq!(
                match next {
                    RecapConnection::Open => "open",
                    RecapConnection::Same => "same",
                    RecapConnection::Choose => "choose",
                },
                v[1].str().unwrap()
            );
            assert_eq!(recap_compatible(m(4), m(5)), b(&v[2]));
        }
        for v in rows("hear") {
            let which = recap_incoming(v[0].str().unwrap(), "hello", b(&v[1]), "me", b(&v[2]).then_some("me"));
            assert_eq!(
                match which {
                    RecapIncoming::Ignore => "ignore",
                    RecapIncoming::Batch => "batch",
                    RecapIncoming::Hello => "hello",
                },
                v[3].str().unwrap()
            );
        }
        for v in rows("models") {
            let out = recap_availability(v[0].str().unwrap(), bit(&v[1], 0), bit(&v[1], 1), bit(&v[1], 2));
            assert_eq!(out.prepare, b(&v[2]));
            assert_eq!(out.status, v[3].str().unwrap());
        }
    }

    #[test]
    fn mailbox_and_waiters_match_dart() {
        let mut rows = include_str!("../../vectors/recap_mail_v1.txt").lines();
        for i in 0..128 {
            let current = i & 2 != 0;
            let receiving = current && i & 4 != 0;
            let kind = (i & 8 != 0).then(|| if i & 64 != 0 { "chatMap" } else { "tldr" }.to_string());
            let received = i & 16 != 0;
            let expected = if i & 32 == 0 {
                "other"
            } else if i & 64 != 0 {
                "chatMap"
            } else {
                "tldr"
            };
            let visible = |remote| {
                recap_visible(RecapRead { current, model: i & 1 != 0, receiving, remote, received, kind: kind.clone(), expected: expected.into() })
            };
            let any = receiving && received && kind.is_some();
            let map = any && kind.as_deref() == Some("chatMap");
            assert_eq!(format!("{} {} {any} {map}", visible(true), visible(false)), rows.next().unwrap());
        }
        for n in 0..64 {
            let plan = recap_waiters((0..6).map(|bit| n & (1 << bit) != 0).collect());
            let stale = plan.cancelled.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
            let chosen = plan.selected.map_or_else(|| "-".into(), |n| n.to_string());
            assert_eq!(format!("{stale}|{chosen}"), rows.next().unwrap());
        }
        assert!(rows.next().is_none());
    }

    #[test]
    fn weight_file_recordings() {
        let mut rows = include_str!("../../vectors/recap_weights_v1.txt").lines();
        for size in [None, Some(0), Some(99), Some(100), Some(101)] {
            for stopped in [false, true] {
                let done = size.unwrap_or_default();
                let report = format!("{} {}", recap_complete(size, 100), recap_end_transfer(done, Some(100), stopped));
                assert_eq!(report, rows.next().unwrap());
            }
        }
        for micros in [-10, 0, 199999, 200000, 200001] {
            assert_eq!(recap_progress_due(micros).to_string(), rows.next().unwrap());
        }
        for folder in ["/root", "d/", r"C:\Desk"] {
            for summaries in [false, true] {
                let choice = recap_choice_file(folder, summaries);
                let file = recap_weight_file(folder, "m");
                assert_eq!(format!("{}|{}|{file}|{}", choice.path, choice.temp, recap_part(&file)), rows.next().unwrap());
            }
        }
        assert!(rows.next().is_none());
        for os in ["android", "linux", "macos", "windows"] {
            let scan = recap_weights("d", os);
            let models = models::model_table(os).models.into_iter().filter(|m| m.supported).collect::<Vec<_>>();
            assert_eq!(scan.len(), models.len());
            for (row, model) in scan.into_iter().zip(models) {
                assert_eq!(row.model, model.name);
                assert_eq!(row.file, format!("d/{}", model.file));
            }
        }
    }
}
