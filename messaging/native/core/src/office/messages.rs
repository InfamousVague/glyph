//! Parsing, paging, optimistic writes and receipts for both providers.
use super::*;
use crate::list::sections::dart_hash;

pub(super) fn body(raw: &Value) -> String {
    let content = field(raw, "content");
    if raw["contentType"] == "html" { text::plain(content) } else { units::trim(content).into() }
}
fn event(raw: &Value) -> Option<String> {
    let kind = field(raw, "@odata.type");
    let members = || items(raw, "members").iter().map(|p| p["displayName"].as_str().unwrap_or("Someone")).collect::<Vec<_>>().join(", ");
    Some(if kind.ends_with("membersAddedEventMessageDetail") {
        format!("{} joined", members())
    } else if kind.ends_with("membersDeletedEventMessageDetail") {
        format!("{} left", members())
    } else if kind.ends_with("chatRenamedEventMessageDetail") {
        format!("Chat renamed to {}", field(raw, "chatDisplayName")).trim().into()
    } else if kind.ends_with("callEndedEventMessageDetail") {
        "Call ended".into()
    } else if kind.ends_with("callStartedEventMessageDetail") {
        "Call started".into()
    } else {
        return None;
    })
}
pub(super) fn row(id: &str, words: &str, date: i64, mine: bool) -> Value {
    json!({"id":id,"text":words,"date":date,"mine":mine,"sender":"","senderId":"","state":"sent","replyTo":null,
        "replyText":null,"replySender":null,"thread":null,"event":false,"edited":false,"versions":[],"media":[],"reactions":[]})
}
fn reaction(emoji: &str, count: i64, mine: bool) -> Value {
    json!({"emoji":emoji,"count":count,"mine":mine})
}

impl State {
    pub(super) fn message(&mut self, p: &Value) -> Option<Value> {
        if self.google {
            return self.google_message(p);
        }
        let id = p["id"].as_str()?;
        if !p["deletedDateTime"].is_null() {
            return None;
        }
        let date = stamp(&p["createdDateTime"]).unwrap_or(self.now * 1000);
        if p["messageType"].as_str().is_some_and(|t| t != "message") {
            let mut line = row(id, &event(&p["eventDetail"])?, date, false);
            line["event"] = json!(true);
            return Some(line);
        }
        let user = &p["from"]["user"];
        let mine = user.is_object() && user["id"].as_str() == self.signed.me.as_deref();
        let mut words = body(&p["body"]);
        let mut m = row(id, "", date, mine);
        m["senderId"] = json!(field(user, "id"));
        if !mine {
            m["sender"] = json!(field(user, "displayName"));
        }
        let mut media = vec![];
        for url in text::images(field(&p["body"], "content")) {
            let file = i64::from(dart_hash(&url));
            self.hosted.insert(file, url);
            media.push(json!({"kind":"photo","file":file,"path":self.files.get(&file),"name":"Picture"}));
        }
        for a in items(p, "attachments") {
            let kind = field(a, "contentType");
            if kind == "messageReference" {
                let reference = read(field(a, "content"));
                m["replyTo"] = json!(reference["messageId"].as_str().or_else(|| a["id"].as_str()));
                m["replyText"] = reference["messagePreview"].clone();
                m["replySender"] = reference["messageSender"]["user"]["displayName"].clone();
            } else if kind == "reference" || kind.starts_with("image/") || kind.starts_with("application/") {
                if !words.is_empty() {
                    words.push('\n');
                }
                words.push_str(&format!("[{}]", a["name"].as_str().unwrap_or("a file")));
            }
        }
        if words.is_empty() && media.is_empty() {
            words = "[a message Uplink can't show]".into();
        }
        m["text"] = json!(words);
        m["media"] = json!(media);
        let mut reactions = vec![];
        for r in items(p, "reactions") {
            let emoji = match field(r, "reactionType") {
                "like" => "👍",
                "heart" => "❤️",
                "laugh" => "😂",
                "surprised" => "😮",
                "sad" => "😢",
                "angry" => "😡",
                it => it,
            };
            let mine = r["user"]["user"]["id"].as_str() == self.signed.me.as_deref();
            if let Some(at) = reactions.iter().position(|it: &Value| it["emoji"] == emoji) {
                let old = &reactions[at];
                reactions[at] = reaction(emoji, number(&old["count"]).unwrap_or(0) + 1, mine || old["mine"] == true);
            } else {
                reactions.push(reaction(emoji, 1, mine));
            }
        }
        m["reactions"] = json!(reactions);
        Some(m)
    }
    fn google_message(&mut self, p: &Value) -> Option<Value> {
        let id = p["name"].as_str()?;
        if let Some(t) = p["thread"]["name"].as_str() {
            self.threads.insert(id.into(), t.into());
        }
        let sender = &p["sender"];
        let user = field(sender, "name");
        let mine = self.signed.me.is_some() && user == self.mine();
        let mut words = p["text"].as_str().map(String::from).unwrap_or_else(|| text::formatted(field(p, "formattedText")));
        for file in items(p, "attachment") {
            if units::trim(&words).is_empty() {
                words.clear();
            } else {
                words.push('\n');
            }
            words.push_str("📎 ");
            words.push_str(file["contentName"].as_str().unwrap_or("Attachment"));
        }
        if units::trim(&words).is_empty() && !p["cardsV2"].is_null() {
            words = "Card".into();
        }
        let mut m = row(id, &words, stamp(&p["createTime"]).unwrap_or(self.now * 1000), mine);
        m["senderId"] = json!(user);
        if !mine {
            m["sender"] = json!(self.names.get(user).map(String::as_str).or_else(|| sender["displayName"].as_str()).unwrap_or("Someone"));
        }
        m["reactions"] = Value::Array(
            items(p, "emojiReactionSummaries")
                .iter()
                .filter_map(|r| Some(reaction(r["emoji"]["unicode"].as_str()?, number(&r["reactionCount"]).unwrap_or(1), false)))
                .collect(),
        );
        Some(m)
    }

    fn replies(&self, messages: &mut [Value]) {
        let mut roots = HashMap::new();
        for m in messages {
            let Some(thread) = self.threads.get(field(m, "id")) else {
                continue;
            };
            let root = roots.entry(thread).or_insert_with(|| m.clone());
            if root["id"] != m["id"] {
                m["replyTo"] = root["id"].clone();
                m["thread"] = root["id"].clone();
                m["replyText"] = root["text"].clone();
                m["replySender"] = if root["mine"] == true { json!("You") } else { root["sender"].clone() };
            }
        }
    }
    pub(super) fn page(&mut self, chat: &str, older: bool, answer: &Value) {
        let google = self.google;
        let list = items(answer, if google { "messages" } else { "value" });
        let previous = self.messages.remove(chat).unwrap_or_default();
        let (mut held, pending): (Vec<_>, Vec<_>) = previous.into_iter().partition(|m| m["state"] == "sent");
        let mut updated = HashSet::new();
        let mut fresh = vec![];
        for item in list {
            if !google
                && !older
                && let Some(id) = item["id"].as_str()
            {
                updated.insert(id.to_owned());
            }
            if let Some(m) = self.message(item) {
                updated.insert(field(&m, "id").to_owned());
                fresh.push(m);
            }
        }
        held.retain(|m| !updated.contains(field(m, "id")));
        let mut seen = HashSet::new();
        fresh.reverse();
        fresh.retain(|m| seen.insert(field(m, "id").to_owned()));
        held.extend(fresh.into_iter().rev());
        held.sort_by_key(|m| m["date"].as_i64().unwrap_or(0));
        if google {
            self.replies(&mut held);
            if let Some(last) = held.last() {
                self.last.insert(chat.into(), last.clone());
            }
            self.wait = 0;
            self.paused = None;
        }
        if older || !self.older.contains_key(chat) {
            let link = answer[if google { "nextPageToken" } else { "@odata.nextLink" }].as_str().filter(|s| !google || !s.is_empty());
            self.older.insert(chat.into(), link.map(Into::into));
        }
        held.extend(pending);
        self.messages.insert(chat.into(), held);
        self.error = None;
        self.snapshot(false, Some(chat));
    }

    fn posting(&mut self, chat: &str, reply: &str, words: &str) -> (String, String, Value) {
        self.sent += 1;
        let local = format!("local-{}", self.sent);
        let mut pending = row(&local, words, self.now * 1000, true);
        pending["state"] = json!("sending");
        let (url, body) = if self.google {
            let mut url = format!("{}/{chat}/messages", self.site());
            let mut body = json!({"text":words});
            if let Some(thread) = self.threads.get(reply) {
                url.push_str("?messageReplyOption=REPLY_MESSAGE_FALLBACK_TO_NEW_THREAD");
                body["thread"] = json!({"name":thread});
            }
            (url, body)
        } else {
            let url = format!("{}/chats/{}/messages", self.site(), seg(chat));
            let quoted = self.messages.get(chat).into_iter().flatten().find(|m| m["id"] == reply);
            let body = if let Some(q) = quoted {
                pending["replyTo"] = q["id"].clone();
                pending["replyText"] = q["text"].clone();
                pending["replySender"] = q["sender"].clone();
                let name = if q["mine"] == true { self.signed.account.as_deref().unwrap_or("") } else { field(q, "sender") };
                let reference = json!({"messageId":reply,"messagePreview":units::start(field(q,"text"),200),"messageSender":{"user":{"displayName":name,"userIdentityType":"aadUser"}}});
                let content = format!("<attachment id=\"{}\"></attachment>{}", text::html(reply), text::html(words).replace('\n', "<br>"));
                json!({"body":{"contentType":"html","content":content},"attachments":[{"id":reply,"contentType":"messageReference","content":reference.to_string()}]})
            } else {
                json!({"body":{"contentType":"text","content":words}})
            };
            (url, body)
        };
        self.messages.entry(chat.into()).or_default().push(pending);
        self.snapshot(false, Some(chat));
        (local, url, body)
    }
    fn reacted(&mut self, chat: &str, id: &str, emoji: &str, remove: bool) {
        let entries = self.messages.entry(chat.into()).or_default();
        if let Some(m) = entries.iter_mut().find(|m| m["id"] == id) {
            let mut reactions = items(m, "reactions").to_vec();
            if let Some(i) = reactions.iter().position(|r| r["emoji"] == emoji) {
                let old = &reactions[i];
                let count = number(&old["count"]).unwrap_or(1);
                if remove && (self.google || old["mine"] == true) {
                    if count <= 1 {
                        reactions.remove(i);
                    } else {
                        reactions[i] = reaction(emoji, count - 1, false);
                    }
                } else if !remove && (self.google || old["mine"] != true) {
                    reactions[i] = reaction(emoji, count + 1, true);
                }
            } else if !remove {
                reactions.push(reaction(emoji, 1, true));
            }
            m["reactions"] = json!(reactions);
        }
        self.snapshot(false, Some(chat));
    }
}

impl Client {
    pub(super) async fn load(&self, chat: &str, older: bool) -> Result<()> {
        let url = {
            let s = self.state();
            if s.asleep() {
                return Ok(());
            }
            let page = s.older.get(chat).and_then(|v| v.as_deref());
            if older && page.is_none() {
                return Ok(());
            }
            if s.google {
                let token = if older { format!("&{}", form(&[("pageToken", page.unwrap_or(""))])) } else { String::new() };
                format!("{}/{chat}/messages?pageSize=50&orderBy=createTime+desc{token}", s.site())
            } else if older {
                page.unwrap_or("").into()
            } else {
                format!("{}/chats/{}/messages?$top=50", s.site(), seg(chat))
            }
        };
        let answer = self.get(&url).await?;
        if self.google() {
            self.learn(items(&answer, "messages")).await?;
        }
        self.state().page(chat, older, &answer);
        Ok(())
    }
    pub(super) async fn send(&self, chat: &str, reply: &str, words: &str) -> Result<()> {
        let words = units::trim(words);
        if words.is_empty() || !self.state().ready() {
            return Err(Fail::Refused);
        }
        let (local, url, body) = self.state().posting(chat, reply, words);
        let result = self.call("POST", &url, body).await;
        let mut s = self.state();
        let sent = match &result {
            Ok(answer) => s.message(answer).or_else(|| (!s.google).then(|| row(answer["id"].as_str().unwrap_or(&local), words, s.now * 1000, true))),
            Err(_) => None,
        };
        let Some(sent) = sent else {
            if let Some(m) = s.messages.get_mut(chat).into_iter().flatten().find(|m| m["id"] == local) {
                *m = row(&local, words, number(&m["date"]).unwrap_or(0), true);
                m["state"] = json!("failed");
            }
            s.snapshot(false, Some(chat));
            return Err(result.err().unwrap_or(Fail::Offline));
        };
        let mut messages = s.messages.remove(chat).unwrap_or_default();
        messages.retain(|m| m["id"] != sent["id"] || m["id"] == local);
        if let Some(slot) = messages.iter_mut().find(|m| m["id"] == local) {
            *slot = sent.clone();
        }
        if s.google {
            s.replies(&mut messages);
            s.last.insert(chat.into(), sent.clone());
        }
        s.messages.insert(chat.into(), messages);
        if let Some(c) = s.chats.iter_mut().find(|c| c["id"] == chat) {
            c["snippet"] = json!(words);
            c["date"] = sent["date"].clone();
            c["mine"] = json!(true);
        }
        s.sorted();
        s.error = None;
        s.snapshot(true, Some(chat));
        Ok(())
    }

    pub(super) async fn mark_read(&self, chat: &str) -> Result<()> {
        let (method, url, body) = {
            let mut s = self.state();
            if !s.ready() || !s.chats.iter().any(|c| c["id"] == chat && number(&c["unread"]).unwrap_or(0) > 0) {
                return Ok(());
            }
            for row in &mut s.chats {
                if row["id"] == chat {
                    row["unread"] = json!(0);
                }
            }
            let now = s.now;
            s.snapshot(true, None);
            if s.google {
                s.read.insert(chat.into(), now * 1000);
                ("PATCH", format!("{}/users/me/{chat}/spaceReadState?updateMask=lastReadTime", s.site()), json!({"lastReadTime":text::iso(now)}))
            } else {
                let mut user = json!({"id":s.signed.me});
                if let Some(tenant) = &s.signed.tenant {
                    user["tenantId"] = json!(tenant);
                }
                ("POST", format!("{}/chats/{}/markChatReadForUser", s.site(), seg(chat)), json!({"user":user}))
            }
        };
        self.call(method, &url, body).await?;
        Ok(())
    }
    pub(super) async fn delete(&self, chat: &str, id: &str, everyone: bool) -> Result<()> {
        let (method, url) = {
            let s = self.state();
            if !s.messages.get(chat).into_iter().flatten().any(|m| m["id"] == id && m["mine"] == true) {
                return Err(Fail::Refused);
            }
            if s.google {
                ("DELETE", format!("{}/{id}", s.site()))
            } else if everyone && let Some(me) = &s.signed.me {
                ("POST", format!("{}/users/{}/chats/{}/messages/{}/softDelete", s.site(), seg(me), seg(chat), seg(id)))
            } else {
                return Err(Fail::Refused);
            }
        };
        self.call(method, &url, Value::Null).await?;
        let mut s = self.state();
        if let Some(m) = s.messages.get_mut(chat) {
            m.retain(|x| x["id"] != id);
        }
        s.snapshot(false, Some(chat));
        Ok(())
    }
    pub(super) async fn react(&self, chat: &str, id: &str, emoji: &str, remove: bool) -> Result<()> {
        let site = self.site();
        if self.google() {
            let url = format!("{site}/{id}/reactions");
            if remove {
                let query = form(&[("filter", &format!("emoji.unicode = \"{emoji}\" AND user.name = \"users/me\""))]);
                let found = self.get(&format!("{url}?{query}")).await?;
                for item in items(&found, "reactions") {
                    self.call("DELETE", &format!("{site}/{}", field(item, "name")), Value::Null).await?;
                }
            } else {
                self.call("POST", &url, json!({"emoji":{"unicode":emoji}})).await?;
            }
        } else {
            let action = if remove { "unsetReaction" } else { "setReaction" };
            let url = format!("{site}/chats/{}/messages/{}/{action}", seg(chat), seg(id));
            self.call("POST", &url, json!({"reactionType":emoji})).await?;
        }
        self.state().reacted(chat, id, emoji, remove);
        Ok(())
    }
    pub(super) async fn erase(&self) {
        let folder = self.config("folder");
        if !folder.is_empty() {
            let _ = self.ask(json!({"what":"clear","folder":folder})).await;
        }
        let mut s = self.state();
        s.hosted.clear();
        s.files.clear();
    }
    pub(super) async fn file(&self, id: i64) -> Result<Value> {
        let (url, path) = {
            let s = self.state();
            if let Some(path) = s.files.get(&id) {
                return Ok(json!(path));
            }
            let Some(url) = s.hosted.get(&id).filter(|url| s.ready() && url.starts_with(&format!("{}/", s.site()))) else {
                return Ok(Value::Null);
            };
            (url.clone(), format!("{}/{id}.img", s.config("folder")))
        };
        let exists = self.ask(json!({"what":"exists","path":path})).await?;
        if exists["exists"] != true {
            let token = self.token(false).await?;
            let response = self.ask(json!({"what":"download","method":"GET","url":url,"token":token,"seconds":30})).await?;
            let stream = response["stream"].as_u64().ok_or(Fail::Offline)?;
            if number(&response["status"]).unwrap_or(500) >= 400 {
                self.state().io(json!({"what":"discard","stream":stream}));
                return Ok(Value::Null);
            }
            self.ask(json!({"what":"save","stream":stream,"path":path})).await?;
        }
        let mut s = self.state();
        s.files.insert(id, path.clone());
        let mut updates = vec![];
        for (chat, list) in &mut s.messages {
            let mut changed = false;
            for m in list {
                for media in m["media"].as_array_mut().into_iter().flatten() {
                    if media["file"] == id {
                        media["path"] = json!(path);
                        changed = true;
                    }
                }
            }
            if changed {
                updates.push(chat.clone());
            }
        }
        for chat in updates {
            s.snapshot(false, Some(&chat));
        }
        Ok(json!(path))
    }
}
