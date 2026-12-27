//! Choices shared by Flutter's appearance and assistant screens. Positions refer
//! to the snapshot supplied by the caller so Flutter can keep its own objects.
pub mod circles;
pub mod contacts;
pub mod forms;
pub mod gates;
pub mod people;
use crate::account::profile::worn::{self, Kind};
use crate::text::units;
use crate::{calls, wire};
use std::collections::HashSet;

wire! {
    pub struct ScreenTagStyle {pub valid:bool,pub level:i64,pub moonfae:bool,pub filigree:bool,pub frame:bool}
    pub struct ScreenPack {pub name:String,pub author:String,pub tags:Vec<String>}
    pub struct ScreenWardrobe {
        pub listed:Vec<String>,pub unlocked:Vec<String>,pub shop:Vec<String>,pub panel:Option<String>,
        pub more:bool,pub custom:bool,pub picture:String,pub selected:Option<String>,
    }
    pub struct ScreenFixSpace {pub seed:String,pub kind:String}
    pub struct ScreenFixPage {pub spaces:Vec<u32>,pub current:Option<u32>,pub devices:Vec<String>}
    pub struct ScreenModelControls {pub selected:bool,pub download:bool,pub confirmation:bool}
    pub struct ScreenImageProviders {pub multiple:bool,pub selected:Option<u32>}
    pub struct ScreenImageInputs {pub generate:bool,pub codex:bool,pub oauth:bool,pub token:bool}
}

calls! {
    now {
        /// Unrecognised frames use the top prismatic style. Only a full match
        /// selects a plate, even for the plain Orbit frame in the shop.
        pub fn screen_tag_style(id:&str,worn:&str)->ScreenTagStyle {
            let fields=worn.strip_prefix(id).and_then(|s|s.strip_prefix('-')).unwrap_or_default().split('-').collect::<Vec<_>>();
            let shape=match (id,fields.as_slice()) {
                ("galaxy",[level,wings,frame @ ("uplink"|"filigree")])=>Some((*level,*wings,*frame=="filigree")),
                ("lotus"|"star-spine"|"orbit",[level,wings])=>Some((*level,*wings,false)),
                _=>None,
            };
            let valid=shape.filter(|(level,wings,_)|matches!(*level,"1"|"2"|"3"|"4"|"5")&&matches!(*wings,"prismatic"|"moonfae"));
            let (level,wings,filigree)=valid.unwrap_or(("5","prismatic",false));
            ScreenTagStyle{valid:valid.is_some(),level:i64::from(level.as_bytes()[0]-b'0'),moonfae:wings=="moonfae",filigree,frame:valid.is_some()||worn==id}
        }
        pub fn screen_pack_matches(query:&str,packs:Vec<ScreenPack>)->Vec<u32>{
            let query=units::trim(query).to_lowercase();
            packs.into_iter().enumerate().filter_map(|(i,p)|{
                let found=query.is_empty()||[p.name,p.author].into_iter().chain(p.tags).any(|s|s.to_lowercase().contains(&query));
                found.then_some(i as u32)
            }).collect()
        }
        pub fn screen_tint(text:&str)->Option<i64>{
            let hex=text.replacen('#',"",1);
            if units::length(&hex)!=6 { return None; }
            let number=i64::from_str_radix(units::trim(&hex),16).ok()?;
            Some(i64::from(0xff000000u32|number as u32))
        }
        pub fn screen_wardrobe(kind:&str,held:Vec<String>,catalog:Vec<&str>,store:bool,worn_id:&str,banner:&str,browser:bool)->ScreenWardrobe{
            let mut listed=vec![];
            let mut unlocked=vec![];
            let mut shop=vec![];
            let mut panel=None;
            let mut picture=String::new();
            let mut custom=false;
            if let Some(kind)=Kind::ALL.into_iter().find(|it|it.key()==kind){
                if kind == Kind::Banner { picture = banner.into(); custom = !browser; }
                let available=catalog.into_iter().collect::<HashSet<_>>();
                panel=worn::find(kind,worn_id)
                    .filter(|p|p.is_open_to(&held)&&(!p.levels.is_empty()||!p.choices.is_empty())).map(|p|p.item());
                for p in worn::listed(kind,&held) {
                    let open=p.is_open_to(&held);
                    let item=p.item();
                    if !available.contains(item.as_str()) || (store&&!open&&p.price.is_some()){continue;}
                    if open {unlocked.push(item.clone());}
                    else if p.price.is_some()&&p.pack.is_none_or(|pack|held.iter().any(|s|s==pack)){shop.push(item.clone());}
                    listed.push(item);
                }
            }
            let selected=picture.is_empty().then(||worn_id.to_owned());
            let more=!store&&listed.len()>unlocked.len();
            ScreenWardrobe{listed,unlocked,shop,panel,more,custom,picture,selected}
        }
        pub fn screen_fix_page(rooms:Vec<ScreenFixSpace>,selected:&str,allowed:Vec<String>,asked:Vec<String>)->ScreenFixPage {
            let spaces=rooms.iter().enumerate().filter_map(|(i,s)|(s.kind=="text").then_some(i as u32)).collect::<Vec<_>>();
            let current=spaces.iter().copied().find(|i|rooms[*i as usize].seed==selected);
            let mut seen=HashSet::new();
            let devices=allowed.into_iter().chain(asked).filter(|id|seen.insert(id.clone())).collect();
            ScreenFixPage{spaces,current,devices}
        }
        pub fn screen_model_controls(ready:bool,active:bool,picked:bool,checking:bool,confirm:bool)->ScreenModelControls {
            ScreenModelControls{selected:ready&&picked,download:!checking&&!confirm&&!ready&&!active,confirmation:confirm&&!checking&&!ready}
        }
        pub fn screen_code_folder(path:&str)->String {
            if path=="/"{path.into()}else{path.strip_suffix('/').unwrap_or(path).into()}
        }
        pub fn screen_image_providers(ids:Vec<&str>,requested:Option<&str>)->ScreenImageProviders{
            let selected=ids.iter().position(|id|requested.is_none_or(|want|want==*id)).map(|i|i as u32);
            ScreenImageProviders{multiple:ids.len()>1,selected}
        }
        pub fn screen_image_inputs(checked:bool,prompt:&str,supported:bool,codex_client:bool,client:bool,has_token:bool)->ScreenImageInputs{
            ScreenImageInputs{generate:checked&&!units::trim(prompt).is_empty(),codex:supported&&codex_client,oauth:client,token:has_token}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;

    #[test]
    fn screen_choices_dart_answers() {
        let old = Json::read(include_str!("../vectors/screen_choices_v3.json")).unwrap();
        for row in old.get("skins").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let answer = screen_tag_style(r[0].str().unwrap(), r[1].str().unwrap());
            assert_eq!(Some(answer.valid), r[2].bool());
            assert_eq!(Some(answer.level), r[3].int());
            assert_eq!(Some(answer.moonfae), r[4].bool());
            assert_eq!(Some(answer.filigree), r[5].bool());
        }
        for row in old.get("tints").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            assert_eq!(screen_tint(r[0].str().unwrap()), r[1].int());
        }
        for (mask, row) in old.get("models").unwrap().list().unwrap().iter().enumerate() {
            let f = |i: usize| mask & (1usize << i) != 0;
            let a = screen_model_controls(f(0), f(1), f(2), f(3), f(4));
            assert_eq!(vec![a.selected, a.download, a.confirmation], row.list().unwrap().iter().map(|v| v.bool().unwrap()).collect::<Vec<_>>());
        }
        let ids = |s: &str| s.split(' ').map(str::to_owned).collect();
        let page = screen_fix_page(
            vec![ScreenFixSpace { seed: "voice".into(), kind: "voice".into() }, ScreenFixSpace { seed: "text".into(), kind: "text".into() }],
            "voice",
            ids("a b c a"),
            ids("a b d"),
        );
        assert_eq!(page.spaces, vec![1]);
        assert_eq!(page.current, None);
        assert_eq!(page.devices, old.get("devices").unwrap().list().unwrap().iter().map(|v| v.str().unwrap()).collect::<Vec<_>>());
    }

    #[test]
    fn screen_choices_local_controls() {
        assert_eq!(screen_code_folder("/"), "/");
        assert_eq!(screen_code_folder("a//"), "a/");
        assert_eq!(screen_pack_matches("  fO ", vec![ScreenPack { name: "A".into(), author: "B".into(), tags: vec!["Food".into()] }]), vec![0]);
        assert_eq!(screen_image_providers(vec!["a", "b", "b"], Some("b")).selected, Some(1));
        assert!(!screen_image_inputs(true, " ", true, true, true, false).generate);
        let look = screen_wardrobe("bn", vec![], vec![], false, "art", "portrait", false);
        assert!(look.custom && look.selected.is_none() && look.listed.is_empty());
    }
}
