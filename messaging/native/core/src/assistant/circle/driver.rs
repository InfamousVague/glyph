//! Commands given to the browser driver. The browser process and socket belong to the computer.
pub mod chords;
pub mod plan;
pub mod registry;
#[cfg(test)]
mod replay;
use super::super::browser;
use crate::json::Json;
use crate::text::{is_gap, units};
use crate::{calls, json, wire};
use std::collections::HashSet;

wire! {
    pub struct BrowserTab {pub id:String,pub title:String,pub url:String}
    pub struct BrowserState {pub block:String,pub pending:Vec<String>}
    pub struct BrowserInput {
        pub enabled:bool,pub button:String,pub clicks:i64,pub modifiers:i64,pub repeat:i64,
        pub seconds:f64,pub wait_ms:i64,pub depth:i64,pub scroll:i64,pub dx:i64,pub dy:i64,pub valid_direction:bool,
    }
    pub struct BrowserZoom {pub x:f64,pub y:f64,pub width:f64,pub height:f64,pub scale:f64}
}

fn modifier(s: &str) -> Option<i64> {
    Some(match units::trim(s).to_ascii_lowercase().as_str() {
        "alt" | "option" | "opt" => 1,
        "ctrl" | "control" => 2,
        "meta" | "cmd" | "command" | "super" | "win" | "windows" => 4,
        "shift" => 8,
        _ => return None,
    })
}

calls! {
    now {
        /// The tools this browser supports.
        pub fn driver_members()->Vec<String> {browser::MEMBERS.iter().map(|s|s.to_string()).collect()}
        /// The address supplied to Page.navigate.
        pub fn driver_address(raw:&str)->Option<String> {browser::address(raw)}
        /// The requested sequence and the limits for its inputs.
        pub fn driver_input(name:&str,input:&str)->BrowserInput {
            let data=Json::read(input).unwrap_or_default();
            let number=|key,default|data.get(key).and_then(Json::whole).unwrap_or(default);
            let clicks=match name {"double_click"=>2,"triple_click"=>3,_=>1};
            let button=match name {"right_click"=>"right","middle_click"=>"middle",_=>"left"};
            let seconds=data.get("duration").and_then(Json::real).unwrap_or(1.0).clamp(0.,30.);
            let modifiers=match data.get("modifiers") {
                Some(Json::List(v))=>v.iter().filter_map(Json::str).filter_map(modifier).fold(0,|a,b|a|b),
                Some(Json::Text(s))=>s.split(|c|is_gap(c)||matches!(c,'+'|',')).filter_map(modifier).fold(0,|a,b|a|b),
                _=>0,
            };
            let scroll=number("scroll_amount",3).clamp(1,10);
            let dist=100*scroll;
            let (dx,dy)=match data.get_str("scroll_direction").unwrap_or("down") {
                "up"=>(0,-dist),"down"=>(0,dist),"right"=>(dist,0),"left"=>(-dist,0),_=>(0,0)
            };
            BrowserInput{enabled:browser::MEMBERS.contains(&name),button:button.into(),clicks,modifiers,repeat:number("repeat",1).clamp(1,100),
                seconds,wait_ms:(seconds*1000.).round() as i64,depth:if name=="find"{1000}else{number("depth",15).clamp(1,1000)},scroll,dx,dy,valid_direction:dx!=0||dy!=0}
        }
        /// A piece of the current viewport in CSS pixels.
        pub fn driver_zoom(region:Vec<f64>)->Option<BrowserZoom> {
            let [x0,y0,x1,y1]=region.as_slice() else {return None};
            if region.iter().any(|v|!v.is_finite()){return None;}
            let (x,y)=(x0.clamp(0.,1280.),y0.clamp(0.,800.));
            let (width,height)=(x1.clamp(0.,1280.)-x,y1.clamp(0.,800.)-y);
            if width<1. || height<1. {return None;}
            Some(BrowserZoom{x,y,width,height,scale:(1280./width).min(800./height).min(8.)})
        }
        /// Words in a browser result.
        pub fn driver_clip(text:&str,most:u32)->String {
            let mut clean=String::new();
            let mut gap=false;
            for c in text.chars(){
                if c.is_ascii_control() || matches!(c,'\u{2028}'|'\u{2029}') {
                    if !gap {clean.push(' ');}
                    gap=true;
                } else {clean.push(c);gap=false;}
            }
            super::cut(units::trim(&clean),most as usize)
        }
        /// A new tab reports only itself. Listing and switching keep any other changes for the next result.
        pub fn driver_state(tabs:Vec<BrowserTab>,active:Option<&str>,pending:Vec<String>,opened:Option<String>,changes:bool)->BrowserState {
            let ids:HashSet<_>=tabs.iter().map(|t|t.id.as_str()).collect();
            let mut events=vec![];
            let mut left=vec![];
            let report=|id:&str|json!({"type":"tab_opened","tab_id":id});
            if let Some(id)=opened {
                if ids.contains(id.as_str()){events.push(report(&id));}
                left.extend(pending.into_iter().filter(|s|s!=&id));
            } else if changes {
                events.extend(pending.iter().filter(|s|ids.contains(s.as_str())).map(|s|report(s)));
            } else {left=pending;}
            let rows:Vec<_>=tabs.iter().take(100).map(|tab|json!({"tab_id":tab.id.as_str(),"title":driver_clip(&tab.title,300),"url":driver_clip(&tab.url,2000)})
                .and("active",(active==Some(tab.id.as_str())).then_some(true))).collect();
            let block=json!({"type":"browser_state","tabs":rows}).and("state_changes",(!events.is_empty()).then_some(events));
            BrowserState{block:block.to_string(),pending:left}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pointer_scroll_and_keyboard() {
        let action = driver_input("double_click", r#"{"modifiers":"ctrl+shift","repeat":1000,"scroll_amount":20,"scroll_direction":"left"}"#);
        assert_eq!((action.clicks, action.modifiers, action.repeat, action.dx), (2, 10, 100, -1000));
        assert_eq!(driver_zoom(vec![0., 0., 20., 20.]).unwrap().scale, 8.);
        assert!(driver_zoom(vec![2000., 0., 3000., 800.]).is_none());
        assert_eq!(driver_address("localhost:8000").as_deref(), Some("http://localhost:8000"));
        assert!(driver_address("file:///notes").is_none());
    }
    #[test]
    fn a_tab_opened_by_a_page_is_reported_once() {
        let tab = BrowserTab { id: "a".into(), title: "a\n b".into(), url: "about:blank".into() };
        let first = driver_state(vec![tab.clone()], Some("a"), vec!["a".into()], None, false);
        assert!(!first.block.contains("state_changes"));
        let next = driver_state(vec![tab], None, first.pending, None, true);
        assert!(next.block.contains("tab_opened") && next.pending.is_empty());
    }
}
