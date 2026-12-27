//! Directory permission, contacts and the chat list. The wire representation is OfficeWire v1.
use super::*;
use crate::linked::lists::{linked_accepts_lookup, linked_matches};

fn contact(id: &str, name: &str, email: Option<&str>) -> Value {
    json!({"id":id,"name":name,"handle":email,"avatar":null,"lookup":false})
}
fn chat(id: &str, title: &str, date: i64, group: bool) -> Value {
    json!({"id":id,"title":title,"date":date,"group":group,"unread":0,"snippet":"","mine":false,"avatar":null,
        "muted":false,"service":false,"stranger":false,"cold":false,"pinned":false,"flag":null})
}
fn direct(kind: &str) -> bool {
    matches!(kind, "DIRECT_MESSAGE" | "DM")
}
impl State {
    pub(super) fn find(&self, query: &str) -> Value {
        let mut people = vec![];
        if self.ready() && !self.google {
            for person in &self.colleagues {
                let id = field(person, "id");
                if !self.direct.contains_key(id)
                    && !self.hidden.contains(id)
                    && linked_matches(field(person, "name"), person["handle"].as_str(), None, query)
                {
                    people.push(person);
                }
            }
        }
        json!(people)
    }
    fn hidden(&self, id: &str) -> bool {
        self.hidden.contains(id) || self.direct.get(id).is_some_and(|cid| self.hidden.contains(cid))
    }
    pub(super) fn team(&mut self, row: &Value, direct: &mut HashMap<String, String>, colleagues: &mut Vec<Value>) -> Option<Value> {
        let id = row["id"].as_str()?;
        let group = row["chatType"] != "oneOnOne";
        let me = self.signed.me.as_deref()?;
        let mut names = vec![];
        for m in items(row, "members") {
            let who = field(m, "userId");
            if who == me {
                if self.signed.tenant.is_none() {
                    self.signed.tenant = m["tenantId"].as_str().map(String::from);
                }
                continue;
            }
            let display = units::trim(field(m, "displayName"));
            names.push(if display.is_empty() { "Someone" } else { display });
            if who.is_empty() {
                continue;
            }
            let user = format!("users/{who}");
            if !group {
                direct.insert(user, id.into());
            } else if m["displayName"].is_string() && !self.hidden.contains(id) {
                let person = contact(&user, field(m, "displayName"), m["email"].as_str());
                if let Some(old) = colleagues.iter_mut().find(|p| p["id"] == user) {
                    *old = person;
                } else {
                    colleagues.push(person);
                }
            }
        }
        let mut title = units::trim(field(row, "topic")).to_owned();
        if title.is_empty() {
            title = if names.is_empty() { "Just you".into() } else { names.join(", ") };
        }
        let last = &row["lastMessagePreview"];
        let date =
            stamp(&last["createdDateTime"]).or_else(|| stamp(&row["lastUpdatedDateTime"])).or_else(|| stamp(&row["createdDateTime"])).unwrap_or(0);
        let from = &last["from"]["user"];
        let mine = from["id"] == me;
        let unread = !last.is_null() && !mine && stamp(&row["viewpoint"]["lastMessageReadDateTime"]).is_none_or(|read| read < date);
        let mut words = if last["isDeleted"] == true { "Message deleted".into() } else { messages::body(&last["body"]) };
        let sender = field(from, "displayName");
        if group && !mine && !words.is_empty() && !sender.is_empty() {
            words = format!("{}: {words}", sender.split(' ').next().unwrap_or(""));
        }
        let mut line = chat(id, &title, date, group);
        line["mine"] = json!(mine);
        line["unread"] = json!(u8::from(unread));
        line["snippet"] = json!(words);
        Some(line)
    }

    fn room(&self, id: &str, kind: &str, active: &str) -> Value {
        let last = self.last.get(id).unwrap_or(&Value::Null);
        let date = stamp(&json!(active)).or_else(|| number(&last["date"])).unwrap_or(0);
        let unread = if let Some(read) = self.read.get(id).filter(|read| **read < date) {
            self.messages.get(id).into_iter().flatten().filter(|m| m["mine"] != true && number(&m["date"]).is_some_and(|d| d > *read)).count().max(1)
        } else {
            0
        };
        let title = self.titles.get(id).map(String::as_str).unwrap_or("Google Chat");
        let mut line = chat(id, title, date, !direct(kind));
        let (sender, words) = (field(last, "sender"), field(last, "text"));
        let snippet = if last["mine"] == true || kind == "DIRECT_MESSAGE" || sender.is_empty() { words.into() } else { format!("{sender}: {words}") };
        line["snippet"] = json!(snippet);
        line["unread"] = json!(unread);
        line["avatar"] = json!(self.avatars.get(id));
        line["mine"] = json!(last["mine"] == true);
        line
    }
}

impl Client {
    pub(super) async fn refresh(&self) -> Result<()> {
        if self.state().asleep() {
            return Ok(());
        }
        let mut chats = if self.google() { self.rooms().await? } else { self.groups().await? };
        chats.sort_by_key(|c| std::cmp::Reverse(c["date"].as_i64().unwrap_or(0)));
        let mut s = self.state();
        let changed = s.error.is_some() || s.chats != chats;
        s.chats = chats;
        s.error = None;
        if s.google {
            s.wait = 0;
            s.paused = None;
        }
        if changed {
            s.snapshot(true, None);
        }
        Ok(())
    }
    async fn groups(&self) -> Result<Vec<Value>> {
        let mut next =
            format!("{}/me/chats?$expand=members,lastMessagePreview&$orderby=lastMessagePreview/createdDateTime%20desc&$top=50", self.site());
        let (mut chats, mut direct, mut colleagues) = (vec![], HashMap::new(), vec![]);
        for _ in 0..4 {
            let page = self.get(&next).await?;
            for row in items(&page, "value") {
                if let Some(chat) = self.state().team(row, &mut direct, &mut colleagues) {
                    chats.push(chat);
                }
            }
            let Some(link) = page["@odata.nextLink"].as_str() else {
                break;
            };
            next = link.into();
        }
        let mut s = self.state();
        s.colleagues = colleagues;
        s.direct = direct;
        Ok(chats)
    }
    async fn rooms(&self) -> Result<Vec<Value>> {
        let site = self.site();
        let mut spaces = vec![];
        let mut next = String::new();
        for _ in 0..3 {
            let page = self.get(&format!("{site}/spaces?pageSize=100{next}")).await?;
            spaces.extend_from_slice(items(&page, "spaces"));
            let token = field(&page, "nextPageToken");
            if token.is_empty() {
                break;
            }
            next = format!("&{}", form(&[("pageToken", token)]));
        }
        let mut rows = vec![];
        for room in spaces {
            let kind = room["spaceType"].as_str().unwrap_or_else(|| field(&room, "type"));
            let id = field(&room, "name");
            if !matches!(kind, "DIRECT_MESSAGE" | "GROUP_CHAT" | "SPACE" | "ROOM" | "DM") || id.is_empty() {
                continue;
            }
            let active = room["lastActiveTime"].as_str().unwrap_or_else(|| field(&room, "createTime"));
            if self.state().active.get(id).is_none_or(|a| a != active) {
                self.fresh(id, kind, units::trim(field(&room, "displayName"))).await?;
                self.state().active.insert(id.into(), active.into());
            }
            rows.push(self.state().room(id, kind, active));
        }
        Ok(rows)
    }
    async fn fresh(&self, id: &str, kind: &str, title: &str) -> Result<()> {
        let site = self.site();
        if !title.is_empty() {
            self.state().titles.insert(id.into(), title.into());
        } else if !self.state().titles.contains_key(id) {
            let title = match self.members(id, kind).await {
                Err(e @ Fail::Http(429, ..)) => return Err(e),
                Err(Fail::Http(..)) => {
                    if kind == "DIRECT_MESSAGE" {
                        "Direct message".into()
                    } else {
                        "Group chat".into()
                    }
                }
                answer => answer?,
            };
            self.state().titles.insert(id.into(), title);
        }
        let read = {
            let s = self.state();
            s.signed.scopes.is_empty() || s.signed.has(auth::READ)
        };
        if read {
            match self.get(&format!("{site}/users/me/{id}/spaceReadState")).await {
                Ok(answer) => {
                    if let Some(date) = stamp(&answer["lastReadTime"]) {
                        self.state().read.insert(id.into(), date);
                    }
                }
                Err(Fail::Http(status, ..)) if status != 429 => {}
                Err(e) => return Err(e),
            }
        }
        match self.get(&format!("{site}/{id}/messages?pageSize=1&orderBy=createTime+desc")).await {
            Ok(answer) => {
                let list = items(&answer, "messages");
                if let Some(raw) = list.first() {
                    self.learn(list).await?;
                    let mut s = self.state();
                    if let Some(m) = s.message(raw) {
                        s.last.insert(id.into(), m);
                    }
                }
            }
            Err(Fail::Http(status, ..)) if status != 429 && status != 401 => {}
            Err(e) => return Err(e),
        }
        Ok(())
    }
    async fn members(&self, id: &str, kind: &str) -> Result<String> {
        let page = self.get(&format!("{}/{id}/members?pageSize=20", self.site())).await?;
        let mut users = vec![];
        {
            let mut s = self.state();
            for m in items(&page, "memberships") {
                let who = &m["member"];
                let user = field(who, "name");
                if user.is_empty() || user == s.mine() || who["type"] == "BOT" {
                    continue;
                }
                let name = units::trim(field(who, "displayName"));
                if !name.is_empty() {
                    s.names.insert(user.into(), name.into());
                }
                users.push(user.to_owned());
            }
            if direct(kind) && users.len() == 1 {
                s.direct.insert(users[0].clone(), id.into());
            }
        }
        self.people(&users).await?;
        let mut s = self.state();
        if kind == "DIRECT_MESSAGE"
            && users.len() == 1
            && let Some(url) = s.photos.get(&users[0]).cloned()
        {
            s.avatars.insert(id.into(), url);
        }
        let names = users.iter().map(|id| s.names.get(id).map(String::as_str).unwrap_or("Someone")).collect::<Vec<_>>();
        Ok(match names.len() {
            0 => "Just you".into(),
            1..=4 => names.join(", "),
            n => format!("{} and {} more", names[..3].join(", "), n - 3),
        })
    }
    pub(super) async fn learn(&self, list: &[Value]) -> Result<()> {
        let mut users = vec![];
        {
            let mut s = self.state();
            for m in list {
                let who = &m["sender"];
                let user = field(who, "name");
                if user.is_empty() || user == s.mine() {
                    continue;
                }
                let name = units::trim(field(who, "displayName"));
                if !name.is_empty() {
                    s.names.insert(user.into(), name.into());
                } else if !s.names.contains_key(user) && !users.iter().any(|u| u == user) {
                    users.push(user.to_owned());
                }
            }
        }
        self.people(&users).await
    }
    async fn people(&self, users: &[String]) -> Result<()> {
        let names = {
            let s = self.state();
            if !s.signed.scopes.is_empty() && !s.signed.has(auth::DIRECTORY) {
                return Ok(());
            }
            users
                .iter()
                .filter(|u| !s.names.contains_key(*u))
                .filter_map(|u| u.strip_prefix("users/"))
                .map(|id| form(&[("resourceNames", &format!("people/{id}"))]))
                .collect::<Vec<_>>()
        };
        if names.is_empty() {
            return Ok(());
        }
        let response = match self.get(&format!("{}/people:batchGet?{}&personFields=names,photos", self.config("peopleBase"), names.join("&"))).await {
            Ok(v) => v,
            Err(e @ Fail::Http(429, ..)) => return Err(e),
            Err(_) => return Ok(()),
        };
        let mut s = self.state();
        for r in items(&response, "responses") {
            let Some(id) = field(r, "requestedResourceName").strip_prefix("people/") else {
                continue;
            };
            let u = format!("users/{id}");
            let who = &r["person"];
            let name = units::trim(field(&who["names"][0], "displayName"));
            if !name.is_empty() {
                s.names.insert(u.clone(), name.into());
            }
            if let Some(url) = who["photos"][0]["url"].as_str() {
                s.photos.insert(u, url.into());
            }
        }
        Ok(())
    }
    pub(super) async fn lookup(&self, q: &str) -> Result<Value> {
        let google = self.google();
        let me = {
            let s = self.state();
            if !s.ready() || s.signed.me.is_none() || !linked_accepts_lookup(q) {
                return Ok(json!([]));
            }
            if google && (!s.signed.has(auth::DIRECTORY) || !s.signed.has(auth::CREATE)) {
                return Err(Fail::Permission("Reconnect Google Chat to allow directory search and starting chats."));
            }
            if !google && !s.signed.directory {
                return Err(Fail::Permission("Reconnect Teams to allow organization directory search."));
            }
            s.mine()
        };
        let q = units::trim(q);
        let url = if google {
            let query =
                form(&[("query", q), ("readMask", "names,emailAddresses"), ("pageSize", "30"), ("sources", "DIRECTORY_SOURCE_TYPE_DOMAIN_PROFILE")]);
            format!("{}/people:searchDirectoryPeople?{query}", self.config("peopleBase"))
        } else {
            let q = q.replace('\'', "''");
            let filter = ["displayName", "mail", "userPrincipalName"].map(|key| format!("startsWith({key},'{q}')")).join(" or ");
            let query = form(&[("$select", "id,displayName,userPrincipalName,mail"), ("$filter", &filter), ("$top", "30")]);
            format!("{}/users?{query}", self.site())
        };
        let response = self.get(&url).await?;
        let s = self.state();
        let mut contacts = vec![];
        for user in items(&response, if google { "people" } else { "value" }) {
            let (uid, name, email) = if google {
                let Some(id) = field(user, "resourceName").strip_prefix("people/") else {
                    continue;
                };
                (id, user["names"][0]["displayName"].as_str(), user["emailAddresses"][0]["value"].as_str())
            } else {
                (field(user, "id"), user["displayName"].as_str(), user["mail"].as_str().or_else(|| user["userPrincipalName"].as_str()))
            };
            let key = format!("users/{uid}");
            if uid.is_empty() || key == me || s.hidden(&key) {
                continue;
            }
            let id = s.direct.get(&key).unwrap_or(&key);
            contacts.push(contact(id, name.or(email).unwrap_or(if google { &key } else { uid }), email));
        }
        Ok(json!(contacts))
    }
    pub(super) async fn open(&self, person: &Value) -> Result<Value> {
        let id = field(person, "id");
        let Some(who) = id.strip_prefix("users/") else {
            return Ok(Value::Null);
        };
        let google = self.google();
        let me = {
            let s = self.state();
            if !s.ready() || s.signed.me.is_none() || id == s.mine() || s.hidden(id) || who.is_empty() {
                return Ok(Value::Null);
            }
            if !google && !who.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
                return Ok(Value::Null);
            }
            if let Some(chat) = s.direct.get(id) {
                return Ok(json!(chat));
            }
            s.signed.me.clone().unwrap()
        };
        let site = self.site();
        let (url, body) = if google {
            (format!("{site}/spaces:setup"), json!({"space":{"spaceType":"DIRECT_MESSAGE"},"memberships":[{"member":{"name":id,"type":"HUMAN"}}]}))
        } else {
            let members=[me.as_str(),who].map(|user|json!({"@odata.type":"#microsoft.graph.aadUserConversationMember","roles":["owner"],"user@odata.bind":format!("{site}/users('{user}')")}));
            (format!("{site}/chats"), json!({"chatType":"oneOnOne","members":members}))
        };
        let response = self.call("POST", &url, body).await?;
        let chat = field(&response, if google { "name" } else { "id" });
        let mut s = self.state();
        if chat.is_empty() || s.hidden.contains(chat) || google && !chat.starts_with("spaces/") {
            return Ok(Value::Null);
        }
        s.direct.insert(id.into(), chat.into());
        if google {
            s.titles.insert(chat.into(), field(person, "name").into());
        }
        Ok(json!(chat))
    }
}
