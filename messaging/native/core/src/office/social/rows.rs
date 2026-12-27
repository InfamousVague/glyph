//! A Bluesky conversation has a message cursor. A Mastodon conversation is anchored at
//! the newest status and may share a thread with public posts, which must never be shown.
use super::*;

impl State {
    fn social_chat(&mut self, chat: &Value) -> Option<Value> {
        let sky = self.bluesky();
        let cid = if sky { chat["id"].as_str()?.to_owned() } else { id(&chat["id"]) };
        let me = self.signed.me.as_deref();
        let people: Vec<_> = items(chat, if sky { "members" } else { "accounts" })
            .iter()
            .filter(|person| if sky { person["did"].as_str() != me } else { Some(id(&person["id"]).as_str()) != me })
            .collect();
        let title = if people.is_empty() {
            "Just you".into()
        } else {
            people
                .iter()
                .map(|p| {
                    let shown = units::trim(field(p, if sky { "displayName" } else { "display_name" }));
                    if !shown.is_empty() {
                        shown.into()
                    } else if sky {
                        p["handle"].as_str().unwrap_or("Someone").into()
                    } else {
                        format!("@{}", field(p, "acct"))
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let avatar = if people.len() == 1 { people[0][if sky { "avatar" } else { "avatar_static" }].as_str() } else { None };
        let (date, snippet, unread, mine) = if sky {
            let last = &chat["lastMessage"];
            let words = last["text"]
                .as_str()
                .unwrap_or_else(|| if last["$type"] == "chat.bsky.convo.defs#deletedMessageView" { "Message deleted" } else { "" });
            (stamp(&last["sentAt"]), words.to_owned(), chat["unreadCount"].as_f64().unwrap_or(0.0) as i64, last["sender"]["did"].as_str() == me)
        } else {
            let last = &chat["last_status"];
            if last.is_object() {
                self.threads.insert(cid.clone(), id(&last["id"]));
            }
            let names = people.iter().map(|p| format!("@{}", field(p, "acct"))).collect::<Vec<_>>().join(" ");
            self.social.recipients.insert(cid.clone(), names);
            (stamp(&last["created_at"]), text::post(last), i64::from(chat["unread"] == true), Some(id(&last["account"]["id"]).as_str()) == me)
        };
        Some(json!({"id":cid,"title":title,"avatar":avatar,"date":date.unwrap_or(0),"snippet":snippet,
            "unread":unread,"group":people.len()>1,"mine":mine,"muted":false,"service":false,
            "stranger":false,"cold":false,"flag":null,"pinned":false}))
    }

    fn social_message(&self, post: &Value) -> Option<Value> {
        let me = self.signed.me.as_deref();
        let (key, words, date, mine, sender) = if self.bluesky() {
            let from = post["sender"]["did"].as_str();
            (post["id"].as_str()?.to_owned(), post["text"].as_str()?.to_owned(), stamp(&post["sentAt"]), from == me, from.unwrap_or("").to_owned())
        } else {
            let from = &post["account"];
            let shown = field(from, "display_name");
            let name = if units::trim(shown).is_empty() { format!("@{}", field(from, "acct")) } else { shown.to_owned() };
            (id(&post["id"]), text::post(post), stamp(&post["created_at"]), Some(id(&from["id"]).as_str()) == me, name)
        };
        let mut row = messages::row(&key, &words, date.unwrap_or(self.now * 1000), mine);
        row["sender"] = json!(sender);
        Some(row)
    }

    fn social_page<'a>(&mut self, chat: &str, posts: impl Iterator<Item = &'a Value>) {
        let previous = self.messages.remove(chat).unwrap_or_default();
        let (mut held, pending): (Vec<_>, Vec<_>) = previous.into_iter().partition(|m| m["state"] == "sent");
        let mut index: HashMap<_, _> = held.iter().enumerate().map(|(n, m)| (field(m, "id").to_owned(), n)).collect();
        for row in posts.filter_map(|post| self.social_message(post)) {
            let key = field(&row, "id");
            if let Some(i) = index.get(key) {
                held[*i] = row;
            } else {
                index.insert(key.into(), held.len());
                held.push(row);
            }
        }
        held.sort_by_key(|m| m["date"].as_i64().unwrap_or_default());
        held.extend(pending);
        self.messages.insert(chat.into(), held);
        self.error = None;
        self.snapshot(false, Some(chat));
    }

    fn social_post(&mut self, chat: &str, words: &str) -> (String, &'static str, Value) {
        self.sent += 1;
        let local = format!("local-{}", self.sent);
        let mut pending = messages::row(&local, words, self.now * 1000, true);
        pending["state"] = json!("sending");
        self.messages.entry(chat.into()).or_default().push(pending);
        self.snapshot(false, Some(chat));
        if self.bluesky() {
            (local, "sendMessage", json!({"convoId":chat,"message":{"text":words}}))
        } else {
            let names = self.social.recipients.get(chat).map(String::as_str).unwrap_or("");
            let status = if names.is_empty() { words.into() } else { format!("{names} {words}") };
            let mut body = json!({"status":status,"visibility":"direct"});
            if let Some(last) = self.threads.get(chat) {
                body["in_reply_to_id"] = json!(last);
            }
            (local, "statuses", body)
        }
    }
}

impl Client {
    pub(super) async fn social_refresh(&self) -> Result<()> {
        let sky = self.state().bluesky();
        let response = self.social_api("GET", if sky { "listConvos?limit=50" } else { "conversations?limit=40" }, Value::Null).await?;
        let chats = if sky { items(&response, "convos") } else { response.as_array().map(Vec::as_slice).unwrap_or_default() };
        let mut s = self.state();
        let previous = std::mem::take(&mut s.chats);
        let next = chats.iter().filter_map(|c| s.social_chat(c)).collect();
        s.chats = next;
        s.sorted();
        if s.error.take().is_some() || s.chats != previous {
            s.snapshot(true, None);
        }
        Ok(())
    }

    pub(super) async fn social_load(&self, chat: &str, older: bool) -> Result<()> {
        if self.state().bluesky() {
            let cursor = self.state().older.get(chat).cloned().flatten();
            let mut params = vec![("convoId", chat), ("limit", "50")];
            if older && let Some(cursor) = cursor.as_deref() {
                params.push(("cursor", cursor));
            }
            let response = self.social_api("GET", &format!("getMessages?{}", form(&params)), Value::Null).await?;
            let mut s = self.state();
            if older || s.older.get(chat).is_none_or(Option::is_none) {
                s.older.insert(chat.into(), response["cursor"].as_str().map(Into::into));
            }
            s.social_page(chat, items(&response, "messages").iter());
        } else {
            let Some(last) = self.state().threads.get(chat).cloned() else { return Ok(()) };
            let context = self.social_api("GET", &format!("statuses/{last}/context"), Value::Null).await?;
            let newest = self.social_api("GET", &format!("statuses/{last}"), Value::Null).await?;
            let posts = items(&context, "ancestors").iter().chain([&newest]).chain(items(&context, "descendants"));
            self.state().social_page(chat, posts.filter(|p| p["visibility"] == "direct"));
        }
        Ok(())
    }

    pub(super) async fn social_send(&self, chat: &str, words: &str) -> Result<Value> {
        if words.is_empty() {
            return Ok(json!(false));
        }
        let (local, path, body) = self.state().social_post(chat, words);
        let answer = self.social_api("POST", path, body).await;
        let mut s = self.state();
        let response = match answer {
            Ok(post) => post,
            Err(fail) => {
                if let Some(row) = s.messages.get_mut(chat).and_then(|rows| rows.iter_mut().find(|m| m["id"] == local)) {
                    row["state"] = json!("failed");
                }
                return Err(fail);
            }
        };
        let sent = s.social_message(&response).unwrap_or_else(|| messages::row(&local, words, s.now * 1000, true));
        if !s.bluesky() {
            s.threads.insert(chat.into(), field(&sent, "id").into());
        }
        if let Some(head) = s.chats.iter_mut().find(|c| c["id"] == chat) {
            head["snippet"] = json!(words);
            head["date"] = sent["date"].clone();
            head["mine"] = json!(true);
            s.sorted();
        }
        if let Some(row) = s.messages.get_mut(chat).and_then(|rows| rows.iter_mut().find(|m| m["id"] == local)) {
            *row = sent;
        }
        s.error = None;
        s.snapshot(true, Some(chat));
        Ok(json!(true))
    }

    pub(super) async fn social_read(&self, chat: &str) {
        let sky = {
            let mut s = self.state();
            let Some(head) = s.chats.iter_mut().find(|c| c["id"] == chat && number(&c["unread"]).unwrap_or(0) > 0) else { return };
            head["unread"] = json!(0);
            s.snapshot(true, None);
            s.bluesky()
        };
        if sky {
            let _ = self.social_api("POST", "updateRead", json!({"convoId":chat})).await;
        } else {
            let _ = self.social_api("POST", &format!("conversations/{chat}/read"), Value::Null).await;
        }
    }

    pub(super) async fn social_remove(&self, chat: &str, message: Option<&str>) -> Result<Value> {
        let sky = self.state().bluesky();
        match (sky, message) {
            (true, Some(key)) => self.social_api("POST", "deleteMessageForSelf", json!({"convoId":chat,"messageId":key})).await?,
            (true, None) => self.social_api("POST", "leaveConvo", json!({"convoId":chat})).await?,
            (false, Some(key)) => {
                let mine = self.state().messages.get(chat).is_some_and(|list| list.iter().any(|m| m["id"] == key && m["mine"] == true));
                if !social_delete("mastodon", mine) {
                    return Ok(json!("local"));
                }
                self.social_api("DELETE", &format!("statuses/{key}"), Value::Null).await?
            }
            (false, None) => self.social_api("DELETE", &format!("conversations/{chat}"), Value::Null).await?,
        };
        let mut s = self.state();
        if let Some(key) = message {
            if let Some(rows) = s.messages.get_mut(chat) {
                rows.retain(|m| m["id"] != key);
            }
            s.snapshot(false, Some(chat));
        } else {
            s.chats.retain(|c| c["id"] != chat);
            s.messages.remove(chat);
            s.threads.remove(chat);
            s.older.remove(chat);
            s.social.recipients.remove(chat);
            s.snapshot(true, None);
        }
        Ok(Value::Null)
    }
}
