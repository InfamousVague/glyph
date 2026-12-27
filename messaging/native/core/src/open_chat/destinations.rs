//! One conversation as addressed by typing, by the composer and by a scheduled delivery.
use super::screen::{ChatFact, ChatFacts, view};
use super::words::sent_with;
use crate::people::{NamedSince, friends_shown};
use crate::text::units;
use crate::{calls, names, wire};

names! {
    pub enum ScheduledWay {
        Text,
        Group,
        Inbox,
        Space,
    }
}
wire! {
    pub struct ChatBuddy {
        pub username: String,
        pub state: String,
        pub at: i64,
    }
    /// Positions in the supplied list. Calls and payments do not always go to the same install.
    pub struct ChatPartners {
        pub call: Option<u32>,
        pub send: Option<u32>,
    }
    pub struct EditedWords {
        pub body: String,
        pub retry: bool,
    }
    pub struct ChatComposer {
        pub can_send: bool,
        pub can_attach: bool,
        pub can_create: bool,
        pub draft_delay: Option<u32>,
        pub typing: bool,
    }
    pub struct ScheduledTo {
        pub kind: String,
        pub target: String,
        pub who: String,
    }
    pub struct ChatDestinations {
        pub typing: Option<String>,
        pub tell_group: Option<String>,
        pub tell_friend: Option<String>,
        pub alone: bool,
        pub scheduled: Option<ScheduledTo>,
    }
    pub struct ScheduledRoute {
        pub way: ScheduledWay,
        pub addresses: Vec<String>,
        pub network: String,
        pub target: String,
    }
}

calls! {
    now {
        /// Calls use the first accepted install. A payment goes to the current install, and only from an account of our own.
        pub fn chat_partners(to: Vec<&str>, group: bool, own: bool, buddies: Vec<ChatBuddy>) -> ChatPartners {
            let none = ChatPartners { call: None, send: None };
            let [address] = to.as_slice() else { return none };
            let Some(name) = address.strip_prefix('@').filter(|_| !group) else { return none };
            let name = name.to_lowercase();
            let yes: Vec<_> = buddies.iter().enumerate().filter(|(_, b)| b.state == "yes").collect();
            let matches = |b: &ChatBuddy| b.username.to_lowercase() == name;
            let call = yes.iter().find(|(_, b)| matches(b)).map(|(i, _)| *i as u32);
            let send = if own && call.is_some() {
                let all = yes.iter().map(|(_, b)| NamedSince { username: b.username.clone(), at: b.at }).collect();
                friends_shown(all).into_iter().find_map(|index| {
                    let (i, b) = yes[index as usize];
                    matches(b).then_some(i as u32)
                })
            } else {
                None
            };
            ChatPartners { call, send }
        }
        /// An effect was part of the original wire text, not the editable words.
        pub fn chat_edit(body: &str, text: &str, failed: bool) -> Option<EditedWords> {
            let was = sent_with(body).text;
            let words = units::trim(text);
            if words.is_empty() || words == units::trim(was) {
                return None;
            }
            Some(EditedWords { body: format!("{words}{}", &body[was.len()..]), retry: failed })
        }
        /// The phone's last ten digits, or an address with no digits as written.
        pub fn chat_same_address(a: &str, b: &str) -> bool {
            let digits = |s: &str| s.bytes().rev().filter(u8::is_ascii_digit).take(10).collect::<Vec<_>>();
            let left = digits(a);
            if left.is_empty() { a == b } else { left == digits(b) }
        }
        pub fn chat_composer(chat: ChatFacts, words: &str, own: bool, friend: bool, pictures: bool) -> ChatComposer {
            use ChatFact::*;
            let has = |fact| chat.facts.contains(&fact);
            let place = view(&chat);
            let editing = has(Editing);
            let ready = !has(Sending);
            let written = !units::trim(words).is_empty();
            let can_send = if editing { written } else { (written || chat.files > 0) && ready };
            let reachable = !chat.to.is_empty() && ready;
            let can_create = reachable
                && !has(Group)
                && !editing
                && chat.files < place.most_files
                && if place.by_name { friend || place.notes && own } else { pictures && !has(Google) };
            ChatComposer {
                can_send,
                can_attach: reachable && !has(Google),
                can_create,
                draft_delay: (!editing && !has(Checking)).then_some(500),
                typing: !editing,
            }
        }
        pub fn chat_destinations(chat: ChatFacts, group: Option<&str>, friend: bool, labels: Vec<&str>) -> ChatDestinations {
            let place = view(&chat);
            let tell_friend = (!place.group && friend && chat.to.len() == 1).then(|| chat.to[0].clone());
            let typing = group.map(|id| format!("group:{id}")).or_else(|| tell_friend.as_ref().map(|id| format!("friend:{id}")));
            let scheduled = if chat.facts.contains(&ChatFact::Checking)
                || chat.facts.contains(&ChatFact::Google)
                || chat.to.is_empty()
                || group.is_some() && place.closed.is_some()
            {
                None
            } else {
                let (kind, target) = match group {
                    Some(id) => ("group", id.to_owned()),
                    None => ("text", chat.to.join(",")),
                };
                Some(ScheduledTo { kind: kind.into(), target, who: labels.join(", ") })
            };
            ChatDestinations { typing, tell_group: group.map(str::to_owned), alone: tell_friend.is_some() && !place.notes, tell_friend, scheduled }
        }
        /// A linked chat id can contain colons. Comma-separated text recipients retain their original spelling.
        pub fn scheduled_route(kind: &str, target: &str) -> Option<ScheduledRoute> {
            use ScheduledWay::*;
            let mut addresses = vec![];
            let mut network = String::new();
            let (way, target) = match kind {
                "text" => {
                    addresses = target.split(',').filter(|it| !it.is_empty()).map(str::to_owned).collect();
                    (Text, "")
                }
                "group" => (Group, target),
                "inbox" => {
                    let (id, chat) = target.split_once(':')?;
                    network = id.into();
                    (Inbox, chat)
                }
                "space" => (Space, target),
                _ => return None,
            };
            Some(ScheduledRoute { way, addresses, network, target: target.into() })
        }
        pub fn follow_new_thread(before: i64, after: i64, empty: bool) -> bool {
            before < 0 && after > 0 && empty
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;
    use crate::json::Json;
    use crate::open_chat::rows::ChatKind;
    fn recordings() -> Json {
        Json::read(include_str!("../../vectors/chat_routes_v1.json")).unwrap()
    }
    #[test]
    fn whom_to_call_and_whom_to_pay() {
        let rows = Json::read(include_str!("../../vectors/chat_tools_v1.json")).unwrap();
        let buddies: Vec<_> = rows
            .get("all")
            .unwrap()
            .list()
            .unwrap()
            .iter()
            .map(|it| ChatBuddy {
                username: it.get_str("username").unwrap().into(),
                state: it.get_str("state").unwrap().into(),
                at: it.get("at").unwrap().int().unwrap(),
            })
            .collect();
        for each in rows.get("partners").unwrap().list().unwrap() {
            let to = each.get("to").unwrap().list().unwrap().iter().map(|it| it.str().unwrap()).collect();
            let group = each.get("group").unwrap().bool().unwrap();
            let own = each.get("own").unwrap().bool().unwrap();
            let partners = chat_partners(to, group, own, buddies.clone());
            assert_eq!(partners.call.map(i64::from), each.get("call").unwrap().int());
            assert_eq!(partners.send.map(i64::from), each.get("send").unwrap().int());
        }
    }
    #[test]
    fn editing_and_picture_controls() {
        let cases = Json::read(include_str!("../../vectors/chat_edits_v1.json")).unwrap();
        for each in cases.get("same").unwrap().list().unwrap() {
            let pair = each.list().unwrap();
            assert_eq!(chat_same_address(pair[0].str().unwrap(), pair[1].str().unwrap()), pair[2].bool().unwrap());
        }
        for each in cases.get("edits").unwrap().list().unwrap() {
            let result = chat_edit(each.get_str("was").unwrap(), each.get_str("text").unwrap(), each.get("failed").unwrap().bool().unwrap());
            let out = match result {
                None => json!({"action":"cancel"}),
                Some(EditedWords { body, retry }) => json!({"action":if retry{"retry"}else{"offer"},"body":body}),
            };
            assert_eq!(out, *each.get("answer").unwrap());
        }
        for each in cases.get("images").unwrap().list().unwrap() {
            let files = each.get("files").unwrap().int().unwrap() as u32;
            let place = each.get_str("place").unwrap();
            let enabled = each.get("enabled").unwrap().bool().unwrap();
            let (facts, to) = match place {
                "empty" => (vec![], vec![]),
                "notes" => (vec![], vec!["@:notes".into()]),
                "friend" => (vec![], vec!["@maya".into()]),
                "group" => (vec![ChatFact::Group], vec!["@maya".into()]),
                "google" => (vec![ChatFact::Google], vec!["x".into()]),
                _ => (vec![], vec!["x".into()]),
            };
            let chat = ChatFacts { kind: ChatKind::Texts, to, facts, files };
            let controls = chat_composer(chat, "", enabled, enabled && place == "friend", enabled);
            assert_eq!(Some(controls.can_create), each.get("create").unwrap().bool());
        }
    }
    #[test]
    fn scheduled_addresses() {
        use ScheduledWay::*;
        let recordings = recordings();
        for it in recordings.get("routes").unwrap().list().unwrap() {
            let next = scheduled_route(it.get_str("kind").unwrap(), it.get_str("target").unwrap());
            let route = next.map(|to| match to.way {
                Text => json!(["text", to.addresses]),
                Group => json!(["group", to.target]),
                Space => json!(["space", to.target]),
                Inbox => json!(["inbox", to.network, to.target]),
            });
            assert_eq!(Json::from(route), *it.get("route").unwrap());
        }
    }
    #[test]
    fn one_open_chat() {
        let recordings = recordings();
        for it in recordings.get("pages").unwrap().list().unwrap() {
            let to: Vec<_> = it.get("to").unwrap().list().unwrap().iter().map(|a| a.str().unwrap().to_owned()).collect();
            let labels: Vec<_> = to.iter().map(|a| format!("label {a}")).collect();
            let friend = to.first().is_some_and(|addr| addr == "@maya");
            let group = it.get_str("group");
            let mut facts = vec![];
            if group.is_some() {
                facts.push(ChatFact::Group);
            }
            for (name, fact) in [("checking", ChatFact::Checking), ("closed", ChatFact::Left), ("google", ChatFact::Google)] {
                if it.get(name).unwrap().bool() == Some(true) {
                    facts.push(fact);
                }
            }
            let chat = ChatFacts { kind: ChatKind::Texts, to, facts, files: 0 };
            assert_eq!(Some(view(&chat).flat), it.get("flat").unwrap().bool());
            let next = chat_destinations(chat, group, friend, labels.iter().map(String::as_str).collect());
            assert_eq!(next.typing.as_deref(), it.get_str("typing"));
            assert_eq!(Some(next.alone), it.get("alone").unwrap().bool());
            assert_eq!(Json::from(next.scheduled.map(|s| json!([s.kind, s.target, s.who]))), *it.get("scheduled").unwrap());
        }
    }
}
