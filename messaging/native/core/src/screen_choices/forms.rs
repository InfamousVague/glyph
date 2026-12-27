//! Contact, circle, assistant and appearance actions attached to form controls.
use crate::text::units;
use crate::{calls, wire};
use std::collections::HashSet;

wire! {
    pub struct ScreenTimers { pub minute: i64, pub live: i64 }
    pub struct ScreenTaskText { pub prompt: Option<String>, pub preview: String }
    pub struct ScreenInvitation {
        pub friends: Vec<u32>,
        pub others: Vec<u32>,
        pub friendless: bool,
        pub empty: bool,
        pub live: bool,
    }
    pub struct ScreenReach { pub number: Option<String>, pub lookup: bool }
    pub struct ScreenAlternatives { pub introductions: bool, pub referral: bool }
    pub struct ScreenService {pub id: String, pub lookup: bool}
    pub struct ScreenReferralFriend {
        pub state: String, pub name: Option<String>, pub days: i64, pub active: bool, pub reward: String,
    }
    pub struct ScreenReferral {
        pub off: bool, pub expired: bool, pub animate: bool, pub friends: Vec<ScreenReferralFriend>,
    }
}

calls! {
    now {
        pub fn screen_timers() -> ScreenTimers {
            ScreenTimers { minute: crate::time::MINUTE, live: 10 * crate::time::SECOND }
        }
        pub fn screen_form(text: &str, busy: bool, allow_empty: bool) -> Option<String> {
            let text = units::trim(text);
            (!busy && (allow_empty || !text.is_empty())).then(|| text.to_owned())
        }
        pub fn screen_blend_switch(active: bool, count: u32) -> bool { active && count > 1 }
        pub fn screen_recording_choice(edit: bool, files: u32) -> bool { edit && files >= 2 }
        pub fn screen_invitation(ghost: Vec<bool>, contacts: bool, failed: bool, has_friends: bool, query: &str, circle: bool) -> ScreenInvitation {
            let friendless = !has_friends && units::trim(query).is_empty();
            let empty = ghost.is_empty() && contacts && (!friendless || failed);
            let live = circle && query.is_empty();
            let mut friends = Vec::new();
            let mut others = Vec::new();
            for (index, on) in ghost.into_iter().enumerate() {
                if on { friends.push(index as u32) } else { others.push(index as u32) }
            }
            ScreenInvitation { friends, others, friendless, empty, live }
        }
        pub fn screen_reach(number: Option<&str>, remote: bool, search: bool) -> ScreenReach {
            let number = number.filter(|s| !s.is_empty()).map(str::to_owned);
            let lookup = number.is_none() && (!remote || search);
            ScreenReach { number, lookup }
        }
        pub fn screen_reach_friends(addresses: Vec<Option<String>>, friends: Vec<&str>) -> Vec<bool> {
            use crate::friends::friend_address_key;
            let known: HashSet<_> = friends.into_iter().map(friend_address_key).collect();
            addresses.iter().map(|v|v.as_deref().is_some_and(|a| known.contains(&friend_address_key(a)))).collect()
        }
        pub fn screen_contact_name(phone: bool, address: &str) -> bool {
            phone || address.starts_with('@')
        }
        pub fn screen_contact_filter(grouping: bool, filter: &str, sections: u32) -> bool {
            grouping && filter == "all" && sections > 1
        }
        pub fn screen_contact_current(network: bool, account: bool) -> bool { network && account }
        pub fn screen_directory(query: &str, filter: &str, services: Vec<ScreenService>) -> Vec<u32> {
            let query = units::trim(query);
            services.into_iter().enumerate().filter_map(|(i,n)| {
                (!query.is_empty() && n.lookup && (filter == "all" || filter == n.id)).then_some(i as u32)
            }).collect()
        }
        pub fn screen_lookup_ready(busy: bool, ready: bool) -> bool { !busy && ready }
        pub fn screen_lookup_scopes(selected: bool, choices: bool) -> bool { !selected && choices }
        pub fn screen_username_relay(name: &str) -> Option<String> { name.split_once('@').map(|(_,host)|host.to_owned()) }
        pub fn screen_taken_relay(relay: &str) -> String {
            let base = relay.split(['?', '#']).next().unwrap_or_default();
            crate::relays::address::bare_host(base).trim_matches(['[',']']).to_owned()
        }
        pub fn screen_profile_picture(units: u32) -> bool { units as usize <= crate::account::profile::MOST_LARGE }
        pub fn screen_profile_links(count: u32, limit: u32) -> bool { count < limit }
        pub fn screen_alternatives(text: &str, nobody: bool, available: bool, friends: bool, store: bool) -> ScreenAlternatives {
            let offer = units::trim(text).is_empty() || nobody;
            ScreenAlternatives { introductions: offer && available && friends, referral: offer && !store }
        }
        pub fn screen_referral_card(named: bool, frame: Option<&str>, failed: bool) -> bool {
            named && frame.map_or(!failed, |text| {
                crate::json::Json::read(text).and_then(|v|v.get("off").and_then(crate::json::Json::bool)) != Some(true)
            })
        }
        pub fn screen_referral(frame: &str, code: bool) -> ScreenReferral {
            let value = crate::json::Json::read(frame).unwrap_or_default();
            let info = crate::money::pages::referral_info(frame);
            let off = value.get("off").and_then(crate::json::Json::bool) == Some(true);
            let expired = code && !info.can_claim && value.get("by").is_none_or(|v| matches!(v,crate::json::Json::Null));
            let animate = info.claimed && info.by.is_some();
            let mut friends = vec![];
            for friend in value.get("friends").and_then(crate::json::Json::list).unwrap_or_default() {
                if friend.map().is_none() { continue; }
                let amount = |key| friend.get(key).map(|v|v.str().map(str::to_owned).unwrap_or_else(||v.to_string())).unwrap_or_else(||"null".to_owned());
                let (state,reward) = match friend.get_str("state") {
                    Some("confirmed") => ("confirmed", format!("+{}",amount("earned"))),
                    Some("dropped") => ("dropped", "0".into()),
                    _ => ("pending", amount("locked")),
                };
                friends.push(ScreenReferralFriend {
                    state:state.into(), name:friend.get_text("name").filter(|n|!n.is_empty()), days:friend.get("days").and_then(crate::json::Json::int).unwrap_or_default(),
                    active:friend.get("active").and_then(crate::json::Json::bool)==Some(true), reward,
                });
            }
            ScreenReferral { off, expired, animate, friends }
        }
        pub fn screen_task_text(prompt: &str, file: Option<&str>, running: bool, doing: &str, reply: Option<&str>, media: Option<&str>) -> ScreenTaskText {
            let prompt = screen_form(prompt,false,false).or_else(||file.map(str::to_owned));
            let preview = if running && !doing.is_empty() { doing } else {
                reply.map(units::trim).filter(|s|!s.is_empty()).or(media).unwrap_or_default()
            };
            ScreenTaskText { prompt, preview:preview.into() }
        }
        pub fn screen_assistant_settings(local: bool, ready: bool, run: bool) -> bool { !local && !ready && run }
        pub fn screen_look_text(bytes: &[u8], most: u32) -> Option<String> {
            if bytes.len() > most as usize { return None; }
            let bytes = bytes.strip_prefix(&[0xef,0xbb,0xbf]).unwrap_or(bytes);
            Some(String::from_utf8_lossy(bytes).into_owned())
        }
    }
}

#[test]
fn screen_forms_match_pre_switch_answers() {
    use serde_json::{Value, json};
    let old: Value = serde_json::from_str(include_str!("../../vectors/screen_forms_v3.json")).unwrap();
    for row in old["draft"].as_array().unwrap() {
        for i in 0usize..4 {
            assert_eq!(row[i + 1], json!(screen_form(row[0].as_str().unwrap(), i & 1 != 0, i & 2 != 0)));
        }
    }
    for row in old["name"].as_array().unwrap() {
        assert_eq!(row[1], json!(screen_username_relay(row[0].as_str().unwrap())));
    }
    for row in old["host"].as_array().unwrap() {
        assert_eq!(row[1], screen_taken_relay(row[0].as_str().unwrap()));
    }
    for (mask, row) in old["display"].as_array().unwrap().iter().enumerate() {
        let f = |b: usize| mask & (1usize << b) != 0;
        let invite = screen_invitation(vec![], f(1), f(4), !f(3), if f(0) { "query" } else { "" }, f(2));
        assert_eq!(row[0], screen_lookup_ready(f(0), f(1)));
        assert_eq!(row[1], screen_contact_current(f(0), f(1)));
        assert_eq!(row[2], screen_contact_filter(f(0), if f(1) { "all" } else { "one" }, if f(2) { 2 } else { 1 }));
        assert_eq!(row[3], screen_reach(f(0).then_some("number"), f(1), f(2)).lookup);
        assert_eq!(row[4], invite.live);
        assert_eq!(row[5], screen_contact_name(f(0), if f(1) { "@name" } else { "123" }));
        assert_eq!(row[6], screen_assistant_settings(f(0), f(1), f(2)));
        assert_eq!(row[7], screen_lookup_scopes(f(0), f(1)));
        assert_eq!(row[8], invite.friendless);
        assert_eq!(row[9], invite.empty);
        let alternatives = screen_alternatives(if f(0) { " " } else { "alice" }, f(1), f(2), f(3), f(4));
        assert_eq!(row[10], alternatives.introductions);
        assert_eq!(row[11], alternatives.referral);
        let frame = json!({"off": f(2)}).to_string();
        assert_eq!(row[12], screen_referral_card(f(0), f(1).then_some(frame.as_str()), f(3)));
        let reply = screen_referral(&json!({"canClaim": f(1), "claimed": f(3), "by": f(2).then_some("alice")}).to_string(), f(0));
        assert_eq!(row[13], reply.expired);
        assert_eq!(row[14], reply.animate);
        assert_eq!(screen_blend_switch(f(0), if f(1) { 2 } else { 1 }), f(0) && f(1));
        assert_eq!(screen_recording_choice(f(0), if f(1) { 2 } else { 1 }), f(0) && f(1));
    }
    for row in old["invite"].as_array().unwrap() {
        let groups = screen_invitation(serde_json::from_value(row[0].clone()).unwrap(), true, false, false, " ", true);
        assert_eq!(row[1], json!(groups.friends));
        assert_eq!(row[2], json!(groups.others));
        assert!(!groups.live && groups.friendless);
    }
    for (mask, row) in old["tasks"].as_array().unwrap().iter().enumerate() {
        let f = |b: usize| mask & (1usize << b) != 0;
        let task = screen_task_text(
            if f(0) { " task " } else { "  " },
            f(1).then_some("file"),
            f(2),
            if f(3) { "doing" } else { "" },
            f(0).then_some(" reply "),
            f(1).then_some("image"),
        );
        assert_eq!(*row, json!([task.prompt, task.preview]));
    }
    for row in old["profile"].as_array().unwrap() {
        assert_eq!(row[1], screen_profile_picture(row[0].as_u64().unwrap() as u32));
    }
    for row in old["look"].as_array().unwrap() {
        let bytes: Vec<u8> = serde_json::from_value(row[0].clone()).unwrap();
        assert_eq!(row[1], json!(screen_look_text(&bytes, 4)));
    }
    let referrals = screen_referral(&json!({"friends":old["friends"]}).to_string(), true);
    assert!(referrals.expired && !referrals.animate && !referrals.off);
    let rows: Vec<_> = referrals.friends.into_iter().map(|f| json!([f.state, f.name, f.days, f.active, f.reward])).collect();
    assert_eq!(old["progress"], json!(rows));
    let intervals = screen_timers();
    assert_eq!(old["timers"], json!([intervals.minute, intervals.live]));
}

#[test]
fn circle_screen_limits_match_public_dart_values() {
    let old: serde_json::Value = serde_json::from_str(include_str!("../../vectors/circle_screen_limits_v3.json")).unwrap();
    let blend = crate::circles::blend::display::blend_limits();
    let live = crate::spaces::live::live_limits();
    let rest = super::contacts::screen_username_rest();
    assert_eq!(old, serde_json::json!([blend.circles, blend.invite, blend.grace, live.recent, live.guests, rest]));
}
