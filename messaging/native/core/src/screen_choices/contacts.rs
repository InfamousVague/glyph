//! Contact views and the decisions behind introductions, invites and badge rows.
use super::gates::ScreenBadgeCache;
use crate::me::rules::{profile_notes, profile_score};
use crate::text::{base64, units};
use crate::{calls, wire};
use std::collections::{HashMap, HashSet};

wire! {
    pub struct ScreenContactMenu {
        pub copy: Option<String>,
        pub username: Option<String>,
        pub block_number: bool,
    }
    pub struct ScreenBadgeList { pub key: String, pub badges: Vec<String> }
    pub struct ScreenBadgePick { pub key: String, pub badge: String }
    pub struct ScreenBadgeReply {
        pub ids: Vec<String>,
        pub names: Vec<String>,
        pub by_id: Vec<ScreenBadgeList>,
        pub by_name: Vec<ScreenBadgeList>,
        pub show_by_id: Vec<ScreenBadgePick>,
        pub show_by_name: Vec<ScreenBadgePick>,
    }
    pub struct ScreenContact {pub friend:bool,pub in_phone:bool,pub routes:Vec<String>}
    pub struct ScreenContactRow {pub person:u32,pub route:Option<u32>}
    pub struct ScreenContactSection {pub id:String,pub rows:Vec<ScreenContactRow>}
    pub struct ScreenContactAccount {pub network:String,pub id:String,pub matches:bool}
    pub struct ScreenContactFace {pub account:Option<u32>,pub specific:bool,pub address:String}
    pub struct ScreenIntroRow {pub id:String,pub needs:bool,pub connected:bool,pub mutual:bool,pub offered:bool}
    pub struct ScreenIntroPage {pub first:Option<u32>,pub order:Vec<u32>,pub request:Option<u32>,pub missing:bool}
    pub struct ScreenIntroChoice {pub id:String,pub name:String,pub username:String}
    pub struct ScreenIntroEditor {pub count:u32,pub selected:Vec<u32>,pub shown:Vec<u32>,pub ready:bool}
    pub struct ScreenInvites {pub texts:u32,pub friends:u32,pub first:Option<u32>,pub enabled:bool}
    pub struct ScreenInviteResult {pub reached:i64,pub only:Option<String>}
    pub struct ScreenBadgeSelection {pub owned:Vec<u32>,pub shown:Option<u32>}
    pub struct ScreenGiftSummary {pub away:bool,pub received:i64}
    pub struct ScreenUsername {pub candidate:String,pub reason:String,pub invalid:bool,pub save:bool}
    pub struct ScreenSign {pub next:String,pub history:Vec<String>}
    pub struct ScreenProofOwner {pub mine:bool,pub friend:Option<u32>}
}

fn routes(person: &ScreenContact, filter: &str, phone: bool) -> Vec<u32> {
    let kind = if filter == "friends" { "phone" } else { filter };
    person
        .routes
        .iter()
        .enumerate()
        .filter_map(|(i, k)| ((k != "phone" || person.friend || phone) && (filter == "all" || kind == k)).then_some(i as u32))
        .collect()
}

fn section(out: &mut Vec<ScreenContactSection>, id: &str) -> usize {
    if let Some(i) = out.iter().position(|s| s.id == id) {
        return i;
    }
    out.push(ScreenContactSection { id: id.into(), rows: vec![] });
    out.len() - 1
}

calls! {
    now {
        pub fn screen_routes(person:ScreenContact,filter:&str,phone:bool)->Vec<u32>{
            routes(&person,filter,phone)
        }
        /// A username is blocked as a friend. Only telephone numbers go to the device's block list.
        pub fn screen_contact_menu(number: Option<&str>, can_block: bool) -> ScreenContactMenu {
            let copy = number.filter(|s| !s.is_empty());
            let username = copy.filter(|s| s.starts_with('@'));
            ScreenContactMenu {
                copy: copy.map(str::to_owned), username: username.map(str::to_owned),
                block_number: can_block && copy.is_some() && username.is_none(),
            }
        }
        /// Update only the entries requested. A missing reply clears any previous
        /// grants and showcase. The legacy case fallback only applied to badges.
        pub fn screen_badge_batch(reply: ScreenBadgeReply) -> Vec<ScreenBadgeCache> {
            let groups = [
                ("i", reply.ids, reply.by_id, reply.show_by_id),
                ("u", reply.names, reply.by_name, reply.show_by_name),
            ];
            let mut updates = vec![];
            for (prefix, keys, lists, choices) in groups {
                let badges: HashMap<_, _> = lists.into_iter().map(|it| (it.key, it.badges)).collect();
                let shown: HashMap<_, _> = choices.into_iter().map(|it| (it.key, it.badge)).collect();
                for raw in keys {
                    let key = if prefix == "u" { raw.chars().map(crate::text::small).collect() } else { raw.clone() };
                    updates.push(ScreenBadgeCache {
                        key: format!("{prefix}:{key}"),
                        badges: badges.get(&key).or_else(|| badges.get(&raw)).cloned().unwrap_or_default(),
                        shown: shown.get(&key).cloned(),
                    });
                }
            }
            updates
        }
        pub fn screen_contact_view(view:&str)->String{
            match view{"cards"|"networks"=>view.into(),_=>"directory".into()}
        }
        pub fn screen_contact_sections(people:Vec<ScreenContact>,networks:Vec<&str>,grouped:bool,filter:&str,phone:bool)->Vec<ScreenContactSection>{
            let mut out=Vec::new();
            if grouped{
                for n in ["friends"].into_iter().chain(networks).chain(["phone"]){section(&mut out,n);}
            }
            for (i,p) in people.iter().enumerate(){
                let person=i as u32;
                if !grouped{
                    let at=section(&mut out,if p.friend&&filter!="friends"{"friends"}else{"all"});
                    out[at].rows.push(ScreenContactRow{person,route:None});
                    continue;
                }
                let ways=routes(p,filter,phone);
                if ways.is_empty(){
                    let at=section(&mut out,"phone");
                    out[at].rows.push(ScreenContactRow{person,route:None});
                }
                for route in ways{
                    let kind=&p.routes[route as usize];
                    if kind=="phone"&&!p.friend&&!p.in_phone{continue;}
                    let at=section(&mut out,if kind=="phone"&&p.friend{"friends"}else{kind});
                    out[at].rows.push(ScreenContactRow{person,route:Some(route)});
                }
            }
            out.retain(|s|!s.rows.is_empty());
            out
        }
        pub fn screen_contact_face(accounts:Vec<ScreenContactAccount>,grouped:bool,ways:u32,number:Option<&str>)->ScreenContactFace{
            let account=accounts.iter().position(|a|a.matches).or_else(||(!accounts.is_empty()).then_some(0));
            let specific=grouped||ways==1;
            let address=match account{
                Some(i) if specific||number.is_none()=>format!("{}:{}",accounts[i].network,accounts[i].id),
                _=>number.unwrap_or_default().to_owned()
            };
            ScreenContactFace{account:account.map(|i|i as u32),specific,address}
        }
        pub fn screen_intro_page(items:Vec<ScreenIntroRow>,editing:Option<&str>,available:bool)->ScreenIntroPage{
            let mut order=Vec::new();
            for group in 0..3 {
                order.extend(items.iter().enumerate().filter_map(|(i,row)|match group {
                    0=>row.needs,1=>row.connected,_=>!row.needs&&!row.connected
                }.then_some(i as u32)));
            }
            let first=items.iter().position(|i|i.connected).map(|i|i as u32);
            let request=items.iter().position(|i|Some(i.id.as_str())==editing&&i.mutual&&!i.offered).map(|i|i as u32);
            ScreenIntroPage{first,order,request,missing:!available||editing.is_some_and(|s|!s.is_empty())&&request.is_none()}
        }
        pub fn screen_intro_editor(friends:Vec<ScreenIntroChoice>,exclude:Option<&str>,chosen:Vec<&str>,query:&str,message:&str)->ScreenIntroEditor{
            let q=units::trim(query).to_lowercase();
            let (mut count,mut selected,mut shown)=(0,vec![],vec![]);
            for (i,b) in friends.into_iter().enumerate(){
                if Some(b.id.as_str())==exclude{continue;}
                count+=1;
                if chosen.contains(&b.id.as_str()){selected.push(i as u32);}
                if q.is_empty()||format!("{} @{}",b.name,b.username).to_lowercase().contains(&q){shown.push(i as u32);}
            }
            let ready=!selected.is_empty()&&selected.len()==chosen.len()&&!units::trim(message).is_empty();
            ScreenIntroEditor{count,selected,shown,ready}
        }
        pub fn screen_intro_pick(chosen:Vec<String>,id:&str,asking:bool,limit:u32)->Vec<String>{
            let mut next=chosen;
            if let Some(i)=next.iter().position(|s|s==id){next.remove(i);return next;}
            if !asking{next.clear();}
            if next.len()<limit as usize{next.push(id.into());}
            next
        }
        pub fn screen_contact_numbers(routes:Vec<Vec<bool>>)->Vec<u32>{
            routes.into_iter().enumerate().filter_map(|(i,r)|r.contains(&true).then_some(i as u32)).collect()
        }
        pub fn screen_inviter(name:&str,username:Option<&str>)->String{
            let name=units::trim(name);
            if name.is_empty(){username.map(|u|format!("@{u}")).unwrap_or_default()}else{name.into()}
        }
        pub fn screen_invites(by_text:Vec<bool>,sending:bool)->ScreenInvites{
            let texts=by_text.iter().filter(|b|**b).count() as u32;
            let first=by_text.iter().position(|b|*b).map(|i|i as u32);
            ScreenInvites{texts,friends:by_text.len() as u32-texts,first,enabled:!by_text.is_empty()&&!sending}
        }
        pub fn screen_invite_result(attempts:i64,names:Vec<&str>,missed:Vec<&str>)->ScreenInviteResult{
            let reached=attempts.saturating_sub(missed.len() as i64);
            let mut names=names.into_iter().filter(|n|!missed.contains(n));
            let only=match (reached,names.next(),names.next()){(1,Some(s),None)=>Some(s.to_owned()),_=>None};
            ScreenInviteResult{reached,only}
        }
        pub fn screen_selected(ids:Vec<&str>,chosen:Vec<&str>)->Vec<u32>{
            let chosen=chosen.into_iter().collect::<HashSet<_>>();
            ids.into_iter().enumerate().filter_map(|(i,id)|chosen.contains(id).then_some(i as u32)).collect()
        }
        pub fn screen_badges(catalog:Vec<&str>,ids:Vec<&str>,chosen:Option<&str>)->ScreenBadgeSelection{
            let owned=screen_selected(catalog.clone(),ids);
            let shown=owned.iter().find(|i|Some(catalog[**i as usize])==chosen).or_else(||owned.first()).copied();
            ScreenBadgeSelection{owned,shown}
        }
        pub fn screen_standing(ids:Vec<String>,me:&str,most:i64)->Vec<String>{
            if ids.len() as i64<=most{return ids;}
            let n=most.saturating_sub(1).max(1) as usize;
            let mine=ids.iter().any(|s|s==me);
            let mut shown=ids.into_iter().take(n).collect::<Vec<_>>();
            if mine&&!shown.iter().any(|s|s==me){shown.pop();shown.push(me.to_owned());}
            shown
        }
        pub fn screen_username_rest() -> i64 { 7 * crate::time::DAY }
        pub fn screen_username_due(started:bool,named:bool,paired:bool,last:&str,now:i64)->bool{
            started&&!named&&!paired&&now.saturating_sub(units::integer(last).unwrap_or_default())>=screen_username_rest()
        }
        pub fn screen_username(typed:&str,current:Option<&str>,ready:bool,saving:bool,rejected:Option<&str>)->ScreenUsername{
            let candidate=crate::me::rules::handle_tidy(typed);
            let name=candidate.as_str();
            let valid=crate::signed::username_fits(name);
            let reason=if !ready{"offline"}else if Some(name)==current{"current"}else if units::length(name)>20{"long"}
                else if name.starts_with(['.','_']){"start"}else if name.contains(".."){"dots"}else if !valid{"invalid"}else{""};
            let save=!saving&&ready&&valid&&Some(name)!=current&&Some(name)!=rejected;
            ScreenUsername{candidate,reason:reason.into(),save,invalid:!typed.is_empty()&&!valid}
        }
        pub fn screen_link_limit(address:&str,links:Vec<&str>,limit:u32)->String{
            if links.len()>=limit as usize{"full"}else if links.contains(&address){"duplicate"}else{""}.into()
        }
        pub fn screen_gifts(amounts:Vec<i64>,away:Vec<bool>)->ScreenGiftSummary{
            let received=amounts.into_iter().filter(|i|*i>0).fold(0i64,i64::saturating_add);
            ScreenGiftSummary{received,away:away.contains(&true)}
        }
        pub fn screen_gift_amount(text:&str)->Option<i64>{units::integer(text)}
        pub fn screen_gift_host(url:&str,home:&str)->Option<String>{
            (url!=home&&!crate::net::using::is_official(url)).then(||crate::relays::address::bare_host(url))
        }
        pub fn screen_proof_owner(key:&[u8],mine:Option<&[u8]>,friends:Vec<&str>)->ScreenProofOwner{
            let mine=mine==Some(key);
            let friend=if mine{None}else{friends.iter().position(|s|base64::decode(s).as_deref()==Some(key)).map(|i|i as u32)};
            ScreenProofOwner{mine,friend}
        }
        /// History is local to an open sheet. Never substitute somebody else's
        /// callsign after the signed-in profile changes during playback.
        pub fn screen_sign_change(current:&str,history:Vec<String>,undo:bool,ready:bool,owns:bool)->Option<ScreenSign>{
            if !ready||!owns{return None;}
            let mut history=history;
            if undo{return Some(ScreenSign{next:history.pop()?,history});}
            let notes=profile_notes(&profile_score(current))?;
            let next=loop {
                let seed=u32::from_le_bytes(crate::crypto::random())&0x3fffffff;
                let name=format!("orbit-{seed}");
                if profile_notes(&profile_score(&name))?.iter().zip(&notes).any(|(n,old)|n.step!=old.step){break name;}
            };
            if history.len()>=20{history.remove(0);}
            history.push(current.to_owned());
            Some(ScreenSign{next,history})
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;
    #[test]
    fn contact_actions_and_badge_assignments_match_release() {
        let old: serde_json::Value = serde_json::from_str(include_str!("../../vectors/rooms_contacts_v1.json")).unwrap();
        for row in old["menus"].as_array().unwrap() {
            let person =
                ScreenContact { friend: row[0].as_bool().unwrap(), in_phone: false, routes: vec!["chat".into(), "phone".into(), "other".into()] };
            let ways = screen_routes(person, "all", row[1].as_bool().unwrap());
            let menu = screen_contact_menu(row[3].as_str(), row[2].as_bool().unwrap());
            assert_eq!(row[4], serde_json::json!(ways));
            assert_eq!(row[5].as_str(), menu.copy.as_deref());
            assert_eq!(row[6].as_str(), menu.username.as_deref());
            assert_eq!(row[7], menu.block_number);
        }
        let list = |key: &str, values: &[&str]| ScreenBadgeList { key: key.into(), badges: values.iter().map(|s| s.to_string()).collect() };
        let pick = |key: &str, value: &str| ScreenBadgePick { key: key.into(), badge: value.into() };
        let rows = screen_badge_batch(ScreenBadgeReply {
            ids: vec!["A".into(), "b".into()],
            names: vec!["Kai".into(), "Jan".into(), "Bea".into(), "C".into()],
            by_id: vec![list("A", &["alpha"]), list("a", &["team"]), list("extra", &["helper"])],
            by_name: vec![
                list("kai", &["alpha", "bughunter"]),
                list("Kai", &["team"]),
                list("Jan", &["founder"]),
                list("bea", &[]),
                list("Bea", &["team"]),
            ],
            show_by_id: vec![pick("A", "alpha")],
            show_by_name: vec![pick("kai", "alpha"), pick("Jan", "founder")],
        });
        let actual: Vec<_> = rows.into_iter().map(|it| serde_json::json!([it.key, it.badges, it.shown])).collect();
        assert_eq!(old["badges"], serde_json::json!(actual));
    }

    #[test]
    fn screen_contacts_dart_answers() {
        let answers = Json::read(include_str!("../../vectors/contact_choices_v3.json")).unwrap();
        for row in answers.get("rows").unwrap().list().unwrap() {
            let inputs = row.list().unwrap();
            let mask = inputs[0].int().unwrap();
            let p = |bit: u32| ScreenContact {
                friend: mask & (1i64 << bit) != 0,
                in_phone: mask & (2i64 << bit) != 0,
                routes: vec!["phone".into(), "app1".into(), "app2".into()],
            };
            let result = screen_contact_sections(vec![p(0), p(2)], vec!["app1", "app2"], true, inputs[1].str().unwrap(), true);
            let expected = inputs[2].list().unwrap();
            assert_eq!(result.len(), expected.len());
            for (section, expected) in result.iter().zip(expected) {
                let pair = expected.list().unwrap();
                assert_eq!(section.id, pair[0].str().unwrap());
                let rows = pair[1].list().unwrap();
                assert_eq!(section.rows.len(), rows.len());
                for (r, e) in section.rows.iter().zip(rows) {
                    let row = e.list().unwrap();
                    assert_eq!(Some(i64::from(r.person)), row[0].int());
                    assert_eq!(r.route.map(i64::from), row[1].int());
                }
            }
        }
        for row in answers.get("prompts").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            assert_eq!(Some(screen_username_due(true, false, false, r[0].str().unwrap(), r[1].int().unwrap())), r[2].bool());
        }
        for row in answers.get("invites").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let result = screen_invite_result(3, vec!["a", "b", "b"], r[0].list().unwrap().iter().map(|s| s.str().unwrap()).collect());
            assert_eq!(Some(result.reached), r[1].int());
            assert_eq!(result.only.as_deref(), r[2].str());
        }
    }
    #[test]
    fn screen_contacts_admission() {
        assert_eq!(screen_intro_pick(vec!["one".into()], "two", false, 5), vec!["two"]);
        assert!(!screen_intro_editor(vec![], None, vec!["gone"], "", "why").ready);
        assert_eq!(screen_standing(vec!["a".into(), "b".into(), "c".into()], "c", 2), vec!["c"]);
        assert_eq!(screen_gifts(vec![10, -30, 4], vec![]).received, 14);
        assert_eq!(screen_badges(vec!["team", "helper"], vec!["helper", "other", "team"], None).shown, Some(0));
        assert!(screen_sign_change("name", vec![], true, true, true).is_none());
    }
}
