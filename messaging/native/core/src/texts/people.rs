//! How the phone's public records give a group its people. Contacts, the identity and shared keys stay with the phone.
use super::keys::{sms_fingerprint, sms_safety};
use super::page::sms_name;
use super::phone::{sms_number, sms_standin};
use crate::crypto::{name_of, p256};
use crate::json::Json;
use crate::text::base64;
use crate::{calls, json, wire};
use std::collections::{HashMap, HashSet};

wire! {
    pub struct SmsAddress {
        pub id: String,
        pub address: String,
    }
    pub struct SmsAccepted {
        pub address: String,
        pub public_key: Vec<u8>,
    }
}

fn valid(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn list<'a>(row: &'a Json, key: &str) -> &'a [Json] {
    row.get(key).and_then(Json::list).unwrap_or_default()
}
fn peer(address: &str, key: &[u8]) -> Option<Json> {
    p256::public_point(key)?;
    Some(json!({"i":name_of(key)?,"k":base64::encode(key),"a":address}))
}

calls! {
    now {
        /// Public peer state for the screen. A missing identity never creates one just for this view.
        pub fn sms_peer(address: &str, record: &str, own: Option<&[u8]>, known: bool, declined: bool) -> String {
            let data = Json::read(record).unwrap_or_default();
            let key = data.get_str("pub").and_then(base64::decode).filter(|k| p256::public_point(k).is_some());
            let state = data.get_str("state").unwrap_or("none");
            let count = |k| data.get(k).and_then(Json::int).unwrap_or_default().clamp(0, i32::MAX.into());
            let unseen = if state == "on" { (count("plain") - count("plainSeen")).max(0) } else { 0 };
            json!({
                "address":data.get_str("address").unwrap_or(address),
                "state":state,
                "verified":data.get("verified").and_then(Json::bool).unwrap_or(false),
                "changed":data.get("changed").and_then(Json::bool).unwrap_or(false),
                "safety":key.as_deref().zip(own).map(|(other,mine)|sms_safety(other,mine)),
                "theirKey":key.as_deref().map(sms_fingerprint),
                "hasGhost":known,
                "declined":declined,
                "friend":data.get_str("friend").unwrap_or_default(),
                "id":key.as_deref().and_then(name_of),
                "plain":unseen
            })
            .to_string()
        }
        /// Accepted usernames by installation. A verified local phone address takes precedence over a username.
        pub fn sms_group_known(buddies: &str, phones: Vec<SmsAddress>) -> Vec<SmsAddress> {
            let mut known = std::collections::BTreeMap::new();
            for b in Json::read(buddies).unwrap_or_default().list().unwrap_or_default() {
                if let (Some(id), Some(name), Some("yes")) = (b.get_str("i"), b.get_str("u"), b.get_str("s"))
                    && !id.is_empty() && !name.is_empty()
                {
                    known.insert(id.to_string(), format!("@{name}"));
                }
            }
            known.extend(phones.into_iter().map(|it| (it.id, it.address)));
            known.into_iter().map(|(id, address)| SmsAddress { id, address }).collect()
        }
        /// The same group always keeps its own provider thread. Ask the phone for one only if no thread is known yet.
        pub fn sms_group_save(state: &str, previous: Option<&str>, created: Option<i64>) -> Option<String> {
            let group = Json::read(state)?;
            let id = group.get_str("id").filter(|it| valid(it))?;
            let thread = previous
                .and_then(Json::read)
                .filter(|o| o.get_str("id") == Some(id))
                .and_then(|o| o.get("thread")?.int())
                .filter(|t| *t > 0)
                .or(created.filter(|t| *t > 0))?;
            let name = group.get_str("name").and_then(sms_name).unwrap_or_default();
            Some(
                json!({"id":id,"name":name,"v":group.get("v").and_then(Json::int).unwrap_or(1),
                "members":list(&group,"members").to_vec(),"admins":list(&group,"admins").to_vec(),
                "gone":group.get("gone").and_then(Json::bool).unwrap_or(false),"thread":thread})
                .to_string(),
            )
        }
        /// Contact lookups by shown address can be added to the result by the host. Preserve the original address for group edits.
        pub fn sms_group_view(record: &str, mine: &str, known: Vec<SmsAddress>, held: Vec<&str>) -> Option<String> {
            let record = Json::read(record)?;
            let known: HashMap<_, _> = known.into_iter().map(|it| (it.id, it.address)).collect();
            let held: HashSet<_> = held.into_iter().collect();
            let admins: HashSet<_> = list(&record, "admins").iter().filter_map(Json::str).collect();
            let mut members = Vec::new();
            for member in list(&record, "members") {
                let id = member.get_str("i")?;
                let address = member.get_str("a").unwrap_or_default();
                let shown = if id == mine {
                    String::new()
                } else if let Some(own) = known.get(id) {
                    own.clone()
                } else if address.is_empty() || address.starts_with('@') || held.contains(sms_number(address).as_str()) {
                    sms_standin(id, true)
                } else {
                    address.to_string()
                };
                members.push(
                    json!({"id":id,"key":member.get_str("k").unwrap_or_default(),"address":address,"shown":shown,"admin":admins.contains(id),"me":id==mine}),
                );
            }
            let mut view = record.into_map();
            view.remove("admins");
            view.set("me", mine);
            view.set("members", members);
            Some(Json::Map(view).to_string())
        }
        /// The phone's own key comes first. No draft if any selected person has no accepted key here.
        pub fn sms_group_draft(id: &str, name: &str, own: &[u8], addresses: Vec<&str>, accepted: Vec<SmsAccepted>) -> Option<String> {
            if !valid(id) {
                return None;
            }
            let mine = name_of(own)?;
            let mut members = vec![peer("", own)?];
            let mut used = HashSet::from([mine.clone()]);
            let mut known = HashMap::new();
            for it in &accepted {
                known.entry(sms_number(&it.address)).or_insert(it);
            }
            for address in addresses {
                let it = known.get(&sms_number(address))?;
                if used.insert(name_of(&it.public_key)?) {
                    members.push(peer(&it.address, &it.public_key)?);
                }
            }
            Some(json!({"id":id,"name":name,"v":1i64,"members":members,"admins":vec![mine]}).to_string())
        }
    }
}
