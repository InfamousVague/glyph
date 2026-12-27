//! Profile subjects, their presence, and edits made in the People screens.
use crate::me::rules::{handle_fits, handle_split, handle_text_code, handle_tidy};
use crate::open_chat::mentions::names_in_words;
use crate::text::format::Named;
use crate::text::{is_gap, units};
use crate::{calls, wire};
use std::collections::HashSet;

wire! {
    pub struct ScreenCardInput<'a> {
        pub id: &'a str,
        pub user: Option<&'a str>,
        pub name: &'a str,
        pub owner: Option<&'a str>,
        pub room_owner: Option<&'a str>,
        pub mine: ScreenCardPerson,
        pub buddy: Option<ScreenCardPerson>,
        pub present: Option<ScreenCardPerson>,
        pub previous: Option<&'a str>,
    }
    pub struct ScreenMention {pub name:String,pub id:String,pub username:String}
    pub struct ScreenAddress {pub network:String,pub id:String,pub merged:bool}
    pub struct ScreenCardPerson {pub id:String,pub name:String,pub username:Option<String>,pub status:String,pub dressed:bool}
    pub struct ScreenCard {pub id:String,pub username:String,pub name:String,pub status:String,pub me:bool,pub dressed:bool}
    pub struct ScreenProfileInput {pub text:String,pub saved:String,pub current:String}
    pub struct ScreenProfileChange {pub name:Option<String>,pub bio:Option<String>,pub status:Option<String>}
    pub struct ScreenStatus {pub words:String,pub edited:bool,pub send:bool}
    pub struct ScreenCodeText {pub body:String,pub at:i64,pub outgoing:bool}
    pub struct ScreenCode {pub digits:String,pub short:bool}
    pub struct ScreenHandles {pub fits:Vec<String>,pub skipped:u32}
    pub struct ScreenWatchProvider {pub network:String,pub follows:bool}
    pub struct ScreenWatchOverview {pub importable:Vec<u32>,pub counts:Vec<u32>}
    pub struct ScreenWatch {pub network:String,pub handle:String}
    pub struct ScreenWatchPage {pub shown:Vec<u32>,pub here:Vec<String>,pub total:u32,pub more:u32}
}

fn digits(address: &str) -> String {
    let all = address.chars().filter(char::is_ascii_digit).collect::<String>();
    all[all.len().saturating_sub(10)..].to_owned()
}

fn handle_at(text: &[u8], start: usize) -> Option<String> {
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'@';
    if start > 0 && (word(text[start - 1]) || text[start - 1] == b'.') {
        return None;
    }
    let tail = &text[start + 1..];
    if !tail.first()?.is_ascii_alphanumeric() {
        return None;
    }
    let mut n = tail.iter().take(20).take_while(|&&c| c.is_ascii_alphanumeric() || c == b'_' || c == b'.').count();
    // The old greedy 3..20 match can back up to punctuation when the next
    // character is part of a word. A period at the very end is not in the id.
    while n >= 3 && tail.get(n).is_some_and(|b| word(*b)) {
        n -= 1;
    }
    let name = std::str::from_utf8(&tail[..n]).ok()?.trim_end_matches('.');
    (name.len() >= 3).then(|| name.to_ascii_lowercase())
}

fn change(input: ScreenProfileInput) -> Option<String> {
    let words = units::trim(&input.text);
    (words != input.saved && words != input.current).then(|| words.to_owned())
}

calls! {
    now {
        pub fn screen_mentions(text:&str)->Vec<Named>{
            let mut names=vec![];
            let mut offset=0u32;
            for (index,c) in text.char_indices(){
                if c=='@' && let Some(name)=handle_at(text.as_bytes(),index){
                    names.push(Named{start:offset,length:name.len() as u32+1,id:format!("u:{name}")});
                    if names.len()==30{break;}
                }
                offset+=c.len_utf16() as u32;
            }
            if names.is_empty(){return names;}
            names_in_words(text,names,false,false)
        }
        pub fn screen_mention(id:&str,words:&str,network:bool)->ScreenMention{
            let name=words.strip_prefix('@').unwrap_or(words);
            let (id,username)=if let Some(s)=id.strip_prefix("u:"){("",s)}
                else if network{id.strip_prefix("n:").map_or(("",name),|s|(s,""))}
                else{(id,"")};
            ScreenMention{name:name.into(),id:id.into(),username:username.into()}
        }
        pub fn screen_address(address:&str,merged:&str)->Option<ScreenAddress>{
            let text=address.trim_start_matches("text:");
            let (network,id)=if text.starts_with('@'){("",text)}else{
                let (n,id)=text.split_once(':')?;
                if n.is_empty()||id.is_empty(){return None;}
                (n,id)
            };
            Some(ScreenAddress{network:network.into(),id:id.into(),merged:network==merged})
        }
        pub fn screen_merged_face(local:Vec<bool>)->Option<u32>{
            if local.is_empty(){None}else{Some(local.iter().position(|b|*b).unwrap_or(0) as u32)}
        }
        pub fn screen_person_face(available:bool,ready:bool,group:bool,service:bool)->bool{
            available&&ready&&!group&&!service
        }
        pub fn screen_person_index(ids:Vec<&str>,id:&str)->Option<u32>{
            ids.iter().position(|s|*s==id).map(|i|i as u32)
        }
        pub fn screen_card_username(user:&str)->Option<String>{
            let raw=user.strip_prefix('@').unwrap_or(user);
            (!raw.is_empty()).then(||handle_tidy(raw))
        }
        pub fn screen_card(input: ScreenCardInput) -> ScreenCard {
            let ScreenCardInput { id, user, name, owner, room_owner, mine, buddy, present, previous } = input;
            let me=!id.is_empty()&&(owner==Some(id)||room_owner==Some(id))||user.is_some()&&user==mine.username.as_deref();
            let id_value=if id.is_empty(){buddy.as_ref().map_or("",|b|b.id.as_str())}else{id};
            let username=buddy.as_ref().and_then(|p|p.username.as_deref()).or_else(||present.as_ref().and_then(|p|p.username.as_deref()))
                .or(previous.filter(|_|!id.is_empty()&&!me)).unwrap_or_else(||if me{mine.username.as_deref().unwrap_or_default()}else{user.unwrap_or_default()});
            let name:&str=if me{&mine.name}else if let Some(b)=&buddy{&b.name}else{present.as_ref().map(|p|p.name.as_str()).filter(|s|!s.is_empty()).unwrap_or(name)};
            let status:&str=if me{&mine.status}else{buddy.as_ref().map(|b|b.status.as_str()).filter(|s|!s.is_empty()).or_else(||present.as_ref().map(|p|p.status.as_str())).unwrap_or_default()};
            ScreenCard{id:id_value.into(),name:name.into(),username:username.into(),status:status.into(),me,dressed:buddy.is_some_and(|b|b.dressed)}
        }
        pub fn screen_presence(busy:bool,away:bool,online:bool,blocked:bool,present:bool)->Option<String>{
            if busy{Some("busy".into())}else if away{Some("away".into())}else if online||!blocked&&present{Some("online".into())}else{None}
        }
        pub fn screen_status(field:ScreenProfileInput)->ScreenStatus{
            let words=units::trim(&field.text).split(is_gap).filter(|s|!s.is_empty()).collect::<Vec<_>>().join(" ");
            let edited=words!=field.saved;
            let send=edited&&words!=field.current;
            ScreenStatus{words,edited,send}
        }
        pub fn screen_profile_change(name:ScreenProfileInput,bio:ScreenProfileInput,status:ScreenProfileInput)->Option<ScreenProfileChange>{
            let name=change(name);
            let bio=change(bio);
            let edit=screen_status(status);
            let status=edit.send.then_some(edit.words);
            (name.is_some()||bio.is_some()||status.is_some()).then_some(ScreenProfileChange{name,bio,status})
        }
        pub fn screen_profile_timeout(directory:bool)->u32{if directory{12}else{10}}
        pub fn screen_phone_blocked(address:&str,blocked:Vec<&str>)->bool{
            let id=digits(address);
            blocked.into_iter().any(|p|digits(p)==id)
        }
        pub fn screen_text_code(since:i64,paired:bool,messages:Vec<ScreenCodeText>)->Option<String>{
            let from=since.saturating_sub(if paired{120000}else{0});
            messages.into_iter().filter(|m|!m.outgoing&&m.at>=from).find_map(|m|handle_text_code(&m.body))
        }
        pub fn screen_typed_code(text:&str)->ScreenCode{
            let digits=text.chars().filter(char::is_ascii_digit).collect::<String>();
            ScreenCode{short:digits.len()<4,digits}
        }
        pub fn screen_handles(network:&str,text:&str)->ScreenHandles{
            let all=handle_split(text);
            let count=all.len();
            let fits=all.into_iter().filter(|h|handle_fits(network,h)).collect::<Vec<_>>();
            ScreenHandles{skipped:(count-fits.len()) as u32,fits}
        }
        pub fn screen_watch_overview(providers:Vec<ScreenWatchProvider>,linked:Vec<&str>,networks:Vec<&str>,watch:Vec<&str>)->ScreenWatchOverview{
            let importable=providers.iter().enumerate().filter_map(|(i,p)|(p.follows&&linked.contains(&p.network.as_str())).then_some(i as u32)).collect();
            let counts=networks.iter().map(|id|watch.iter().filter(|w|*w==id).count() as u32).collect();
            ScreenWatchOverview{importable,counts}
        }
        pub fn screen_watch_page(network:&str,watch:Vec<ScreenWatch>,joined:Vec<ScreenWatch>)->ScreenWatchPage{
            let mut shown=Vec::new();
            let mut total=0u32;
            for (i,w) in watch.iter().enumerate(){
                if w.network!=network{continue;}
                if total<400{shown.push(i as u32);}
                total+=1;
            }
            let mut present=HashSet::new();
            let here=joined.into_iter().filter(|w|w.network==network&&present.insert(w.handle.clone())).map(|w|w.handle).collect();
            ScreenWatchPage{shown,here,total,more:total.saturating_sub(400)}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;
    #[test]
    fn screen_people_dart_answers() {
        let cases = Json::read(include_str!("../../vectors/people_choices_v3.json")).unwrap();
        for row in cases.get("names").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let names = screen_mentions(r[0].str().unwrap());
            let expected = r[1].list().unwrap();
            assert_eq!(names.len(), expected.len());
            for (name, e) in names.iter().zip(expected) {
                let e = e.list().unwrap();
                assert_eq!(Some(i64::from(name.start)), e[0].int());
                assert_eq!(Some(i64::from(name.length)), e[1].int());
                assert_eq!(Some(name.id.as_str()), e[2].str());
            }
        }
        for row in cases.get("addresses").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let target = screen_address(r[0].str().unwrap(), "merged");
            assert_eq!(target.as_ref().map(|a| (a.network.as_str(), a.id.as_str())), r[1].list().map(|v| (v[0].str().unwrap(), v[1].str().unwrap())));
        }
        for row in cases.get("digits").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            assert_eq!(digits(r[0].str().unwrap()), r[1].str().unwrap());
        }
        for row in cases.get("status").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let edit =
                screen_status(ScreenProfileInput { text: r[0].str().unwrap().into(), saved: r[1].str().unwrap().into(), current: "remote".into() });
            assert!(!edit.edited && !edit.send);
        }
    }
    #[test]
    fn screen_people_rules() {
        assert_eq!(screen_merged_face(vec![false, true, true]), Some(1));
        assert!(!screen_person_face(true, true, false, true));
        assert_eq!(screen_mention("n:123", "@Name", true).id, "123");
        assert!(screen_presence(false, false, false, true, true).is_none());
        assert_eq!(screen_typed_code("2x5 35").digits, "2535");
        let watch = (0..405).map(|i| ScreenWatch { network: "one".into(), handle: i.to_string() }).collect();
        let page = screen_watch_page("one", watch, vec![]);
        assert_eq!((page.shown.len(), page.total, page.more), (400, 405, 5));
    }
}
