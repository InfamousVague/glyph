//! When the account, relationship and device permit a screen action.
use super::contacts::ScreenBadgeSelection;
use crate::text::units;
use crate::{calls, wire};

wire! {
    pub struct ScreenAssistantAccessInput<'a> {
        pub read: bool,
        pub answerer: Option<&'a str>,
        pub me: Option<&'a str>,
        pub edit: bool,
        pub web: bool,
        pub here: bool,
        pub computer: bool,
        pub owner: &'a str,
    }
    pub struct ScreenAddLink {pub ask:String,pub fallback:Option<String>,pub note:String}
    pub struct ScreenAddChoice {pub stop:String,pub friends:bool,pub accepted:bool,pub code:Option<String>}
    pub struct ScreenCardButtons {
        pub primary:String,pub friend:bool,pub enlarge:bool,pub report:bool,pub block:bool,pub unblock:bool,pub copy:bool,
        pub chat:bool,pub links:bool,pub vouch:bool,pub known:bool,
    }
    pub struct ScreenCardProfile {pub name:String,pub username:String,pub status:String,pub bio:String}
    pub struct ScreenCardLink {pub key:String,pub value:String,pub ready:bool}
    pub struct ScreenCardRoutes {pub phone:Option<String>,pub accounts:Vec<ScreenCardLink>}
    pub struct ScreenAccountSource {pub soon:bool,pub ready:bool,pub blocked:bool}
    pub struct ScreenBlocked {pub networks:Vec<u32>,pub numbers:bool}
    pub struct ScreenAssistantAccess {pub read:bool,pub edit:bool,pub fixes:bool}
    pub struct ScreenBlendActions {pub people:bool,pub circle:bool,pub available:bool}
    pub struct ScreenRelayRefresh {pub watch:bool,pub sync:bool}
}

wire! {
    pub struct ScreenAccountPage {pub preview:bool,pub profile:bool,pub number:bool,pub callsign:bool,pub account:bool,pub pairing:bool,pub identity:bool,pub own_number:bool}
    pub struct ScreenLinkNetwork {pub linked:bool,pub soon:bool,pub sign:bool,pub configured:bool}
    pub struct ScreenLinkChoice {pub show:bool,pub action:String}
    pub struct ScreenLinkList {pub choices:Vec<ScreenLinkChoice>,pub linked:Vec<u32>,pub available:Vec<u32>,pub username:bool}
    pub struct ScreenBackground {pub can_sync:bool,pub key:String,pub file:String,pub sync:String,pub sent:String,pub known:bool}
    pub struct ScreenCssProperty {pub name:String,pub value:Option<String>}
    pub struct ScreenCssCopy {pub count:u32,pub text:String}
    pub struct ScreenCssState {pub active:bool,pub sample:bool,pub clear:bool}
    pub struct ScreenBadgeCache {pub key:String,pub badges:Vec<String>,pub shown:Option<String>}
    pub struct ScreenBadgeSource {
        pub mine:Option<ScreenBadgeCache>,pub verified:Option<bool>,pub received:Option<ScreenBadgeCache>,
        pub id:ScreenBadgeCache,pub username:Option<ScreenBadgeCache>,
    }
}

fn link_choice(network: &ScreenLinkNetwork, store: bool, paired: bool, ready: bool) -> ScreenLinkChoice {
    let n = network;
    let show = !store || n.linked || (!n.soon && (!n.sign || n.configured));
    let action = if n.linked {
        "linked"
    } else if n.soon {
        "soon"
    } else if paired || !ready {
        "offline"
    } else if n.sign && !n.configured {
        "unavailable"
    } else if n.sign {
        "browser"
    } else {
        "code"
    };
    ScreenLinkChoice { show, action: action.into() }
}

calls! {
    now {
        pub fn screen_account_page(paired:bool,desktop:bool,store:bool,callsign:bool,own:bool)->ScreenAccountPage{
            ScreenAccountPage{preview:!paired&&desktop,profile:!paired&&!desktop,number:!store&&!paired&&!desktop,callsign:!paired&&callsign,
                account:own,pairing:!own&&paired,identity:!store,own_number:!store&&(paired||desktop)}
        }
        pub fn screen_link_list(networks:Vec<ScreenLinkNetwork>,store:bool,paired:bool,ready:bool)->ScreenLinkList{
            let mut choices=vec![];
            let mut linked=vec![];
            let mut available=vec![];
            for (i,n) in networks.iter().enumerate(){
                let choice=link_choice(n,store,paired,ready);
                if n.linked{linked.push(i as u32);}
                if choice.show{available.push(i as u32);}
                choices.push(choice);
            }
            ScreenLinkList{choices,linked,username:available.is_empty(),available}
        }
        pub fn screen_background(thread:Option<i64>,people:bool,group:bool,remote:bool,known:Option<bool>)->ScreenBackground{
            let can_sync=thread.is_some()&&people&&!group&&!remote;
            let key=thread.map_or_else(||"chat_bg".to_owned(),|id|format!("chat_bg_{id}"));
            let file=thread.map_or_else(||"all".to_owned(),|id|format!("t{id}"));
            let id=thread.map_or_else(||"null".to_owned(),|id|id.to_string());
            ScreenBackground{can_sync,key,file,sync:format!("chat_bg_sync_{id}"),sent:format!("chat_bg_synced_{id}"),known:known.unwrap_or_default()}
        }
        pub fn screen_background_send(sync:bool,dirty:bool,raw:Option<&str>,sent:&str)->bool{
            sync&&dirty&&raw.is_some_and(|s|s!=sent)
        }
        pub fn screen_background_delete(before:&str,next:Option<&str>,remote:bool)->bool{
            !remote&&before=="image"&&next!=Some("image")
        }
        pub fn screen_css_copy(properties:Vec<ScreenCssProperty>)->ScreenCssCopy{
            let mut text=String::from(":root {\n");
            let mut count=0;
            for p in properties{
                if let Some(v)=p.value.filter(|s|!s.is_empty()){
                    text.push_str(&format!("  {}: {v};\n",p.name));
                    count+=1;
                }
            }
            text.push_str("}\n");
            ScreenCssCopy{count,text}
        }
        pub fn screen_css_state(typed:&str,saved:&str,on:bool)->ScreenCssState{
            ScreenCssState{active:on&&typed==saved,sample:units::trim(typed).is_empty(),clear:!typed.is_empty()}
        }
        pub fn screen_look_files(web:bool,save:bool,pick:bool)->bool{!web&&save&&pick}
        /// A verified face supersedes lookup replies. While it is pending,
        /// combine the two cached answers, preferring the id's showcase.
        pub fn screen_badge_source(catalog:Vec<&str>,source:ScreenBadgeSource)->ScreenBadgeSelection{
            let mut picked=source.id;
            if let Some(extra)=source.username{
                picked.badges.extend(extra.badges);
                picked.shown=picked.shown.or(extra.shown);
            }
            let override_badge=if let Some(mine)=source.mine{
                picked=mine;
                None
            }else if let Some(received)=source.received{
                let shown=received.shown.clone();
                if source.verified.is_some(){
                    picked.badges=received.badges;
                }
                shown
            }else{None};
            let mut result=super::contacts::screen_badges(catalog.clone(),picked.badges.iter().map(String::as_str).collect(),picked.shown.as_deref());
            if let Some(id)=override_badge{result.shown=catalog.iter().position(|s|*s==id).map(|i|i as u32);}
            result
        }


        /// An unnamed relay is tried after the local one only when a link
        /// supplies a key prefix against which the answer can be checked.
        pub fn screen_add_link(name:&str,theirs:Option<&str>,mine:Option<&str>,local:bool,default_hub:bool,key:bool,official:&str)->ScreenAddLink {
            let (ask,fallback,note)=match theirs{
                Some(host) if Some(host)!=mine&&!local=>(format!("{name}@{host}"),None,"other"),
                None if !default_hub&&key=>(name.into(),Some(format!("{name}@{official}")),"unnamed"),
                None if !default_hub=>(name.into(),None,"elsewhere"),
                _=>(name.into(),None,"")
            };
            ScreenAddLink{ask,fallback,note:note.into()}
        }
        pub fn screen_add_choice(name:&str,mine:Option<&str>,state:Option<&str>,store:bool,code:Option<&str>,accepted:Option<&str>)->ScreenAddChoice{
            let code=code.filter(|_|!store);
            let friends=state==Some("yes");
            let stop=if Some(name)==mine{"self"}else if friends&&code.is_none(){"already"}else if mine.is_none(){"name"}else{""};
            ScreenAddChoice{stop:stop.into(),friends,accepted:code.is_some()&&code==accepted,code:code.map(str::to_owned)}
        }
        pub fn screen_card_buttons(me:bool,state:Option<&str>,user:bool,named:bool,shared:bool,known_id:bool,copy:bool)->ScreenCardButtons{
            let friend=state==Some("yes");
            let blocked=state==Some("blocked");
            let primary=if me{"edit"}else if friend{"chat"}else if state==Some("invited"){"accept"}else if state.is_none()&&user&&named{"add"}else{""};
            ScreenCardButtons{
                primary:primary.into(),friend,enlarge:me||friend||!blocked&&shared,report:!me&&(known_id||user),
                block:!me&&!blocked&&known_id,unblock:!me&&blocked,copy:!me&&copy&&user,chat:!me&&friend,links:me||friend,
                vouch:me||friend,known:known_id||user,
            }
        }
        pub fn screen_card_profile(who:ScreenCardProfile,ghost:Option<ScreenCardProfile>,network:Option<ScreenCardProfile>)->ScreenCardProfile{
            let base=ScreenCardProfile{name:if who.name.is_empty(){who.username.clone()}else{who.name},..who};
            let mut value=ghost.map(|g|ScreenCardProfile{name:if g.name.is_empty(){base.name.clone()}else{g.name},..g}).unwrap_or(base);
            if let Some(n)=network{
                if !n.name.is_empty(){value.name=n.name;}
                if !n.username.is_empty(){value.username=n.username;}
                if !n.bio.is_empty(){value.bio=n.bio;}
                if !n.status.is_empty(){value.status=n.status;}
            }
            value.status=units::trim(&value.status).to_owned();
            value
        }
        pub fn screen_card_routes(links:Vec<ScreenCardLink>)->ScreenCardRoutes{
            let mut phone=None;
            let mut accounts=vec![];
            for link in links{
                if link.key=="phone"{
                    if !link.value.is_empty(){phone=Some(link.value);}
                }else if link.ready{accounts.push(link);}
            }
            ScreenCardRoutes{phone,accounts}
        }
        pub fn screen_network_chat(id:&str)->bool{id.starts_with('-')}
        pub fn screen_new_group(chosen:u32,making:bool)->bool{chosen>0&&!making}
        pub fn screen_blocked(sources:Vec<ScreenAccountSource>,capable:bool,failed:bool,numbers:bool)->ScreenBlocked{
            let networks=sources.into_iter().enumerate().filter_map(|(i,s)|(!s.soon&&(s.ready||s.blocked)).then_some(i as u32)).collect();
            ScreenBlocked{networks,numbers:capable&&(failed||numbers)}
        }
        pub fn screen_assistant_access(input: ScreenAssistantAccessInput) -> ScreenAssistantAccess {
            let ScreenAssistantAccessInput { read, answerer, me, edit, web, here, computer, owner } = input;
            ScreenAssistantAccess{read:!read&&answerer.is_some()&&answerer==me,edit:edit&&!web,fixes:here&&computer&&Some(owner)==me}
        }
        /// The value of a key stays on the device. The controls need only
        /// whether the user typed anything and whether the form is busy.
        pub fn screen_assistant_save(busy:bool,forgetting:bool,typed:bool)->bool{!busy&&!forgetting&&typed}
        pub fn screen_fix_folder(typed:&str,current:&str)->bool{let text=units::trim(typed);!text.is_empty()&&text!=current}
        pub fn screen_key_end(key:&str)->String{
            let skip=units::length(key).saturating_sub(4);
            String::from_utf16_lossy(&key.encode_utf16().skip(skip).collect::<Vec<_>>())
        }
        pub fn screen_blend_room(invites:u32)->bool{crate::circles::blend::display::blend_room_left(invites)>0}
        pub fn screen_blend_actions(invite:bool,edit:bool,room:bool)->ScreenBlendActions{
            let circle=edit&&room;
            ScreenBlendActions{people:invite,circle,available:invite||circle}
        }
        pub fn screen_relay_refresh(remote:bool,chosen:bool,setup:bool,limits:bool)->ScreenRelayRefresh{
            ScreenRelayRefresh{watch:!remote&&chosen,sync:if remote{limits}else{setup}}
        }
        pub fn screen_blend_epoch(epochs:Vec<i64>,epoch:i64)->Option<u32>{epochs.iter().position(|e|*e==epoch).map(|i|i as u32)}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;
    #[test]
    fn screen_gates_look_answers() {
        let answers = Json::read(include_str!("../../vectors/look_choices_v3.json")).unwrap();
        for (mask, row) in answers.get("links").unwrap().list().unwrap().iter().enumerate() {
            let f = |b: usize| mask & (1usize << b) != 0;
            let n = ScreenLinkNetwork { linked: f(1), soon: f(2), sign: f(3), configured: f(4) };
            let answer = link_choice(&n, f(0), f(5), f(6));
            let expected = row.list().unwrap();
            assert_eq!(Some(answer.show), expected[0].bool());
            assert_eq!(Some(answer.action.as_str()), expected[1].str());
        }
        for (mask, row) in answers.get("backgrounds").unwrap().list().unwrap().iter().enumerate() {
            let f = |b: usize| mask & (1usize << b) != 0;
            let p = screen_background(f(0).then_some(54), f(1), f(2), f(3), None);
            let expected = row.list().unwrap();
            assert_eq!(Some(p.can_sync), expected[0].bool());
            let send = screen_background_send(p.can_sync && f(5), f(4), Some("new"), if f(6) { "old" } else { "new" });
            assert_eq!(Some(send), expected[1].bool());
        }
        let css = screen_css_copy(
            [("accent", Some("blue")), ("absent", None), ("empty", Some("")), ("font", Some("bold"))]
                .into_iter()
                .map(|(name, v)| ScreenCssProperty { name: name.into(), value: v.map(str::to_owned) })
                .collect(),
        );
        assert_eq!(answers.get_str("css"), Some(css.text.as_str()));
        assert_eq!(css.count, 2);
    }

    #[test]
    fn screen_gates_dart_answers() {
        let cases = Json::read(include_str!("../../vectors/screen_gates_v3.json")).unwrap();
        for (mask, row) in cases.get("add").unwrap().list().unwrap().iter().enumerate() {
            let r = row.list().unwrap();
            let plan = screen_add_link(
                "amy",
                (mask & 1 != 0).then_some("relay"),
                Some(if mask & 2 != 0 { "relay" } else { "other" }),
                mask & 4 != 0,
                mask & 8 != 0,
                mask & 16 != 0,
                "satellite.im",
            );
            assert_eq!(Some(plan.ask.as_str()), r[0].str());
            assert_eq!(plan.fallback.as_deref(), r[1].str());
            assert_eq!(Some(plan.note.as_str()), r[2].str());
        }
        for row in cases.get("cards").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let mask = r[0].int().unwrap();
            let answer = screen_card_buttons(mask & 1 != 0, r[1].str(), mask & 2 != 0, mask & 4 != 0, mask & 8 != 0, mask & 16 != 0, true);
            assert_eq!(Some(answer.primary.as_str()), r[2].str());
            assert_eq!(Some(answer.enlarge), r[3].bool());
            assert_eq!(Some(answer.report), r[4].bool());
            assert_eq!(Some(answer.unblock), r[5].bool());
            assert_eq!(Some(answer.block), r[6].bool());
        }
        for (mask, row) in cases.get("controls").unwrap().list().unwrap().iter().enumerate() {
            let r = row.list().unwrap();
            let access = screen_assistant_access(ScreenAssistantAccessInput {
                read: false,
                answerer: None,
                me: Some("me"),
                edit: mask & 1 != 0,
                web: mask & 2 != 0,
                here: mask & 4 != 0,
                computer: mask & 8 != 0,
                owner: if mask & 16 != 0 { "me" } else { "you" },
            });
            assert_eq!(Some(access.edit), r[0].bool());
            assert_eq!(Some(access.fixes), r[1].bool());
        }
        assert_eq!(screen_key_end("abcdef"), "cdef");
        assert!(screen_blend_actions(false, true, true).available);
        assert!(!screen_relay_refresh(true, true, true, false).sync);
    }
}
