//! The direct-message clients. Sessions, requests, view updates and polling share
//! the office engine. The app supplies only settings and the device IO.
mod rows;
#[cfg(test)]
mod tests;

use super::*;

const OOB: &str = "urn:ietf:wg:oauth:2.0:oob";
const SCOPES: &str = "read write";
const PROXY: &str = "did:web:api.bsky.chat#bsky_chat";

pub(super) fn provider(id: &str) -> bool {
    matches!(id, "bluesky" | "mastodon")
}

pub(super) fn server(said: &str) -> String {
    let mut name = units::trim(said);
    if !name.starts_with("http") {
        name = name.rsplit('@').find(|s| !s.is_empty()).unwrap_or("");
    }
    let prefix = if name.starts_with("http") { "" } else { "https://" };
    format!("{prefix}{name}").trim_end_matches('/').into()
}

fn id(value: &Value) -> String {
    value.as_str().map(String::from).unwrap_or_else(|| value.to_string())
}

#[derive(Default)]
pub(super) struct Session {
    server: String,
    client: Option<String>,
    secret: Option<String>,
    refresh: Option<String>,
    recipients: HashMap<String, String>,
}

impl State {
    pub(super) fn bluesky(&self) -> bool {
        self.config("provider") == "bluesky"
    }
    pub(super) fn is_social(&self) -> bool {
        provider(self.config("provider"))
    }

    pub(super) fn social_view(&self, event: &mut Value) {
        event["identity"] = Value::Null;
        event["step"] = json!(if self.state == OUT {
            "credentials"
        } else if self.social.client.is_some() && self.access.is_none() {
            "code"
        } else {
            "none"
        });
        event["older"] = json!(self.older.iter().filter_map(|(chat, cursor)| cursor.as_ref().map(|_| chat)).collect::<Vec<_>>());
    }

    fn clear_social(&mut self) {
        self.social = Session::default();
        self.signed = auth::Session::default();
        self.access = None;
        self.state = OUT;
        self.chats.clear();
        self.messages.clear();
        self.older.clear();
        self.threads.clear();
        self.error = None;
        self.timers();
    }

    fn social_ready(&mut self) {
        self.state = READY;
        self.error = None;
        self.snapshot(false, None);
        self.timers();
        self.io(json!({"what":"wake","name":"refresh"}));
    }

    fn keep_social(&mut self) {
        let session = if self.bluesky() {
            json!({"pds":self.social.server,"did":self.signed.me,"handle":self.signed.account,"refresh":self.social.refresh})
        } else {
            json!({"server":self.social.server,"token":self.access,"me":self.signed.me,"handle":self.signed.account})
        };
        self.out.push(json!({"session":session.to_string()}));
    }

    fn take_sky(&mut self, answer: &Value) {
        self.access = answer["accessJwt"].as_str().map(Into::into);
        if let Some(refresh) = answer["refreshJwt"].as_str() {
            self.social.refresh = Some(refresh.into());
        }
        if let Some(did) = answer["did"].as_str() {
            self.signed.me = Some(did.into());
        }
        if let Some(handle) = answer["handle"].as_str() {
            self.signed.account = Some(handle.into());
        }
    }

    fn social_error(&self, fail: Fail, resume: bool) -> String {
        let sky = self.bluesky();
        let Fail::Http(code, raw, _) = fail else {
            return match fail {
                Fail::Said(s) => s,
                _ if sky => "Bluesky can't be reached just now.".into(),
                _ => "That server can't be reached just now.".into(),
            };
        };
        let body = read(raw.as_deref().unwrap_or(""));
        let error = body["error"].as_str();
        let message = body["message"].as_str();
        if !sky {
            return match code {
                401 | 403 => error.unwrap_or("Mastodon did not let Uplink in. Sign in again.").into(),
                404 => "That server doesn't look like a Mastodon server.".into(),
                429 => "Mastodon asks to slow down. Try again in a minute.".into(),
                _ => error.map(Into::into).unwrap_or_else(|| format!("Mastodon answered {code}.")),
            };
        }
        if resume {
            return format!("Bluesky {code} {} {}", error.unwrap_or(""), message.unwrap_or("")).trim().into();
        }
        if error == Some("AuthenticationRequired") || (code == 401 && message.is_some_and(|m| m.contains("password"))) {
            "That handle and app password don't match.".into()
        } else if message.is_some_and(|m| m.to_lowercase().contains("scope")) {
            "This app password can't read direct messages. Make a new one with \"Allow access to your direct messages\" ticked.".into()
        } else if error == Some("AuthFactorTokenRequired") {
            "Use an app password here, not your account's password.".into()
        } else if code == 429 {
            "Bluesky asks to slow down. Try again in a minute.".into()
        } else {
            message.or(error).map(Into::into).unwrap_or_else(|| format!("Bluesky answered {code}."))
        }
    }
}

impl Client {
    pub(super) async fn social_dispatch(&self, q: &Value) {
        let op = field(q, "op");
        let result = self.social_run(q).await;
        let mut s = self.state();
        let result = match result {
            Ok(value) => value,
            Err(e) => {
                let message = s.social_error(e, op == "start");
                if matches!(op, "start" | "begin") {
                    s.state = OUT;
                    s.social.refresh = None;
                }
                if matches!(op, "start" | "begin" | "code") {
                    s.access = None;
                }
                s.error = Some(if op == "start" { format!("Sign in to Bluesky again: {message}") } else { message });
                s.snapshot(false, if op == "send" { q["chat"].as_str() } else { None });
                Value::Null
            }
        };
        if !q["id"].is_null() {
            s.out.push(json!({"reply":q["id"],"result":result}));
        }
    }

    async fn social_run(&self, q: &Value) -> Result<Value> {
        let chat = field(q, "chat");
        match field(q, "op") {
            "start" => self.social_start(q).await?,
            "begin" => {
                {
                    let mut s = self.state();
                    s.clear_social();
                    s.state = SIGNING;
                    s.snapshot(true, None);
                }
                if self.state().bluesky() {
                    self.sky_sign_in(field(q, "handle"), field(q, "password")).await?;
                } else {
                    return self.register_mastodon(field(q, "server")).await;
                }
            }
            "code" => self.mastodon_code(field(q, "code")).await?,
            "signOut" => self.social_out().await,
            _ if !self.state().ready() => (),
            "refresh" => self.social_refresh().await?,
            "load" => self.social_load(chat, q["older"] == true).await?,
            "watching" => {
                let watching = self.state().watch.clone();
                if let Some(open) = watching {
                    self.social_load(&open, false).await?;
                }
            }
            "send" => return self.social_send(chat, units::trim(field(q, "text"))).await,
            "read" => self.social_read(chat).await,
            "delete" => return self.social_remove(chat, q["message"].as_str()).await,
            _ => (),
        }
        Ok(Value::Null)
    }

    async fn social_fetch(&self, method: &str, url: &str, token: Option<&str>, body: &Value, proxy: bool) -> Result<Value> {
        let r = self
            .ask(json!({"what":"http","method":method,"url":url,"token":token,"body":body,
            "seconds":20,"proxy":proxy.then_some(PROXY)}))
            .await?;
        let status = number(&r["status"]).ok_or(Fail::Offline)?;
        if status >= 400 {
            return Err(Fail::Http(status, Some(field(&r, "body").into()), None));
        }
        Ok(read(field(&r, "body")))
    }

    async fn social_api(&self, method: &str, path: &str, body: Value) -> Result<Value> {
        let (url, sky, token) = {
            let s = self.state();
            let prefix = if s.bluesky() { "/xrpc/chat.bsky.convo." } else { "/api/v1/" };
            (format!("{}{prefix}{path}", s.social.server), s.bluesky(), s.access.clone())
        };
        let response = self.social_fetch(method, &url, token.as_deref(), &body, sky).await;
        if sky
            && let Err(Fail::Http(status, raw, _)) = &response
            && (*status == 401 || read(raw.as_deref().unwrap_or(""))["error"] == "ExpiredToken")
        {
            self.sky_renew().await?;
            let token = self.state().access.clone();
            return self.social_fetch(method, &url, token.as_deref(), &body, true).await;
        }
        response
    }

    async fn social_start(&self, q: &Value) -> Result<()> {
        let saved = read(field(q, "session"));
        let sky = {
            let mut s = self.state();
            s.config = json!({"provider":q["provider"],"entryway":q["entryway"],"plc":q["plc"],"site":q["site"]});
            s.visible = q["visible"] != false;
            s.clear_social();
            s.snapshot(true, None);
            let sky = s.bluesky();
            let Some(server) = saved[if sky { "pds" } else { "server" }].as_str() else { return Ok(()) };
            let Some(token) = saved[if sky { "refresh" } else { "token" }].as_str() else { return Ok(()) };
            s.social.server = server.into();
            s.signed.me = saved[if sky { "did" } else { "me" }].as_str().map(Into::into);
            s.signed.account = saved["handle"].as_str().map(Into::into);
            if sky {
                s.social.refresh = Some(token.into());
            } else {
                s.access = Some(token.into());
            }
            sky
        };
        if sky {
            self.sky_renew().await?;
        }
        self.state().social_ready();
        Ok(())
    }

    async fn sky_renew(&self) -> Result<()> {
        let (url, token) = {
            let s = self.state();
            (format!("{}/xrpc/com.atproto.server.refreshSession", s.social.server), s.social.refresh.clone())
        };
        let answer = self.social_fetch("POST", &url, token.as_deref(), &Value::Null, false).await?;
        let mut s = self.state();
        s.take_sky(&answer);
        // A sign-in probe may need a retry. Persist only after the probe has succeeded.
        if s.state != SIGNING {
            s.keep_social();
        }
        Ok(())
    }

    async fn sky_sign_in(&self, handle: &str, password: &str) -> Result<()> {
        let handle = units::trim(handle);
        let handle = handle.strip_prefix('@').unwrap_or(handle);
        let handle = if handle.contains('.') { handle.into() } else { format!("{handle}.bsky.social") };
        let url = format!("{}/xrpc/com.atproto.identity.resolveHandle?{}", self.config("entryway"), form(&[("handle", &handle)]));
        let resolved = self.social_fetch("GET", &url, None, &Value::Null, false).await?;
        let did = resolved["did"].as_str().ok_or_else(|| Fail::Said("That handle was not found on Bluesky.".into()))?;
        let url = if did.starts_with("did:plc:") {
            format!("{}/{did}", self.config("plc"))
        } else if let Some(host) = did.strip_prefix("did:web:") {
            format!("https://{host}/.well-known/did.json")
        } else {
            return Err(Fail::Said(format!("Accounts named by {did} are not understood here yet.")));
        };
        let doc = self.social_fetch("GET", &url, None, &Value::Null, false).await?;
        let server = items(&doc, "service")
            .iter()
            .filter(|s| s["id"] == "#atproto_pds")
            .find_map(|s| s["serviceEndpoint"].as_str())
            .ok_or_else(|| Fail::Said("That account names no server to sign in to.".into()))?
            .trim_end_matches('/');
        let body = json!({"identifier":handle,"password":units::trim(password)});
        let answer = self.social_fetch("POST", &format!("{server}/xrpc/com.atproto.server.createSession"), None, &body, false).await?;
        {
            let mut s = self.state();
            s.social.server = server.into();
            s.take_sky(&answer);
        }
        self.social_api("GET", "listConvos?limit=1", Value::Null).await?;
        let mut s = self.state();
        s.keep_social();
        s.social_ready();
        Ok(())
    }

    async fn register_mastodon(&self, said: &str) -> Result<Value> {
        let server = server(said);
        let body = json!({"client_name":"Uplink","redirect_uris":OOB,"scopes":SCOPES,"website":self.config("site")});
        let app = self.social_fetch("POST", &format!("{server}/api/v1/apps"), None, &body, false).await?;
        let client = app["client_id"].as_str().ok_or_else(|| Fail::Said("That server did not let Uplink sign in.".into()))?;
        let params = form(&[("client_id", client), ("redirect_uri", OOB), ("response_type", "code"), ("scope", SCOPES)]);
        let mut s = self.state();
        s.social.server = server.clone();
        s.social.client = Some(client.into());
        s.social.secret = app["client_secret"].as_str().map(Into::into);
        s.snapshot(false, None);
        Ok(json!(format!("{server}/oauth/authorize?{params}")))
    }

    async fn mastodon_code(&self, code: &str) -> Result<()> {
        let (server, body) = {
            let s = self.state();
            let (Some(client), Some(secret)) = (&s.social.client, &s.social.secret) else { return Ok(()) };
            (
                s.social.server.clone(),
                json!({"grant_type":"authorization_code","code":units::trim(code),
                "client_id":client,"client_secret":secret,"redirect_uri":OOB,"scope":SCOPES}),
            )
        };
        let reply = self.social_fetch("POST", &format!("{server}/oauth/token"), None, &body, false).await?;
        let token = reply["access_token"].as_str().ok_or_else(|| Fail::Said("That code was not taken. Copy it again from the page.".into()))?;
        let me = self.social_fetch("GET", &format!("{server}/api/v1/accounts/verify_credentials"), Some(token), &Value::Null, false).await?;
        let host = crate::relays::address::bare_host(&server).replace(['[', ']'], "");
        let mut s = self.state();
        s.access = Some(token.into());
        s.signed.me = Some(id(&me["id"]));
        s.signed.account = Some(format!("@{}@{host}", id(&me["acct"])));
        s.keep_social();
        s.social_ready();
        Ok(())
    }

    async fn social_out(&self) {
        let (session, token) = {
            let mut s = self.state();
            let old = std::mem::take(&mut s.social);
            let token = s.access.take();
            s.clear_social();
            s.out.push(json!({"session":""}));
            s.snapshot(true, None);
            (old, token)
        };
        let server = session.server;
        if let Some(refresh) = session.refresh {
            let _ = self.social_fetch("POST", &format!("{server}/xrpc/com.atproto.server.deleteSession"), Some(&refresh), &Value::Null, false).await;
        } else if let (Some(client), Some(secret), Some(token)) = (session.client, session.secret, token) {
            let body = json!({"client_id":client,"client_secret":secret,"token":token});
            let _ = self.social_fetch("POST", &format!("{server}/oauth/revoke"), None, &body, false).await;
        }
    }
}
