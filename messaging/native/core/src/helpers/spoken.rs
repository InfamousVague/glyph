//! The helper of an account that runs, of whichever network it is.
use super::accounts::Accounts;
use super::matrix::Matrix;
use super::signal::Signal;
use super::telegram::{LinkedClient, LinkedSeen, Telegram};
use super::whatsapp::WhatsApp;
use super::*;

/// The ticket of what a person asked for, or none where that is done already.
type Asked = Result<Option<i64>, LinkedRefusal>;

pub enum Spoken {
    Cookies(Box<Helper<Accounts>>),
    Signal(Box<Helper<Signal>>),
    WhatsApp(Box<Helper<WhatsApp>>),
    Matrix(Box<Helper<Matrix>>),
    Telegram(Box<Helper<Telegram>>),
}

/// Does the same with a helper of any network.
macro_rules! each {
    ($of:expr, $it:ident => $what:expr) => {
        match $of {
            Spoken::Cookies($it) => $what,
            Spoken::Signal($it) => $what,
            Spoken::WhatsApp($it) => $what,
            Spoken::Matrix($it) => $what,
            Spoken::Telegram($it) => $what,
        }
    };
}

impl Spoken {
    /// The helper that speaks for `account`. `is_leaving`: it was signed out of, and no helper has heard of that yet.
    pub fn of(account: Account, client: Option<LinkedClient>, is_leaving: bool) -> Self {
        fn new<N: Network>(network: N, account: Account, is_leaving: bool) -> Box<Helper<N>> {
            Box::new(Helper::new(network, account, if is_leaving { "waits" } else { "" }))
        }
        match account.service {
            LinkedService::Signal => Self::Signal(new(Signal::default(), account, is_leaving)),
            LinkedService::WhatsApp => Self::WhatsApp(new(WhatsApp::default(), account, is_leaving)),
            LinkedService::Matrix => Self::Matrix(new(Matrix::default(), account, is_leaving)),
            LinkedService::Telegram => Self::Telegram(new(Telegram::new(client), account, is_leaving)),
            _ => Self::Cookies(new(Accounts::default(), account, is_leaving)),
        }
    }

    pub fn account(&self) -> &Account {
        each!(self, it => &it.account)
    }
    pub fn account_mut(&mut self) -> &mut Account {
        each!(self, it => &mut it.account)
    }
    pub fn signing(&self) -> Option<&LinkedSigning> {
        each!(self, it => it.signing.as_ref())
    }
    pub fn stage(&self) -> LinkedStage {
        let none = LinkedStage {
            step: None,
            code_by: None,
            code_to: String::new(),
            hint: String::new(),
            waits: false,
            lists: false,
            closed: false,
            plain_server: None,
            verified: false,
        };
        match self {
            Self::Telegram(it) => {
                let Telegram { step, code_by, code_to, hint, is_closed, .. } = &it.network;
                let (waits, lists, closed) = (it.network.is_giving(), it.network.is_listing, *is_closed);
                LinkedStage { step: *step, code_by: *code_by, code_to: code_to.clone(), hint: hint.clone(), waits, lists, closed, ..none }
            }
            Self::Matrix(it) => LinkedStage { plain_server: it.network.plain_server.clone(), verified: it.network.verified, ..none },
            _ => none,
        }
    }
    pub fn trouble(&self) -> Option<LinkedTrouble> {
        each!(self, it => it.trouble)
    }
    /// Whether a sign-out has yet to be told.
    pub fn is_leaving(&self) -> bool {
        each!(self, it => it.program.sign_out_waits)
    }
    pub fn is_busy(&self) -> bool {
        each!(self, it => it.is_busy())
    }

    /// None if the file made no sense, false if this account already has it.
    pub fn read_old(&mut self, now: i64, text: &str) -> Option<bool> {
        match self {
            Self::Matrix(it) => it.read_old(now, text).then_some(true),
            it => it.account_mut().read_old_file(text),
        }
    }

    pub fn started(&mut self, now: i64) {
        each!(self, it => it.started(now, None));
    }
    /// The program wrote this line.
    pub fn came(&mut self, now: i64, line: &str) {
        each!(self, it => {
            it.came(now, line.as_bytes());
            it.came(now, b"\n");
        });
    }
    pub fn ended(&mut self, now: i64) {
        each!(self, it => it.ended(now, false));
    }
    pub fn tick(&mut self, now: i64) {
        each!(self, it => it.tick(now));
    }
    pub fn wake(&self) -> Option<i64> {
        each!(self, it => it.wake())
    }
    pub fn sign_out(&mut self, now: i64) -> i64 {
        each!(self, it => it.sign_out(now))
    }
    pub fn ping(&mut self, now: i64, number: u32, by_hand: bool) {
        each!(self, it => it.ping(now, number, by_hand));
    }
    /// Has what the account asks for asked now.
    pub fn go_on(&mut self, now: i64) {
        each!(self, it => {
            it.now = now;
            it.settle();
        });
    }

    pub fn lines(&mut self) -> Vec<Zeroizing<String>> {
        each!(self, it => it.lines())
    }
    /// What it said of its connection since the last time.
    pub fn up(&mut self) -> Option<bool> {
        each!(self, it => it.up.take())
    }
    pub fn pinged(&mut self) -> Vec<(u32, Option<Answer>)> {
        each!(self, it => std::mem::take(&mut it.pinged))
    }

    // --- what each network has its own way for

    /// The chat on screen, or none.
    pub fn watch(&mut self, now: i64, chat: Option<&str>) {
        match self {
            Self::Telegram(it) => it.watch(now, chat),
            it => it.account_mut().watching = chat.map(Into::into),
        }
    }
    /// Someone's picture is wanted, as they are on screen.
    pub fn want_face(&mut self, now: i64, who: &str, workspace: Option<&str>) {
        match self {
            Self::Telegram(it) => it.face(now, who),
            it => it.account_mut().want_face(now, who, workspace),
        }
    }
    /// Someone, by all that is known of them.
    pub fn person(&self, who: &str) -> LinkedPerson {
        match self {
            Self::Telegram(it) => it.person(who),
            it => it.account().someone(who),
        }
    }
    /// Takes a message back for everyone, or lets go of it for the account alone.
    pub fn delete(&mut self, now: i64, chat: &str, id: &str, everyone: bool) -> Asked {
        match self {
            it if everyone => it.account_mut().delete(chat, id).map(Some),
            Self::Telegram(it) => it.delete_here(now, chat, id).map(Some),
            it => {
                it.account_mut().delete_here(chat, id);
                Ok(None)
            }
        }
    }
    pub fn delete_chat(&mut self, now: i64, chat: &str) -> Asked {
        if let Self::Telegram(it) = self {
            return it.delete_chat(now, chat).map(Some);
        }
        self.account_mut().delete_chat(chat);
        Ok(None)
    }
    pub fn join(&mut self, now: i64, chat: &str) -> Asked {
        match self {
            Self::Matrix(it) => it.accept(now, chat),
            it => it.account_mut().join(chat),
        }
        .map(Some)
    }
    pub fn leave(&mut self, now: i64, chat: &str) -> Asked {
        match self {
            Self::Matrix(it) => it.leave(now, chat),
            it => it.account_mut().leave(chat),
        }
        .map(Some)
    }

    // --- people and groups

    /// The chat with someone called `name`.
    pub fn open_chat(&mut self, now: i64, workspace: Option<&str>, who: &str, name: &str) -> Asked {
        match self {
            Self::Cookies(it) => it.account.open_direct(workspace, who, name),
            Self::Signal(it) => it.open_chat(now, who),
            Self::WhatsApp(it) => it.open_chat(now, who),
            Self::Matrix(it) => it.open_chat(now, who, name),
            Self::Telegram(it) => it.open_chat(now, who),
        }
        .map(Some)
    }
    pub fn profile(&mut self, now: i64, workspace: &str, who: &str, username: &str) -> Asked {
        match self {
            Self::Signal(it) => it.profile(now, who),
            Self::Telegram(it) => it.profile(now, who, username),
            it => it.account_mut().profile(workspace, who),
        }
        .map(Some)
    }
    /// Looks up people in the service's own directory.
    pub fn look_up(&mut self, now: i64, query: &str) -> Asked {
        match self {
            Self::Cookies(_) => Err(LinkedRefusal::Unknown),
            Self::Signal(it) => it.look_up(now, query),
            Self::WhatsApp(it) => it.look_up(now, query),
            Self::Matrix(it) => it.look_up(now, query),
            Self::Telegram(it) => it.look_up(now, query),
        }
        .map(Some)
    }
    pub fn block(&mut self, now: i64, who: &str, on: bool) -> Asked {
        match self {
            Self::Cookies(_) | Self::Matrix(_) => Err(LinkedRefusal::Unknown),
            Self::Signal(it) => it.block(now, who, on),
            Self::WhatsApp(it) => it.block(now, who, on),
            Self::Telegram(it) => it.block(now, who, on),
        }
        .map(Some)
    }
    pub fn blocked(&mut self, now: i64) -> Asked {
        match self {
            Self::Cookies(_) | Self::Matrix(_) => Err(LinkedRefusal::Unknown),
            Self::Signal(it) => it.blocked(now),
            Self::WhatsApp(it) => it.blocked(now),
            Self::Telegram(it) => it.blocked(now),
        }
        .map(Some)
    }
    pub fn group(&mut self, now: i64, chat: &str) -> Asked {
        match self {
            Self::Cookies(_) => Err(LinkedRefusal::Unknown),
            Self::Signal(it) => it.group_details(now, chat),
            Self::WhatsApp(it) => it.group_details(now, chat),
            Self::Matrix(it) => it.group_details(chat),
            Self::Telegram(it) => it.group_details(now, chat),
        }
        .map(Some)
    }
    pub fn change_group(&mut self, now: i64, chat: &str, change: &LinkedGroupChange) -> Asked {
        match self {
            Self::Signal(it) => it.change_group(now, chat, change),
            Self::Telegram(it) => it.change_group(now, chat, change),
            Self::Matrix(it) if change.leave => it.leave(now, chat),
            _ => Err(LinkedRefusal::Unknown),
        }
        .map(Some)
    }

    /// Everyone of whom it is known whether they are there, and those of them who came or went since the last time.
    pub fn seen(&self) -> Vec<LinkedSeen> {
        if let Self::Telegram(it) = self { it.network.seen() } else { Vec::new() }
    }
    pub fn came_or_went(&mut self) -> Vec<LinkedSeen> {
        if let Self::Telegram(it) = self { it.network.came_or_went() } else { Vec::new() }
    }
    /// Who was blocked at the network itself since the last time, or no longer is: their id, their name, and whether.
    pub fn blocks(&mut self) -> Vec<(String, String, bool)> {
        if let Self::Telegram(it) = self { std::mem::take(&mut it.network.blocks) } else { Vec::new() }
    }

    // --- what the account has no part in

    /// Whether the last line said something new.
    pub fn has_news(&self) -> bool {
        if let Self::Cookies(it) = self { it.network.is_news } else { self.account().news != Default::default() }
    }
    /// What it said of a call or of a server that is copied.
    pub fn others(&mut self) -> Vec<Map> {
        if let Self::Cookies(it) = self { std::mem::take(&mut it.network.other) } else { Vec::new() }
    }
    /// What was answered to [`Helper::ask_for`], by its tickets.
    pub fn answers(&mut self) -> Vec<(i64, Result<Json, String>)> {
        if let Self::Cookies(it) = self { std::mem::take(&mut it.network.answers) } else { Vec::new() }
    }
}
