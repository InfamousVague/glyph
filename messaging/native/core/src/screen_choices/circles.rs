//! Navigation, drafts and actions for a circle and its live room.
use super::contacts::screen_selected;
use crate::circles::pages::CircleSection;
use crate::circles::record::SpaceKind;
use crate::text::units;
use crate::{calls, wire};
use std::collections::HashSet;

wire! {
    pub struct ScreenCircleSettings {
        pub groups:Vec<CircleSection>,pub views:Vec<CircleSection>,pub active:Option<CircleSection>,pub keep:bool,
    }
    pub struct ScreenCircleSpace {
        pub offer:bool,pub sms:Option<String>,pub mode:Option<String>,pub show_mode:bool,pub name:String,pub checked:bool,
    }
    pub struct ScreenDraftSpace {pub name:String,pub kind:SpaceKind}
    pub struct ScreenSpaceControls {pub agents:bool,pub read_only:bool,pub admins_only:bool,pub web:bool}
    pub struct ScreenCircleRelay {pub mine:bool,pub withdraw:bool,pub local:bool}
    pub struct ScreenCircleRole {pub id:String,pub signs:bool}
    pub struct ScreenRoleReview {pub roles:Vec<u32>,pub admin:bool}
    pub struct ScreenCirclePlugins {pub order:Vec<u32>,pub packed:bool}
    pub struct ScreenLiveCircle {pub seed:String,pub spaces:Vec<String>}
    pub struct ScreenLiveSpot {pub circle:u32,pub space:u32}
    pub struct ScreenLiveCard {pub hidden:bool,pub planning:bool,pub reviewing:bool,pub suggest:bool}
    pub struct ScreenLiveVoice {pub id:String,pub muted:bool,pub level:f64}
}

calls! {
    now {
        pub fn screen_circle_home(section:CircleSection)->CircleSection{
            use CircleSection::*;
            match section{Paid=>Overview,Roles=>Members,Welcome=>Invite,_=>section}
        }
        pub fn screen_circle_settings(sections:Vec<CircleSection>,target:CircleSection)->ScreenCircleSettings{
            let mut groups=Vec::new();
            let mut views=Vec::new();
            for &s in &sections{
                let home=screen_circle_home(s);
                if !groups.iter().any(|g|screen_circle_home(*g)==home){groups.push(s);}
                if home==screen_circle_home(target){views.push(s);}
            }
            let keep=sections.contains(&target);
            let active=if keep{Some(target)}else{sections.first().copied()};
            ScreenCircleSettings{groups,views,active,keep}
        }
        pub fn screen_circle_owner(owner:&str,me:Option<&str>)->bool{!owner.is_empty()&&Some(owner)==me}
        pub fn screen_circle_may_open(kind:&str,owner:bool,spaces:bool,roles:bool)->bool{
            owner||if kind=="space"{spaces}else{roles}
        }
        pub fn screen_circle_plugins(enabled:Vec<bool>,packed:Vec<bool>)->ScreenCirclePlugins{
            let mut order=(0..enabled.len() as u32).collect::<Vec<_>>();
            order.sort_by_key(|i|!enabled[*i as usize]);
            ScreenCirclePlugins{order,packed:packed.contains(&true)}
        }
        pub fn screen_circle_role_review(roles:Vec<ScreenCircleRole>,next:Vec<&str>)->ScreenRoleReview{
            let rows=screen_selected(roles.iter().map(|r|r.id.as_str()).collect(),next);
            let admin=rows.iter().any(|i|roles[*i as usize].signs);
            ScreenRoleReview{roles:rows,admin}
        }
        pub fn screen_circle_first(flags:Vec<bool>)->Option<u32>{flags.iter().position(|b|*b).map(|i|i as u32)}
        pub fn screen_circle_rows(flags:Vec<bool>,wanted:bool)->Vec<u32>{
            flags.into_iter().enumerate().filter_map(|(i,flag)|(flag==wanted).then_some(i as u32)).collect()
        }
        pub fn screen_circle_roles(guest:bool,roles:bool)->bool{!guest&&roles}
        pub fn screen_circle_files(kinds:Vec<SpaceKind>)->Vec<u32>{
            kinds.iter().enumerate().filter_map(|(i,k)|(*k==SpaceKind::Files).then_some(i as u32)).collect()
        }
        pub fn screen_circle_recording(clear:bool,kind:Option<SpaceKind>)->bool{clear||kind==Some(SpaceKind::Files)}
        pub fn screen_circle_starters()->Vec<ScreenDraftSpace>{
            vec![ScreenDraftSpace{name:"General".into(),kind:SpaceKind::Text},ScreenDraftSpace{name:"Lounge".into(),kind:SpaceKind::Voice}]
        }
        pub fn screen_circle_draft(name:&str,fallback:&str)->String{
            let text=units::trim(name);
            if text.is_empty(){fallback.into()}else{text.into()}
        }
        pub fn screen_circle_headings(headings:Vec<String>)->Vec<String>{
            let mut seen=HashSet::new();
            headings.into_iter().filter(|h|seen.insert(h.clone())).collect()
        }
        pub fn screen_circle_space(kind:SpaceKind,mode:&str,can_text:bool,checked:bool,me:Option<&str>,typed:&str,fallback:&str)->ScreenCircleSpace{
            let offer=kind==SpaceKind::Text&&mode!="a"&&can_text;
            let sms=me.filter(|_|checked&&offer).map(str::to_owned);
            let show_mode=kind!=SpaceKind::Files;
            let name=if !units::trim(typed).is_empty(){typed}else if sms.is_some(){"Texts"}else{fallback}.into();
            ScreenCircleSpace{offer,sms,mode:(show_mode&&mode!="m").then(||mode.into()),show_mode,name,checked:checked&&mode!="a"}
        }
        pub fn screen_space_controls(kind:SpaceKind,blend:bool,mode:&str,may_open:bool,open:bool)->ScreenSpaceControls{
            let agents=kind!=SpaceKind::Files&&!blend;
            ScreenSpaceControls{agents,read_only:agents&&mode!="a",admins_only:!blend&&matches!(kind,SpaceKind::Voice|SpaceKind::Open),web:may_open||open}
        }
        pub fn screen_circle_relay(me:Option<&str>,host:&str,grant:bool,relay:&str,local:Option<&str>)->ScreenCircleRelay{
            let mine=Some(host)==me;
            ScreenCircleRelay{mine,withdraw:mine||grant,local:mine&&local==Some(relay)}
        }
        pub fn screen_circle_passes(store:bool,member:Vec<bool>,invites:Vec<bool>)->bool{
            !store&&(member.contains(&true)||invites.contains(&true))
        }
        pub fn screen_circle_charge(blend:bool,paid:bool)->bool{!blend&&paid}
        pub fn screen_blend_manage(joined:bool,edit:bool)->bool{joined&&edit}
        pub fn screen_live_spots(circles:Vec<ScreenLiveCircle>,seed:Option<&str>,target:Option<&str>,channel:Option<&str>)->Vec<ScreenLiveSpot>{
            let mut spots=vec![];
            for (i,c) in circles.iter().enumerate(){
                if seed.is_some_and(|s|s!=c.seed)||channel.is_some()&&target!=Some(c.seed.as_str()){continue;}
                for (j,s) in c.spaces.iter().enumerate(){
                    if channel.is_none_or(|id|id==s){spots.push(ScreenLiveSpot{circle:i as u32,space:j as u32});}
                }
            }
            spots
        }
        pub fn screen_live_card(sheet:bool,goal:bool,invites:bool,planning:bool,inviting:bool)->ScreenLiveCard{
            let planning=planning&&!goal;
            ScreenLiveCard{hidden:sheet&&!goal&&!invites,planning,reviewing:inviting&&!planning,suggest:invites&&!planning}
        }
        pub fn screen_live_speaker(active:bool,people:Vec<ScreenLiveVoice>,threshold:f64)->Option<String>{
            if !active{return None;}
            people.into_iter().find(|p|!p.muted&&p.level>threshold).map(|p|p.id)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;
    fn section(value: &Json) -> CircleSection {
        use CircleSection::*;
        match value.str().unwrap() {
            "overview" => Overview,
            "paid" => Paid,
            "members" => Members,
            "roles" => Roles,
            "spaces" => Spaces,
            "invite" => Invite,
            "welcome" => Welcome,
            "automod" => Automod,
            "plugins" => Plugins,
            _ => panic!(),
        }
    }
    #[test]
    fn screen_circle_dart_answers() {
        let cases = Json::read(include_str!("../../vectors/circle_choices_v3.json")).unwrap();
        for row in cases.get("groups").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let list = |i: usize| r[i].list().unwrap().iter().map(section).collect::<Vec<_>>();
            let plan = screen_circle_settings(list(0), section(&r[1]));
            assert_eq!(plan.views, list(2));
            assert_eq!(plan.groups, list(3));
            assert_eq!(plan.active, r[4].str().map(|_| section(&r[4])));
        }
        for row in cases.get("spaces").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let kind = match r[0].str().unwrap() {
                "voice" => SpaceKind::Voice,
                "files" => SpaceKind::Files,
                "open" => SpaceKind::Open,
                _ => SpaceKind::Text,
            };
            let mode = r[1].str().unwrap();
            let mask = r[2].int().unwrap();
            let plan = screen_circle_space(kind, mode, mask & 1 != 0, mask & 4 != 0, (mask & 2 != 0).then_some("who"), " ", "Default");
            assert_eq!(Some(plan.offer), r[3].bool());
            assert_eq!(Some(plan.sms.is_some()), r[4].bool());
            assert_eq!(plan.mode.as_deref(), r[5].str());
            let controls = screen_space_controls(kind, mask & 8 != 0, mode, false, false);
            assert_eq!(Some(controls.agents), r[6].bool());
            assert_eq!(Some(controls.read_only), r[7].bool());
            assert_eq!(Some(controls.admins_only), r[8].bool());
        }
    }
    #[test]
    fn screen_circle_visibility() {
        assert_eq!(screen_circle_plugins(vec![false, true, false, true], vec![]).order, vec![1, 3, 0, 2]);
        assert!(!screen_circle_relay(Some("me"), "other", true, "relay", Some("relay")).local);
        assert!(!screen_circle_passes(true, vec![true], vec![true]));
        assert!(screen_live_card(true, false, false, true, true).hidden);
        assert!(screen_live_speaker(true, vec![ScreenLiveVoice { id: "me".into(), muted: true, level: 1.0 }], 0.04).is_none());
    }
}
