//! Rows and counts for the recap and the small lists reached through Settings.
use crate::{
    calls,
    json::{Json, Map},
    text::{is_gap, units},
    wire,
};
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
};
use unicode_segmentation::UnicodeSegmentation;

wire! {
    pub struct PanelSource {
        pub name:String,
        pub dm:bool,
        pub checked:bool,
    }
    pub struct PanelSourceList {
        pub rows:Vec<u32>,
        pub all:bool,
    }
    pub struct PanelCard {
        pub kind:String,
        pub count:i64,
        pub unread:i64,
        pub missed:bool,
        pub last:i64,
    }
    pub struct PanelTotals {
        pub total:Vec<i64>,
        pub missed:Vec<i64>,
        pub sum:i64,
    }
    pub struct PanelAsset {
        pub message:u32,
        pub asset:Option<u32>,
        pub url:Option<String>,
    }
    pub struct PanelLine {
        pub text:String,
        pub assets:Vec<String>,
    }
    pub struct PulseEntry {
        pub key:String,
        pub time:i64,
    }
    pub struct PulseKey {
        pub key:String,
        pub last:u32,
        pub count:u32,
    }
    pub struct PanelPulse {
        pub hours:i64,
        pub since:i64,
        pub groups:Vec<PulseKey>,
        pub active:Option<String>,
        pub rows:Vec<u32>,
    }
    pub struct PanelSlot {
        pub id:String,
        pub hours:i64,
    }
    pub struct PanelDelivery {
        pub included:bool,
        pub source:String,
        pub time:i64,
    }
    pub struct PanelTip {
        pub sender:String,
        pub count:i64,
    }
    pub struct PanelStore {
        pub active:Option<u32>,
        pub featured:Option<u32>,
        pub pieces:Vec<u32>,
        pub scene:String,
    }
}

fn links(mut text: &str) -> Vec<String> {
    let mut out = Vec::new();
    while let Some(i) = text.find(['h', 'H']) {
        text = &text[i..];
        let len = if text.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://")) {
            8
        } else if text.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("http://")) {
            7
        } else {
            text = &text[1..];
            continue;
        };
        let rest = &text[len..];
        let end = len + rest.find(|c| is_gap(c) || matches!(c, '<' | '>')).unwrap_or(rest.len());
        if end > len {
            out.push(text[..end].into());
        }
        text = &text[end..];
    }
    out
}

/// The shared response may contain only indices, never arbitrary generated text.
fn indices(value: &str) -> bool {
    if value == "NONE" {
        return true;
    }
    if !value.starts_with(|c: char| c.is_ascii_digit()) || !value.ends_with(|c: char| c.is_ascii_digit()) {
        return false;
    }
    value.split(',').all(|part| {
        let s = part.trim_matches(is_gap);
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
    })
}

calls! {
    now {
        pub fn panel_indices(value:&str)->bool { indices(value) }
        pub fn panel_transcript(enabled:bool,lines:Vec<&str>)->Option<String> {
            if !enabled||lines.is_empty(){return None;}
            Some(lines.into_iter().enumerate().map(|(i,l)|{
                let mut text=format!("{}. ",i+1);
                let mut newline=false;
                for c in l.chars() {
                    if matches!(c,'\r'|'\n'){if !newline{text.push(' ');} newline=true;}
                    else {text.push(c); newline=false;}
                }
                text.graphemes(true).take(240).collect::<String>()
            }).collect::<Vec<_>>().join("\n"))
        }
        pub fn panel_sources(query:&str, sources:Vec<PanelSource>)->PanelSourceList {
            let q=units::trim(query).to_lowercase();
            let mut selected:Vec<_>=sources.iter().enumerate().filter_map(|(i,s)|{
                let name=s.name.to_lowercase();
                name.contains(&q).then_some((i as u32,s.dm,name))
            }).collect();
            selected.sort_by(|a,b|a.1.cmp(&b.1).then_with(||units::order(&a.2,&b.2)));
            let all=selected.iter().all(|s|sources[s.0 as usize].checked);
            PanelSourceList{rows:selected.into_iter().map(|s|s.0).collect(),all}
        }
        pub fn panel_clock(slots:Vec<PanelSlot>)->bool{
            slots.iter().any(|s|s.hours>0||matches!(s.id.as_str(),"activity"|"topicTides"))
        }
        pub fn panel_cards(tile:&str,cards:Vec<PanelCard>)->Vec<u32>{
            let mut indexes:Vec<_>=cards.iter().enumerate().filter_map(|(i,c)| {
                (match tile {"dms"=>c.kind=="dm","circles"=>c.kind=="circle","chats"=>c.kind=="chat","missed"=>c.missed,_=>true}).then_some(i as u32)
            }).collect();
            if tile!="missed" {indexes.sort_by_key(|i|Reverse(cards[*i as usize].last));}
            indexes
        }
        pub fn panel_totals(kinds:Vec<&str>,cards:Vec<PanelCard>)->PanelTotals{
            let mut out=PanelTotals{total:vec![0;kinds.len()],missed:vec![0;kinds.len()],sum:0};
            for c in cards {
                if let Some(i)=kinds.iter().position(|k|*k==c.kind) {
                    out.total[i]=out.total[i].wrapping_add(c.count.max(c.unread));
                    out.missed[i]=out.missed[i].wrapping_add(c.unread);
                }
                out.sum=out.sum.wrapping_add(c.unread);
            }
            out
        }
        pub fn panel_media(filter:&str,lines:Vec<PanelLine>)->Vec<PanelAsset>{
            let mut out=Vec::new();
            for (i,line) in lines.into_iter().enumerate(){
                for (a,kind) in line.assets.iter().enumerate(){
                    if filter.is_empty()||kind==filter{out.push(PanelAsset{message:i as u32,asset:Some(a as u32),url:None});}
                }
                if filter.is_empty()||filter=="link"{
                    for url in links(&line.text){out.push(PanelAsset{message:i as u32,asset:None,url:Some(url)});}
                }
            }
            out
        }
        pub fn panel_pulse(entries:Vec<PulseEntry>,now:i64,hours:i64,source:Option<&str>)->PanelPulse {
            let hours=if hours==0 {24} else {hours};
            let since=now.saturating_sub(hours.saturating_mul(3_600_000_000));
            let mut groups:Vec<PulseKey>=vec![];
            let mut places=HashMap::new();
            let mut rows=Vec::new();
            for (i,e) in entries.iter().enumerate(){
                if e.time<=since || e.time>now {continue;}
                let place=*places.entry(e.key.as_str()).or_insert(groups.len());
                if place==groups.len(){groups.push(PulseKey{key:e.key.clone(),last:0,count:0});}
                groups[place].count+=1;
                groups[place].last=i as u32;
                rows.push(i as u32);
            }
            let active=source.filter(|s|places.contains_key(*s));
            if let Some(id)=active{rows.retain(|i|entries[*i as usize].key==id);}
            PanelPulse{hours,since,groups,active:active.map(String::from),rows}
        }
        pub fn panel_deliveries(rows:Vec<PanelDelivery>,sources:Vec<&str>,hours:i64,now:i64)->Vec<u32>{
            let end=now.saturating_add(hours.saturating_mul(3_600_000_000));
            rows.into_iter().enumerate().filter_map(|(i,r)|{
                (r.included && (sources.is_empty()||sources.contains(&r.source.as_str())) && (hours==0||r.time<=end)).then_some(i as u32)
            }).collect()
        }
        pub fn panel_recordings(times:Vec<Option<i64>>)->Vec<u32>{
            let mut out:Vec<_>=times.iter().enumerate().filter_map(|(i,t)|t.map(|time|(i as u32,time))).collect();
            out.sort_by_key(|r|Reverse(r.1));
            out.into_iter().take(6).map(|r|r.0).collect()
        }
        pub fn panel_changes(changed:Vec<bool>)->Vec<u32>{
            changed.into_iter().enumerate().filter_map(|(i,yes)|yes.then_some(i as u32)).take(12).collect()
        }
        pub fn panel_recent(times:Vec<Option<i64>>)->Vec<u32>{
            let mut rows:Vec<_>=(0..times.len() as u32).collect();
            rows.sort_by_key(|i|Reverse(times[*i as usize]));
            rows.truncate(4);
            rows
        }
        pub fn panel_first_amount(amount:i64)->i64{
            crate::money::pages::first_message_choices().into_iter().min_by_key(|x|x.abs_diff(amount)).unwrap_or_default()
        }
        pub fn panel_amount(raw:&str,positive:bool)->Option<i64>{
            units::integer(raw).filter(|n|!positive||*n>0)
        }
        pub fn panel_vouchers(until:Vec<i64>,millis:i64)->Vec<u32>{
            until.into_iter().enumerate().filter_map(|(i,t)|(t>millis/1000).then_some(i as u32)).collect()
        }
        pub fn panel_tip_rows(items:Vec<PanelTip>)->Vec<PanelTip>{
            let mut rows:Vec<PanelTip>=Vec::new();
            let mut places=HashMap::new();
            for item in items {
                let i=*places.entry(item.sender.clone()).or_insert(rows.len());
                if i==rows.len(){rows.push(item);}else{rows[i].count=rows[i].count.wrapping_add(item.count);}
            }
            rows.sort_by_key(|r|Reverse(r.count));
            rows
        }
        pub fn panel_pay_enabled(spends:bool,store:bool)->bool{spends&&!store}
        pub fn panel_store(scenes:Vec<&str>,active:Option<&str>,slide:i64,selected:Vec<&str>,sold:Vec<&str>)->PanelStore{
            let active=active.and_then(|id|scenes.iter().position(|s|*s==id)).map(|i|i as u32);
            let featured=(!scenes.is_empty()).then(||slide.rem_euclid(scenes.len() as i64) as u32);
            let scene=active.or(featured).map(|i|scenes[i as usize]).unwrap_or("orbit").to_owned();
            let available:HashSet<_>=sold.into_iter().collect();
            let pieces=selected.into_iter().enumerate().filter_map(|(i,id)|available.contains(id).then_some(i as u32)).collect();
            PanelStore{active,featured,pieces,scene}
        }
        pub fn panel_api_example(method:&str)->String{
            let method=Json::read(method).unwrap_or_default();
            if let Some(value)=method.get("example").filter(|v|v.map().is_some()){return value.to_string();}
            let mut example=Map::default();
            for p in method.get("params").and_then(Json::list).unwrap_or_default(){
                if p.get("required").and_then(Json::bool)==Some(true)
                    && let Some(value)=p.get("example").filter(|v|!matches!(v,Json::Null))
                    && let Some(name)=p.get_str("name"){example.set(name,value.clone());}
            }
            Json::Map(example).to_string()
        }
        pub fn panel_api_parameters(typed:&str)->Option<String>{
            let text=units::trim(typed);
            if text.is_empty(){return Some("{}".into());}
            Json::read(text)?.map()?;
            Some(text.to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{json, json::Json};
    fn indexes(v: Vec<u32>) -> Json {
        Json::from(v.into_iter().map(i64::from).collect::<Vec<_>>())
    }

    #[test]
    fn dashboard_panels() {
        let cases = Json::read(include_str!("../../vectors/dashboard_panels_v1.json")).unwrap();
        for case in cases.list().unwrap() {
            let r = case.list().unwrap();
            let text = || r[1].str().unwrap();
            let got = match r[0].str().unwrap() {
                "indices" => Json::from(panel_indices(text())),
                "links" => Json::from(links(text())),
                "amount" => Json::from(panel_amount(text(), false)),
                "price" => Json::from(panel_first_amount(r[1].int().unwrap())),
                "palette" => indexes(panel_recent(r[1].list().unwrap().iter().map(Json::int).collect())),
                "pulse" => {
                    let entries = ["c", "a", "b", "a", "b"]
                        .into_iter()
                        .zip([0, 1, 4, 10, 11])
                        .map(|(key, time)| PulseEntry { key: key.into(), time: time * 360_000_000 })
                        .collect();
                    indexes(panel_pulse(entries, 3_600_000_000, 1, r[1].str()).rows)
                }
                "source" => {
                    let sources = [("Alpha", true), ("Book", false), ("#one", false), ("Zoo", true), ("air", false)]
                        .into_iter()
                        .map(|(name, dm)| PanelSource { name: name.into(), dm, checked: true })
                        .collect();
                    indexes(panel_sources(text(), sources).rows)
                }
                "cards" => {
                    let cards = [("dm", 5, 2, 3), ("chat", 1, 3, 1), ("circle", 6, 1, 0), ("dm", 0, 5, 2)]
                        .into_iter()
                        .map(|(k, last, count, unread)| PanelCard { kind: k.into(), last, count, unread, missed: unread > 0 })
                        .collect();
                    indexes(panel_cards(text(), cards))
                }
                _ => panic!("{case}"),
            };
            assert_eq!(&got, r.last().unwrap(), "{case}");
        }
        let method = json!({"params":json!([json!({"name":"a","example":5i64,"required":true}),json!({"name":"b","example":6i64})])});
        assert_eq!(panel_api_example(&method.to_string()), r#"{"a":5}"#);
        assert_eq!(panel_api_parameters(" [] "), None);
        assert_eq!(panel_api_parameters("  ").as_deref(), Some("{}"));
    }
}
