//! Choices offered with the local API, diagnostics and the feedback form.
use crate::json::{Json, Map};
use crate::text::units;
use crate::{calls, json, names, wire};

names! {
    pub enum TestTimeUnit { Milliseconds, Seconds, Minutes }
    pub enum SyncNeed { Connection, Spaces, Ready, Wait }
}
const FEEDBACK_AFTER: i64 = 5;
const SHOTS: i64 = 3;
const SHOT_BYTES: i64 = 2400 * 1024;
const SIDES: [i64; 5] = [2400, 1800, 1400, 1080, 800];
wire! {
    pub struct FeedbackDraft {
        pub title:String,
        pub text:String,
        pub username:Option<String>,
    }
    pub struct FeedbackDimensions {
        pub width:i64,
        pub height:i64,
    }
    pub struct DiagnosticsSample {
        pub lag:i64,
        pub slow:i64,
        pub cpu:Option<i64>,
    }
    pub struct DiagnosticsTimeline {
        pub cpu:bool,
        pub peak:i64,
        pub selected:u32,
    }
    pub struct FeedbackNudge {
        pub after: i64,
        pub count: i64,
        pub due: bool,
        pub keep: bool,
        pub changed: bool,
    }
    pub struct FeedbackPage {
        pub username: Option<String>,
        pub send: bool,
        pub add: bool,
        pub room: bool,
        pub choose: bool,
        pub words: bool,
    }
    pub struct FeedbackShot {
        pub keep: bool,
        pub mime: String,
        pub name: String,
        pub most: i64,
        pub resize: Vec<i64>,
    }
    pub struct TestSummary {
        pub failed: i64,
        pub passed: i64,
        pub ran: bool,
    }
    pub struct TestTime {
        pub units: TestTimeUnit,
        pub value: String,
    }
}
calls! {
    now {
        pub fn feedback_nudge(kept: &str, done: bool, sent: bool) -> FeedbackNudge {
            let keep = sent && !done;
            let count = units::integer(kept).unwrap_or(0).wrapping_add(i64::from(keep));
            FeedbackNudge { after: FEEDBACK_AFTER, count, due: !done && count >= FEEDBACK_AFTER, keep, changed: keep && count == FEEDBACK_AFTER }
        }
        pub fn feedback_page(username: Option<&str>, text: &str, sending: bool, picking: bool, shots: i64) -> FeedbackPage {
            let username = username.map(units::trim).map(|name| name.strip_prefix('@').unwrap_or(name)).filter(|n| !n.is_empty()).map(String::from);
            let words=!units::trim(text).is_empty();
            let room=shots<SHOTS;
            let choose=!sending&&!picking;
            FeedbackPage { username, send: choose && words, add: !picking && room, room, choose, words }
        }
        pub fn feedback_draft(title:&str,text:&str,username:Option<&str>,include:bool)->FeedbackDraft{
            FeedbackDraft{title:units::trim(title).into(),text:units::trim(text).into(),username:username.filter(|_|include).map(String::from)}
        }
        pub fn feedback_filename(path:&str)->String{
            path.rsplit(['/', '\\']).next().unwrap_or_default().into()
        }
        pub fn feedback_picture(name:&str,size:i64)->FeedbackShot{
            feedback_shot(name,crate::spaces::file::mime_of(&name.to_lowercase()),size)
        }
        pub fn feedback_dimensions(width:i64,height:i64)->Vec<FeedbackDimensions>{
            if width<=0 || height<=0{return vec![];}
            SIDES.into_iter().map(|side|{
                let k=(side as f64 / width.max(height) as f64).min(1.);
                let scale=|value:i64|((value as f64*k).round() as i64).max(1);
                FeedbackDimensions{width:scale(width),height:scale(height)}
            }).collect()
        }
        pub fn feedback_png(size:i64)->bool{
            (0..=SHOT_BYTES).contains(&size)
        }
        pub fn feedback_shot(name: &str, mime: &str, size: i64) -> FeedbackShot {
            let most = SHOT_BYTES;
            let keep = matches!(mime,"image/png"|"image/jpeg"|"image/webp"|"image/gif") && size <= most;
            let base = name.rsplit_once('.').map_or(name, |(base,_)|base);
            FeedbackShot { keep, most, mime: mime.into(), name: if keep {name.into()} else {format!("{base}.png")}, resize: SIDES.to_vec() }
        }
        pub fn api_agent_config(name: &str, token: &str, port: i64) -> String {
            let server = name.to_lowercase().split(|c: char|!c.is_ascii_alphanumeric()).filter(|s|!s.is_empty()).collect::<Vec<_>>().join("-");
            let url = format!("http://127.0.0.1:{port}");
            let mut servers = Map::default();
            servers.set(&format!("uplink-{server}"),json!({
                "command":"node", "args":vec!["tool/uplink-agent-mcp.mjs"], "env":json!({"UPLINK_AGENT_URL":url,"UPLINK_AGENT_TOKEN":token})
            }));
            let mut out = String::new();
            super::export::pretty(&json!({"mcpServers":Json::Map(servers)}), &mut out,0);
            out
        }
        pub fn api_agent_hours() -> Vec<Option<i64>> { vec![None, Some(24), Some(7*24), Some(30*24)] }
        pub fn api_agent_name(text: &str) -> Option<String> {
            let text=units::trim(text);
            (!text.is_empty()).then(||text.into())
        }
        pub fn diagnostics_timeline(samples:Vec<DiagnosticsSample>)->DiagnosticsTimeline{
            let cpu=samples.iter().any(|s|s.cpu.is_some());
            let mut best=i64::MIN;
            let mut selected=0;
            let mut peak=i64::MIN;
            for (i,s) in samples.iter().enumerate(){
                let score=s.lag.saturating_add(s.slow.saturating_mul(100)).saturating_add(s.cpu.unwrap_or_default());
                if score>best{best=score;selected=i as u32;}
                peak=peak.max(if cpu{s.cpu.unwrap_or_default()}else{s.lag});
            }
            DiagnosticsTimeline{cpu,selected,peak:if samples.is_empty(){0}else{peak}}
        }
        pub fn diagnostics_tests(passed: Vec<i64>, failed: Vec<i64>) -> TestSummary {
            let sum = |v:Vec<i64>|v.into_iter().fold(0i64,i64::saturating_add);
            TestSummary { ran: !passed.is_empty() || !failed.is_empty(), passed:sum(passed), failed:sum(failed) }
        }
        pub fn diagnostics_time(ms:i64) -> TestTime {
            let (units,value) = match ms {
                60_000.. => (TestTimeUnit::Minutes, (ms as f64 / 60_000.).round().to_string()),
                10_000.. => (TestTimeUnit::Seconds, (ms as f64 / 1000.).round().to_string()),
                1_000.. => (TestTimeUnit::Seconds, format!("{:.1}", (((ms as f64 / 1000.) * 10.).round())/10.)),
                _ => (TestTimeUnit::Milliseconds, ms.to_string())
            };
            TestTime {units,value}
        }
        pub fn diagnostics_sync(online: bool, circles: bool, spaces: bool, ready: bool, chosen: bool) -> SyncNeed {
            match () {
                _ if chosen && (!online || !circles && !ready) => SyncNeed::Wait,
                _ if !online => SyncNeed::Connection,
                _ if !circles && !spaces => SyncNeed::Spaces,
                _ => SyncNeed::Ready,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feedback_after_five() {
        assert!(feedback_nudge("4", false, true).changed);
        assert!(!feedback_nudge("5", true, true).due);
        assert!(!feedback_nudge("5", true, true).keep);
        let page = feedback_page(Some("  @someone "), " ", false, false, 3);
        assert!(!page.send && !page.add);
        assert_eq!(page.username.as_deref(), Some("someone"));
        assert_eq!(feedback_shot("shot.jpg", "image/jpeg", 3_000_000).name, "shot.png");
    }

    #[test]
    fn feedback_counts_accept_the_released_preference_format() {
        let recorded = Json::read(include_str!("../../vectors/review_choices.json")).unwrap();
        for case in recorded.get("choices").unwrap().list().unwrap() {
            let [kept, _, count, due, changed] = case.list().unwrap() else { panic!() };
            let nudge = feedback_nudge(kept.str().unwrap(), false, true);
            assert_eq!(Some(nudge.count), count.int());
            assert_eq!(Some(nudge.due), due.bool());
            assert_eq!(Some(nudge.changed), changed.bool());
        }
    }

    #[test]
    fn config_uses_the_gateway_here() {
        let config = api_agent_config(" --A b--- ", "local", 8765);
        let server = Json::read(&config).unwrap();
        let env = server.get("mcpServers").unwrap().get("uplink-a-b").unwrap().get("env").unwrap();
        assert_eq!(env.get_str("UPLINK_AGENT_URL"), Some("http://127.0.0.1:8765"));
    }
}

#[cfg(test)]
mod panel_tests {
    use super::*;
    use crate::settings::pages::*;

    #[test]
    fn settings_and_feedback_answers() {
        let samples = Json::read(include_str!("../../vectors/market_settings_v1.json")).unwrap();
        for sample in samples.list().unwrap() {
            let r = sample.list().unwrap();
            let bit = |n: i64| r[1].int().unwrap() & n != 0;
            let answer = match r[0].str().unwrap() {
                "file" => Json::from(feedback_filename(r[1].str().unwrap())),
                "size" => Json::List(
                    feedback_dimensions(r[1].int().unwrap(), r[2].int().unwrap()).into_iter().map(|d| json!([d.width, d.height])).collect(),
                ),
                "page" => {
                    let p = feedback_page(Some("@name"), if bit(4) { "x" } else { " " }, bit(2), bit(1), if bit(8) { 3 } else { 2 });
                    let data = feedback_draft("  title ", " body ", p.username.as_deref(), bit(16));
                    assert_eq!((data.title.as_str(), data.text.as_str()), ("title", "body"));
                    json!([p.send, p.add, p.room, p.choose, data.username])
                }
                "setting" => {
                    let device = if bit(4) {
                        "everywhere"
                    } else if bit(8) {
                        "phone"
                    } else {
                        "computer"
                    };
                    let id = if bit(16) { "vpn" } else { "general" };
                    let row = SettingsVisibility { id: id.into(), device: device.into(), conditional: false };
                    json!([settings_eligible(id, device, bit(1), bit(2)), settings_unconditional(vec![row], bit(2))])
                }
                "timeline" => {
                    let samples = r[1]
                        .list()
                        .unwrap()
                        .iter()
                        .enumerate()
                        .map(|(i, v)| DiagnosticsSample { lag: [7, 1, 8][i], slow: [0, 1, 0][i], cpu: v.int() })
                        .collect();
                    let plan = diagnostics_timeline(samples);
                    json!([plan.cpu, plan.peak, i64::from(plan.selected)])
                }
                other => panic!("{other}"),
            };
            assert_eq!(answer, *r.last().unwrap(), "{sample}");
        }
        assert!(feedback_picture("CAPTURE.PNG", 10).keep);
        assert!(!feedback_png(SHOT_BYTES + 1));
        let rows = vec![
            SettingsListEntry { id: "plugins".into(), group: "plugins".into(), listed: true },
            SettingsListEntry { id: "hidden".into(), group: "app".into(), listed: false },
            SettingsListEntry { id: "display".into(), group: "app".into(), listed: true },
        ];
        let list = settings_list_plan(rows, " hello ");
        assert_eq!(list.first, Some(2));
        assert_eq!(list.catalog, Some(0));
        assert_eq!(list.rows, vec![2]);
        assert_eq!(list.query, "hello");
    }
}
