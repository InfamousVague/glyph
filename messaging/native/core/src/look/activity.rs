//! Counting time in front, relay interruptions and changes of page. The app supplies the clock,
//! visible surfaces and words verified against its translation catalogue.
use crate::time::MINUTE;
use crate::{calls, wire};

wire! {
    pub struct ActivityBeat {pub capture:bool,pub front:bool,pub elapsed:i64,pub recent:bool}
    pub struct ActivityConnection {pub up:bool,pub lost:Option<i64>,pub change:Option<String>,pub after:Option<i64>}
    pub struct ActivityLayer {pub layer:String,pub page:Option<String>,pub floor:Option<String>,pub sheet:Option<String>}
    pub struct ActivitySurface {
        pub layers:Vec<ActivityLayer>,pub pages:Vec<Option<String>>,pub sheet:Option<String>,
        pub screen:Option<String>,pub opened:Option<String>,pub list:Option<String>,
    }
    pub struct ActivityFront {pub screen:Option<String>,pub sheet:Option<String>}
    pub struct ActivityScreen {pub changed:bool,pub group:String,pub previous:Option<String>,pub seconds:Option<i64>}
}

fn slug(words: &str) -> String {
    words.to_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-")
}
// The face supplies clock readings in milliseconds, while usage observes microseconds.
// Measure each interval before truncating it, including the inclusive last-input boundary.
pub(crate) fn beat_elapsed(front_ms: i64, input_us: Option<i64>, away: bool, call: bool, enabled: bool, opened: bool) -> ActivityBeat {
    let period = 4 * MINUTE;
    ActivityBeat {
        capture: enabled && opened && (!away || call),
        front: !away,
        elapsed: front_ms.clamp(0, period),
        recent: input_us.is_some_and(|age| age <= period * 1000),
    }
}

pub(crate) fn connection_at(state: &str, enabled: bool, up: bool, lost: Option<i64>, now: i64, second: i64) -> ActivityConnection {
    let mut out = ActivityConnection { up, lost, change: None, after: None };
    if enabled {
        match state {
            "" | "off" => {
                out.up = false;
                out.lost = None;
            }
            "up" => {
                out.up = true;
                if let Some(at) = out.lost.take() {
                    out.change = Some("recovered".into());
                    out.after = Some(now.saturating_sub(at) / second);
                }
            }
            _ if up => {
                out.lost = Some(now);
                out.up = false;
                out.change = Some("lost".into());
            }
            _ => {}
        }
    }
    out
}

pub(crate) fn screen_after(name: &str, prior: &str, seconds: Option<i64>) -> ActivityScreen {
    ActivityScreen {
        changed: !name.is_empty() && prior != name,
        group: name.split('/').next().unwrap_or_default().into(),
        previous: (!prior.is_empty()).then(|| prior.into()),
        seconds: seconds.filter(|_| !prior.is_empty()),
    }
}

calls! {
    now{
        /// No heartbeat for an unopened install or an idle background process.
        pub fn activity_beat(now:i64,since:Option<i64>,input:Option<i64>,away:bool,call:bool,enabled:bool,opened:bool)->ActivityBeat {
            let front_ms = since.map_or(0, |at| now.saturating_sub(at));
            let input_us = input.map(|at| now.saturating_sub(at).saturating_mul(1000));
            beat_elapsed(front_ms, input_us, away, call, enabled, opened)
        }
        /// Count a loss once, after the connection was up. Turning it off forgets that interval.
        pub fn activity_connection(state:&str,enabled:bool,up:bool,lost:Option<i64>,now:i64)->ActivityConnection{
            connection_at(state, enabled, up, lost, now, 1000)
        }
        /// The app covers a pane, a pane covers a list, a page covers the layer's floor.
        pub fn activity_front(layers:Vec<ActivityLayer>)->ActivityFront {
            let mut out=ActivityFront{screen:None,sheet:None};
            for name in ["app","pane","list"]{
                if let Some(layer)=layers.iter().find(|l|l.layer==name){
                    if out.screen.is_none(){out.screen=layer.page.clone().or_else(||layer.floor.clone());}
                    if out.sheet.is_none(){out.sheet=layer.sheet.clone();}
                }
            }
            out
        }
        /// Only a change of the foremost sheet opens a sheet. A tab changing
        /// underneath a pane is counted separately from visiting a new page.
        pub fn activity_surface(previous:Vec<ActivityLayer>,action:&str,layer:&str,name:Option<&str>,current:&str)->ActivitySurface{
            let mut layers=previous;
            if layers.is_empty(){
                layers=["app","pane","list"].map(|key| ActivityLayer{layer:key.into(),page:None,floor:None,sheet:None}).to_vec();
            }
            let old=activity_front(layers.clone());
            let mut tab=None;
            let mut changed=false;
            let value=name.filter(|v|!v.is_empty()).map(str::to_owned);
            if let Some(row)=layers.iter_mut().find(|l|l.layer==layer){
                match action{
                    "page"=>{row.page=value;changed=true;}
                    "floor" if value.is_some() && row.floor!=value=>{
                        if row.floor.is_some() && layer=="list" {tab=value.clone();}
                        row.floor=value;changed=true;
                    }
                    "left" if row.floor==value=>{row.floor=None;changed=true;}
                    "sheet"=>row.sheet=value,
                    _=>{}
                }
            }
            let front=activity_front(layers.clone());
            let screen=front.screen.filter(|s|changed && s!=current);
            let list=tab.filter(|s|s!=screen.as_deref().unwrap_or(current));
            let opened=front.sheet.clone().filter(|_|front.sheet!=old.sheet);
            let pages=layers.iter().map(|l|l.page.clone().or_else(||l.floor.clone())).collect();
            ActivitySurface{layers,pages,sheet:front.sheet,screen,opened,list}
        }
        /// A duplicate notification from the navigator doesn't restart the screen timer.
        pub fn activity_screen(name:&str,prior:&str,since:Option<i64>,now:i64)->ActivityScreen{
            screen_after(name, prior, since.map(|at| now.saturating_sub(at) / 1000))
        }
        /// A page name made from one of the app's own translated labels.
        pub fn activity_name(kind:&str,own:Option<&str>,bare:bool)->String{
            let part=slug(own.unwrap_or_default());
            if kind.is_empty(){return part}
            if !part.is_empty(){format!("{kind}/{part}")}else if bare{kind.into()}else{String::new()}
        }
        /// Only static UI keys can name a control. Do not add dynamic widget keys to this list.
        pub fn activity_controls()->Vec<String>{
            ["welcome-sign-in",
"welcome-continue",
"welcome-add-referral",
"composer-send",
"composer-plus",
"add-friend",
"add-me-copy",
"add-me-qr",
"call-friend",
"call-banner-pop-out",
"call-more",
"call-island-leave",
"call-island-mute",
"call-island-open",
"call-mini-leave",
"call-mini-mute",
"call-mini-deafen",
"call-mini-back",
"quick-mark-read",
"messages-open-palette",
"archived-row",
"share-feedback",
"feedback-tab-open",
"hover-react-more",
"hover-reply",
"hover-thread",
"hover-edit",
"composer-emoji",
"composer-stickers",
"composer-mic",
"composer-field",
"secure-notice"].into_iter().map(String::from).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn foreground_is_capped_across_suspension() {
        let beat = activity_beat(999_000, Some(0), Some(0), true, true, true, true);
        assert_eq!(beat.elapsed, 240_000);
        assert!(!beat.recent);
        assert!(beat.capture);
        assert!(!activity_beat(0, None, None, false, true, false, true).capture);
    }
    #[test]
    fn a_relay_is_back_only_after_a_loss() {
        let up = activity_connection("up", true, false, None, 1);
        assert!(up.change.is_none());
        let lost = activity_connection("connecting", true, up.up, up.lost, 2);
        assert_eq!(activity_connection("up", true, lost.up, lost.lost, 3002).after, Some(3));
        assert_eq!(activity_name("settings", Some("  Mute  &  Hold!"), true), "settings/mute-hold");
    }
}

#[cfg(test)]
mod layer_recording {
    use super::*;
    use crate::json::Json;
    #[test]
    fn visible_page_sheet_and_event_order() {
        let input = Json::read(include_str!("../../vectors/activity_layers_v1.json")).unwrap();
        let mut layers = Vec::new();
        let mut current = String::new();
        for row in input.list().unwrap() {
            let [label, screen, sheet, events, pages] = row.list().unwrap() else { panic!() };
            let mut words = label.str().unwrap().split_whitespace();
            let view = activity_surface(layers, words.next().unwrap(), words.next().unwrap(), words.next(), &current);
            let mut sent = Vec::new();
            if let Some(next) = view.screen {
                current = next;
                sent.push(("screen", current.as_str()));
            }
            if let Some(name) = view.list.as_deref() {
                sent.push(("listShown", name));
            }
            if let Some(name) = view.opened.as_deref() {
                sent.push(("sheetOpened", name));
            }
            assert_eq!(screen.str(), Some(current.as_str()));
            assert_eq!(sheet.str(), view.sheet.as_deref());
            let expected = events
                .list()
                .unwrap()
                .iter()
                .map(|e| {
                    let [key, val] = e.list().unwrap() else { panic!() };
                    (key.str().unwrap(), val.str().unwrap())
                })
                .collect::<Vec<_>>();
            assert_eq!(sent, expected);
            assert_eq!(view.pages.iter().map(|p| p.as_deref()).collect::<Vec<_>>(), pages.list().unwrap().iter().map(Json::str).collect::<Vec<_>>());
            layers = view.layers;
        }
    }
}
