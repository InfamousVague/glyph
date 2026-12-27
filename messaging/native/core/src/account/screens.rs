//! The steps a person sees while making, opening or replacing an account. The
//! entry itself owns the words, password and key. A page knows none of them.
use super::{entry, install, profile, words};
use crate::running::{Core, Engine};
use crate::signed::{is_username, tidy_username};
use crate::start::host::{SignupCode, signup_code};
use crate::text::units;
use crate::time::DAY;
use crate::{calls, names, wire};
use std::collections::HashSet;
use unicode_segmentation::UnicodeSegmentation;

const MIN_PASSWORD: usize = 10;

names! {
    pub enum SignupImage { Local, Remote, Decode, Omit }
    pub enum EntryPage {
        Welcome, Create, WriteWords, CheckWords, Credentials, PhoneNumber, VerifyCode, Approval,
        RecoveryWords, NewPassword, DifferentIdentity, StartOver, CheckPin, CheckPassword,
        Progress, Restart, SignOut, DeleteAccount, Done
    }
    /// Actions of the person, or the outcome of a request.
    pub enum EntryEvent {
        Back, Submit, Skip, ShowWords, AskDevice, Resend, Claimed, Referred, Created, Failed,
        CredentialsRejected, NeedsNumber, CodeSent, CodeAutomatic, NeedsApproval, Approved, Refused,
        NoAnswer, NeedsPassword, Different, Confirmed, Opened, Restart, PinRequired, PasswordRequired, Authenticated, Underway
    }
    pub enum EntryAction {
        None, Leave, Claim, Refer, Make, Remind, SignIn, SendCode, Verify, Ask, Wait, ReadWords,
        CheckIdentity, Finish, Authenticate, CheckPin, CheckPassword, Replace, SignOut, DeleteAccount, BackedUp
    }
}

wire! {
    pub struct EntryPageStep {
        pub page: EntryPage,
        pub action: EntryAction,
        /// The next answer must name the same step.
        pub ticket: u32,
        pub problem: String,
        pub automatic: bool,
    }
    /// Only the length in UTF-16 code units is needed to check a new password.
    pub struct WelcomeInput<'a> {
        pub typed: &'a str,
        pub password_units: u32,
        pub referral: &'a str,
        pub browser: bool,
        pub store: bool,
    }
    pub struct WelcomeAttempt {
        pub username: Option<String>,
        pub password: bool,
        pub short_password: bool,
        pub code: Option<SignupCode>,
    }
    pub struct WelcomeReferral {
        pub accepted: Option<String>,
        pub event: EntryEvent,
    }
    pub struct WelcomeCallsign<'a> {
        pub made: bool,
        pub ended: bool,
        pub signed_in: bool,
        pub username: Option<&'a str>,
        pub claimed: &'a str,
    }
    pub struct SignupRead {
        pub keep: Option<u32>,
        pub wait: Option<u32>,
    }
    pub struct SignupPhoto {
        pub connect: u32,
        pub wait: u32,
        pub most: u32,
        pub status: u32,
    }
    pub struct SignupProfile {
        pub name: String,
        pub username: String,
        pub status: String,
        pub bio: String,
    }
    pub struct AccountOptions {
        pub show_address: bool,
        pub show_username: bool,
        pub scan: bool,
        pub delete: bool,
        pub update_backup: bool,
        pub scope: String,
        pub offers_erase: bool,
        pub erase_on_exit: bool,
    }
    pub struct EntrySetupState<'a> {
        pub kept: &'a str,
        pub computer: bool,
        pub browser: bool,
        pub named: bool,
        pub ended: bool,
        pub locked: bool,
        pub in_call: bool,
        pub current: bool,
    }
    pub struct PairPage {
        pub poll: u32,
        pub page: String,
        pub cancel: bool,
        pub shown: bool,
        pub modes: Vec<String>,
    }
}

#[derive(Default)]
pub struct Entry {
    next: u32,
    session: u32,
    step: Option<EntryPageStep>,
    /// The page to return to when a request is refused.
    previous: Option<EntryPage>,
    referral: bool,
    password: bool,
    made: bool,
    replacing: bool,
}
impl Engine for Entry {}

calls! {
    now {
        /// What Settings can offer for this account and this device.
        pub fn account_options(system: &str, store: bool, keeps_words: bool, browser: bool, standalone: bool, paired: bool, follows: bool) -> AccountOptions {
            AccountOptions {
                show_address: !store, show_username: !follows, scan: system == "android" && keeps_words && !paired,
                delete: system == "ios" && keeps_words && !paired, update_backup: !keeps_words,
                offers_erase: standalone && !browser, erase_on_exit: browser,
                scope: if browser {"browser"} else if standalone {"standalone"} else if paired {"paired"} else {"phone"}.into(),
            }
        }
        /// Which proof is required to show recovery words, list devices, list this
        /// device again, or change the backup.
        pub fn account_proof(page: &str, keeps_words: bool, no_password: bool, has_keys: bool) -> String {
            match page {
                "devices" if keeps_words || has_keys => "list",
                "words" if no_password => "show",
                "listAgain" if keeps_words => "restore",
                "password" if no_password => "set",
                "password" => "change",
                "words" | "devices" | "listAgain" | "backup" => "check",
                _ => "cancel",
            }.into()
        }
        /// Where a picture may be fetched, and the limits for one download.
        pub fn entry_photo(scheme: &str) -> Option<SignupPhoto> {
            (scheme == "https").then_some(SignupPhoto {connect:10_000,wait:20_000,most:8*1024*1024,status:200})
        }
        /// Read a local picture first. An empty file is a result, unlike a missing file.
        pub fn entry_picture(path: Option<&str>, url: Option<&str>, tried: Option<SignupImage>, bytes: Option<i64>) -> SignupImage {
            use SignupImage::*;
            match bytes {
                Some(n) if n > 0 => Decode,
                Some(_) => Omit,
                None if tried.is_none() && path.is_some_and(|s| !s.is_empty()) => Local,
                None if matches!(tried, None | Some(Local)) && url.is_some_and(|s| !s.is_empty()) => Remote,
                None => Omit,
            }
        }
        /// A reply without a name can still supply the username and bio. Retain it over
        /// a failed read. The host checks the live connection after each requested wait.
        pub fn entry_profile_read(replies: Vec<Option<bool>>) -> SignupRead {
            let keep = replies.iter().rposition(Option::is_some);
            let named = keep.is_some_and(|i| replies[i] == Some(true));
            let wait = (!named && replies.len() < 4).then_some(if replies.is_empty() { 0 } else { 2000 });
            SignupRead { keep: keep.map(|i| i as u32), wait }
        }
        /// The code both devices compare when approving a request by password.
        pub fn entry_comparison(request: &str, by: &str) -> String {
            entry::code_of(request,by)
        }
        /// Without locally kept recovery words the password is needed to sign in again.
        pub fn entry_ask_password(browser: bool) -> bool {
            !install::account_keeps_words(browser)
        }
        /// Validate before claiming. Use the same password requirement during creation, even if
        /// the claim itself replaced the welcome page. A bad username is reported first.
        pub fn entry_signup(input: WelcomeInput) -> WelcomeAttempt {
            let username = entry_name(input.typed);
            let password = entry_ask_password(input.browser);
            let short_password = username.is_some() && password && (input.password_units as usize) < MIN_PASSWORD;
            WelcomeAttempt { username, password, short_password, code: signup_code(input.referral, input.store) }
        }
        /// A profile already named while the relay was answering keeps that exact name.
        pub fn entry_claimed_name(claimed: &str, display: &str) -> Option<String> {
            display.is_empty().then(|| claimed.to_owned())
        }
        /// A failed referral never cancels a successful username claim.
        pub fn entry_referral(success: Option<bool>, accepted: Option<String>) -> WelcomeReferral {
            if success == Some(true) {
                WelcomeReferral { accepted, event: EntryEvent::Referred }
            } else {
                WelcomeReferral { accepted: None, event: EntryEvent::Failed }
            }
        }
        /// After leaving the welcome page an account may have ended or changed underneath it.
        pub fn entry_callsign(state: WelcomeCallsign) -> bool {
            state.made && !state.ended && state.signed_in && state.username == Some(state.claimed)
        }
        /// The account name, or nothing if it cannot be claimed.
        pub fn entry_name(typed: &str) -> Option<String> {
            let name = tidy_username(typed);
            is_username(&name).then_some(name)
        }
        /// Whether the password and its confirmation can be used for a new backup.
        pub fn entry_password(password: &str, again: Option<&str>) -> Option<String> {
            if units::length(password) < MIN_PASSWORD { Some("short".into()) }
            else if again.is_some_and(|other| other != password) { Some("different".into()) }
            else { None }
        }
        /// Checks only what the sign-in form can check before asking the account.
        pub fn entry_credentials(name: &str, password_empty: bool, verify: bool, code: &str) -> Option<String> {
            if !is_username(name) { Some("username".into()) }
            else if password_empty { Some("missing".into()) }
            else if verify && (!(4..=10).contains(&code.len()) || !code.bytes().all(|c| c.is_ascii_digit())) { Some("code".into()) }
            else { None }
        }
        /// A number with its country code for a relay that still asks the person for it.
        pub fn entry_number(typed: &str) -> Option<String> {
            profile::accounts::number(typed)
        }
        /// Whether the phone and this computer would become different identities, and whether the account also differs.
        pub fn entry_identity(paired: bool, changes: bool, address: &str, phone: Option<&str>) -> String {
            if !paired || !changes { "" }
            else if phone.is_some_and(|other| !other.eq_ignore_ascii_case(address)) { "account" }
            else { "identity" }.into()
        }
        /// Which of the typed words, if any, is not in the list. No words appear in the answer.
        pub fn entry_word_error(typed: Vec<&str>) -> i32 {
            if let Some(index) = typed.iter().position(|word| word.is_empty() || !words::strange(word).is_empty()) {
                index as i32
            } else if !matches!(typed.len(),12 | 24) { -2 } else { -1 }
        }
        /// The three positions asked for in the written check, in increasing order.
        pub fn entry_ask_words(shuffled: Vec<u32>) -> Vec<u32> {
            if shuffled.len() != 12 || shuffled.iter().any(|n| *n >= 12) || shuffled.iter().collect::<HashSet<_>>().len() != 12 { return vec![]; }
            let mut places = shuffled[..3].to_vec();
            places.sort_unstable();
            places
        }
        /// The next chip may have been pressed twice before the page could redraw.
        pub fn entry_chip(tapped: Vec<u32>, index: u32, matches: bool) -> String {
            if tapped.len() >= 12 || index >= 12 || tapped.contains(&index) { "ignore" }
            else if matches { "take" }
            else { "wrong" }.into()
        }
        /// Three typed answers or twelve taps. Reusing a chip is not a second word.
        pub fn entry_words_match(draft: Vec<&str>, positions: Vec<u32>, answers: Vec<&str>, typed: bool) -> bool {
            let count = if typed { 3 } else { 12 };
            draft.len() == 12 && positions.len() == count && answers.len() == count &&
                positions.iter().all(|n| *n < 12) && positions.iter().collect::<HashSet<_>>().len() == count &&
                answers.iter().enumerate().all(|(i,word)| {
                    if typed { units::trim(word).to_lowercase() == draft[positions[i] as usize] } else { *word == draft[i] }
                })
        }
        /// The reminder returns fifteen days after creating a passwordless account or pressing Later.
        pub fn entry_remind_at(now: i64) -> i64 {
            now.saturating_add(15 * DAY)
        }
        pub fn entry_reminder(now: i64, at: &str, no_password: bool, backed_up: bool) -> bool {
            no_password && !backed_up && units::integer(at).is_none_or(|t| now >= t)
        }
        /// Whether a move may still be contested here.
        pub fn entry_may_contest(now: i64, moved: i64, keeps_words: bool) -> bool {
            keeps_words && now.saturating_sub(moved) < DAY
        }
        /// What to do with the computer's first setup, without displacing a call, a prompt or another page.
        pub fn entry_setup(state: EntrySetupState<'_>) -> String {
            let EntrySetupState { kept, computer, browser, named, ended, locked, in_call, current } = state;
            if kept.is_empty() && computer && !browser { "due" }
            else if kept == "due" && named && !ended && !locked && !in_call && current { "show" }
            else { "" }.into()
        }
        /// The networks still to connect after the last page of setup.
        pub fn entry_connect(picked: Vec<String>, connected: Vec<&str>, finished: bool) -> Vec<String> {
            let connected: HashSet<_> = connected.into_iter().collect();
            picked.into_iter().filter(|id| finished && !connected.contains(id.as_str())).collect()
        }
        pub fn entry_sources(discord: bool, telegram: bool, signal: bool) -> Vec<String> {
            [("discord",discord),("telegram",telegram),("signal",signal)].into_iter()
                .filter(|&(_, offered)| offered).map(|(id, _)| id.into()).collect()
        }
        /// A starting profile made from another account's own public fields.
        pub fn entry_profile(source: &str, name: &str, handle: &str, status: &str, bio: &str) -> SignupProfile {
            profile_from(source,name,handle,status,bio)
        }
        /// A pairing offer is always put to the person first.
        pub fn entry_pair(phase: &str, offered: bool, accepted: bool, relay: &str) -> PairPage {
            let page = match phase {
                "waiting" | "code" | "done" | "failed" => phase,
                _ if offered && !accepted => "ask",
                _ => "start",
            };
            let modes = if units::trim(relay).is_empty() { vec!["local".into()] } else { vec!["both".into(),"local".into(),"relay".into()] };
            PairPage {poll:5_000,page:page.into(),cancel:matches!(phase,"waiting"|"code"),shown:matches!(phase,"failed"|"done"),modes}
        }
    }
    turn {
        /// Starts a page. A fresh session makes late answers for a closed screen harmless.
        pub fn entry_begin(core: &mut Core, session: u32, page: EntryPage, referral: bool, password: bool, made: bool) -> EntryPageStep {
            let next = core.entry_page.next.wrapping_add(1);
            let action = if page == EntryPage::Approval { EntryAction::Wait } else { EntryAction::None };
            let step = EntryPageStep {page, action, ticket:next, problem:String::new(), automatic:false};
            *core.entry_page = Entry {session, next, step:Some(step.clone()), previous:None, referral, password, made, replacing:page == EntryPage::StartOver};
            step
        }
        /// The outcome for the page that asked. None for stale or out-of-order answers.
        pub fn entry_advance(core: &mut Core, session: u32, ticket: u32, event: EntryEvent) -> Option<EntryPageStep> {
            core.entry_page.advance(session,ticket,event)
        }
        pub fn entry_closed(core: &mut Core, session: u32) {
            if core.entry_page.session == session { core.entry_page.step = None; }
        }
    }
    watch {
        pub fn entry_page(core: &Core, session: u32) -> Option<EntryPageStep> {
            (core.entry_page.session == session).then(|| core.entry_page.step.clone()).flatten()
        }
    }
}

impl Entry {
    fn advance(&mut self, session: u32, ticket: u32, event: EntryEvent) -> Option<EntryPageStep> {
        use EntryAction as A;
        use EntryEvent as E;
        use EntryPage as P;
        let old = self.step.as_ref()?;
        if session != self.session || old.ticket != ticket {
            return None;
        }
        let (page, action) = (old.page, old.action);
        let mut automatic = old.automatic;
        let mut problem = "";
        let (page, action) = match (page, action, event) {
            (P::Approval, _, E::Back) => (self.previous.take().unwrap_or(P::Credentials), A::None),
            (P::PhoneNumber | P::VerifyCode, A::None, E::Back) => (P::Credentials, A::None),
            (P::DifferentIdentity, _, E::Back) => (self.previous.take().unwrap_or(P::Credentials), A::None),
            (P::CheckWords, A::None, E::Back) => (P::WriteWords, A::None),
            (_, A::None, E::Back) => (page, A::Leave),
            (P::SignOut, A::None, E::Confirmed) => (page, A::SignOut),
            (P::DeleteAccount, A::None, E::Confirmed) => (page, A::DeleteAccount),
            (P::Welcome, A::None, E::Submit) => (page, A::Claim),
            (P::Welcome, A::Claim, E::Claimed) => (page, if self.referral { A::Refer } else { A::Make }),
            (P::Welcome, A::Refer, E::Referred | E::Failed) => (page, A::Make),
            (P::Welcome, A::Make, E::Created) => (P::Done, if self.password { A::None } else { A::Remind }),
            (P::Welcome, A::Make, E::Failed) => {
                problem = "account";
                (P::Done, A::None)
            }
            (P::Create, A::None, E::Submit) => (P::WriteWords, A::None),
            (P::WriteWords, A::None, E::Submit) if self.made => (P::Done, A::BackedUp),
            (P::WriteWords, A::None, E::Submit) => (P::CheckWords, A::None),
            (P::WriteWords | P::CheckWords, A::None, E::Skip) if !self.replacing => {
                if self.made {
                    (P::Done, A::Leave)
                } else {
                    (page, A::Make)
                }
            }
            (P::CheckWords, A::None, E::Submit) if self.replacing => (P::NewPassword, A::None),
            (P::CheckWords, A::None, E::Submit) if self.made => (P::Done, A::BackedUp),
            (P::CheckWords, A::None, E::Submit) => (page, A::Make),
            (_, A::Make, E::Created) => (P::Done, A::None),
            (_, A::Make, E::Failed) => {
                problem = "create";
                (P::CheckWords, A::None)
            }
            (P::Credentials, A::None, E::Submit) => (page, A::SignIn),
            (P::Credentials, A::None, E::ShowWords) => (P::RecoveryWords, A::None),
            (P::RecoveryWords, A::None, E::Submit) => (page, A::ReadWords),
            (_, A::ReadWords, E::NeedsPassword) => (P::NewPassword, A::None),
            (P::PhoneNumber, A::None, E::Submit) => (page, A::SendCode),
            (P::VerifyCode, A::None, E::Resend) => (page, if automatic { A::SignIn } else { A::SendCode }),
            (P::VerifyCode, A::None, E::Submit) => (page, A::Verify),
            (P::PhoneNumber | P::VerifyCode, A::None, E::AskDevice) => (page, A::Ask),
            (_, A::SignIn | A::Ask | A::Verify, E::NeedsNumber) => (P::PhoneNumber, A::None),
            (_, A::SignIn | A::Ask | A::Verify, E::CodeAutomatic) => {
                automatic = true;
                (P::VerifyCode, A::None)
            }
            (_, A::SendCode, E::CodeSent) => {
                automatic = false;
                (P::VerifyCode, A::None)
            }
            (_, A::SignIn | A::Verify | A::Ask, E::NeedsApproval) => {
                self.previous = Some(page);
                (P::Approval, A::Wait)
            }
            (P::Approval, A::Wait, E::Approved) => (self.previous.take().unwrap_or(P::Credentials), A::Ask),
            (P::Approval, A::Wait, E::Refused | E::NoAnswer) => {
                problem = if event == E::Refused { "refused" } else { "timeout" };
                (self.previous.take().unwrap_or(P::Credentials), A::None)
            }
            (_, A::SignIn | A::Verify | A::Ask, E::CredentialsRejected) => {
                problem = "credentials";
                (P::Credentials, A::None)
            }
            (_, A::SignIn | A::Verify | A::Ask | A::ReadWords, E::Opened) => (page, A::CheckIdentity),
            (P::NewPassword, A::None, E::Submit) => (page, if self.replacing { A::Replace } else { A::CheckIdentity }),
            (_, A::CheckIdentity, E::Different) => {
                self.previous = Some(page);
                (P::DifferentIdentity, A::None)
            }
            (_, A::CheckIdentity, E::Confirmed) => (page, A::Finish),
            (P::DifferentIdentity, A::None, E::Confirmed) => (self.previous.take().unwrap_or(P::Credentials), A::Finish),
            (P::StartOver, A::None, E::Submit) => (page, A::Authenticate),
            (_, A::Authenticate, E::PinRequired) => (P::CheckPin, A::None),
            (P::CheckPin, A::None, E::Submit) => (page, A::CheckPin),
            (_, A::Authenticate | A::CheckPin, E::PasswordRequired) => (P::CheckPassword, A::None),
            (P::CheckPassword, A::None, E::Submit) => (page, A::CheckPassword),
            (_, A::Authenticate | A::CheckPin | A::CheckPassword, E::Authenticated) => (P::WriteWords, A::None),
            (_, A::Replace, E::Underway) => (P::Progress, A::None),
            (_, A::Replace | A::Finish | A::SignOut | A::DeleteAccount, E::Restart) => (P::Restart, A::None),
            (_, A::Replace | A::Finish | A::SignOut | A::DeleteAccount, E::Opened) => (P::Done, A::None),
            (_, _, E::Failed) if action != A::None => {
                problem = "failed";
                (page, A::None)
            }
            _ => return None,
        };
        if matches!(page, P::Credentials | P::PhoneNumber) {
            automatic = false;
        }
        self.next = self.next.wrapping_add(1);
        let step = EntryPageStep { page, action, ticket: self.next, problem: problem.into(), automatic };
        self.step = Some(step.clone());
        Some(step)
    }
}

fn profile_from(source: &str, name: &str, handle: &str, status: &str, bio: &str) -> SignupProfile {
    let username: String = tidy_username(handle).chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_')).take(20).collect();
    let username = if is_username(&username) { username } else { String::new() };
    let line = match source {
        "Signal" => format!("{status} {bio}"),
        "Discord" => String::new(),
        _ if !bio.is_empty() => bio.to_owned(),
        _ => status.to_owned(),
    };
    let mut status = profile::one_line(&line);
    if status.chars().count() > profile::MOST_STATUS {
        let mut n = 0;
        let prefix: String = status
            .graphemes(true)
            .take_while(|g| {
                n += g.chars().count();
                n < profile::MOST_STATUS
            })
            .collect();
        status = format!("{}…", prefix.trim_end());
    }
    SignupProfile {
        name: units::trim(name).into(),
        username,
        status,
        bio: if source == "Telegram" { units::trim(bio).into() } else { String::new() },
    }
}

#[cfg(test)]
#[path = "screens_tests.rs"]
mod tests;
