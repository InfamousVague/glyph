//! Other services share the chat room. No caller needs to know a packet's short field names.
use super::RoomKey;
use crate::agents::{AgentNotice, agent_notice};
use crate::json::Json;
use crate::{json, names, wire};

const MOST_NOTICES: usize = 100;

names! {
    pub enum SpaceSignal { Typing, AskPicture, Picture, Sms, Sync, Revoked, Blend }
}
wire! {
    pub struct SpaceOpened { pub said: String, pub proof: Option<String>, pub id: String }
    pub struct SpaceSignalPlan {
        pub kind: SpaceSignal, pub typing: bool, pub small: String, pub picture: String,
        pub revoked: Vec<AgentNotice>,
    }
    pub struct SpacePhotoRequest { pub clear: bool, pub hash: Option<String>, pub packet: Option<String>, pub wait_ms: u32 }
}

pub(super) fn opened(words: &[u8], key: RoomKey) -> Option<SpaceOpened> {
    let raw = std::str::from_utf8(words).ok()?;
    let said = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let mut result = SpaceOpened { said: said.into(), proof: None, id: String::new() };
    if key == RoomKey::Page && said.contains("\"im\"") {
        let m = Json::read(said)?;
        m.map()?;
        result.proof = m.get_text("im");
        if result.proof.is_some() {
            result.id = m.get("id").map_or_else(|| "null".into(), crate::spaces::said);
        }
    }
    Some(result)
}

pub(super) fn receive(from: &str, packet: &str) -> Option<SpaceSignalPlan> {
    let said = Json::read(packet)?;
    let word = said.get_str("t")?;
    let mut plan = SpaceSignalPlan { kind: SpaceSignal::Typing, typing: false, small: String::new(), picture: String::new(), revoked: vec![] };
    plan.kind = match word {
        "typing" => {
            plan.typing = said.get("on").and_then(Json::bool) == Some(true);
            SpaceSignal::Typing
        }
        "pic?" => SpaceSignal::AskPicture,
        "pic" => {
            plan.small = said.get_text("p")?;
            plan.picture = said.get_text("pp").filter(|s| !s.is_empty()).unwrap_or_else(|| plan.small.clone());
            SpaceSignal::Picture
        }
        "sms?" | "sms#" => SpaceSignal::Sms,
        "sync?" => SpaceSignal::Sync,
        "agrev" | "agrevs" => {
            let revoked = said.get("r")?;
            if word == "agrev" {
                if let Some(notice) = agent_notice(&revoked.to_string()).filter(|it| it.person == from) {
                    plan.revoked.push(notice);
                }
            } else if let Some(items) = revoked.list() {
                plan.revoked = items.iter().take(MOST_NOTICES).filter_map(|it| agent_notice(&it.to_string())).collect();
            }
            SpaceSignal::Revoked
        }
        "blend" | "blend?" | "blend-hi" | "blend-bye" => SpaceSignal::Blend,
        _ => return None,
    };
    Some(plan)
}

pub(super) fn request(id: &str, present: Option<&str>) -> SpacePhotoRequest {
    let hash = present.filter(|h| !h.is_empty()).map(str::to_owned);
    let packet = hash.as_ref().map(|_| json!({"t":"pic?", "to":id}).to_string());
    SpacePhotoRequest { clear: present == Some(""), hash, packet, wait_ms: 6000 }
}

pub(super) fn picture(to: &str, small: &str, sharp: &str) -> Option<String> {
    (!small.is_empty()).then(|| json!({"t":"pic","to":to,"p":small}).and("pp", (sharp != small).then_some(sharp)).to_string())
}

pub(super) fn revoke(to: Option<&str>, raw: &str) -> Option<String> {
    let value = Json::read(raw)?;
    Some(
        if let Some(id) = to {
            let Json::List(mut items) = value else { return None };
            if items.is_empty() {
                return None;
            }
            items.truncate(MOST_NOTICES);
            json!({"t":"agrevs","to":id,"r":items})
        } else {
            json!({"t":"agrev","r":value})
        }
        .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pictures_and_revocations() {
        assert!(request("a", Some("")).clear);
        assert!(!request("a", None).clear);
        let packet = picture("a", "small", "hd").unwrap();
        let read = receive("b", &packet).unwrap();
        assert_eq!(read.small, "small");
        assert_eq!(read.picture, "hd");
        assert!(revoke(Some("b"), "[]").is_none());
        let tape: serde_json::Value = serde_json::from_str(include_str!("../../../vectors/room_notices_0166.json")).unwrap();
        let notice = json!({"a":"example","p":"amy","k":"sample","at":5,"s":"placeholder"});
        let large = Json::List(vec![notice.clone(); 102]);
        let items = [notice.clone(), json!([notice.clone()]), json!([Json::Null, notice]), large.clone()];
        let mut counts = Vec::new();
        for from in ["amy", "bob"] {
            for word in ["agrev", "agrevs"] {
                for item in &items {
                    let packet = json!({"t":word,"r":item.clone()}).to_string();
                    counts.push(receive(from, &packet).unwrap().revoked.len());
                }
            }
        }
        assert_eq!(tape["counts"], serde_json::json!(counts));
        let packet = revoke(Some("b"), &large.to_string()).unwrap();
        assert_eq!(Json::read(&packet).unwrap().get("r").unwrap().list().unwrap().len(), 100);
    }
    #[test]
    fn membership_proof_is_only_for_pages() {
        let words = br#"{"id":17,"im":"signed"}"#;
        assert_eq!(opened(words, RoomKey::Page).unwrap().id, "17");
        assert!(opened(words, RoomKey::Inside).unwrap().proof.is_none());
        assert!(opened(&[255], RoomKey::Page).is_none());
    }
}
