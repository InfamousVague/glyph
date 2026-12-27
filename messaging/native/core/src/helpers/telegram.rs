//! Telegram, by its own library, which runs in the app and is spoken with like a helper. It keeps the messages itself and
//! says how everything stands as it changes, so nothing is counted or kept here that it says. What a message says is read in
//! [`content`](super::content).
//!
//! There is one client in a process. The next is made once the one before has said that it is closed.
use super::content::{self, at, full_name, kind_of};
use super::phone::{phone_number, plus};
use super::*;
use crate::linked::{file_number, whole};
use std::collections::{BTreeSet, HashMap, HashSet};

/// The account by which Telegram itself writes to people.
const TELEGRAM: i64 = 777_000;
const MAIN: &str = "chatListMain";
const ARCHIVE: &str = "chatListArchive";
/// How many hundreds of chats are asked for, in the list and in the archive.
const MOST_CHATS: u32 = 50;
const MOST_ARCHIVED: u32 = 20;
/// A page of a chat is asked for in pieces, as the library gives few at once.
const PAGE: usize = 30;
const PIECES: u32 = 4;
/// How many messages are said to be read at once, and how many people a search looks at.
const READ: usize = 100;
const MOST_PEOPLE: usize = 30;
/// How long a card of someone waits for their picture.
const PICTURE_WITHIN: i64 = 15 * SECOND;

names! {
    /// What a sign-in waits for.
    pub enum LinkedStep {
        Phone,
        /// The code that Telegram sent, by [`LinkedCodeWay`].
        Code,
        /// The password the person set for their account.
        Password,
        /// Another device is to scan a link, or to open it.
        Elsewhere,
    }

    /// How a code reaches the person.
    pub enum LinkedCodeWay {
        /// Telegram's app on another device.
        App,
        Text,
        Call,
        Fragment,
        /// It does not say.
        Other,
    }

    /// When someone was there, where Telegram says no more than about when.
    pub enum LinkedRough { Recently, Week, Month }
}

wire! {
    /// Whether someone is there, or when they last were.
    pub struct LinkedSeen {
        pub who: String,
        pub online: bool,
        /// Until when they are, unless it is said again; or since when they are not.
        pub at: Option<i64>,
        pub rough: Option<LinkedRough>,
    }

    /// What a client of Telegram's library is made with.
    pub struct LinkedClient {
        /// Where the library keeps what is its own.
        pub folder: String,
        pub api_id: i64,
        pub api_hash: String,
        pub device: String,
        pub system: String,
        pub app: String,
    }
}

/// What is done as soon as a client asks for a number.
enum Next {
    Number(Zeroizing<String>),
    Link,
}

#[derive(Default)]
pub struct Telegram {
    pub step: Option<LinkedStep>,
    pub code_by: Option<LinkedCodeWay>,
    /// The number a text goes to.
    pub code_to: String,
    /// What the person wrote to remember their password by.
    pub hint: String,
    /// The client has closed. It is to be let go of, and another made where a sign-in is under way.
    pub is_closed: bool,
    /// Something the person gave to sign in with has not been answered.
    is_giving: bool,
    /// The list of chats is still coming.
    pub is_listing: bool,
    /// Whether it has its connection, as it last said.
    connected: Option<bool>,
    /// Who was blocked or no longer is, by any of the account's devices: their id, their name, and whether. Whoever takes
    /// them leaves none.
    pub blocks: Vec<(String, String, bool)>,
    client: Option<LinkedClient>,
    next: Option<Next>,
    rooms: HashMap<i64, Room>,
    people: HashMap<i64, Someone>,
    /// Those who came or went since [`Telegram::came_or_went`] was last asked.
    seen: BTreeSet<i64>,
    /// Whose picture a file is, or was.
    pictures: HashMap<i64, HashSet<Whose>>,
    /// The pictures that were asked for. Each is once.
    asked: HashSet<i64>,
    profiles: HashMap<String, (i64, LinkedPerson)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Whose {
    Chat(i64),
    Person(i64),
}

/// A chat, as far as the account does not hold it.
#[derive(Default)]
struct Room {
    /// Whom it is with, where it is a chat of two.
    user: Option<i64>,
    is_group: bool,
    /// Nobody but its owners writes in a channel, and no chat is shown of it.
    is_channel: bool,
    is_cold: bool,
    /// Nothing in it may be taken out of it: it is secret or protected.
    is_closed: bool,
    /// How long a message stays in it, in seconds. Nought where it stays for good.
    timer: i64,
    /// Its places in the list and in the archive. Nought where it is not in one.
    main: i64,
    archive: i64,
    is_pinned: bool,
    last: Option<i64>,
    /// Its newest message where that is a line of Telegram's own, in which people stand by name.
    event: Option<Json>,
    /// The file of its small picture.
    photo: Option<i64>,
}

#[derive(Default)]
struct Someone {
    name: String,
    /// Without its `@`.
    handle: String,
    phone: String,
    is_contact: Option<bool>,
    is_bot: bool,
    is_regular: bool,
    mark: &'static str,
    photo: Option<i64>,
    seen: Option<LinkedSeen>,
    emoji: String,
}

impl Network for Telegram {
    const FORM: Form = Form::Tagged;
    const SIGN_OUT: &'static str = "logOut";

    fn limit(op: &str) -> i64 {
        SECOND
            * match op {
                "downloadFile" => 300,
                "sendMessage" | "addChatMember" | "leaveChat" => 120,
                "logOut" => 10,
                "pingProxy" => 20,
                _ if op.starts_with("setChat") => 120,
                _ => 30,
            }
    }
    /// The library begins with the first thing it is asked, and says by itself how it stands. Each client counts its files
    /// anew and says every chat again, so nothing the one before said is held on to.
    fn begin(it: &mut Helper<Self>) {
        it.account.forget();
        it.network.forget();
        it.network.is_closed = false;
        it.ask("getAuthorizationState", json!({}), |_, _| {});
    }
    fn heard_leaving(it: &mut Helper<Self>, m: &Map) {
        let Some(state) = m.get("authorization_state") else { return };
        match kind_of(Some(state)) {
            "authorizationStateReady" => it.tell_leaving(),
            "authorizationStateWaitTdlibParameters" | "authorizationStateClosed" => it.authorization(state),
            // Nobody is signed in there any more.
            state if state.starts_with("authorizationStateWait") => {
                it.program.sign_out_waits = false;
                it.authorization(m.get("authorization_state").unwrap_or(&Json::Null));
            }
            _ => {}
        }
    }
    fn has_account(it: &Helper<Self>) -> bool {
        it.network.step.is_none()
    }
    fn ping(it: &mut Helper<Self>, number: u32, _by_hand: bool) {
        it.ask("pingProxy", json!({"proxy": Json::Null}), move |it, answer| {
            let took = answer.ok().and_then(|it| it.get("seconds")?.real());
            let answered = took.is_some();
            let (heard, took) = (took.map(|_| it.now), took.map(|it| (it * 1000.0).round() as i64));
            let answer = Answer { connected: it.network.connected.unwrap_or(answered), answered, heard, took, ..Answer::default() };
            it.pinged.push((number, Some(answer)));
        });
    }

    fn heard(it: &mut Helper<Self>, m: &Map) {
        let chat = whole(m.get("chat_id")).unwrap_or(0);
        let id = word(m.get("message_id"));
        let of = |key: &str| m.get(key).unwrap_or(&Json::Null);
        match m.get("@type").and_then(Json::str).unwrap_or_default() {
            "updateConnectionState" => {
                let up = ["connectionStateReady", "connectionStateUpdating"].contains(&kind_of(m.get("state")));
                if it.network.connected.replace(up) != Some(up) {
                    it.up = Some(up);
                }
            }
            "updateAuthorizationState" => it.authorization(of("authorization_state")),
            "updateUser" => it.take_user(of("user")),
            "updateUserStatus" => it.is_seen(whole(m.get("user_id")).unwrap_or(0), of("status")),
            "updateNewChat" => it.take_room(of("chat")),
            "updateChatTitle" => {
                let title = word(m.get("title"));
                it.say_of(chat, "title", title.as_str());
                // What a group itself wrote is headed by it.
                if chat < 0 && !it.account.someone(&chat.to_string()).name.is_empty() {
                    it.hear(json!({"ev": "name", "id": chat.to_string(), "name": title}));
                }
            }
            "updateChatPhoto" => it.photo_is(chat, at(of("photo"), &["small"])),
            "updateChatNotificationSettings" => it.say_of(chat, "muted", is_muted(of("notification_settings"))),
            "updateChatReadInbox" => it.say_of(chat, "unread", whole(m.get("unread_count"))),
            "updateChatActionBar" => {
                it.network.rooms.entry(chat).and_modify(|it| it.is_cold = is_cold(of("action_bar")));
                it.stands_so(chat);
            }
            "updateChatLastMessage" => {
                for one in of("positions").list().unwrap_or_default() {
                    it.move_to(chat, one);
                }
                it.last_is(chat, of("last_message"));
                it.stands_so(chat);
            }
            "updateChatPosition" => {
                it.move_to(chat, of("position"));
                it.stands_so(chat);
            }
            "updateChatMessageAutoDeleteTime" => {
                it.network.rooms.entry(chat).and_modify(|it| it.timer = whole(m.get("message_auto_delete_time")).unwrap_or(0));
                it.stands_so(chat);
            }
            "updateChatHasProtectedContent" => {
                it.network.rooms.entry(chat).and_modify(|it| it.is_closed = flag(m.get("has_protected_content")));
                it.stands_so(chat);
            }
            "updateChatBlockList" => it.is_blocked(chat, kind_of(m.get("block_list")) == "blockListMain"),
            "updateFile" => it.take_file(of("file")),
            "updateNewMessage" => it.arrived(of("message")),
            "updateMessageSendSucceeded" => {
                let (Some(chat), message) = (whole(of("message").get("chat_id")), of("message")) else { return };
                let (old, new, at) = (word(m.get("old_message_id")), word(message.get("id")), seconds(message.get("date")));
                it.hear(json!({"ev": "went", "chat": chat.to_string(), "target": old, "id": new, "ts": at}));
                it.arrived(message);
            }
            "updateMessageSendFailed" => {
                let chat = word(of("message").get("chat_id"));
                it.hear(json!({"ev": "went", "chat": chat, "target": word(m.get("old_message_id")), "failed": true}));
                it.account.trouble = Some(word(of("error").get("message")));
            }
            "updateMessageInteractionInfo" => {
                let now: Json = content::reactions(of("interaction_info")).into();
                let had = it.account.held(&chat.to_string(), &id).map(|it| it.is.get("reactions").cloned().unwrap_or(Json::List(Vec::new())));
                if had.is_some_and(|had| had != now) {
                    it.hear(json!({"ev": "reactions", "chat": chat.to_string(), "target": id, "reactions": now}));
                }
            }
            "updateMessageContent" => it.changed(&chat.to_string(), &id, of("new_content")),
            "updateMessageEdited" => {
                it.hear(json!({"ev": "edited", "chat": chat.to_string(), "target": id, "edited": whole(m.get("edit_date")) > Some(0)}));
            }
            // The library lets go of messages of its own as well, which stay in the chat.
            "updateDeleteMessages" if flag(m.get("is_permanent")) => {
                for id in of("message_ids").list().unwrap_or_default().iter().map(|it| word(Some(it))) {
                    if it.account.held(&chat.to_string(), &id).is_some() {
                        it.hear(json!({"ev": "deleted", "chat": chat.to_string(), "target": id}));
                    }
                }
            }
            _ => {}
        }
    }

    fn asked(it: &mut Helper<Self>, ask: Ask) {
        let Ask { ticket, op, args } = ask;
        let number = |key: &str| args.get(key).and_then(Json::str).and_then(|it| it.parse::<i64>().ok());
        if op == "chats" {
            it.know_contacts();
            it.network.is_listing = true;
            return it.bring_chats(ticket, MAIN, MOST_CHATS);
        }
        if op == "download" {
            let Some(file) = args.get("pointer").and_then(|it| it.get("id")).cloned() else {
                return it.account.refused(ticket, LinkedRefusal::Unknown, "");
            };
            return it.ask("downloadFile", download(file, 32, true), move |it, answer| {
                it.answer(ticket, answer.map(|said| json!({"path": content::path(&said)})));
            });
        }
        let Some(chat) = number("to").or(number("chat")) else { return it.account.refused(ticket, LinkedRefusal::ChatGone, "") };
        match op {
            "history" => it.page(ticket, chat, number("before").unwrap_or(0), Vec::new(), PIECES),
            "send" => it.send(ticket, chat, &args, content::words_to_send(&word(args.get("text")))),
            "send_media" => {
                let of = |key: &str| word(args.get(key));
                let file = content::file_to_send(&of("path"), units::trim(&of("text")), flag(args.get("voice")), flag(args.get("sticker")));
                it.send(ticket, chat, &args, file);
            }
            "react" | "delete" => {
                let Some(id) = number("target") else { return it.account.refused(ticket, LinkedRefusal::MessageGone, "") };
                if op == "delete" {
                    return it.pass(ticket, "deleteMessages", json!({"chat_id": chat, "message_ids": vec![Json::from(id)], "revoke": true}));
                }
                let given = json!({"@type": "reactionTypeEmoji", "emoji": args.get("emoji").cloned()});
                let mut line = json!({"chat_id": chat, "message_id": id, "reaction_type": given});
                let takes = flag(args.get("remove"));
                if !takes {
                    line = with(with(line, "is_big", false), "update_recent_reactions", true);
                }
                let op = if takes { "removeMessageReaction" } else { "addMessageReaction" };
                it.ask(op, line, move |it, answer| match answer {
                    // The chat does not take this one.
                    Err(Failure::Told(words, _)) if words == "REACTION_INVALID" => it.account.refused(ticket, LinkedRefusal::Unknown, ""),
                    answer => it.answer(ticket, answer),
                });
            }
            "read" => {
                let all = it.account.messages_of(&chat.to_string());
                let theirs = all.iter().rev().filter(|it| !it.mine()).filter_map(|it| it.id.parse().ok()).take(READ);
                let mut ids: Vec<i64> = theirs.collect();
                if ids.is_empty() {
                    ids.extend(it.network.rooms.get(&chat).and_then(|it| it.last));
                }
                if ids.is_empty() {
                    return it.answer(ticket, Ok(Json::Null));
                }
                ids.reverse();
                let ids: Vec<Json> = ids.into_iter().map(Into::into).collect();
                it.pass(ticket, "viewMessages", json!({"chat_id": chat, "message_ids": ids, "force_read": true}));
            }
            // It is not told that somebody writes.
            "typing" => it.answer(ticket, Ok(Json::Null)),
            _ => it.account.refused(ticket, LinkedRefusal::Unknown, ""),
        }
    }
    /// What a client is made with stays, and what the person signs in by.
    fn forget(&mut self) {
        let (client, next) = (self.client.take(), self.next.take());
        *self = Self { client, next, is_closed: self.is_closed, ..Self::default() };
    }
}

impl Telegram {
    pub fn new(client: Option<LinkedClient>) -> Self {
        Self { client, ..Self::default() }
    }
    /// Whether something the person gave to sign in with is on its way, or waits for another client.
    pub fn is_giving(&self) -> bool {
        self.is_giving || self.next.is_some()
    }
    fn is_channel(&self, chat: i64) -> bool {
        self.rooms.get(&chat).is_some_and(|it| it.is_channel)
    }
    /// Only a private chat names a directory contact. Its user id is given
    /// separately by TDLib and may differ from the chat id.
    pub(crate) fn direct_user(&self, chat: &str) -> Option<String> {
        self.rooms.get(&chat.parse::<i64>().ok()?)?.user.map(|id| id.to_string())
    }
    /// Everyone of whom it is known whether they are there. Never a bot.
    pub fn seen(&self) -> Vec<LinkedSeen> {
        self.people.values().filter(|it| !it.is_bot).filter_map(|it| it.seen.clone()).collect()
    }
    /// Those of them who came or went since the last time.
    pub fn came_or_went(&mut self) -> Vec<LinkedSeen> {
        let who = std::mem::take(&mut self.seen);
        who.iter().filter_map(|it| self.people.get(it).filter(|it| !it.is_bot)?.seen.clone()).collect()
    }
    /// What someone is called in a line about them.
    pub(super) fn called(&self, who: Option<i64>) -> &str {
        who.and_then(|it| self.people.get(&it)).map(|it| it.name.as_str()).filter(|it| !it.is_empty()).unwrap_or("Someone")
    }
}

// --- signing in

impl LinkedTrouble {
    /// What Telegram's own word for a failure means. None for one that says it best by itself.
    pub fn of_telegram(words: &str) -> Option<Self> {
        Some(match words {
            "PHONE_NUMBER_INVALID" => Self::NoNumber,
            "PHONE_CODE_INVALID" => Self::WrongCode,
            "PHONE_CODE_EXPIRED" => Self::RanOut,
            "PASSWORD_HASH_INVALID" => Self::WrongPassword,
            "PHONE_NUMBER_BANNED" => Self::Barred,
            "API_ID_INVALID" | "API_ID_PUBLISHED_FLOOD" => Self::WrongApp,
            _ if words.starts_with("Too Many Requests") || words.starts_with("FLOOD_WAIT") => Self::Wait,
            _ => return None,
        })
    }
}

impl Helper<Telegram> {
    fn authorization(&mut self, state: &Json) {
        let step = match kind_of(Some(state)) {
            "authorizationStateWaitTdlibParameters" => return self.give_setup(),
            "authorizationStateReady" => return self.is_in(),
            "authorizationStateClosed" => return self.closed(),
            "authorizationStateLoggingOut" => {
                // Not by the person here: that would have let go of the account already.
                self.trouble = Some(LinkedTrouble::Removed).filter(|_| self.account.is_ready());
                return self.stands(LinkedStanding::SignedOut);
            }
            "authorizationStateWaitPhoneNumber" => LinkedStep::Phone,
            "authorizationStateWaitCode" => LinkedStep::Code,
            "authorizationStateWaitPassword" => LinkedStep::Password,
            "authorizationStateWaitOtherDeviceConfirmation" => LinkedStep::Elsewhere,
            "authorizationStateWaitEmailAddress" | "authorizationStateWaitEmailCode" | "authorizationStateWaitRegistration" => {
                self.trouble = Some(LinkedTrouble::Unready);
                LinkedStep::Phone
            }
            _ => return,
        };
        self.network.step = Some(step);
        self.stands(LinkedStanding::SignedOut);
        let signing = self.signing.get_or_insert_with(LinkedSigning::begun);
        signing.link = Some(state).filter(|_| step == LinkedStep::Elsewhere).map(|it| word(it.get("link"))).unwrap_or_default();
        match step {
            LinkedStep::Phone => match self.network.next.take() {
                Some(Next::Number(number)) => self.give("setAuthenticationPhoneNumber", "phone_number", &number),
                Some(Next::Link) => self.want_link(),
                None => {}
            },
            LinkedStep::Code => {
                let info = state.get("code_info").unwrap_or(&Json::Null);
                self.network.code_by = Some(match kind_of(info.get("type")) {
                    "authenticationCodeTypeTelegramMessage" => LinkedCodeWay::App,
                    "authenticationCodeTypeSms"
                    | "authenticationCodeTypeSmsWord"
                    | "authenticationCodeTypeSmsPhrase"
                    | "authenticationCodeTypeFirebaseAndroid"
                    | "authenticationCodeTypeFirebaseIos" => LinkedCodeWay::Text,
                    "authenticationCodeTypeCall" => LinkedCodeWay::Call,
                    "authenticationCodeTypeFragment" => LinkedCodeWay::Fragment,
                    _ => LinkedCodeWay::Other,
                });
                self.network.code_to = word(info.get("phone_number"));
            }
            LinkedStep::Password => self.network.hint = units::trim(&word(state.get("password_hint"))).into(),
            LinkedStep::Elsewhere => (self.trouble, self.account.trouble) = (None, None),
        }
    }

    fn give_setup(&mut self) {
        let Some(it) = self.network.client.clone() else { return };
        let (database, files) = (format!("{}/db", it.folder), format!("{}/files", it.folder));
        let line = json!({
            "use_test_dc": false, "database_directory": database, "files_directory": files, "database_encryption_key": "",
            "use_file_database": false, "use_chat_info_database": true, "use_message_database": true, "use_secret_chats": false,
            "api_id": it.api_id, "api_hash": it.api_hash, "system_language_code": "en", "device_model": it.device,
            "system_version": it.system, "application_version": it.app,
        });
        self.ask("setTdlibParameters", line, |_, _| {});
    }

    fn is_in(&mut self) {
        (self.network.step, self.signing, self.network.next) = (None, None, None);
        (self.trouble, self.account.trouble) = (None, None);
        self.stands(LinkedStanding::Ready);
        // It may have said so before anyone was signed in.
        self.up = self.network.connected;
        self.ask("getMe", json!({}), |it, answer| {
            let Ok(me) = answer else { return it.hear(json!({"ev": "connected"})) };
            let handle = at(&me, &["usernames", "active_usernames"]).and_then(|it| it.list()?.first()).map(|it| word(Some(it)));
            it.hear(json!({"ev": "linked", "me": word(me.get("id")), "name": full_name(&me), "handle": handle}));
        });
    }

    /// The client is no more. Whatever it had of the account it lets go of by itself.
    fn closed(&mut self) {
        let signing = self.signing.take();
        self.network.is_closed = true;
        self.up = None;
        self.let_go();
        self.is_running = false;
        self.line.ended();
        self.signing = signing;
        self.stands(LinkedStanding::SignedOut);
    }

    /// The person begins to sign in. There is to be a client; what it waits for is [`Telegram::step`].
    pub fn sign_in(&mut self, now: i64) {
        self.now = now;
        if self.account.is_ready() {
            return;
        }
        (self.trouble, self.account.trouble) = (None, None);
        self.signing.get_or_insert_with(LinkedSigning::begun);
        self.stands(LinkedStanding::SignedOut);
        // It said how it stands while nobody was signing in.
        if self.is_running && self.network.step.is_none() {
            self.ask("getAuthorizationState", json!({}), |it, answer| {
                if let (Ok(state), None) = (answer, it.network.step) {
                    it.authorization(&state);
                }
            });
        }
        self.settle();
    }
    /// After a login link the library takes no number until the client is made anew.
    pub fn send_phone(&mut self, now: i64, number: &str) {
        self.now = now;
        match self.network.step {
            Some(LinkedStep::Elsewhere) | None => {
                self.network.next = Some(Next::Number(Zeroizing::new(number.into())));
                self.start_over(now);
            }
            Some(_) => self.give("setAuthenticationPhoneNumber", "phone_number", number),
        }
        self.settle();
    }
    pub fn send_code(&mut self, now: i64, code: &str) {
        self.now = now;
        self.give("checkAuthenticationCode", "code", units::trim(code));
        self.settle();
    }
    pub fn send_password(&mut self, now: i64, password: &str) {
        self.now = now;
        self.give("checkAuthenticationPassword", "password", password);
        self.settle();
    }
    /// Has a link made that another device signs this one in by. It comes as [`LinkedSigning::link`].
    pub fn ask_link(&mut self, now: i64) {
        self.now = now;
        (self.trouble, self.account.trouble) = (None, None);
        match self.network.step {
            Some(LinkedStep::Elsewhere) => {}
            Some(_) => self.want_link(),
            None => self.network.next = Some(Next::Link),
        }
        self.settle();
    }
    /// Has the client close, and another begin where it waits for a number.
    pub fn start_over(&mut self, now: i64) {
        self.now = now;
        if !self.account.is_ready() && self.network.step.is_some() {
            self.ask("destroy", json!({}), |_, _| {});
        }
        self.settle();
    }

    fn want_link(&mut self) {
        self.by("requestQrCodeAuthentication", json!({"other_user_ids": Json::List(Vec::new())}));
    }
    fn give(&mut self, op: &str, key: &str, what: &str) {
        let what = if op == "setAuthenticationPhoneNumber" { units::trim(what) } else { what };
        self.by(op, with(json!({}), key, what));
    }
    fn by(&mut self, op: &str, args: Json) {
        (self.trouble, self.account.trouble) = (None, None);
        self.network.is_giving = true;
        self.ask(op, args, |it, answer| {
            it.network.is_giving = false;
            it.account.news.list = true;
            if let Err(why) = answer {
                let words = why.refusal().1;
                it.trouble = Some(LinkedTrouble::of_telegram(&words).unwrap_or(LinkedTrouble::Refused));
                it.account.trouble = Some(words).filter(|it| !it.is_empty());
            }
        });
    }

    /// Lets another device of the person's in, by the link that it shows.
    pub fn approve(&mut self, now: i64, link: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask(now)?;
        let link = units::trim(link);
        let token = link.strip_prefix("tg://login?token=").unwrap_or_default();
        if token.is_empty() || !token.bytes().all(|it| it.is_ascii_alphanumeric() || b"_-=".contains(&it)) {
            return Err(LinkedRefusal::Unfit);
        }
        Ok(self.once("confirmQrCodeAuthentication", json!({"link": link}), |_, said, end| {
            if kind_of(Some(&said)) != "session" {
                end.refusal = Some(LinkedRefusal::Unsure);
            }
        }))
    }

    /// The network under the device is another, or it was asleep: the library is to look to its connection.
    pub fn reconnect(&mut self, now: i64) {
        self.now = now;
        self.ask("setNetworkType", json!({"type": json!({"@type": "networkTypeOther"})}), |_, _| {});
        self.settle();
    }
}

// --- chats

/// Whether Telegram asks what is to become of a stranger's chat.
fn is_cold(bar: &Json) -> bool {
    ["chatActionBarReportSpam", "chatActionBarReportAddBlock"].contains(&kind_of(Some(bar)))
}
fn is_muted(settings: &Json) -> bool {
    settings.get("use_default_mute_for").and_then(Json::bool) != Some(true) && whole(settings.get("mute_for")) > Some(0)
}
/// A time of the library's, which counts in seconds.
fn seconds(at: Option<&Json>) -> i64 {
    whole(at).unwrap_or(0).saturating_mul(SECOND)
}
fn download(file: Json, priority: i64, is_waited_for: bool) -> Json {
    json!({"file_id": file, "priority": priority, "offset": 0, "limit": 0, "synchronous": is_waited_for})
}

impl Helper<Telegram> {
    /// Something asked for once, whose end is told by a ticket.
    fn once(&mut self, op: &str, args: Json, read: impl FnOnce(&mut Self, Json, &mut LinkedEnd) + Send + 'static) -> i64 {
        let ticket = self.account.ticket();
        self.ask(op, args, move |it, answer| it.end(ticket, answer, read));
        self.settle();
        ticket
    }

    fn bring_chats(&mut self, ticket: i64, list: &'static str, left: u32) {
        self.ask("loadChats", json!({"chat_list": json!({"@type": list}), "limit": 100}), move |it, answer| match answer {
            Ok(_) if left > 1 => it.bring_chats(ticket, list, left - 1),
            // There are no more in it.
            Ok(_) | Err(Failure::Told(..)) if list == MAIN => it.bring_chats(ticket, ARCHIVE, MOST_ARCHIVED),
            _ => {
                it.network.is_listing = false;
                it.answer(ticket, Ok(Json::Null));
            }
        });
    }

    fn take_room(&mut self, c: &Json) {
        let Some(id) = whole(c.get("id")) else { return };
        let kind = kind_of(c.get("type"));
        let had = self.network.rooms.remove(&id).unwrap_or_default();
        self.network.rooms.insert(
            id,
            Room {
                user: whole(at(c, &["type", "user_id"])).filter(|_| kind == "chatTypePrivate"),
                is_group: ["chatTypeBasicGroup", "chatTypeSupergroup"].contains(&kind),
                is_channel: kind == "chatTypeSupergroup" && flag(at(c, &["type", "is_channel"])),
                is_cold: c.get("action_bar").is_some_and(is_cold),
                is_closed: kind == "chatTypeSecret" || flag(c.get("has_protected_content")),
                timer: whole(c.get("message_auto_delete_time")).unwrap_or(0),
                ..had
            },
        );
        for one in c.get("positions").and_then(Json::list).unwrap_or_default() {
            self.move_to(id, one);
        }
        let mut line = json!({
            "ev": "chat", "id": id.to_string(), "title": word(c.get("title")), "group": self.network.rooms[&id].is_group,
            "unread": whole(c.get("unread_count")).unwrap_or(0), "muted": c.get("notification_settings").is_some_and(is_muted),
        })
        .into_map();
        line.0.extend(self.standing_of(id).0);
        self.hear(line.into());
        self.photo_is(id, at(c, &["photo", "small"]));
        self.last_is(id, c.get("last_message").unwrap_or(&Json::Null));
        if kind_of(c.get("block_list")) == "blockListMain" {
            self.is_blocked(id, true);
        }
    }

    /// Something is another than it was in a chat that is known.
    fn say_of(&mut self, chat: i64, key: &str, one: impl Into<Json>) {
        if self.network.rooms.contains_key(&chat) {
            self.hear(with(json!({"ev": "chat", "id": chat.to_string()}), key, one));
        }
    }
    fn move_to(&mut self, chat: i64, position: &Json) {
        let Some(room) = self.network.rooms.get_mut(&chat) else { return };
        let order = whole(position.get("order")).or_else(|| position.get_str("order")?.parse().ok()).unwrap_or(0);
        match kind_of(position.get("list")) {
            MAIN => (room.main, room.is_pinned) = (order, order != 0 && flag(position.get("is_pinned"))),
            ARCHIVE => room.archive = order,
            _ => {}
        }
    }
    /// Where a chat stands, and what is known of whom it is with.
    fn standing_of(&self, chat: i64) -> Map {
        let Some(it) = self.network.rooms.get(&chat) else { return Map::default() };
        let someone = it.user.and_then(|it| self.network.people.get(&it));
        let is_official = it.user == Some(TELEGRAM) || someone.is_some_and(|it| it.is_bot);
        let is_cold = it.user.is_some() && it.is_cold;
        json!({
            "unlisted": it.is_channel || (it.main == 0 && it.archive == 0), "put_away": it.main == 0 && it.archive != 0,
            "pinned": it.is_pinned, "official": is_official, "cold": is_cold,
            "stranger": is_cold || someone.is_some_and(|it| it.is_contact == Some(false)),
            "mark": someone.map_or("", |it| it.mark), "fleeting": it.is_closed || it.timer > 0,
        })
        .into_map()
    }
    /// A chat has another picture, or none.
    fn photo_is(&mut self, chat: i64, small: Option<&Json>) {
        let Some(room) = self.network.rooms.get_mut(&chat) else { return };
        room.photo = small.and_then(|it| whole(it.get("id")));
        if let Some(photo) = room.photo {
            self.network.pictures.entry(photo).or_default().insert(Whose::Chat(chat));
        }
        self.say_of(chat, "avatar", small.map(content::path).unwrap_or_default());
        self.want_picture(chat);
    }
    /// Brings down the picture of a chat that is in the list.
    fn want_picture(&mut self, chat: i64) {
        let Some(it) = self.network.rooms.get(&chat).filter(|it| !it.is_channel && it.main.max(it.archive) != 0) else { return };
        let has_one = self.account.chat(&chat.to_string()).is_some_and(|it| it.get("avatar").is_some());
        if let Some(photo) = it.photo.filter(|_| !has_one) {
            self.bring_picture(photo);
        }
    }
    fn stands_so(&mut self, chat: i64) {
        self.want_picture(chat);
        let mut line = json!({"ev": "chat", "id": chat.to_string()}).into_map();
        let standing = self.standing_of(chat);
        let is_news = self.account.chat(&chat.to_string()).is_some_and(|had| standing.0.iter().any(|(key, one)| had.get(key) != Some(one)));
        if is_news {
            line.0.extend(standing.0);
            self.hear(line.into());
        }
    }
    fn last_is(&mut self, chat: i64, last: &Json) {
        let Some(room) = self.network.rooms.get_mut(&chat) else { return };
        room.last = whole(last.get("id"));
        let (said, kind, is_event) = if last.map().is_some() { content::line(&self.network, last) } else { Default::default() };
        let kind = kind.map(|it| format!("{it:?}")).unwrap_or_default();
        self.network.rooms.entry(chat).and_modify(|it| it.event = Some(last.clone()).filter(|_| is_event));
        self.hear(json!({
            "ev": "chat", "id": chat.to_string(), "last": seconds(last.get("date")), "snippet": said, "snippet_kind": kind,
            "snippet_mine": flag(last.get("is_outgoing")),
        }));
    }

    /// The person looks at a chat, or at none. A channel's posts come only while one does.
    pub fn watch(&mut self, now: i64, chat: Option<&str>) {
        self.now = now;
        let was = std::mem::replace(&mut self.account.watching, chat.map(Into::into));
        if was.as_deref() != chat && self.account.is_ready() {
            for (op, chat) in [("closeChat", was.as_deref()), ("openChat", chat)] {
                if let Some(chat) = chat.and_then(|it| it.parse::<i64>().ok()) {
                    self.ask(op, json!({"chat_id": chat}), |_, _| {});
                }
            }
        }
        self.settle();
    }
    /// A chat by its number, for something the person asks for now.
    fn number(&mut self, now: i64, chat: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask(now)?;
        chat.parse().map_err(|_| LinkedRefusal::ChatGone)
    }
    pub fn pin(&mut self, now: i64, chat: &str, on: bool) -> Result<i64, LinkedRefusal> {
        let chat = self.number(now, chat)?;
        let line = json!({"chat_list": json!({"@type": MAIN}), "chat_id": chat, "is_pinned": on});
        Ok(self.once("toggleChatIsPinned", line, |_, _, _| {}))
    }
    pub fn archive(&mut self, now: i64, chat: &str, on: bool) -> Result<i64, LinkedRefusal> {
        let chat = self.number(now, chat)?;
        let list = if on { ARCHIVE } else { MAIN };
        Ok(self.once("addChatToList", json!({"chat_id": chat, "chat_list": json!({"@type": list})}), |_, _, _| {}))
    }
    /// Deletes a chat for the account alone, and leaves it where it is a group.
    pub fn delete_chat(&mut self, now: i64, chat: &str) -> Result<i64, LinkedRefusal> {
        let id = self.number(now, chat)?;
        let ticket = self.account.ticket();
        let delete = move |it: &mut Self| {
            it.ask("deleteChatHistory", json!({"chat_id": id, "remove_from_chat_list": true, "revoke": false}), move |it, answer| {
                it.end(ticket, answer, |it, _, _| {
                    it.network.rooms.entry(id).and_modify(|it| (it.main, it.archive) = (0, 0));
                    it.stands_so(id);
                    it.account.delete_chat(&id.to_string());
                });
            });
        };
        if self.network.rooms.get(&id).is_some_and(|it| it.is_group) {
            self.ask("leaveChat", json!({"chat_id": id}), move |it, _| delete(it));
        } else {
            delete(self);
        }
        self.settle();
        Ok(ticket)
    }
}

// --- people

impl Helper<Telegram> {
    fn take_user(&mut self, u: &Json) {
        let Some(id) = whole(u.get("id")) else { return };
        let kind = kind_of(u.get("type"));
        let is = |key: &str| flag(u.get(key)) || flag(at(u, &["verification_status", key]));
        let had = self.network.people.remove(&id).unwrap_or_default();
        let someone = Someone {
            name: full_name(u),
            handle: at(u, &["usernames", "active_usernames"]).and_then(|it| it.list()?.first()).map(|it| word(Some(it))).unwrap_or_default(),
            phone: word(u.get("phone_number")).chars().filter(char::is_ascii_digit).collect(),
            is_contact: u.get("is_contact").and_then(Json::bool),
            is_bot: kind == "userTypeBot",
            is_regular: kind == "userTypeRegular",
            mark: if is("is_scam") {
                "scam"
            } else if is("is_fake") {
                "fake"
            } else {
                ""
            },
            photo: whole(at(u, &["profile_photo", "small", "id"])),
            seen: had.seen,
            emoji: at(u, &["emoji_status", "type", "custom_emoji_id"])
                .or(at(u, &["emoji_status", "custom_emoji_id"]))
                .map(|it| word(Some(it)))
                .unwrap_or_default(),
        };
        let is_renamed = had.name != someone.name;
        let is_other = (&had.handle, &had.phone, had.photo) != (&someone.handle, &someone.phone, someone.photo);
        let mut line = json!({"ev": "name", "id": id.to_string(), "name": someone.name.clone()}).into_map();
        let handle = if !someone.handle.is_empty() { format!("@{}", someone.handle) } else { plus(&someone.phone) };
        line.set("handle", handle);
        line.set("contact", someone.is_contact == Some(true) && !someone.is_bot && id != TELEGRAM);
        // Another picture, or none. It is brought down once somebody is to see it.
        let picture = at(u, &["profile_photo", "small"]).map(content::path).unwrap_or_default();
        put(&mut line, "avatar", Some(picture.clone()).filter(|_| had.photo != someone.photo || !picture.is_empty()));
        if let Some(photo) = someone.photo {
            self.network.pictures.entry(photo).or_default().insert(Whose::Person(id));
        }
        self.network.people.insert(id, someone);
        self.hear(line.into());
        if is_other {
            self.account.is_other(&id.to_string());
        }
        self.is_seen(id, u.get("status").unwrap_or(&Json::Null));
        self.stands_so(id);
        if is_renamed {
            let named: Vec<_> = self.network.rooms.iter().filter_map(|(chat, it)| Some((*chat, it.event.clone()?))).collect();
            named.iter().for_each(|(chat, last)| self.last_is(*chat, last));
        }
    }

    /// Has those of `ids` asked about that aren't known, one after another.
    fn know(&mut self, mut ids: VecDeque<i64>, then: impl FnOnce(&mut Self) + Send + 'static) {
        while let Some(id) = ids.pop_front() {
            if !self.network.people.contains_key(&id) {
                return self.ask("getUser", json!({"user_id": id}), move |it, answer| {
                    if let Ok(user) = answer {
                        it.take_user(&user);
                    }
                    it.know(ids, then);
                });
            }
        }
        then(self);
    }
    fn know_contacts(&mut self) {
        self.ask("getContacts", json!({}), |it, answer| {
            let ids = answer.as_ref().ok().and_then(|it| it.get("user_ids")?.list()).unwrap_or_default().iter().filter_map(|it| whole(Some(it)));
            it.know(ids.collect(), |_| {});
        });
    }
    /// Someone Telegram told of, with their number and their username both.
    pub fn person(&self, who: &str) -> LinkedPerson {
        let known = self.account.someone(who);
        let Some(it) = who.parse().ok().and_then(|it: i64| self.network.people.get(&it)) else { return known };
        let handle = if it.handle.is_empty() { String::new() } else { format!("@{}", it.handle) };
        LinkedPerson { handle, phone: plus(&it.phone), bot: it.is_bot, ..known }
    }

    /// Looks up people by their number, or by a public name.
    pub fn look_up(&mut self, now: i64, query: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask(now)?;
        let query = units::trim(query);
        let name = query.strip_prefix('@').unwrap_or(query).to_owned();
        if query.starts_with('+') {
            let number = phone_number(query).ok_or(LinkedRefusal::Unfit)?;
            let ticket = self.account.ticket();
            self.ask("searchUserByPhoneNumber", json!({"phone_number": number.as_str(), "only_local": false}), move |it, answer| match answer {
                Ok(user) => {
                    it.take_user(&user);
                    it.are_found(ticket, &whole(user.get("id")).into_iter().collect::<Vec<_>>(), &number);
                }
                // Nobody has it.
                Err(Failure::Told(_, 404)) => it.are_found(ticket, &[], ""),
                Err(_) => it.end(ticket, answer, |_, _, _| {}),
            });
            self.settle();
            return Ok(ticket);
        }
        if !(2..=100).contains(&units::length(&name)) {
            return Err(LinkedRefusal::Unfit);
        }
        let ticket = self.account.ticket();
        self.ask("searchPublicChats", json!({"query": name}), move |it, answer| {
            let Ok(said) = answer else { return it.end(ticket, answer, |_, _, _| {}) };
            let mut ids: Vec<i64> = Vec::new();
            for id in said.get("chat_ids").and_then(Json::list).unwrap_or_default().iter().filter_map(|it| whole(Some(it))) {
                if id > 0 && ids.len() < MOST_PEOPLE && !ids.contains(&id) {
                    ids.push(id);
                }
            }
            it.know(ids.iter().copied().collect(), move |it| it.are_found(ticket, &ids, ""));
        });
        self.settle();
        Ok(ticket)
    }
    fn are_found(&mut self, ticket: i64, ids: &[i64], number: &str) {
        let row = |id: &i64| {
            let it = self.network.people.get(id).filter(|it| it.is_regular && *id != TELEGRAM)?;
            Some(json!({"id": id.to_string(), "name": it.name.clone(), "handle": it.handle.clone(), "number": number}))
        };
        let people = found(&Json::List(ids.iter().filter_map(row).collect()), self.account.me_in(""));
        self.account.ended.push(LinkedEnd { people, ..LinkedEnd::of(ticket) });
    }
    pub fn open_chat(&mut self, now: i64, who: &str) -> Result<i64, LinkedRefusal> {
        let who = self.number(now, who)?;
        Ok(self.once("createPrivateChat", json!({"user_id": who, "force": false}), |_, said, end| end.chat = Some(word(said.get("id")))))
    }

    /// Someone's profile, for a card of them: by id, or by username where that is all there is.
    pub fn profile(&mut self, now: i64, who: &str, username: &str) -> Result<i64, LinkedRefusal> {
        self.may_ask(now)?;
        let username = units::trim(username).trim_start_matches('@').to_owned();
        let key = if who.is_empty() { format!("@{}", username.to_lowercase()) } else { who.to_owned() };
        let ticket = self.account.ticket();
        if let Some((_, kept)) = self.network.profiles.get(&key).filter(|it| now.saturating_sub(it.0) < PROFILE_FOR) {
            self.account.ended.push(LinkedEnd { people: vec![kept.clone()], ..LinkedEnd::of(ticket) });
            return Ok(ticket);
        }
        match who.parse() {
            Ok(id) => self.profile_of(ticket, key, id),
            Err(_) if !who.is_empty() || username.is_empty() => return Err(LinkedRefusal::Unfit),
            Err(_) => self.ask("searchPublicChat", json!({"username": username.as_str()}), move |it, answer| match &answer {
                Ok(chat) if kind_of(chat.get("type")) == "chatTypePrivate" => {
                    it.profile_of(ticket, key, whole(at(chat, &["type", "user_id"])).unwrap_or(0))
                }
                _ => it.end(ticket, answer, |_, chat, end| {
                    let id = word(chat.get("id"));
                    let name = word(chat.get("title"));
                    let picture = at(&chat, &["photo", "small"]).map(content::path).filter(|it| !it.is_empty());
                    end.people.push(LinkedPerson { name, handle: format!("@{username}"), picture, ..LinkedPerson::of(&id) });
                }),
            }),
        }
        self.settle();
        Ok(ticket)
    }
    fn profile_of(&mut self, ticket: i64, key: String, id: i64) {
        self.know([id].into(), move |it| {
            if !it.network.people.contains_key(&id) {
                return it.account.ended.push(LinkedEnd { refusal: Some(LinkedRefusal::Unknown), ..LinkedEnd::of(ticket) });
            }
            it.ask("getUserFullInfo", json!({"user_id": id}), move |it, answer| {
                let full = answer.unwrap_or(Json::Null);
                let words = |path: &[&str]| Some(units::trim(&word(at(&full, path))).to_owned()).filter(|it| !it.is_empty());
                let status = words(&["bio", "text"]).or_else(|| words(&["bot_info", "short_description"])).unwrap_or_default();
                it.with_picture(id, move |it| {
                    let done = move |it: &mut Self, emoji: String| {
                        let person = LinkedPerson { status, status_emoji: emoji, ..it.person(&id.to_string()) };
                        for key in [key, person.id.clone(), person.handle.to_lowercase()] {
                            it.network.profiles.insert(key, (it.now, person.clone()));
                        }
                        it.account.ended.push(LinkedEnd { people: vec![person], ..LinkedEnd::of(ticket) });
                    };
                    let emoji = it.network.people.get(&id).map(|it| it.emoji.clone()).unwrap_or_default();
                    let Ok(emoji) = emoji.parse::<i64>() else { return done(it, String::new()) };
                    it.ask("getCustomEmojiStickers", json!({"custom_emoji_ids": vec![Json::from(emoji)]}), move |it, answer| {
                        let emoji = answer.ok().and_then(|it| it.get("stickers")?.list()?.first().map(|it| word(it.get("emoji"))));
                        done(it, emoji.unwrap_or_default());
                    });
                });
            });
        });
    }
    /// Does `then` once someone's picture is here, or could not be had soon.
    fn with_picture(&mut self, who: i64, then: impl FnOnce(&mut Self) + Send + 'static) {
        let Some(photo) = self.picture_wanted(who) else { return then(self) };
        self.ask_within(PICTURE_WITHIN, "downloadFile", download(photo.into(), 8, true), move |it, answer| {
            if let Ok(file) = answer {
                it.take_file(&file);
            }
            then(it);
        });
    }

    // --- whether they are there

    fn is_seen(&mut self, who: i64, status: &Json) {
        let when = |key: &str| whole(status.get(key)).map(|at| at.saturating_mul(SECOND));
        let (online, at, rough) = match kind_of(Some(status)) {
            "userStatusOnline" => (true, when("expires"), None),
            "userStatusOffline" => (false, when("was_online"), None),
            "userStatusRecently" => (false, None, Some(LinkedRough::Recently)),
            "userStatusLastWeek" => (false, None, Some(LinkedRough::Week)),
            "userStatusLastMonth" => (false, None, Some(LinkedRough::Month)),
            _ => return,
        };
        let seen = LinkedSeen { who: who.to_string(), online, at, rough };
        if self.network.people.entry(who).or_default().seen.replace(seen.clone()) != Some(seen) {
            self.network.seen.insert(who);
            self.account.news.presence = true;
        }
    }

    // --- blocking

    fn is_blocked(&mut self, chat: i64, on: bool) {
        let name = word(self.account.chat(&chat.to_string()).and_then(|it| it.get("title")));
        self.network.blocks.push((chat.to_string(), name, on));
    }
    /// Blocks a person on Telegram itself, or no longer.
    pub fn block(&mut self, now: i64, who: &str, on: bool) -> Result<i64, LinkedRefusal> {
        let who = self.number(now, who)?;
        let who = self.network.rooms.get(&who).and_then(|it| it.user).unwrap_or(who);
        if who <= 0 {
            return Err(LinkedRefusal::Unfit);
        }
        let list = if on { json!({"@type": "blockListMain"}) } else { Json::Null };
        Ok(self.once("setMessageSenderBlockList", json!({"sender_id": member(who), "block_list": list}), |_, _, _| {}))
    }
    /// Those blocked there. Where there are more than it says at once, the end has a [`LinkedEnd::next`].
    pub fn blocked(&mut self, now: i64) -> Result<i64, LinkedRefusal> {
        self.may_ask(now)?;
        let line = json!({"block_list": json!({"@type": "blockListMain"}), "offset": 0, "limit": 100});
        Ok(self.once("getBlockedMessageSenders", line, |it, said, end| {
            let senders = said.get("senders").and_then(Json::list).unwrap_or_default();
            let ids = senders.iter().filter_map(|it| whole(it.get("user_id")));
            end.people = ids.map(|id| it.person(&id.to_string())).collect();
            let is_all = whole(said.get("total_count")).unwrap_or(0) <= end.people.len() as i64;
            end.next = if is_all { String::new() } else { end.people.len().to_string() };
        }))
    }
}

fn member(who: i64) -> Json {
    json!({"@type": "messageSenderUser", "user_id": who})
}

// --- files

impl Helper<Telegram> {
    fn bring_picture(&mut self, file: i64) {
        if self.network.asked.insert(file) {
            self.ask("downloadFile", download(file.into(), 1, false), |_, _| {});
        }
    }
    /// Has someone's picture brought down, as they are to be shown.
    pub fn face(&mut self, now: i64, who: &str) {
        self.now = now;
        if let Some(photo) = who.parse().ok().and_then(|it| self.picture_wanted(it)) {
            self.bring_picture(photo);
        }
        self.settle();
    }
    /// The file of someone's picture, where that isn't on this device yet.
    fn picture_wanted(&self, who: i64) -> Option<i64> {
        let photo = self.network.people.get(&who)?.photo;
        photo.filter(|_| self.account.someone(&who.to_string()).picture.is_none())
    }
    fn take_file(&mut self, file: &Json) {
        let (path, Some(id)) = (content::path(file), whole(file.get("id"))) else { return };
        if path.is_empty() {
            return;
        }
        self.account.file_is_here(file_number(&content::pointer(id)), &path);
        // Whoever it was the picture of may have another by now.
        let (is_it, network) = (|photo: Option<i64>| photo == Some(id), &self.network);
        let is_theirs = |whose: &Whose| match whose {
            Whose::Chat(chat) => network.rooms.get(chat).is_some_and(|it| is_it(it.photo)),
            Whose::Person(who) => network.people.get(who).is_some_and(|it| is_it(it.photo)),
        };
        let theirs: Vec<Whose> = network.pictures.get(&id).into_iter().flatten().filter(|it| is_theirs(it)).copied().collect();
        for whose in theirs {
            match whose {
                Whose::Chat(chat) => self.say_of(chat, "avatar", path.as_str()),
                Whose::Person(who) => self.hear(json!({"ev": "name", "id": who.to_string(), "avatar": path.as_str()})),
            }
        }
    }
}

// --- messages

impl Helper<Telegram> {
    fn arrived(&mut self, m: &Json) {
        let chat = whole(m.get("chat_id")).unwrap_or(0);
        let name = chat.to_string();
        let all = self.account.messages_of(&name);
        // One on its way from here comes with the answer to what sent it.
        let is_going = !kind_of(m.get("sending_state")).is_empty() && all.iter().any(|it| it.state() == "sending" && !it.is_named());
        let is_shown = self.account.watching.as_ref() == Some(&name) || !all.is_empty();
        if is_going || (self.network.is_channel(chat) && !is_shown) {
            return;
        }
        let mut line = self.message(m);
        line.set("ev", "message");
        self.hear(line.into());
    }

    /// A message as the account has it.
    fn message(&mut self, m: &Json) -> Map {
        let (chat, id) = (word(m.get("chat_id")), word(m.get("id")));
        let (sender, mine) = (m.get("sender_id").unwrap_or(&Json::Null), flag(m.get("is_outgoing")));
        let from = whole(sender.get("user_id"));
        let it = content::read(&self.network, m.get("content").unwrap_or(&Json::Null), from, mine);
        let is_edited = whole(m.get("edit_date")) > Some(0);
        let mut line = json!({
            "chat": chat, "id": id, "mine": mine, "ts": seconds(m.get("date")), "text": it.text, "event": it.is_event, "media": it.media,
            "for_all": flag(m.get("can_be_deleted_for_all_users")),
            "reactions": content::reactions(m.get("interaction_info").unwrap_or(&Json::Null)), "from": word(sender.get("user_id")),
        })
        .into_map();
        let state = match kind_of(m.get("sending_state")) {
            "messageSendingStatePending" => "sending",
            "messageSendingStateFailed" => "failed",
            _ => "sent",
        };
        line.set("state", state);
        let is_timed = ["self_destruct_in", "auto_delete_in", "ttl"].iter().any(|key| m.get(key).and_then(Json::real) > Some(0.0));
        let is_closed = flag(m.get("has_protected_content")) || m.get("self_destruct_type").is_some_and(|it| !it.is_null());
        line.set("durable_text", !is_timed && !is_closed);
        // A group itself may write, or a channel in one.
        if let (None, Some(by)) = (from, sender.get("chat_id")) {
            let by = word(Some(by));
            let title = word(self.account.chat(&by).and_then(|it| it.get("title")));
            self.hear(json!({"ev": "name", "id": by.clone(), "name": title}));
            line.set("from", by);
        }
        put(&mut line, "entities", Some(it.entities).filter(|it| !it.is_empty()));
        put(&mut line, "edited", Some(true).filter(|_| is_edited));
        if let Some(reply) = m.get("reply_to").filter(|it| kind_of(Some(it)) == "messageReplyToMessage") {
            line.set("quote", json!({"id": word(reply.get("message_id")), "text": word(at(reply, &["quote", "text", "text"]))}));
        }
        for (pointer, path) in it.here {
            self.account.file_is_here(file_number(&pointer), &path);
        }
        line
    }

    /// What is in a message is another than it was: whoever wrote it changed it, or a file of it is gone.
    fn changed(&mut self, chat: &str, id: &str, now: &Json) {
        let Some(had) = self.account.held(chat, id) else { return };
        let (from, mine) = (had.from().parse().ok(), had.mine());
        let it = content::read(&self.network, now, from, mine);
        for (pointer, path) in &it.here {
            self.account.file_is_here(file_number(pointer), path);
        }
        self.hear(json!({
            "ev": "edited", "chat": chat, "target": id, "text": it.text, "media": it.media, "entities": it.entities,
            "event": it.is_event, "was": true,
        }));
    }

    fn send(&mut self, ticket: i64, chat: i64, args: &Map, content: Json) {
        let mut line = json!({"chat_id": chat, "input_message_content": content}).into_map();
        let target = args.get("quote").and_then(|it| it.get("id")?.str()?.parse::<i64>().ok());
        put(&mut line, "reply_to", target.map(|id| json!({"@type": "inputMessageReplyToMessage", "message_id": id})));
        self.ask("sendMessage", line.into(), move |it, answer| {
            let answer = answer.and_then(|m| {
                if kind_of(m.get("sending_state")) == "messageSendingStateFailed" {
                    return Err(Failure::Told(word(at(&m, &["sending_state", "error", "message"])), 0));
                }
                let mut line = it.message(&m);
                let media = line.get("media").and_then(|it| it.list()?.first().cloned());
                put(&mut line, "pointer", media.as_ref().and_then(|it| it.get("pointer").cloned()));
                line.set("media", media);
                Ok(line.into())
            });
            it.answer(ticket, answer);
        });
    }

    fn page(&mut self, ticket: i64, chat: i64, from: i64, mut had: Vec<Json>, left: u32) {
        let line = json!({"chat_id": chat, "from_message_id": from, "offset": 0, "limit": 50, "only_local": false});
        self.ask("getChatHistory", line, move |it, answer| {
            let list = match &answer {
                Ok(said) => said.get("messages").and_then(Json::list).unwrap_or_default().to_vec(),
                Err(_) if had.is_empty() => return it.answer(ticket, answer),
                Err(_) => Vec::new(),
            };
            // They come newest first. There are no more where none come.
            let is_end = answer.is_ok() && list.is_empty();
            let next = list.last().and_then(|it| whole(it.get("id")));
            had.extend(list);
            if let Some(next) = next.filter(|_| left > 1 && had.len() < PAGE) {
                return it.page(ticket, chat, next, had, left - 1);
            }
            let messages: Vec<Json> = had.iter().rev().map(|m| it.message(m).into()).collect();
            it.answer(ticket, Ok(json!({"messages": messages, "more": !is_end})));
        });
    }

    /// Deletes a message for the account alone, on all its devices.
    pub fn delete_here(&mut self, now: i64, chat: &str, id: &str) -> Result<i64, LinkedRefusal> {
        let number = self.number(now, chat)?;
        let message: i64 = id.parse().map_err(|_| LinkedRefusal::MessageGone)?;
        let (chat, id) = (chat.to_owned(), id.to_owned());
        let line = json!({"chat_id": number, "message_ids": vec![Json::from(message)], "revoke": false});
        Ok(self.once("deleteMessages", line, move |it, _, _| it.account.delete_here(&chat, &id)))
    }
}

// --- groups

/// What an administrator may do that the person makes one.
const RIGHTS: [&str; 7] = [
    "can_manage_chat",
    "can_change_info",
    "can_delete_messages",
    "can_invite_users",
    "can_restrict_members",
    "can_pin_messages",
    "can_manage_video_chats",
];

/// What everyone in a group may do, once `change` is made to it.
pub(super) fn permissions(now: &Json, change: &LinkedGroupChange) -> Json {
    let mut all = now.map().cloned().unwrap_or_default();
    all.set("@type", "chatPermissions");
    if let Some(only_admins) = change.admins_write {
        for (_, one) in all.0.iter_mut().filter(|it| it.0.starts_with("can_send_")) {
            *one = (!only_admins).into();
        }
        all.set("can_send_basic_messages", !only_admins);
    }
    put(&mut all, "can_change_info", change.admins_edit.map(|it| !it));
    put(&mut all, "can_invite_users", change.admins_add.map(|it| !it));
    all.into()
}

/// A group, from what the library says of it, of the account in it and of its members.
pub(super) fn group(chat: &Json, mine: &Json, full: &Json) -> LinkedGroup {
    let everyone = |key: &str| at(chat, &["permissions", key]).and_then(Json::bool);
    let owner = kind_of(Some(mine)) == "chatMemberStatusCreator";
    let admin = owner || kind_of(Some(mine)) == "chatMemberStatusAdministrator";
    let right = |key: &str| owner || (admin && flag(at(mine, &["rights", key])));
    LinkedGroup {
        admin,
        timer: whole(chat.get("message_auto_delete_time")).unwrap_or(0),
        description: word(full.get("description")),
        invite_link: at(full, &["invite_link", "invite_link"]).and_then(Json::str).map(Into::into),
        admins_edit: everyone("can_change_info") != Some(true),
        admins_add: everyone("can_invite_users") != Some(true),
        admins_write: everyone("can_send_basic_messages") == Some(false),
        changes: LinkedChanges::All,
        can_edit: right("can_change_info") || everyone("can_change_info") == Some(true),
        can_add: right("can_invite_users") || everyone("can_invite_users") == Some(true),
        can_remove: right("can_restrict_members"),
        can_set_admins: right("can_promote_members"),
        can_set_rules: right("can_restrict_members"),
        ..LinkedGroup::read(&json!({"title": word(chat.get("title"))}).into_map())
    }
}

impl Helper<Telegram> {
    /// A group in full, for the page about it.
    pub fn group_details(&mut self, now: i64, chat: &str) -> Result<i64, LinkedRefusal> {
        let chat = self.number(now, chat)?;
        let ticket = self.account.ticket();
        self.details(ticket, chat);
        self.settle();
        Ok(ticket)
    }
    fn details(&mut self, ticket: i64, id: i64) {
        self.ask("getChat", json!({"chat_id": id}), move |it, answer| {
            let Ok(chat) = answer else { return it.end(ticket, answer, |_, _, _| {}) };
            let is_basic = kind_of(chat.get("type")) == "chatTypeBasicGroup";
            let is_super = kind_of(chat.get("type")) == "chatTypeSupergroup" && !flag(at(&chat, &["type", "is_channel"]));
            if !is_basic && !is_super {
                return it.account.ended.push(LinkedEnd { refusal: Some(LinkedRefusal::ChatGone), ..LinkedEnd::of(ticket) });
            }
            let me = it.account.me_in("").and_then(|it| it.parse().ok()).unwrap_or(0);
            it.ask("getChatMember", json!({"chat_id": id, "member_id": member(me)}), move |it, answer| {
                let mine = answer.ok().and_then(|it| it.get("status").cloned()).unwrap_or(Json::Null);
                let key = if is_basic { "basic_group_id" } else { "supergroup_id" };
                let which = with(json!({}), key, at(&chat, &["type", key]).cloned());
                let op = if is_basic { "getBasicGroupFullInfo" } else { "getSupergroupFullInfo" };
                it.ask(op, which.clone(), move |it, answer| {
                    let full = answer.unwrap_or(Json::Null);
                    if is_basic {
                        return it.members_are(ticket, id, group(&chat, &mine, &full), full.get("members"), None);
                    }
                    let filter = json!({"@type": "supergroupMembersFilterRecent"});
                    let line = with(with(with(which, "filter", filter), "offset", 0), "limit", 200);
                    it.ask("getSupergroupMembers", line, move |it, answer| {
                        let got = answer.unwrap_or(Json::Null);
                        let count = whole(got.get("total_count")).or(whole(full.get("member_count")));
                        it.members_are(ticket, id, group(&chat, &mine, &full), got.get("members"), count);
                    });
                });
            });
        });
    }
    fn members_are(&mut self, ticket: i64, chat: i64, mut group: LinkedGroup, members: Option<&Json>, count: Option<i64>) {
        let one = |it: &Json| {
            let status = kind_of(it.get("status")).to_owned();
            let is_in = !["chatMemberStatusLeft", "chatMemberStatusBanned"].contains(&status.as_str());
            whole(at(it, &["member_id", "user_id"])).filter(|_| is_in).map(|who| (who, status))
        };
        let all: Vec<(i64, String)> = members.and_then(Json::list).unwrap_or_default().iter().filter_map(one).collect();
        self.know(all.iter().map(|it| it.0).collect(), move |it| {
            for (who, status) in &all {
                let owner = status == "chatMemberStatusCreator";
                let admin = owner || status == "chatMemberStatusAdministrator";
                group.people.push(LinkedPerson { admin, owner, ..it.person(&who.to_string()) });
            }
            group.me = it.account.me_in("").unwrap_or_default().into();
            group.picture = it.account.chat(&chat.to_string()).and_then(|it| Some(it.get("avatar")?.str()?.into()));
            group.members = count.filter(|it| *it > all.len() as i64).and_then(|it| it.try_into().ok());
            it.account.ended.push(LinkedEnd { group: Some(group), ..LinkedEnd::of(ticket) });
        });
    }

    /// Changes a group, one thing after another, until one of them is refused. Its end has the group as it is then, or none
    /// where the account left it.
    pub fn change_group(&mut self, now: i64, chat: &str, change: &LinkedGroupChange) -> Result<i64, LinkedRefusal> {
        let id = self.number(now, chat)?;
        let ticket = self.account.ticket();
        let mut steps: VecDeque<(&'static str, Json)> = VecDeque::new();
        let mut add = |op, key, one: Json| steps.push_back((op, with(json!({"chat_id": id}), key, one)));
        let trimmed = |it: &str| Json::from(units::trim(it));
        if change.leave {
            self.ask("leaveChat", json!({"chat_id": id}), move |it, answer| it.end(ticket, answer, |_, _, _| {}));
            self.settle();
            return Ok(ticket);
        }
        change.title.iter().for_each(|it| add("setChatTitle", "title", trimmed(it)));
        change.description.iter().for_each(|it| add("setChatDescription", "description", trimmed(it)));
        if let Some(path) = &change.picture {
            let photo = json!({"@type": "inputChatPhotoStatic", "photo": content::local_file(path)});
            add("setChatPhoto", "photo", if path.is_empty() { Json::Null } else { photo });
        }
        change.timer.iter().for_each(|it| add("setChatMessageAutoDeleteTime", "message_auto_delete_time", (*it).into()));
        let ids = |all: &[String]| all.iter().filter_map(|it| it.parse::<i64>().ok()).collect::<Vec<_>>();
        for who in ids(&change.add) {
            steps.push_back(("addChatMember", json!({"chat_id": id, "user_id": who, "forward_limit": 100})));
        }
        let rights = RIGHTS.iter().map(|key| ((*key).to_owned(), true.into())).chain([("can_promote_members".into(), false.into())]);
        let rights = Json::Map(Map([("@type".into(), "chatAdministratorRights".into())].into_iter().chain(rights).collect()));
        let admin = json!({"@type": "chatMemberStatusAdministrator", "custom_title": "", "can_be_edited": true, "rights": rights});
        let becomes = |status: &str| json!({"@type": status});
        for (all, status) in
            [(&change.remove, becomes("chatMemberStatusLeft")), (&change.admin, admin), (&change.unadmin, becomes("chatMemberStatusMember"))]
        {
            for who in ids(all) {
                steps.push_back(("setChatMemberStatus", json!({"chat_id": id, "member_id": member(who), "status": status.clone()})));
            }
        }
        let has_rules = change.admins_write.is_some() || change.admins_edit.is_some() || change.admins_add.is_some();
        self.change(ticket, id, steps, Some(change.clone()).filter(|_| has_rules));
        self.settle();
        Ok(ticket)
    }
    fn change(&mut self, ticket: i64, id: i64, mut steps: VecDeque<(&'static str, Json)>, rules: Option<LinkedGroupChange>) {
        if let Some((op, line)) = steps.pop_front() {
            self.ask(op, line, move |it, answer| match answer {
                Ok(_) => it.change(ticket, id, steps, rules),
                Err(_) => it.end(ticket, answer, |_, _, _| {}),
            });
        } else if let Some(rules) = rules {
            // What everyone may do is said as a whole, so it is asked for first.
            self.ask("getChat", json!({"chat_id": id}), move |it, answer| {
                let Ok(chat) = answer else { return it.end(ticket, answer, |_, _, _| {}) };
                let all = permissions(chat.get("permissions").unwrap_or(&Json::Null), &rules);
                it.change(ticket, id, [("setChatPermissions", json!({"chat_id": id, "permissions": all}))].into(), None);
            });
        } else {
            self.details(ticket, id);
        }
    }
}
