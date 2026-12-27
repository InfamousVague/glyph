//! Small decisions shared by the space screens, including the second look at a held message.
use super::room::RoomPoll;
use super::roster::{PERMS, Role, Roster};
use crate::automod::{self, Review, Verdict};
use crate::json::Json;
use crate::text::units;
use crate::{calls, wire};
mod roles;
use roles::{SpaceRoleData, SpaceRosterData};

wire! {
    pub struct SpaceRights {
        pub id: String,
        pub role: String,
        pub perms: Vec<String>,
        pub owner: bool,
        pub manages: bool,
        pub outranked: bool,
    }
    pub struct PendingSpaceLink {
        pub mark_checked: bool,
        pub check_clipboard: bool,
        pub link: Option<String>,
    }
    pub struct GatheringDraft {
        pub topic: String,
        pub poll: RoomPoll,
    }
}

fn local(scheme: &str, host: &str) -> bool {
    matches!(scheme, "http" | "https") && matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]")
}
fn roster(text: &str) -> Option<Roster> {
    Roster::read(&Json::read(text)?)
}

wire! {

    pub struct ReviewRequest {
        pub path:String, pub body:Option<String>, pub connect_ms:u32, pub wait_ms:u32,
    }

}

calls! {
    now {

        /// A missing prompt asks for models. Never send held messages to a non-local endpoint.
        pub fn space_review_request(scheme:&str,host:&str,path:&str,model:&str,prompt:Option<&str>) -> Option<ReviewRequest> {
            if !local(scheme,host) { return None; }
            let base = path.trim_end_matches('/');
            let Some(prompt) = prompt else {
                return Some(ReviewRequest{path:format!("{base}/models"),body:None,connect_ms:3000,wait_ms:5000});
            };
            let messages=vec![
                crate::json!({"role":"system","content":automod::QUESTION}),
                crate::json!({"role":"user","content":prompt}),
            ];
            let body=crate::json!({"model":model,"temperature":0,"max_tokens":80,"messages":messages});
            Some(ReviewRequest{path:format!("{base}/chat/completions"),body:Some(body.to_string()),connect_ms:5000,wait_ms:60000})
        }
        pub fn space_review_ok(status:i64) -> bool { status==200 }
        pub fn space_review_models(raw:&str) -> Vec<String> {
            let body=Json::read(raw).unwrap_or_default();
            body.get("data").and_then(Json::list).unwrap_or_default().iter().filter_map(|m|m.get_text("id")).collect()
        }
        pub fn space_review_reply(raw:&str) -> Option<Review> {
            let body=Json::read(raw)?;
            let text=body.get("choices")?.list()?.first()?.get("message")?.get_str("content")?;
            automod::review(text)
        }
        pub fn space_review_action(automatic:bool,known:bool,answered:bool,available:bool,pending:bool) -> String {
            if automatic && (known || pending) { "skip" }
            else if answered { "show" }
            else if !available { "skip" }
            else if pending { "wait" }
            else { "ask" }.into()
        }

        pub fn space_role_read(raw: &str) -> Option<SpaceRoleData> { SpaceRoleData::read(&Json::read(raw)?) }
        pub fn space_role_write(role: SpaceRoleData) -> String { role.into_role().write().to_string() }
        pub fn space_roster_read(raw: &str) -> Option<SpaceRosterData> { SpaceRosterData::read(&Json::read(raw)?) }
        pub fn space_roster_write(roster: SpaceRosterData) -> String { roster.write() }
        pub fn space_owner_id(owner: &str) -> String {
            super::unhex(owner).and_then(|key| crate::crypto::name_of(&key)).unwrap_or_default()
        }
        /// A single roster read for the people on a page. The role includes fields a newer app may have written.
        pub fn space_rights(text: &str, actor: &str, ids: Vec<&str>) -> Vec<SpaceRights> {
            let Some(book) = roster(text) else { return vec![] };
            ids.into_iter()
                .map(|id| SpaceRights {
                    id: id.to_owned(),
                    role: book.role_of(id).write().to_string(),
                    owner: book.is_owner(id),
                    manages: book.can_manage(id),
                    outranked: book.outranks(actor, id),
                    perms: PERMS.iter().filter(|(p, _)| book.can(id, *p)).map(|(_, n)| n.to_string()).collect(),
                })
                .collect()
        }
        /// The indexes of the supplied rows. Resolve equal ranks or times in the order shown already.
        pub fn space_row_order(values: Vec<i64>, newest_first: bool) -> Vec<u32> {
            let mut indexes: Vec<_> = (0..values.len() as u32).collect();
            indexes.sort_by(|&i, &j| {
                let order = values[i as usize].cmp(&values[j as usize]);
                if newest_first { order.reverse() } else { order }
            });
            indexes
        }
        pub fn space_permissions(files: bool, chosen: Option<Vec<&str>>) -> Vec<String> {
            let mut out = vec![];
            for (_, name) in PERMS {
                if !files && matches!(name, "uploadFiles" | "manageFiles") {
                    continue;
                }
                if let Some(keep) = &chosen
                    && (!keep.contains(&name) || name == "comment" && keep.contains(&"chat"))
                {
                    continue;
                }
                out.push(name.to_owned());
            }
            out
        }
        pub fn space_roles(files: bool) -> Vec<String> {
            Role::first(files).iter().map(|r| r.write().to_string()).collect()
        }
        pub fn space_roster_trusted(text: &str, owner: &str) -> bool {
            roster(text).is_some_and(|r| r.trusted(owner))
        }
        pub fn space_roster_words(text: &str) -> Option<Vec<u8>> {
            Some(roster(text)?.words_to_sign())
        }
        pub fn space_grant_words(owner: &str, id: &str) -> Vec<u8> {
            Roster::first(owner, false).grant_to_sign(id)
        }
        pub fn space_poll(options: Vec<&str>, multi: bool, shown: bool) -> Option<RoomPoll> {
            let options: Vec<_> = options.into_iter().map(units::trim).filter(|s| !s.is_empty()).take(10).map(|o| units::start(o, 80)).collect();
            (options.len() >= 2).then_some(RoomPoll { options, multi, shown, needed: None, until: None })
        }
        pub fn space_vote(mine: Vec<u32>, option: u32, multi: bool) -> Vec<u32> {
            let mut mine = mine;
            let remove = mine.contains(&option);
            mine.retain(|&i| multi && i != option);
            if !remove {
                mine.push(option);
            }
            mine
        }
        pub fn space_gather(
            now: i64,
            may_invite: bool,
            waiting: bool,
            featured: bool,
            needed: i64,
            minutes: i64,
            activity: &str,
        ) -> Option<GatheringDraft> {
            let topic = units::trim(activity);
            if !may_invite || waiting || featured || !(2..=12).contains(&needed) || !(1..=240).contains(&minutes) || units::length(topic) > 220 {
                return None;
            }
            let what = if topic.is_empty() { "I’m in" } else { topic };
            let poll = RoomPoll {
                options: vec!["Count me in".into(), "Can’t make it".into()],
                multi: false,
                shown: false,
                needed: Some(needed),
                until: Some(now.checked_add(minutes * 60_000)?),
            };
            Some(GatheringDraft { topic: format!("{what} if {needed} of us are free in the next {minutes} minutes."), poll })
        }
        /// Read the clipboard at most once, only on a new installation with no pending invite.
        pub fn pending_space_link(checked: bool, fresh: bool, held: Option<&str>, saved: Option<&str>) -> PendingSpaceLink {
            let link = held.or_else(|| saved.filter(|s| !s.is_empty())).map(str::to_owned);
            PendingSpaceLink { mark_checked: !checked, check_clipboard: !checked && fresh && link.is_none(), link }
        }
        pub fn pending_space_invite(text: &str) -> Option<String> {
            crate::circles::links::link_in(text).map(str::to_owned)
        }
        pub fn space_review_question() -> String {
            automod::QUESTION.into()
        }
        pub fn space_review_prompt(text: &str, verdict: Verdict) -> String {
            automod::prompt(text, &verdict)
        }
        pub fn space_review_answer(answer: &str) -> Option<Review> {
            automod::review(answer)
        }
        pub fn space_review_local(scheme: &str, host: &str) -> bool {
            local(scheme, host)
        }
        pub fn space_review_choice(kind: &str, apple: bool, scheme: &str, host: &str, model: &str) -> bool {
            match kind {
                "off" => true,
                "apple" => apple,
                "qwen" => !apple,
                "server" => !apple && !model.is_empty() && local(scheme, host),
                _ => false,
            }
        }
        /// Preserve a previous opt-in when moving to an Apple device.
        pub fn space_reviewer(kind: &str, apple: bool, qwen: bool, scheme: &str, host: &str, model: &str) -> String {
            match kind {
                "apple" | "qwen" | "server" if apple => "apple",
                "qwen" if qwen => "qwen",
                "server" if space_review_choice(kind, apple, scheme, host, model) => "server",
                _ => "off",
            }
            .into()
        }
        pub fn space_review_ask(held: bool, available: bool, acting: bool, allowed: bool) -> bool {
            held && available && acting && allowed
        }
        /// Recheck after an asynchronous model answer: nothing unreviewable or replaced can be let through.
        pub fn space_review_approve(acting: bool, can_review: bool, current: bool, same: bool, review: Option<Review>) -> bool {
            acting && can_review && current && same && review.is_some_and(|r| matches!(r.opinion, automod::Opinion::Fine))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drafts_and_review() {
        assert_eq!(space_vote(vec![1, 3], 1, true), [3]);
        assert_eq!(space_vote(vec![1], 3, false), [3]);
        assert_eq!(space_permissions(true, Some(vec!["comment", "chat"])), ["chat"]);
        assert_eq!(space_row_order(vec![2, 5, 2], true), [1, 0, 2]);
        assert_eq!(space_reviewer("server", true, false, "https", "localhost", "m"), "apple");
        assert!(space_poll(vec!["  ", "one"], false, false).is_none());
        assert_eq!(space_poll(vec![" A ", " B "], false, false).unwrap().options, ["A", "B"]);
        assert!(space_gather(99, true, false, false, 12, 241, "").is_none());
        assert_eq!(space_gather(99, true, false, false, 12, 240, "").unwrap().poll.until, Some(14_400_099));
        assert!(!space_review_choice("server", false, "http", "localhost.example", "a"));
        assert!(!space_review_approve(true, true, true, false, space_review_answer("FINE - yes")));
    }
}

#[test]
fn local_review_transport_matches_the_device() {
    let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/device_adapters_v1.json")).unwrap();
    assert_eq!(serde_json::json!(space_review_models(&cases["models"][0].to_string())), cases["models"][1]);
    assert!(space_review_request("https", "example.org", "/v1", "model", Some("private")).is_none());
    for it in cases["review"].as_array().unwrap() {
        let req = space_review_request("http", "127.0.0.1", it[0].as_str().unwrap(), "model", Some("text")).unwrap();
        assert_eq!(req.path, it[1].as_str().unwrap());
        let data: serde_json::Value = serde_json::from_str(&req.body.unwrap()).unwrap();
        assert_eq!(data["messages"][1]["content"], "text");
    }
    assert_eq!(space_review_action(true, true, false, true, false), "skip");
    assert_eq!(space_review_action(false, true, false, true, false), "ask");
}
