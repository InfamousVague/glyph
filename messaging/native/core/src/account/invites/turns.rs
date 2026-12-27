//! Invitations by text. The device sends each text separately and signs where it can.
//! Each slow seal and open runs aside. A copy waits on the relay until the app holds it.
use super::{Copy, Do, Invite, NotOpen, Taking, Waited, number, whom_for};
use crate::account::profile::bare_name;
use crate::json::Json;
use crate::running::{Core, Engine};
use crate::{calls, json, wire};

wire! {
    pub struct InviteReply {
        pub reply: Option<String>,
        pub error: Option<String>,
        pub away: bool,
    }
    pub struct InviteAddress {
        pub link: String,
        pub relay: Option<String>,
    }
    pub struct ToInvite {
        pub number: String,
        pub on_app: bool,
    }
    pub struct InviteTextReport {
        pub failed: Vec<u32>,
        pub copies: Vec<String>,
    }
    pub struct InviteSign {
        pub number: String,
        pub words: Vec<u8>,
    }
    pub struct InvitePlan {
        pub phone: Option<String>,
        pub sign: Vec<InviteSign>,
    }
    pub struct InviteCopy {
        pub id: String,
        pub body: String,
        pub at: Option<i64>,
    }
    pub struct InviteOpened {
        pub id: String,
        pub invite: Option<String>,
        pub at: Option<i64>,
        pub signer: Option<String>,
    }
    /// The device supplies the words for an invite with no known friend.
    pub struct InviteOffer {
        pub id: String,
        pub invite: String,
        pub at: Option<i64>,
        pub signer: Option<String>,
        pub friend: Option<String>,
    }
    /// A request for this installation's own relay, copies to open aside, or invitations to offer.
    pub struct InviteJob {
        pub ticket: u32,
        pub ask: Option<String>,
        pub number: Option<String>,
        pub copies: Vec<InviteCopy>,
        pub offers: Vec<InviteOffer>,
    }
}

const TIMER: &str = "invites: check";

#[derive(Default)]
pub struct Pending {
    questions: std::collections::BTreeMap<u32, Question>,
    taking: Taking,
    proved: Option<String>,
    ticket: u32,
    waiting: Option<Stage>,
    out: Option<InviteJob>,
}

const ASKS: &str = "invites: relay";

struct Question {
    link: u32,
    kind: String,
    until: i64,
    answer: Option<InviteReply>,
}

fn deadlines(core: &mut Core) {
    let mut next: Option<i64> = None;
    for one in core.invites.questions.values_mut().filter(|one| one.answer.is_none()) {
        if one.until <= core.now {
            one.answer = Some(InviteReply { reply: None, error: None, away: false });
        } else {
            next = Some(next.map_or(one.until, |n| n.min(one.until)));
        }
    }
    match next {
        Some(at) => core.later(ASKS, at.saturating_sub(core.now), deadlines),
        None => core.not_later(ASKS),
    }
}

/// An invitation may use an isolated carrier without an account profile.
/// Only unanswered matching verbs on the same connection receive this frame.
pub(crate) fn heard(core: &mut Core, link: u32, words: &str) {
    if core.invites.questions.is_empty() {
        return;
    }
    let Some(frame) = Json::read(words) else { return };
    let Some(dir) = frame.get_str("dir") else { return };
    let refused = dir == "err";
    let reply = if refused { frame.get_str("about") } else { Some(dir) };
    for q in core.invites.questions.values_mut() {
        if q.link == link && q.answer.is_none() && reply == Some(q.kind.as_str()) {
            q.answer = Some(InviteReply {
                reply: (!refused).then(|| words.into()),
                error: refused.then(|| frame.get_text("err").unwrap_or_default()),
                away: false,
            });
        }
    }
    deadlines(core)
}

enum Stage {
    Asking,
    Opening(Vec<String>),
    Offering(Vec<String>),
}

impl Engine for Pending {
    fn settle(&mut self) {
        self.out = None;
    }
}

fn read(text: &str) -> Option<Invite> {
    Invite::read(&Json::read(text)?)
}

fn from_friend(core: &Core, signer: Option<&str>) -> Option<String> {
    let friend = core.people.friend(signer?)?;
    Some(bare_name(if friend.name.is_empty() { &friend.username } else { &friend.name }).into())
}

fn tick(core: &mut Core) {
    let pending = &mut *core.invites;
    pending.taking.tick(pending.proved.as_deref(), core.now);
    let wake = pending.taking.wake();
    work(core);
    if let Some(at) = wake.filter(|at| *at > core.now) {
        core.later(TIMER, at.saturating_sub(core.now), tick);
    }
}

fn work(core: &mut Core) {
    let Some(next) = core.invites.taking.todo().pop() else { return };
    let ticket = core.invites.ticket.wrapping_add(1).max(1);
    let mut job = InviteJob { ticket, ask: None, number: None, copies: vec![], offers: vec![] };
    let stage = match next {
        Do::Ask(what) => {
            job.ask = Some(what.to_string());
            (what.get_str("dir") == Some("invites")).then_some(Stage::Asking)
        }
        Do::Open(copies) => {
            job.number = core.invites.proved.clone();
            job.copies = copies.into_iter().map(|it| InviteCopy { id: it.id, body: it.copy, at: it.at }).collect();
            Some(Stage::Opening(job.copies.iter().map(|it| it.id.clone()).collect()))
        }
        Do::Offer(all) => {
            job.offers = all
                .into_iter()
                .map(|it| InviteOffer {
                    friend: from_friend(core, it.signer.as_deref()),
                    id: it.id,
                    invite: it.invite.to_json().to_string(),
                    at: it.at,
                    signer: it.signer,
                })
                .collect();
            Some(Stage::Offering(job.offers.iter().map(|it| it.id.clone()).collect()))
        }
    };
    let pending = &mut *core.invites;
    pending.ticket = ticket;
    pending.waiting = stage;
    pending.out = Some(job);
}

calls! {
    now {
        /// Exactly the same address rules as the circle and space readers.
        pub fn invite_mark(link: &str, relay: Option<&str>) -> String {
            crate::circles::links::marked(link.to_owned(), relay)
        }
        pub fn invite_address(link: &str) -> InviteAddress {
            let (link, relay) = crate::circles::links::split_relay(link);
            InviteAddress { link: link.to_owned(), relay }
        }
        pub fn invite_other(link: &str, mine: Option<&str>) -> Option<String> {
            crate::circles::links::split_relay(link).1.filter(|host| Some(host.as_str()) != mine)
        }
        /// Stop sending further batches on a malformed count. Missing counts mean zero.
        pub fn invite_receipt(kept: i64, reply: &str) -> Option<i64> {
            let reply = Json::read(reply)?;
            let Some(left) = reply.get("left").filter(|it| !it.is_null()) else { return Some(kept) };
            Some(kept.saturating_add(left.whole()?))
        }
        /// No group texts, even if multiple entries have the same number.
        pub fn invite_texts(numbers: Vec<String>) -> Vec<Vec<String>> {
            numbers.into_iter().map(|n| vec![n]).collect()
        }
        /// Missing results in a partial send count as failures. A caller leaving copies
        /// directly has no SMS report and supplies only people it already reached.
        pub fn invite_text_report(people: Vec<ToInvite>, sent: Option<Vec<bool>>) -> InviteTextReport {
            let mut report = InviteTextReport { failed: vec![], copies: vec![] };
            for (index, person) in people.into_iter().enumerate() {
                if sent.as_ref().is_some_and(|all| all.get(index) != Some(&true)) {
                    report.failed.push(index as u32);
                } else if !person.on_app {
                    report.copies.push(person.number);
                }
            }
            report
        }
        pub fn invite_record(kind: &str, link: &str, name: &str, by: &str) -> String {
            json!({"v":1,"k":kind,"l":link,"n":name,"by":by}).to_string()
        }
        /// A friend's name can only come from the matching entry in the list.
        pub fn invite_sender(signer: Option<&str>, id: Option<&str>, state: Option<&str>, name: Option<&str>) -> Option<String> {
            (signer.is_some() && signer == id && state == Some(crate::people::friend::YES)).then(|| name.map(str::to_owned)).flatten()
        }
        /// The phone sees the numbers as saved, before local-number resolution and de-duplication.
        pub fn invite_plan(wanted: Vec<&str>, text: &str, own: Option<&str>, paired: bool) -> Option<InvitePlan> {
            let invite = read(text)?;
            if paired && !wanted.is_empty() {
                let phone = json!({"dir":"invite-leave","who":wanted,"invite":invite.to_json()}).to_string();
                return Some(InvitePlan { phone: Some(phone), sign: vec![] });
            }
            let sign =
                whom_for(&wanted, own).into_iter().map(|number| InviteSign { words: invite.words_to_sign(&number).into_bytes(), number }).collect();
            Some(InvitePlan { phone: None, sign })
        }
    }
    aside {
        pub fn invite_open(number: &str, copies: Vec<InviteCopy>) -> Vec<InviteOpened> {
            copies
                .into_iter()
                .map(|it| {
                    let copy = Copy { number: number.into(), id: it.id.clone(), at: it.at, copy: it.body };
                    let opened = copy.open().ok();
                    InviteOpened {
                        id: it.id,
                        invite: opened.as_ref().map(|it| it.invite.to_json().to_string()),
                        at: it.at,
                        signer: opened.and_then(|it| it.signer),
                    }
                })
                .collect()
        }
    }
    turn {
        pub fn invite_question(core: &mut Core, number: u32, link: u32, text: &str, within: Option<i64>) {
            let kind = Json::read(text).and_then(|it|it.get_text("dir")).unwrap_or_default();
            let sent = !kind.is_empty() && crate::net::links::tell(core,link,text);
            let until = core.now.saturating_add(within.unwrap_or(15_000));
            let answer = (!sent).then_some(InviteReply {reply:None,error:None,away:true});
            core.invites.questions.insert(number, Question {link,kind,until,answer});
            deadlines(core)
        }
        pub fn invite_finished(core: &mut Core, number: u32) {
            core.invites.questions.remove(&number);
            deadlines(core)
        }
        /// Called when circles and spaces have been read and whenever the phone's verification changes.
        pub fn invites_check(core: &mut Core, verified: Option<&str>, ready: bool, paired: bool) {
            let proved = verified.filter(|_| ready && !paired).and_then(number);
            if core.invites.proved != proved {
                core.invites.proved = proved;
                core.invites.waiting = None;
                core.not_later(TIMER);
            }
            if core.invites.proved.is_some() {
                tick(core)
            }
        }
        pub fn invites_end(core: &mut Core) {
            core.not_later(TIMER);
            let questions = std::mem::take(&mut core.invites.questions);
            *core.invites = Pending { ticket: core.invites.ticket, questions, ..Pending::default() };
        }
        pub fn invites_heard(core: &mut Core, ticket: u32, answer: Option<&str>) {
            if core.invites.ticket != ticket || !matches!(core.invites.waiting, Some(Stage::Asking)) {
                return;
            }
            core.invites.waiting = None;
            core.invites.taking.heard(answer.and_then(Json::read).as_ref());
            work(core)
        }
        pub fn invites_opened(core: &mut Core, ticket: u32, all: Vec<InviteOpened>) {
            if core.invites.ticket != ticket {
                return;
            }
            let Some(Stage::Opening(ids)) = &core.invites.waiting else { return };
            if !ids.iter().eq(all.iter().map(|it| &it.id)) {
                return;
            }
            core.invites.waiting = None;
            let all = all
                .into_iter()
                .map(|it| {
                    let Some(invite) = it.invite.as_deref().and_then(read) else { return Err(NotOpen(it.id)) };
                    Ok(Waited { id: it.id, invite, at: it.at, signer: it.signer })
                })
                .collect();
            core.invites.taking.opened(all);
            work(core)
        }
        pub fn invites_confirmed(core: &mut Core, ticket: u32, held: Vec<&str>) {
            if core.invites.ticket != ticket {
                return;
            }
            let pending = &mut *core.invites;
            let Some(Stage::Offering(offered)) = &pending.waiting else { return };
            let ids = offered.iter().map(String::as_str).filter(|id| held.contains(id)).collect::<Vec<_>>();
            pending.taking.held(&ids);
            pending.waiting = None;
            work(core)
        }
    }
    watch {
        pub fn invite_reply(core: &Core, number: u32) -> Option<InviteReply> {
            match core.invites.questions.get(&number) {
                Some(q) => q.answer.clone(),
                None => Some(InviteReply {reply:None,error:None,away:true}),
            }
        }
    }
    feed {
        pub fn invite_jobs(core: &Core, _first: bool) -> Option<InviteJob> {
            core.invites.out.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const NUMBER: &str = "+12125550123";
    const WORDS: &str = r#"{"v":1,"k":"space","l":"https://satellite.im/join/#a","n":"Friday","by":"Sam"}"#;

    const RELEASE: &str = include_str!("../../../vectors/rooms_invite_v1.txt");

    #[test]
    fn release_text_batches_failures_versions_and_receipts() {
        let people = ["111", "222", "111", "333"].map(|n| ToInvite { number: n.to_string(), on_app: n == "222" });
        let texts = Json::from(invite_texts(people.iter().map(|p| p.number.clone()).collect()));
        let mut lines = RELEASE.lines();
        for mask in [0, 2, 5, 12, 15] {
            let sent = (0..4).map(|i| mask & (1 << i) != 0).collect();
            let delivery = invite_text_report(people.to_vec(), Some(sent));
            let wanted = Json::from(delivery.copies);
            assert_eq!(format!("{mask}|{texts}|{:?}|{wanted}", delivery.failed), lines.next().unwrap());
        }
        assert_eq!(invite_text_report(people.to_vec(), Some(vec![true])).failed, [1, 2, 3]);
        let versions = ["1", "1.0", r#""1""#, "true", "1.1"].map(|v| read(&WORDS.replace("v\":1", &format!("v\":{v}"))).is_some());
        assert_eq!(format!("{versions:?}"), lines.nth(1).unwrap());
        let mut kept = 0;
        let mut receipts = vec![];
        for count in ["null", "2.1", "4", r#""1""#, "9"] {
            let Some(total) = invite_receipt(kept, &format!(r#"{{"left":{count}}}"#)) else {
                receipts.push("stop".to_owned());
                break;
            };
            kept = total;
            receipts.push(kept.to_string());
        }
        assert_eq!(format!("[{}]", receipts.join(", ")), lines.next().unwrap());
    }

    #[test]
    fn copies_are_left_only_for_reached_people_off_the_app() {
        let to = |number: &str, on_app| ToInvite { number: number.into(), on_app };
        let people = vec![to("555-010-1234", false), to("+15550101234", false), to(NUMBER, true)];
        let delivery = invite_text_report(people, None);
        let wanted = delivery.copies.iter().map(String::as_str).collect::<Vec<_>>();
        let plan = invite_plan(wanted.clone(), WORDS, Some(NUMBER), false).unwrap();
        assert_eq!(plan.sign.len(), 1);
        assert_eq!(plan.sign[0].number, "+15550101234");
        assert_eq!(plan.sign[0].words, super::super::invite_words("+15550101234", WORDS).unwrap());
        let phone = invite_plan(wanted, WORDS, None, true).unwrap();
        assert!(phone.sign.is_empty());
        let request = Json::read(&phone.phone.unwrap()).unwrap();
        assert_eq!(request.get("who").unwrap().list().unwrap().len(), 2);
        assert_eq!(request.get_str("dir"), Some("invite-leave"));
        assert_eq!(invite_plan(vec!["5550101234"], WORDS, Some("+447700900123"), false).unwrap().sign.len(), 0);
    }

    #[test]
    fn only_an_offered_copy_held_here_and_an_unreadable_one_can_be_dropped() {
        let mut c = Core::default();
        invites_check(&mut c, Some(NUMBER), true, true);
        assert!(invite_jobs(&c, true).is_none());
        invites_check(&mut c, Some(NUMBER), true, false);
        let first = c.invites.out.take().unwrap();
        assert_eq!(c.invites.taking.wake(), Some(super::super::EVERY));
        invites_heard(&mut c, first.ticket, Some(r#"{"dir":"invites","list":[{"i":"a","b":"one"},{"i":"b","b":"two"},{"i":"c","b":"three"}]}"#));
        let open = c.invites.out.take().unwrap();
        let opened = open
            .copies
            .into_iter()
            .map(|it| InviteOpened { invite: (it.id != "c").then(|| WORDS.to_string()), id: it.id, at: None, signer: None })
            .collect();
        invites_opened(&mut c, open.ticket, opened);
        let offer = c.invites.out.take().unwrap();
        assert_eq!(offer.offers.len(), 2);
        assert!(offer.offers.iter().all(|it| it.friend.is_none()));
        invites_confirmed(&mut c, offer.ticket, vec!["b", "extra"]);
        let drop = c.invites.out.take().unwrap();
        let request = Json::read(&drop.ask.unwrap()).unwrap();
        assert_eq!(request.get("ids").unwrap().to_string(), RELEASE.lines().nth(5).unwrap());
        invites_check(&mut c, Some(NUMBER), true, false);
        assert!(invite_jobs(&c, false).is_none());
    }

    #[test]
    fn a_question_is_bound_to_its_link_and_verb() {
        let mut c = Core::default();
        for (n, link, kind) in [(1, 7, "invites"), (2, 8, "invites"), (3, 7, "invite")] {
            c.invites.questions.insert(n, Question { link, kind: kind.into(), until: 30, answer: None });
        }
        heard(&mut c, 7, r#"{"dir":"err","about":"invites","err":"no"}"#);
        assert_eq!(invite_reply(&c, 1).unwrap().error.as_deref(), Some("no"));
        assert!(invite_reply(&c, 2).is_none());
        assert!(invite_reply(&c, 3).is_none());
        c.now = 30;
        deadlines(&mut c);
        assert!(!invite_reply(&c, 3).unwrap().away);
        assert!(!c.is_later(ASKS));
    }

    #[test]
    fn the_original_hour_stands_when_the_phone_clock_moves_back() {
        let mut c = Core::default();
        let asks = [
            (5, NUMBER, true, false),
            (4, NUMBER, true, false),
            (3_600_004, NUMBER, true, false),
            (3_600_005, NUMBER, false, false),
            (3_600_005, NUMBER, true, false),
            (3_600_005, "+15550101111", true, false),
            (3_600_005, NUMBER, true, true),
        ]
        .map(|(now, verified, ready, paired)| {
            c.now = now;
            invites_check(&mut c, Some(verified), ready, paired);
            c.invites.out.take().is_some()
        });
        assert_eq!(Json::from(asks.to_vec()).to_string(), include_str!("../../../vectors/rooms_check_v1.json").trim());
        assert!(!c.is_later(TIMER));
    }

    #[test]
    fn only_the_current_number_may_continue() {
        let mut c = Core::default();
        invites_check(&mut c, Some(NUMBER), true, false);
        let old = c.invites.out.take().unwrap();
        invites_check(&mut c, Some("+15550101111"), true, false);
        let next = c.invites.out.take().unwrap();
        assert_ne!(old.ticket, next.ticket);
        invites_heard(&mut c, old.ticket, Some(r#"{"list":[{"i":"a","b":"one"}]}"#));
        assert!(invite_jobs(&c, false).is_none());
        invites_end(&mut c);
        assert!(!c.is_later(TIMER));
    }
}
