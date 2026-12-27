//! Microsoft device codes and Google's loopback sign-in. The saved record never contains a bearer.
use super::*;
use crate::crypto::{random, sha256};
use crate::time::{MINUTE, SECOND};

const MS_SCOPES: &str = "offline_access User.Read Chat.ReadWrite ChatMessage.Send";
const MS_DIR: &str = "User.ReadBasic.All";
const WORK: &str = "Microsoft Teams works with work and school accounts only. Personal Microsoft accounts (Teams free) can't be read by other apps.";
const ADMIN: &str =
    "Your organisation needs its IT admin to approve Uplink before you can sign in. Ask them to allow it in Microsoft Entra, then try again.";
const NEEDED: [&str; 2] = ["https://www.googleapis.com/auth/chat.spaces.readonly", "https://www.googleapis.com/auth/chat.messages"];
pub(super) const DIRECTORY: &str = "https://www.googleapis.com/auth/directory.readonly";
pub(super) const CREATE: &str = "https://www.googleapis.com/auth/chat.spaces.create";
pub(super) const READ: &str = "https://www.googleapis.com/auth/chat.users.readstate";
pub(super) fn scopes(google: bool) -> Vec<String> {
    if !google {
        return format!("{MS_SCOPES} {MS_DIR}").split_whitespace().map(Into::into).collect();
    }
    [
        "openid",
        "email",
        NEEDED[0],
        NEEDED[1],
        CREATE,
        "https://www.googleapis.com/auth/chat.messages.reactions",
        "https://www.googleapis.com/auth/chat.memberships.readonly",
        READ,
        DIRECTORY,
    ]
    .into_iter()
    .map(Into::into)
    .collect()
}
pub(super) fn challenge(verifier: &str) -> String {
    base64::for_link(&sha256(verifier.as_bytes()))
}
fn claims(token: &str) -> Value {
    token.split('.').nth(1).and_then(base64::from_link).and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

#[derive(Default)]
pub(super) struct Session {
    pub me: Option<String>,
    pub tenant: Option<String>,
    pub account: Option<String>,
    refresh: Option<String>,
    pub directory: bool,
    pub scopes: Vec<String>,
}
impl Session {
    pub fn has(&self, scope: &str) -> bool {
        self.scopes.iter().any(|s| s == scope)
    }
    fn restore(raw: &str, google: bool) -> Option<Self> {
        let saved = read(raw);
        for key in if google { ["refresh", "me", "email", "email"] } else { ["refresh", "me", "account", "tenant"] } {
            if !saved[key].is_null() && !saved[key].is_string() {
                return None;
            }
        }
        if !google && !saved["me"].is_string() {
            return None;
        }
        if google && !saved["scopes"].is_null() && !saved["scopes"].is_array() {
            return None;
        }
        Some(Self {
            refresh: Some(saved["refresh"].as_str()?.into()),
            me: saved["me"].as_str().map(String::from),
            tenant: saved["tenant"].as_str().map(String::from),
            account: saved[if google { "email" } else { "account" }].as_str().map(String::from),
            directory: saved["directory"] == true,
            scopes: items(&saved, "scopes").iter().map(|v| v.as_str().map(String::from)).collect::<Option<Vec<_>>>()?,
        })
    }
}

impl State {
    fn save(&mut self) {
        let a = &self.signed;
        let record = if self.google {
            json!({"refresh":a.refresh,"me":a.me,"email":a.account,"scopes":a.scopes})
        } else {
            json!({"refresh":a.refresh,"me":a.me,"tenant":a.tenant,"account":a.account,"directory":a.directory})
        };
        self.out.push(json!({"session":record.to_string()}));
    }
    fn take_token(&mut self, answer: &Value) {
        self.access = answer["access_token"].as_str().map(Into::into);
        let life = number(&answer["expires_in"]).unwrap_or(3600);
        self.until = self.now.saturating_add(life.saturating_sub(60).saturating_mul(SECOND));
        if !self.google
            && let Some(t) = answer["refresh_token"].as_str()
        {
            self.signed.refresh = Some(t.into());
        }
    }
    fn tenant(&mut self) {
        if self.signed.tenant.is_none()
            && let Some(a) = &self.access
            && a.split('.').count() == 3
        {
            self.signed.tenant = claims(a)["tid"].as_str().map(String::from);
        }
    }
    fn stop_login(&mut self) {
        self.timer(if self.google { "expire" } else { "poll" }, None, false);
        if self.google {
            self.io(json!({"what":"close"}));
        }
        self.login = Value::Null;
        self.code = Value::Null;
    }
    pub(super) fn cancel(&mut self) {
        self.stop_login();
        if self.state == SIGNING {
            self.state = OUT;
        }
        self.snapshot(false, None);
    }
    fn online(&mut self) {
        self.stop_login();
        self.state = READY;
        self.error = None;
        self.snapshot(true, None);
        self.timers();
        self.io(json!({"what":"wake","name":"refresh"}));
    }
    fn forget(&mut self) {
        let mut replacement = State {
            config: std::mem::take(&mut self.config),
            google: self.google,
            visible: self.visible,
            next: self.next,
            now: self.now,
            state: OUT,
            watch: self.watch.take(),
            out: std::mem::take(&mut self.out),
            ..State::default()
        };
        replacement.stop_login();
        replacement.timers();
        replacement.out.push(json!({"session":""}));
        *self = replacement;
    }
    pub(super) fn failed(&mut self, error: &Fail, op: &str) {
        if matches!(error, Fail::Refused) {
            return;
        }
        if matches!(op, "poll" | "begin" | "redirect" | "expire") {
            self.stop_login();
            self.state = OUT;
            self.access = None;
            self.signed = Session::default();
        }
        if self.google && matches!(op, "refresh" | "load" | "watching") {
            if let Fail::Http(429, _, after) = error {
                self.wait = after.unwrap_or_else(|| if self.wait == 0 { 30000 } else { self.wait.saturating_mul(2).min(600_000) });
                self.paused = Some(self.now.saturating_add(self.wait));
            }
            if matches!(error, Fail::Revoked) {
                self.forget();
            }
        }
        self.error = Some(match error {
            Fail::Said(m) => m.clone(),
            Fail::Permission(m) => (*m).into(),
            Fail::Offline => if self.google { "Google can't be reached just now." } else { "Microsoft can't be reached just now." }.into(),
            Fail::Revoked => "Google no longer lets Uplink into your Google Chat (the access was removed or ran out). Sign in again.".into(),
            Fail::Http(status, msg, _) => match (self.google, status) {
                (true, 401) => "Google did not let Uplink in. Sign in again.".into(),
                (true, 403) => msg.clone().unwrap_or_else(|| {
                    "Google Chat refused. Your organisation may not allow Uplink, or this isn't a Google Workspace account.".into()
                }),
                (true, 429) => "Google Chat asks to slow down. Uplink will try again shortly.".into(),
                (true, _) => msg.clone().unwrap_or_else(|| format!("Google answered {status}.")),
                (_, 401) => "Microsoft did not let Uplink in. Sign in to Teams again.".into(),
                (_, 403) if msg.as_ref().is_some_and(|m| m.contains("MSA") || m.to_lowercase().contains("personal")) => WORK.into(),
                (_, 403) => msg.clone().unwrap_or_else(|| "Microsoft says this account may not do that.".into()),
                (_, 404) => "Teams can't find that chat or message any more.".into(),
                (_, 429) => "Microsoft asks Uplink to slow down. It will try again shortly.".into(),
                _ => msg.clone().unwrap_or_else(|| format!("Microsoft Graph answered {status}.")),
            },
            Fail::Refused => return,
        });
        self.snapshot(!self.ready(), None);
    }
}

fn token_error(r: &Value) -> Fail {
    let desc = field(r, "error_description");
    let has = |n: &str| {
        let code = n.parse::<i64>().ok();
        items(r, "error_codes").iter().any(|v| v.as_str() == Some(n) || code.is_some_and(|n| v.as_i64() == Some(n)))
            || desc.contains(&format!("AADSTS{n}"))
    };
    let error = field(r, "error");
    let words = if has("65001") || has("90094") || has("90095") || desc.contains("admin approval") || desc.contains("needs permission") {
        ADMIN
    } else if error == "expired_token" || has("70020") {
        "The code ran out before it was used. Ask for a new one."
    } else if error == "authorization_declined" || has("70019") || has("65004") {
        "Sign-in was declined on Microsoft's page."
    } else if has("50020") || has("9002331") || desc.contains("Microsoft Account") || desc.contains("personal") {
        WORK
    } else if has("700016") {
        "Microsoft doesn't know this build's app id. It needs to be registered in Microsoft Entra."
    } else if error == "invalid_grant" {
        "Microsoft wants you to sign in again."
    } else if !desc.is_empty() {
        desc.split("\r\n").next().unwrap_or(desc)
    } else {
        return Fail::Said(format!("Microsoft refused the sign-in ({error})."));
    };
    Fail::Said(words.into())
}

impl Client {
    pub(super) async fn start(&self, q: &Value) -> Result<Value> {
        let provider = field(q, "provider");
        if !(matches!(provider, "teams" | "googlechat") && q["version"] == VERSION) {
            return Err(Fail::Refused);
        }
        {
            let mut s = self.state();
            s.google = provider == "googlechat";
            s.config = q.clone();
            s.config.as_object_mut().unwrap().remove("session");
            for (key, url) in [
                ("login", "https://login.microsoftonline.com/organizations"),
                ("graph", "https://graph.microsoft.com/v1.0"),
                ("authUrl", "https://accounts.google.com/o/oauth2/v2/auth"),
                ("tokenUrl", "https://oauth2.googleapis.com/token"),
                ("revokeUrl", "https://oauth2.googleapis.com/revoke"),
                ("chatBase", "https://chat.googleapis.com/v1"),
                ("peopleBase", "https://people.googleapis.com/v1"),
            ] {
                if s.config[key].is_null() {
                    s.config[key] = json!(url);
                }
            }
            s.visible = q["visible"] != false;
            s.state = OUT;
            if s.config("clientId").is_empty() {
                s.state = "unavailable";
                s.error = Some(
                    if s.google {
                        "This build has no Google app id yet, so Google Chat can't sign in here."
                    } else {
                        "This build has no Microsoft app id yet, so Teams can't sign in here."
                    }
                    .into(),
                );
            } else if let Some(account) = Session::restore(field(q, "session"), s.google) {
                s.signed = account;
                s.online();
                return Ok(json!(VERSION));
            }
            s.snapshot(true, None);
        }
        if !self.google() && field(q, "session").is_empty() && q["clean"] != false {
            self.erase().await;
        }
        Ok(json!(VERSION))
    }

    pub(super) async fn begin(&self) -> Result<Value> {
        let client = self.config("clientId");
        if client.is_empty() {
            return Ok(Value::Null);
        }
        {
            let mut s = self.state();
            s.stop_login();
            s.error = None;
            s.state = SIGNING;
            s.snapshot(false, None);
        }
        let google = self.google();
        let scopes = scopes(google).join(" ");
        if google {
            let port = self
                .ask(json!({"what":"listen"}))
                .await
                .map_err(|_| Fail::Said("Uplink could not listen for Google's answer on this device.".into()))?;
            let redirect = format!("http://127.0.0.1:{}", port["port"]);
            let verifier = base64::for_link(&random::<48>());
            let state = base64::for_link(&random::<18>());
            let page = form(&[
                ("client_id", &client),
                ("redirect_uri", &redirect),
                ("response_type", "code"),
                ("scope", &scopes),
                ("code_challenge", &challenge(&verifier)),
                ("code_challenge_method", "S256"),
                ("state", &state),
                ("access_type", "offline"),
                ("prompt", "consent"),
                ("include_granted_scopes", "true"),
            ]);
            let mut s = self.state();
            s.login = json!({"state":state,"redirect":redirect,"verifier":verifier});
            s.timer("expire", Some(10 * MINUTE), false);
            return Ok(json!(format!("{}?{page}", s.config("authUrl"))));
        }
        let url = format!("{}/oauth2/v2.0/devicecode", self.config("login"));
        let answer = self.form(&url, &[("client_id", &client), ("scope", &scopes)]).await?;
        if !answer["user_code"].is_string() || !answer["device_code"].is_string() {
            return Err(Fail::Said("Microsoft did not give a sign-in code. Try again.".into()));
        }
        let mut s = self.state();
        let interval = number(&answer["interval"]).unwrap_or(5).saturating_mul(SECOND);
        let until = s.now.saturating_add(number(&answer["expires_in"]).unwrap_or(900).saturating_mul(SECOND));
        s.login = json!({"device":answer["device_code"],"interval":interval});
        s.code = json!({"user":answer["user_code"],"page":answer["verification_uri"].as_str().unwrap_or("https://microsoft.com/devicelogin"),"until":until});
        s.snapshot(false, None);
        s.timer("poll", Some(interval), false);
        Ok(Value::Null)
    }

    pub(super) async fn redirect(&self, q: &Value) -> Result<()> {
        let login = self.state().login.clone();
        if login.is_null() {
            return Ok(());
        }
        let query = &q["query"];
        let (status, words) = if query["error"].is_null() && query["code"].is_null() {
            (404, "")
        } else if query["state"] != login["state"] {
            (400, "This answer was not for Uplink's sign-in. Go back to Uplink and try again.")
        } else if !query["error"].is_null() {
            (200, "Uplink was not signed in. You can close this tab.")
        } else {
            (200, "Signed in. You can close this tab and go back to Uplink.")
        };
        if status == 200 {
            self.state().login = Value::Null;
        }
        self.ask(json!({"what":"page","socket":q["socket"],"status":status,"words":words})).await?;
        if status != 200 {
            return Ok(());
        }
        self.state().io(json!({"what":"close"}));
        if let Some(error) = query["error"].as_str() {
            return Err(Fail::Said(match error {
                "access_denied" => "Google Chat was not allowed. Sign in again when you're ready, and allow what Uplink asks for.".into(),
                "admin_policy_enforced" | "org_internal" => {
                    "Your organisation's admin hasn't allowed Uplink. Ask them to allow it in the Google Admin console.".into()
                }
                _ => format!("Google said: {error}"),
            }));
        }
        let token = self
            .form(
                &self.config("tokenUrl"),
                &[
                    ("grant_type", "authorization_code"),
                    ("code", field(query, "code")),
                    ("client_id", &self.config("clientId")),
                    ("client_secret", &self.config("clientSecret")),
                    ("redirect_uri", field(&login, "redirect")),
                    ("code_verifier", field(&login, "verifier")),
                ],
            )
            .await?;
        let refresh = token["refresh_token"].as_str().ok_or_else(|| Fail::Said("Google gave no lasting sign-in. Try again.".into()))?;
        let mut granted = vec![];
        for scope in field(&token, "scope").split_whitespace() {
            if !granted.iter().any(|it| it == scope) {
                granted.push(scope.to_owned());
            }
        }
        let mut s = self.state();
        if !granted.is_empty() && NEEDED.iter().any(|want| !granted.iter().any(|it| it == want)) {
            s.revoke(refresh);
            return Err(Fail::Said("Uplink needs to read your spaces and your messages. Sign in again and leave those ticked.".into()));
        }
        let identity = claims(field(&token, "id_token"));
        s.signed = Session {
            refresh: Some(refresh.into()),
            me: identity["sub"].as_str().map(Into::into),
            account: identity["email"].as_str().map(Into::into),
            scopes: granted,
            ..Session::default()
        };
        s.take_token(&token);
        s.save();
        s.online();
        Ok(())
    }

    pub(super) async fn poll(&self) -> Result<()> {
        let login = self.state().login.clone();
        if login["device"].is_null() {
            return Ok(());
        }
        let res = self
            .ms_token(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("client_id", &self.config("clientId")),
                ("device_code", field(&login, "device")),
            ])
            .await;
        let mut delay = number(&login["interval"]).unwrap_or(5000);
        let response = match res {
            Ok(v) => v,
            Err(Fail::Offline) => {
                let mut s = self.state();
                if s.now < number(&s.code["until"]).unwrap_or(0) {
                    s.timer("poll", Some(delay), false);
                    return Ok(());
                }
                return Err(token_error(&json!({"error":"expired_token"})));
            }
            Err(e) => return Err(e),
        };
        match field(&response, "error") {
            "authorization_pending" | "slow_down" => {
                let mut s = self.state();
                if response["error"] == "slow_down" {
                    delay = delay.saturating_add(number(&s.config["slowDown"]).unwrap_or(5000));
                }
                s.login["interval"] = json!(delay);
                s.timer("poll", Some(delay), false);
                return Ok(());
            }
            "" if response["access_token"].is_string() => {}
            _ => return Err(token_error(&response)),
        }
        {
            let mut s = self.state();
            s.signed.directory = response["scope"].is_null() || field(&response, "scope").split_whitespace().any(|it| it == MS_DIR);
            s.take_token(&response);
        }
        let me = self.get(&format!("{}/me?$select=id,displayName,userPrincipalName,mail", self.site())).await?;
        let mut s = self.state();
        s.signed.me = me["id"].as_str().map(String::from);
        if s.signed.me.is_none() {
            return Err(Fail::Said("Microsoft did not say who signed in. Try again.".into()));
        }
        s.signed.account = ["userPrincipalName", "mail", "displayName"].into_iter().find_map(|key| me[key].as_str().map(String::from));
        s.tenant();
        s.save();
        s.online();
        Ok(())
    }

    pub(super) async fn sign_out(&self) {
        {
            let mut s = self.state();
            if s.google
                && let Some(token) = s.signed.refresh.take()
            {
                s.revoke(&token);
            }
            s.forget();
            s.snapshot(true, None);
        }
        if !self.google() {
            self.erase().await;
        }
    }

    async fn form(&self, url: &str, fields: &[(&str, &str)]) -> Result<Value> {
        let response = self.ask(json!({"what":"http","url":url,"method":"POST","form":form(fields),"seconds":20})).await?;
        let body = read(field(&response, "body"));
        let status = number(&response["status"]).unwrap_or(0);
        if status >= 400 {
            if !self.google() {
                return Err(token_error(&body));
            }
            return Err(http_error(status, &body, &response));
        }
        Ok(body)
    }
    async fn ms_token(&self, fields: &[(&str, &str)]) -> Result<Value> {
        let url = format!("{}/oauth2/v2.0/token", self.config("login"));
        let response = self.ask(json!({"what":"http","url":url,"method":"POST","form":form(fields),"seconds":20})).await?;
        Ok(read(field(&response, "body")))
    }

    pub(super) async fn token(&self, force: bool) -> Result<String> {
        let (refresh, directory) = {
            let s = self.state();
            if !force
                && s.now < s.until
                && let Some(a) = &s.access
            {
                return Ok(a.clone());
            }
            (s.signed.refresh.clone(), s.signed.directory)
        };
        let google = self.google();
        let refresh = refresh.ok_or_else(|| if google { Fail::Revoked } else { Fail::Said("Sign in to Microsoft Teams again.".into()) })?;
        let client = self.config("clientId");
        let answer = if google {
            match self
                .form(
                    &self.config("tokenUrl"),
                    &[
                        ("grant_type", "refresh_token"),
                        ("refresh_token", &refresh),
                        ("client_id", &client),
                        ("client_secret", &self.config("clientSecret")),
                    ],
                )
                .await
            {
                Err(Fail::Http(400 | 401, ..)) => return Err(Fail::Revoked),
                r => r?,
            }
        } else {
            let scope = if directory { scopes(false).join(" ") } else { MS_SCOPES.into() };
            self.ms_token(&[("grant_type", "refresh_token"), ("client_id", &client), ("refresh_token", &refresh), ("scope", &scope)]).await?
        };
        let mut s = self.state();
        s.take_token(&answer);
        let token = s.access.clone().ok_or_else(|| if google { Fail::Revoked } else { token_error(&answer) })?;
        if !google {
            s.tenant();
            s.save();
        }
        Ok(token)
    }

    pub(super) async fn get(&self, url: &str) -> Result<Value> {
        self.call("GET", url, Value::Null).await
    }
    pub(super) async fn call(&self, method: &str, url: &str, body: Value) -> Result<Value> {
        let permitted = url.starts_with(&format!("{}/", self.site())) || self.google() && url.starts_with(&format!("{}/", self.config("peopleBase")));
        if !permitted {
            return Err(Fail::Refused);
        }
        for retry in [false, true] {
            let token = self.token(retry).await?;
            let r = self.ask(json!({"what":"http","method":method,"url":url,"token":token,"seconds":20,"body":body})).await?;
            let status = number(&r["status"]).unwrap_or(0);
            let body = read(field(&r, "body"));
            if status == 401 && !retry {
                self.state().access = None;
                continue;
            }
            if status >= 400 {
                let err = http_error(status, &body, &r);
                if !self.google()
                    && let Fail::Http(429, _, delay) = &err
                {
                    let mut s = self.state();
                    s.paused = Some(s.now.saturating_add(delay.unwrap_or(30000)));
                }
                return Err(err);
            }
            return Ok(body);
        }
        Err(Fail::Offline)
    }
}

impl State {
    fn revoke(&mut self, token: &str) {
        self.io(json!({"what":"http","url":self.config("revokeUrl"),"method":"POST","form":form(&[("token",token)]),"seconds":20}));
    }
}
fn http_error(status: i64, body: &Value, response: &Value) -> Fail {
    let message = body["error"]["message"].as_str().or_else(|| body["error_description"].as_str()).or_else(|| body["error"].as_str());
    Fail::Http(status, message.map(Into::into), number(&response["retry"]).map(|s| s.saturating_mul(SECOND)))
}
