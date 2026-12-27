//! Messenger, Instagram, X, Slack and Discord. Their helpers speak the form that [`crate::linked`] holds, so what they say
//! and are asked for goes as it is. An account is signed in with the cookies of a browser that is, or with a code that the
//! service's own app scans.
use super::*;

#[derive(Default)]
pub struct Accounts {
    /// Which sign-in with a code is the latest. The helper gives it back with what it says of one, so that the end of one is
    /// not taken for the next one's.
    round: i64,
    reactions: std::collections::HashMap<i64, Reactors>,
    icons: std::collections::HashMap<String, (i64, Json)>,
    /// The trouble there is came of a code, and is said where that was shown alone.
    is_of_code: bool,
    /// The person is in this app.
    is_here: bool,
    /// The last line said something new: a message that was held already is none.
    pub is_news: bool,
    /// What the helper said of a call in a voice channel, or of a server that is being copied. Whoever takes it leaves none.
    pub other: Vec<Map>,
    /// What was answered to [`Helper::ask_for`], by its tickets: a result, or the helper's own words for why not.
    pub answers: Vec<(i64, Result<Json, String>)>,
}

impl Network for Accounts {
    fn limit(op: &str) -> i64 {
        SECOND
            * match op {
                "download" | "send_media" => 190,
                "status" | "who" | "ping" => 30,
                _ => 90,
            }
    }
    fn begin(it: &mut Helper<Self>) {
        it.ask("status", json!({}), |it, answer| match answer {
            Ok(said) if flag(said.get("linked")) => it.is_in(said),
            none => it.nobody_is_in(&none),
        });
    }
    fn heard(it: &mut Helper<Self>, m: &Map) {
        let of = |key: &str| word(m.get(key));
        let is_held = of("ev") == "message" && it.account.held(&of("chat"), &of("id")).is_some();
        it.said(m);
        it.network.is_news = !is_held && it.account.news != Default::default();
    }
    fn asked(it: &mut Helper<Self>, ask: Ask) {
        it.pass(ask.ticket, ask.op, ask.args.into());
    }
    fn forget(&mut self) {
        *self = Self { round: self.round, is_here: self.is_here, ..Self::default() };
    }
}

pub(crate) fn valid_code(code: &str) -> bool {
    code.len() == 4 && code.bytes().all(|it| it.is_ascii_digit())
}

/// Those a sign-in can't do without that are not among `cookies`.
pub fn missing(service: LinkedService, cookies: &[(String, String)]) -> Vec<&'static str> {
    service.cookies().0.iter().filter(|name| !cookies.iter().any(|it| it.0 == **name)).copied().collect()
}

/// The workspace that was signed in to, as the helper lists them. It lists none of them otherwise until it is asked.
fn added(said: &Json) -> Vec<Json> {
    let of = |key: &str| said.get(key).cloned();
    let one = json!({"id": of("team"), "name": of("team_name"), "domain": of("team_domain"), "me": of("me"), "my_name": of("name")});
    Some(one).filter(|it| it.get_str("id").is_some()).into_iter().collect()
}

impl Helper<Accounts> {
    fn said(&mut self, m: &Map) {
        let line: Json = m.clone().into();
        match word(m.get("ev")).as_str() {
            "linked" => return self.is_in(line),
            "qr" | "link_scanned" | "link_agreed" | "link_check" | "link_failed" => return self.code_is(m),
            "disconnected" => self.up = Some(false),
            "connected" => self.up = Some(true),
            ev if ev == "clone_wait" || ev.starts_with("voice_") => {
                self.network.other.push(m.clone());
            }
            _ => {}
        }
        let was_in = self.account.is_ready();
        self.hear(line);
        if was_in && !self.account.is_ready() {
            self.trouble = Some(LinkedTrouble::Removed);
        }
    }

    fn is_in(&mut self, said: Json) {
        self.signed_in(with(said.clone(), "ev", "linked"), &said);
        self.tell_here();
    }

    /// Signs in with the cookies of a browser. X wants its passcode of four digits too. `browser` is what that browser calls
    /// itself and the page it was at, where they are known. A workspace may be added to those that are signed in already,
    /// which stay so whatever becomes of it.
    pub fn sign_in(&mut self, now: i64, cookies: &[(String, String)], passcode: &str, browser: (&str, &str)) -> Result<(), LinkedRefusal> {
        self.now = now;
        let (service, code) = (self.account.service, units::trim(passcode));
        let wants_code = service == LinkedService::Twitter;
        if !missing(service, cookies).is_empty() || (wants_code && !valid_code(code)) {
            return Err(LinkedRefusal::Unfit);
        }
        let cookies = Json::Map(Map(cookies.iter().map(|(name, value)| (name.clone(), value.as_str().into())).collect()));
        let mut args = json!({"cookies": cookies}).into_map();
        for (key, one) in [("passcode", Some(code).filter(|_| wants_code)), ("agent", Some(browser.0)), ("site", Some(browser.1))] {
            put(&mut args, key, one.filter(|it| !it.is_empty()));
        }
        let mut args = Zeroizing::new(Json::Map(args));
        if self.account.is_ready() && service.has_workspaces() {
            (self.trouble, self.account.trouble, self.signing) = (None, None, Some(LinkedSigning::begun()));
            self.ask("sign_in", std::mem::replace(&mut *args, Json::Null), |it, answer| {
                it.signing = None;
                match answer {
                    Ok(said) => it.hear(json!({"ev": "connected", "workspaces": added(&said)})),
                    Err(why) => {
                        it.trouble = Some(LinkedTrouble::Refused);
                        it.account.trouble = Some(why.refusal().1).filter(|it| !it.is_empty());
                    }
                }
            });
        } else {
            self.begin_signing(move |it| {
                it.ask("sign_in", std::mem::replace(&mut *args, Json::Null), |it, answer| match answer {
                    Ok(said) => it.is_in(said),
                    Err(why) => it.not_in(LinkedTrouble::Refused, &why.refusal().1),
                });
            });
        }
        self.settle();
        Ok(())
    }

    /// Has a code made to sign in with, in place of one that is under way. It comes as [`LinkedSigning::link`].
    pub fn sign_in_by_code(&mut self, now: i64) {
        self.now = now;
        if self.account.is_ready() {
            return;
        }
        self.network.is_of_code = false;
        self.network.round += 1;
        let round = self.network.round;
        let is_this = move |it: &Self| it.network.round == round && it.signing.is_some();
        self.begin_signing(move |it| {
            if is_this(it) {
                it.ask("link", json!({"try": round}), move |it, answer| {
                    if let (Err(why), true) = (answer, is_this(it)) {
                        it.no_code(LinkedTrouble::Refused, &why.refusal().1);
                    }
                });
            }
        });
        self.settle();
    }
    /// The person left the code. One who has agreed to it already is signed in all the same.
    pub fn leave_code(&mut self, now: i64) {
        self.now = now;
        if std::mem::take(&mut self.network.is_of_code) {
            (self.trouble, self.account.trouble) = (None, None);
        }
        if self.signing.take().is_some() {
            self.account.news.list = true;
            self.ask("link_cancel", json!({}), |_, _| {});
            self.settle();
        }
    }
    fn no_code(&mut self, why: LinkedTrouble, words: &str) {
        self.not_in(why, words);
        self.network.is_of_code = true;
    }
    /// What the helper says of a sign-in with a code. Nothing of one that is over is taken.
    fn code_is(&mut self, m: &Map) {
        if m.get("try").and_then(Json::int) != Some(self.network.round) {
            return;
        }
        let Some(signing) = &mut self.signing else { return };
        let had = std::mem::replace(signing, LinkedSigning::begun());
        match word(m.get("ev")).as_str() {
            "qr" => signing.link = word(m.get("url")),
            "link_scanned" => (signing.scanned, signing.who) = (true, units::trim(&word(m.get("name"))).into()),
            "link_failed" => {
                // Another try may do harm: the service would only trust the account less.
                let is_over = m.get("again") == Some(&Json::Bool(false));
                self.no_code(if is_over { LinkedTrouble::Wait } else { LinkedTrouble::Refused }, units::trim(&word(m.get("error"))));
            }
            _ => *signing = LinkedSigning { agreed: true, page: word(m.get("url")), link: String::new(), ..had },
        }
    }

    /// Asks the helper for something the account has no part in: a call in a voice channel, or a server that is to be copied.
    /// It is answered in [`Accounts::answers`].
    pub fn ask_for(&mut self, now: i64, op: &str, args: Map) -> Result<i64, LinkedRefusal> {
        self.may_ask(now)?;
        let ticket = self.account.ticket();
        let icons = (op == "emoji").then(|| word(args.get("team")));
        if let Some((at, list)) = icons.as_ref().and_then(|team| self.network.icons.get(team))
            && (0..10 * MINUTE).contains(&now.saturating_sub(*at))
        {
            self.network.answers.push((ticket, Ok(list.clone())));
            return Ok(ticket);
        }
        let limit = if op == "people" && self.account.service == LinkedService::Slack && args.get("team").is_some() {
            6 * SECOND
        } else {
            Accounts::limit(op)
        };
        self.ask_within(limit, op, args.into(), move |it, answer| {
            if let (Some(team), Ok(rows)) = (icons, &answer) {
                it.network.icons.insert(team, (it.now, rows.clone()));
            }
            it.network.answers.push((ticket, answer.map_err(|why| why.refusal().1)));
        });
        self.settle();
        Ok(ticket)
    }
    /// The person came to this app, or left it. Slack shows them to be there while they are.
    pub fn is_here(&mut self, now: i64, on: bool) {
        (self.now, self.network.is_here) = (now, on);
        self.tell_here();
        self.settle();
    }
    fn tell_here(&mut self) {
        if self.account.is_ready() && self.account.service == LinkedService::Slack {
            self.ask("active", json!({"on": self.network.is_here}), |_, _| {});
        }
    }
}

/// The names on one reaction, in service order. Looking up names does not create contacts.
#[derive(Default)]
struct Reactors {
    chat: String,
    me: Option<String>,
    users: Vec<LinkedPerson>,
    remaining: usize,
}

impl Helper<Accounts> {
    pub(super) fn reactors(&mut self, now: i64, chat: &str, message: &str, key: &str, users: Vec<String>) -> Result<i64, LinkedRefusal> {
        self.now = now;
        let ticket = self.account.ticket();
        let me = self.account.me_in(chat).map(String::from);
        let mut batch = Reactors { chat: chat.into(), me, ..Reactors::default() };
        for id in users {
            if !batch.users.iter().any(|p| p.id == id) {
                batch.users.push(self.account.someone(&id));
            }
        }
        let team = self.account.team_of(chat);
        let active = self.account.is_ready() && !self.account.is_off(chat);
        let discord = self.account.service == LinkedService::Discord;
        let missing: Vec<_> =
            batch.users.iter().filter(|p| Some(&p.id) != batch.me.as_ref() && p.name.is_empty()).take(12).map(|p| p.id.clone()).collect();
        batch.remaining = if !active {
            0
        } else if discord {
            1
        } else {
            missing.len()
        };
        if batch.remaining == 0 {
            self.finish_names(ticket, batch);
            return Ok(ticket);
        }
        self.network.reactions.insert(ticket, batch);
        if discord {
            self.ask("reactors", json!({"to":chat,"target":message,"emoji":key}), move |it, answer| {
                if let Some(mut batch) = it.network.reactions.remove(&ticket) {
                    if let Ok(Json::List(rows)) = answer {
                        for row in rows {
                            if let (Some(id), Some(name)) = (row.get_str("id"), row.get_str("name")) {
                                if let Some(p) = batch.users.iter_mut().find(|p| p.id == id) {
                                    p.name = name.into();
                                } else {
                                    batch.users.push(LinkedPerson { name: name.into(), ..LinkedPerson::of(id) });
                                }
                            }
                        }
                    }
                    it.finish_names(ticket, batch);
                }
            });
        } else {
            for id in missing {
                let mut args = json!({"who":id.clone()}).into_map();
                put(&mut args, "team", team.as_deref());
                self.ask("who", args.into(), move |it, answer| {
                    let Some(batch) = it.network.reactions.get_mut(&ticket) else { return };
                    if !it.account.is_off(&batch.chat)
                        && let Ok(p) = answer
                        && p.get_str("id") == Some(&id)
                        && let Some(name) = p.get_str("name")
                        && let Some(person) = batch.users.iter_mut().find(|p| p.id == id)
                    {
                        person.name = name.into();
                        it.account.remember_name(&id, name);
                    }
                    batch.remaining -= 1;
                    if batch.remaining == 0
                        && let Some(batch) = it.network.reactions.remove(&ticket)
                    {
                        it.finish_names(ticket, batch);
                    }
                });
            }
        }
        self.settle();
        Ok(ticket)
    }

    fn finish_names(&mut self, ticket: i64, mut batch: Reactors) {
        let mut end = LinkedEnd::of(ticket);
        if !self.account.is_off(&batch.chat) && self.account.me_in(&batch.chat) == batch.me.as_deref() {
            // The account's own row goes first. The host supplies the translated word.
            if let Some(i) = batch.users.iter().position(|p| Some(&p.id) == batch.me.as_ref()) {
                end.people.push(batch.users.remove(i));
            }
            end.people.extend(batch.users.into_iter().filter(|p| !p.name.is_empty()));
        }
        self.account.ended.push(end);
    }
}
