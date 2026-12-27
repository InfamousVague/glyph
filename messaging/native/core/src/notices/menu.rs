//! Actions for the list, a new conversation and the command picker. The face supplies the translated labels.

use crate::text::{fold, is_gap, units};
use crate::{calls, names, wire};

names! {
    pub enum OutgoingRoute { Username, UsernameAlone, Text, TextsOff }
    pub enum ButtonAction { Nothing, Reply, MarkRead, Mute }
    pub enum ChatButtonStep { Ignore, Reopen, Reply, Read, Mute, Unsent }
    pub enum MenuAction {
        NewMessage, Topics, MarkRead, Plugins, Feedback, VoiceCall, VideoCall, Dial, Archive, Mute, Unmute,
        CallKeys, Tor, Vpn, Search, NextChat, PreviousChat, ClosePage, ToggleSidebar, Back, Forward
    }
}

wire! {
    pub struct NoticeButton {
        pub action: ButtonAction,
        pub reply: String,
        pub tries: u32,
        pub every_ms: i64,
    }
    pub struct MenuContext {
        pub topics: bool,
        pub unread: Option<u32>,
        pub list: bool,
        pub open: bool,
        pub callable: bool,
        pub remote: bool,
        pub group: bool,
        pub address: Option<String>,
        pub muted: bool,
        pub in_call: bool,
        pub tor: bool,
        pub vpn: bool,
        pub typed: bool,
        pub has_chats: bool,
        pub page: bool,
        pub sidebar: bool,
        pub back: bool,
        pub forward: bool,
    }
    pub struct MenuChoice {
        pub action: MenuAction,
        pub disabled: bool,
    }
    pub struct RecipientView {
        pub ready:bool, pub typed:Option<String>, pub lookup:bool, pub results:bool,
    }
    pub struct ComposePlan {
        pub typed: Option<String>,
        pub networks: bool,
        pub most_each: u32,
        pub wait_ms: i64,
        pub timeout_ms: i64,
    }
    pub struct DirectoryPerson<'a> {
        pub state: &'a str,
        pub name: &'a str,
        pub username: &'a str,
    }
    pub struct DirectoryRows {
        pub peers: Vec<u32>,
        pub friends: Vec<u32>,
    }
    pub struct ChatCandidate<'a> {
        pub address: &'a str,
        pub title: &'a str,
        pub at: i64,
        pub person: Option<&'a str>,
    }
}

calls! {
    now {
        /// A username is sent as a direct message even on a phone with texts turned off.
        pub fn outgoing_route(addresses: Vec<&str>, sending: bool, texts_off: bool) -> OutgoingRoute {
            if addresses.iter().any(|it| it.starts_with('@')) {
                if addresses.len()==1 { return OutgoingRoute::Username; }
                if sending { return OutgoingRoute::UsernameAlone; }
            }
            if texts_off { OutgoingRoute::TextsOff } else { OutgoingRoute::Text }
        }
        /// A phone replying while waking up has half a minute to reach a route.
        pub fn notice_button(what: &str, text: &str) -> NoticeButton {
            let reply = units::trim(text);
            let action = match what {
                "reply" if !reply.is_empty() => ButtonAction::Reply,
                "read" => ButtonAction::MarkRead,
                "mute" => ButtonAction::Mute,
                _ => ButtonAction::Nothing,
            };
            NoticeButton { action, reply:reply.into(), tries:30, every_ms:crate::time::SECOND }
        }

        /// A notification can outlive its conversation. Reopen the store at most
        /// once for this press, then look up the original thread again.
        pub fn chat_button_step(action: ButtonAction, thread: i64, available: bool, found: bool, retried: bool) -> ChatButtonStep {
            use ChatButtonStep::*;
            if thread < 1 << 40 || action == ButtonAction::Nothing { return Ignore; }
            if !available && !retried { return Reopen; }
            if !available || !found {
                return if action == ButtonAction::Reply { Unsent } else { Ignore };
            }
            match action {
                ButtonAction::Reply => Reply,
                ButtonAction::MarkRead => Read,
                ButtonAction::Mute => Mute,
                ButtonAction::Nothing => Ignore,
            }
        }

        /// In the order in which the picker offers them.
        pub fn menu_choices(here: MenuContext) -> Vec<MenuChoice> {
            use MenuAction::*;
            let mut out = Vec::new();
            let mut add = |action|out.push(MenuChoice {action,disabled:action==MarkRead && here.unread==Some(0)});
            add(NewMessage);
            if here.topics { add(Topics); }
            if here.unread.is_some() { add(MarkRead); }
            if here.list { add(Plugins); }
            add(Feedback);
            if here.list && here.open {
                if here.callable {
                    add(VoiceCall);
                    add(VideoCall);
                } else if !here.remote && !here.group && here.address.as_ref().is_some_and(|it|!it.starts_with('@')) { add(Dial); }
                add(Archive);
                add(if here.muted {Unmute} else {Mute});
            }
            if here.in_call {add(CallKeys);}
            if here.tor {add(Tor);}
            if here.vpn {add(Vpn);}
            if here.typed {
                add(Search);
                if here.list && here.has_chats {add(NextChat);add(PreviousChat);}
                if here.page {add(ClosePage);}
                if here.sidebar {add(ToggleSidebar);}
                if here.back {add(Back);}
                if here.forward {add(Forward);}
            }
            out
        }

        /// Whether to search other networks, and what can already be written to as typed.
        pub fn compose_recipient_view(query:&str,chosen:bool,matches:bool,network:bool)->RecipientView{
            let typed=compose_plan(query).typed;
            RecipientView{ready:chosen||typed.is_some(),lookup:!chosen,results:typed.is_some()||matches||(!chosen&&network),typed}
        }
        pub fn compose_plan(query: &str) -> ComposePlan {
            let q = units::trim(query);
            let number = q.chars().all(|c| c.is_ascii_digit() || "+()-. ".contains(c) || is_gap(c))
                && q.bytes().filter(u8::is_ascii_digit).take(3).count()==3;
            let email = !q.chars().any(is_gap) && q.split_once('@').is_some_and(|(user,domain)| {
                !user.is_empty() && !domain.contains('@') && domain.match_indices('.').any(|(at,_)| at>0 && at+1<domain.len())
            });
            ComposePlan {typed:(number || email).then(||q.into()),networks:!q.is_empty(),most_each:6,wait_ms:120,timeout_ms:8000}
        }

        pub fn chat_linkable(group: bool, service: bool, merged: bool, assistant: bool) -> bool {
            !group && !service && !merged && !assistant
        }

        /// Requests can supply route keys. Only accepted friends may supply a name, address or picture.
        pub fn directory_rows(people: Vec<DirectoryPerson>, query: &str) -> DirectoryRows {
            let mut out = DirectoryRows { peers: vec![], friends: vec![] };
            let q = query.to_lowercase().replace('@', "");
            for (at, person) in people.iter().enumerate() {
                if matches!(person.state, "yes" | "asked" | "invited") {
                    out.peers.push(at as u32);
                }
                if person.state == "yes" && (q.is_empty() || person.username.to_lowercase().contains(&q) || person.name.to_lowercase().contains(&q)) {
                    out.friends.push(at as u32);
                }
            }
            out
        }

        /// A full name match comes first, then the same first name.
        pub fn link_candidates(address: &str, person: Option<&str>, title: &str, query: &str, candidates: Vec<ChatCandidate>) -> Vec<u32> {
            let title=title.to_lowercase();
            let query=units::trim(query).to_lowercase();
            let mut rows=Vec::new();
            for (at, row) in candidates.iter().enumerate() {
                if row.address==address || (person.is_some() && row.person==person) {continue;}
                let name=row.title.to_lowercase();
                if !name.contains(&query) {continue;}
                let rank=if name==title {0} else if name.split(' ').next()==title.split(' ').next() {1} else {2};
                rows.push((rank,std::cmp::Reverse(row.at),at as u32));
            }
            rows.sort_unstable();
            rows.into_iter().map(|it|it.2).collect()
        }

        /// A message hit on one line, with enough preceding words for context.
        pub fn command_context(said: &str, query: &str) -> String {
            let flat=super::single_line(said);
            let folded:String=fold(&flat).collect();
            let query:String=fold(units::trim(query)).collect();
            let Some(at)=folded.find(&query) else {return flat};
            let at=units::length(&folded[..at]);
            if at<=32 || at>=units::length(&flat) {return flat;}
            let before=units::cut(&flat,at-16).len();
            let cut = if flat[before..].starts_with(' ') { before+1 } else { flat[..before].rfind(' ').map_or(before,|n|n+1) };
            format!("…{}",&flat[cut..])
        }

        pub fn report_available(browser: bool, hub: &str) -> bool { !browser || crate::packs::shop::market_home(hub) }
    }
}
