//! A gift of Stardust. A message says what was given. Only a receipt for that very gift confirms it.
use super::cards::tidy_note;
use super::chain::{Fault, OWN};
use super::stardust::What;
use super::wallet::{Did, MoneyNo, to_app};
use super::{outside, shop, spending};
use crate::crypto::random;
use crate::files::{hex, is_hex};
use crate::json::{Json, Map};
use crate::running::Core;
use crate::text::{is_gap, units};
use crate::time::MINUTE;
use crate::{calls, json, names, wire};
use std::collections::HashMap;

const RECEIPTS: &str = "souls_receipts";
const PENDING: &str = "souls_pending";
const MOST: usize = 400;
const LIMIT: i64 = 100;

names! {
    pub enum GiftConsent { Blocked, Ask, Warn, Changed, Approved }
    pub enum GiftState { Unknown, Refused, Confirmed }
    pub enum GiftProblem { NoneHeld, NoAmount, TooMany, TooMuch }
}

wire! {
    pub struct GiftStatus {
        pub state: GiftState,
        pub asking: bool,
    }
    pub struct GiftCard {
        pub id: String,
        pub count: i64,
        pub note: String,
    }
    /// Everything a person agreed to, including the wallet their friend's app said was theirs.
    pub struct GiftReview {
        pub from: String,
        pub to: String,
        pub count: i64,
        pub wallet: Option<String>,
        pub chain: bool,
        pub own: Option<String>,
    }
}

fn receipt(row: &Json) -> Option<GiftReceipt> {
    Some(GiftReceipt {
        id: row.get_text("id")?,
        at: row.get("at")?.int()?,
        from: row.get_text("from")?,
        to: row.get_text("to")?,
        souls: row.get("souls")?.int()?,
    })
}

impl GiftReceipt {
    fn matches(&self, claim: &GiftClaim<'_>) -> bool {
        self.id == claim.id && self.souls == claim.count && self.from == claim.from && self.to == claim.to
    }
}

wire! {

    pub struct GiftReceipt { pub id:String, pub at:i64, pub from:String, pub to:String, pub souls:i64 }
    pub struct GiftRoute { pub scheme:String, pub parts:Vec<String> }
    pub struct GiftRequest { pub time:i64, pub body:Vec<u8>, pub words:Vec<u8> }
    pub struct GiftAnswer { pub local:bool, pub receipt:Option<GiftReceipt>, pub balance:Option<i64>, pub error:Option<String>, pub message:Option<String> }
    pub struct GiftClaim<'a> { pub id:&'a str, pub count:i64, pub from:&'a str, pub to:&'a str }
    pub struct GiftLookup { pub state:GiftState, pub ask:bool }

}

calls! {
    now {

        pub fn gift_route(scheme:&str, parts:Vec<String>, action:&str) -> GiftRoute {
            let scheme=match scheme { "ws"=>"http", "wss"=>"https", other=>other }.into();
            let mut parts:Vec<_>=parts.into_iter().filter(|part| !part.is_empty()).collect();
            if parts.last().is_some_and(|s|s=="hub") { parts.pop(); }
            parts.extend(["souls".into(), action.into()]);
            GiftRoute {scheme,parts}
        }
        pub fn gift_request(path:&str, id:&str, to:Option<&str>, count:i64, now:i64, previous:i64) -> GiftRequest {
            let body=outside::gift_body(to.map(|to|(to,count)), id).to_string().into_bytes();
            let time=now.max(previous.saturating_add(1));
            let words=crate::relays::request::words_to_sign("souls","POST",path,time,&hex(&crate::crypto::sha256(&body)));
            GiftRequest {time,body,words}
        }
        pub fn gift_receipt(raw:&str) -> Option<GiftReceipt> { receipt(&Json::read(raw)?) }
        pub fn gift_agrees(claim:GiftClaim, proof:GiftReceipt) -> bool {
            !claim.from.is_empty() && !claim.to.is_empty() && proof.matches(&claim)
        }
        pub fn gift_answer(status:i64, body:&[u8], expected:Option<GiftClaim>) -> GiftAnswer {
            let error=|code:&str,message:Option<String>| GiftAnswer {local:true,receipt:None,balance:None,error:Some(code.into()),message};
            let data=std::str::from_utf8(super::reply_bytes(body)).ok().and_then(Json::read).unwrap_or_default();
            let Some(ok)=data.get("ok").and_then(Json::bool) else {
                return error(if status>=500 {"unreachable"} else {"not_here"},None);
            };
            if !ok || status!=200 {
                return GiftAnswer { local:false, ..error(data.get_str("error").filter(|s|!s.is_empty()).unwrap_or("refused"),
                    data.get_str("message").map(units::trim).filter(|v|!v.is_empty()).map(Into::into)) };
            }
            let receipt=data.get("receipt").and_then(receipt);
            let balance=data.get("n").and_then(Json::int);
            if let Some(expected)=expected && (balance.is_none() || receipt.as_ref().is_none_or(|proof|!proof.matches(&expected))) {
                return error("unreachable",None);
            }
            GiftAnswer {local:false,receipt,balance,error:None,message:None}
        }
        /// The standalone transport keeps the same insertion order as the 0.16.6 receipt map.
        pub fn gift_keep(kept:&str, proof:GiftReceipt) -> Option<String> {
            let mut all=Json::read(kept).unwrap_or_default().into_map();
            let line=Claim::new(&proof.id,proof.souls,&proof.from,&proof.to).line();
            if all.get(&proof.id).and_then(Json::str)==Some(&line) {return None}
            all.0.retain(|(_,it)| it.str().is_some());
            all.set(&proof.id,line);
            all.0.drain(..all.0.len().saturating_sub(MOST));
            Some(Json::Map(all).to_string())
        }
        pub fn gift_lookup(kept:&str, claim:GiftClaim, refused:bool, asking:bool, failed:Option<i64>, now:i64) -> GiftLookup {
            let c=Claim::new(claim.id,claim.count,claim.from,claim.to);
            let named=!c.from.is_empty() && !c.to.is_empty();
            let state=match Json::read(kept).as_ref().and_then(|j|j.get_str(&c.id)) {
                Some(line) if named && line==c.line() => GiftState::Confirmed,
                Some(_) => GiftState::Refused,
                None if refused => GiftState::Refused,
                None => GiftState::Unknown,
            };
            let ask=state==GiftState::Unknown && named && !asking && failed.is_none_or(|last|now>=last.saturating_add(MINUTE*1000));
            GiftLookup{state,ask}
        }

        pub fn gift_note(raw: &str) -> String { tidy_note(raw) }
        pub fn gift_saved(kept: &str, id: &str, count: i64, from: &str, to: &str) -> GiftState {
            let claim=Claim::new(id,count,from,to);
            if !claim.is_valid() { return GiftState::Refused }
            match Json::read(kept).as_ref().and_then(|it| it.get_str(id)) {
                Some(line) if line == claim.line() => GiftState::Confirmed,
                Some(_) => GiftState::Refused,
                None => GiftState::Unknown,
            }
        }
        pub fn gift_read(words: &str) -> Option<GiftCard> {
            let mut lines = units::trim(words).split('\n');
            let (digits, unit) = lines.next()?.strip_prefix("I sent you ")?.split_once(' ')?;
            if !matches!(unit, "soul." | "souls." | "stardust.") || digits.len() > 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let count = digits.parse().ok()?;
            let next = lines.next()?;
            let (note, receipt) = match lines.next() {
                None => ("", next),
                Some(line) if (1..=80).contains(&units::length(next)) && lines.next().is_none() => (next, line),
                _ => return None,
            };
            let id = receipt.strip_prefix("Souls receipt: ").or_else(|| receipt.strip_prefix("Stardust receipt: "))?;
            valid(id, count).then(|| GiftCard { id: id.into(), count, note: note.into() })
        }
        pub fn gift_words(card: GiftCard) -> Option<String> {
            valid(&card.id, card.count).then(|| words(&card))
        }
        pub fn gift_preview(text: &str) -> String {
            if text.starts_with("I sent you ") {
                let end = text.trim_end_matches(is_gap);
                for mark in ["Souls receipt: ", "Stardust receipt: "] {
                    if let Some((before, id)) = end.rsplit_once(mark)
                        && id.len() <= 32 && is_hex(id, id.len()) {
                        return before.trim_end_matches(is_gap).into();
                    }
                }
            }
            text.into()
        }
        /// Check the values the person saw before presenting or accepting a confirmation.
        /// The actual spend separately checks the live account and recipient again.
        pub fn gift_consent(have: i64, current: GiftReview, shown: Option<GiftReview>) -> GiftConsent {
            if gift_problem(have, current.count).is_some() {
                return GiftConsent::Blocked;
            }
            match shown {
                None if current.chain && current.wallet.is_none() => GiftConsent::Warn,
                None => GiftConsent::Ask,
                Some(it) if it.count != current.count => GiftConsent::Blocked,
                Some(it) if it != current => GiftConsent::Changed,
                Some(_) => GiftConsent::Approved,
            }
        }
        pub fn gift_problem(have: i64, count: i64) -> Option<GiftProblem> {
            match () {
                _ if have < 1 => Some(GiftProblem::NoneHeld),
                _ if count < 1 => Some(GiftProblem::NoAmount),
                _ if count > LIMIT => Some(GiftProblem::TooMany),
                _ if count > have => Some(GiftProblem::TooMuch),
                _ => None,
            }
        }
    }
    turn {
        /// Compares the account, recipient and wallet again after confirmation. On success money_did carries
        /// the card to put in this chat, also when signed and still on its way.
        pub fn gift_send(core: &mut Core, number: u32, shown: GiftReview, current: GiftReview, note: &str) {
            let no = |core: &mut Core, no| to_app(number)(core, Err((no, String::new())));
            if shown != current || !current.matches(core) {
                return no(core, MoneyNo::Changed);
            }
            if gift_problem(core.money.shop.balance.count, shown.count).is_some() {
                return no(core, MoneyNo::NoAmount);
            }
            let Some(id) = core.money.gifts.start(&shown) else { return no(core, MoneyNo::Busy) };
            keep_pending(core);
            let gift = Sending { number, shown, id, note: tidy_note(note) };
            if gift.shown.chain { gift.on_chain(core) } else { gift.ask(core, true) }
        }
        /// Asks about a card once. A silent relay can be asked again after a minute.
        pub fn gift_check(core: &mut Core, id: &str, count: i64, from: &str, to: &str) {
            let claim = Claim::new(id, count, from, to);
            if !claim.is_valid() || (from != core.me && to != core.me) || !core.money.gifts.ask(&claim, core.now) {
                return;
            }
            let me = core.me.clone();
            let time = core.money.gifts.time(core.now);
            outside::gift(core, None, id, time, Box::new(move |core, answer| {
                if core.me != me { return }
                if answer.as_ref().is_ok_and(|said| claim.agrees(said)) {
                    confirm(core, &claim);
                    if claim.to == me { shop::refresh(core); }
                } else {
                    let result = if answer.is_ok() { Check::No } else { Check::Again(core.now.saturating_add(MINUTE)) };
                    core.money.gifts.checks.insert(claim, result);
                }
            }));
        }
    }
    watch {
        pub fn gift_status(core: &Core, id: &str, count: i64, from: &str, to: &str) -> GiftStatus {
            let claim=Claim::new(id,count,from,to);
            GiftStatus { state: core.money.gifts.state(&claim), asking:matches!(core.money.gifts.checks.get(&claim),Some(Check::Asking)) }
        }
        pub fn gift_state(core: &Core, id: &str, count: i64, from: &str, to: &str) -> GiftState {
            core.money.gifts.state(&Claim::new(id, count, from, to))
        }
    }
}

fn valid(id: &str, count: i64) -> bool {
    is_hex(id, 32) && (1..=LIMIT).contains(&count)
}

fn words(card: &GiftCard) -> String {
    let note = tidy_note(&card.note);
    let line = if note.is_empty() { String::new() } else { format!("{note}\n") };
    format!("I sent you {} stardust.\n{line}Stardust receipt: {}", card.count, card.id)
}

impl GiftReview {
    fn matches(&self, core: &Core) -> bool {
        let shop = &core.money.shop;
        if self.from.is_empty()
            || self.from != core.me
            || self.to.is_empty()
            || self.to == self.from
            || self.own != core.money.wallet.own
            || self.chain != shop.balance.chain.is_some()
            || !shop.spends
            || shop.me != self.from
        {
            return false;
        }
        self.recipient(core)
    }

    fn recipient(&self, core: &Core) -> bool {
        if !core.people.is_of(&core.me) {
            return true;
        }
        let Some(friend) = core.people.friend(&self.to) else { return false };
        let wallet = friend.wallet.as_ref().filter(|it| it.chain == OWN.id);
        wallet.map(|it| &it.address) == self.wallet.as_ref()
    }
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct Claim {
    id: String,
    count: i64,
    from: String,
    to: String,
}

impl Claim {
    fn new(id: &str, count: i64, from: &str, to: &str) -> Self {
        Self { id: id.into(), count, from: from.into(), to: to.into() }
    }
    fn is_valid(&self) -> bool {
        valid(&self.id, self.count) && [&self.from, &self.to].into_iter().all(|it| !it.is_empty() && !it.contains(',') && it.len() <= 256)
    }
    fn line(&self) -> String {
        format!("{},{},{}", self.from, self.to, self.count)
    }
    fn agrees(&self, answer: &Json) -> bool {
        answer.get("receipt").is_some_and(|r| {
            r.get_str("id") == Some(&self.id)
                && r.get("at").and_then(Json::int).is_some()
                && r.get_str("from") == Some(&self.from)
                && r.get_str("to") == Some(&self.to)
                && r.get("souls").and_then(Json::int) == Some(self.count)
        })
    }
}

enum Check {
    Asking,
    No,
    Again(i64),
}

#[derive(Default)]
pub struct Gifts {
    receipts: Vec<(String, String)>,
    checks: HashMap<Claim, Check>,
    pending: Vec<Claim>,
    busy: Option<String>,
    last: i64,
}

impl Gifts {
    pub(super) fn load(core: &Core) -> Self {
        let read = |key| Json::read(core.kept(key)).unwrap_or(Json::Null);
        let mut receipts: Vec<_> = read(RECEIPTS).members().iter().filter_map(|(id, line)| Some((id.clone(), line.str()?.to_owned()))).collect();
        receipts.drain(..receipts.len().saturating_sub(MOST));
        let pending = read(PENDING)
            .list()
            .unwrap_or_default()
            .iter()
            .filter_map(|v| {
                let it = Claim::new(v.get_str("id")?, v.get("n")?.int()?, v.get_str("from")?, v.get_str("to")?);
                it.is_valid().then_some(it)
            })
            .take(MOST)
            .collect();
        Self { receipts, pending, ..Self::default() }
    }
    fn time(&mut self, now: i64) -> i64 {
        self.last = now.max(self.last.saturating_add(1));
        self.last
    }
    fn state(&self, claim: &Claim) -> GiftState {
        if !claim.is_valid() {
            return GiftState::Refused;
        }
        if let Some((_, line)) = self.receipts.iter().find(|(id, _)| *id == claim.id) {
            return if line == &claim.line() { GiftState::Confirmed } else { GiftState::Refused };
        }
        if matches!(self.checks.get(claim), Some(Check::No)) { GiftState::Refused } else { GiftState::Unknown }
    }
    fn ask(&mut self, claim: &Claim, now: i64) -> bool {
        if self.state(claim) != GiftState::Unknown {
            return false;
        }
        if self.checks.len() >= 4000 {
            self.checks.retain(|_, it| matches!(it, Check::Asking));
            if self.checks.len() >= 4000 {
                return false;
            }
        }
        if self.checks.get(claim).is_some_and(|it| !matches!(it, Check::Again(at) if *at <= now)) {
            return false;
        }
        self.checks.insert(claim.clone(), Check::Asking);
        true
    }
    fn start(&mut self, shown: &GiftReview) -> Option<String> {
        if self.busy.is_some() {
            return None;
        }
        let same = |it: &&Claim| it.from == shown.from && it.to == shown.to && it.count == shown.count;
        let id = if let Some(it) = self.pending.iter().find(same) {
            it.id.clone()
        } else {
            if self.pending.len() >= MOST {
                return None;
            }
            let id = hex(&random::<16>());
            let claim = Claim::new(&id, shown.count, &shown.from, &shown.to);
            if !claim.is_valid() {
                return None;
            }
            self.pending.push(claim);
            id
        };
        self.busy = Some(id.clone());
        Some(id)
    }
}

fn keep_pending(core: &mut Core) {
    let all = &core.money.gifts.pending;
    let kept =
        Json::List(all.iter().map(|it| json!({"id": it.id.as_str(), "from": it.from.as_str(), "to": it.to.as_str(), "n": it.count})).collect());
    core.keep(PENDING, kept.to_string());
}

fn confirm(core: &mut Core, claim: &Claim) {
    let it = &mut core.money.gifts;
    it.checks.remove(claim);
    if let Some((_, line)) = it.receipts.iter_mut().find(|(id, _)| id == &claim.id) {
        *line = claim.line();
    } else {
        it.receipts.push((claim.id.clone(), claim.line()));
        it.receipts.drain(..it.receipts.len().saturating_sub(MOST));
    }
    let kept = Json::Map(Map(it.receipts.iter().map(|(k, v)| (k.clone(), v.as_str().into())).collect()));
    core.keep(RECEIPTS, kept.to_string());
    if core.money.gifts.pending.contains(claim) {
        core.money.gifts.pending.retain(|it| it != claim);
        keep_pending(core);
    }
}

struct Sending {
    number: u32,
    shown: GiftReview,
    id: String,
    note: String,
}

impl Sending {
    fn current(&self, core: &Core) -> bool {
        self.shown.from == core.me && core.money.gifts.busy.as_ref() == Some(&self.id)
    }
    fn ask(self, core: &mut Core, retry: bool) {
        let time = core.money.gifts.time(core.now);
        let (id, to, count) = (self.id.clone(), self.shown.to.clone(), self.shown.count);
        outside::gift(core, Some((&to, count)), &id, time, Box::new(move |core, answer| self.heard(core, answer, retry)));
    }
    fn heard(self, core: &mut Core, answer: Result<Json, Fault>, retry: bool) {
        if !self.current(core) {
            return to_app(self.number)(core, Err((MoneyNo::Changed, String::new())));
        }
        let claim = Claim::new(&self.id, self.shown.count, &self.shown.from, &self.shown.to);
        let answer = answer.and_then(|said| said.get("n").and_then(Json::int).filter(|_| claim.agrees(&said)).ok_or(Fault::Silent));
        match answer {
            Ok(balance) => {
                confirm(core, &claim);
                shop::count(core, balance);
                self.end(core, Ok(String::new()));
            }
            Err(Fault::Refused(code)) if code == "chain" => self.on_chain(core),
            Err(Fault::Refused(code)) if code != "unreachable" => self.end(core, Err((MoneyNo::Stardust, code))),
            Err(_) if retry => self.ask(core, false),
            Err(_) => self.end(core, Err((MoneyNo::Silent, String::new()))),
        }
    }
    fn on_chain(self, core: &mut Core) {
        if !self.shown.recipient(core) || self.shown.own != core.money.wallet.own {
            return self.end(core, Err((MoneyNo::Changed, String::new())));
        }
        let what = What::Gift { to: self.shown.to.clone(), wallet: self.shown.wallet.clone(), id: self.id.clone() };
        spending::spend(core, self.number, what, self.shown.count, Box::new(move |core, did| self.end(core, did)));
    }
    fn end(self, core: &mut Core, did: Did) {
        let tell = to_app(self.number);
        if !self.current(core) {
            return tell(core, Err((MoneyNo::Changed, String::new())));
        }
        core.money.gifts.busy = None;
        // An accepted transfer already has its card even while the receipt is pending.
        let finished = match &did {
            Ok(_) | Err((MoneyNo::Underway, _)) => true,
            Err((MoneyNo::Stardust, code)) => spending::final_answer(code),
            _ => false,
        };
        if finished {
            core.money.gifts.pending.retain(|it| it.id != self.id);
            keep_pending(core);
        }
        let card = GiftCard { count: self.shown.count, id: self.id, note: self.note };
        tell(
            core,
            match did {
                Ok(_) => Ok(words(&card)),
                Err((MoneyNo::Underway, _)) => Err((MoneyNo::Underway, words(&card))),
                err => err,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::running::signed_in;
    use crate::running::tests::Device;

    #[test]
    fn recorded_cards_and_their_previews() {
        let rows = Json::read(include_str!("../../vectors/gift_cards_v1.json")).unwrap();
        for row in rows.list().unwrap() {
            let [body, preview, expected] = row.list().unwrap() else { panic!() };
            let text = body.str().unwrap();
            assert_eq!(gift_preview(text), preview.str().unwrap());
            assert_eq!(gift_read(text).and_then(gift_words).as_deref(), expected.str());
        }
    }

    fn start(it: &mut Device) {
        it.turn(|core| {
            signed_in(core, "me");
            shop::shop_begin(core, false, true, "");
        });
    }

    fn offer() -> GiftReview {
        GiftReview { from: "me".into(), to: "friend".into(), wallet: None, own: None, chain: false, count: 7 }
    }

    #[test]
    fn a_review_can_only_authorize_the_same_gift_and_chain() {
        let recording = Json::read(include_str!("../../vectors/rooms_pay_v1.json")).unwrap();
        for row in recording.get("gifts").unwrap().list().unwrap() {
            let [chain, wallet, change, expected] = row.list().unwrap() else { panic!() };
            let shown = GiftReview { chain: chain.bool().unwrap(), wallet: wallet.str().map(str::to_owned), own: Some("home".into()), ..offer() };
            let mut current = shown.clone();
            let mut have = 7;
            let change = change.str().unwrap();
            match change {
                "review" | "none" => {}
                "wallet" => current.wallet = Some("new".into()),
                "chain" => current.chain = !current.chain,
                "destination" => current.to = "other".into(),
                "count" => current.count = 6,
                "funds" => have = 6,
                "owner" => current.own = Some("new".into()),
                "from" => current.from = "other".into(),
                _ => panic!(),
            }
            let result = gift_consent(have, current, (change != "review").then_some(shown));
            assert_eq!(format!("{result:?}").to_lowercase(), expected.str().unwrap());
        }
    }

    #[test]
    fn each_gift_has_its_own_card() {
        use crate::running::QUESTIONS;
        use crate::wire::{In, Take};

        for reopen in [false, true] {
            let mut it = Device::new([("me_souls", "20")]);
            start(&mut it);
            it.turn(|core| gift_send(core, 1, offer(), offer(), "hello"));
            let id = it.core.money.gifts.busy.clone().unwrap();
            let first = Sending { number: 1, shown: offer(), id: id.clone(), note: "hello".into() };
            it.turn(|core| first.end(core, Err((MoneyNo::Underway, String::new()))));
            let reply = it.asked.iter().find(|a| QUESTIONS[a.question as usize].name == "money_did").unwrap();
            let mut given = In::new(&reply.given);
            assert_eq!(u32::take(&mut given).unwrap(), 1);
            assert_eq!(<Option<MoneyNo> as Take>::take(&mut given).unwrap(), Some(MoneyNo::Underway));
            let card = gift_read(&String::take(&mut given).unwrap()).unwrap();
            assert_eq!(card, GiftCard { id: id.clone(), count: 7, note: "hello".into() });
            assert!(given.finished());
            if reopen {
                it.open_again();
                start(&mut it);
            }
            assert_eq!(gift_state(&it.core, &id, 7, "me", "friend"), GiftState::Unknown);
            it.turn(|core| gift_send(core, 2, offer(), offer(), "hello"));
            let next = it.core.money.gifts.busy.as_ref().unwrap();
            assert_ne!(next, &id);
            assert!(!it.kept(PENDING).contains(&id));
            assert!(it.kept(PENDING).contains(next));
        }
    }

    #[test]
    fn a_gift_keeps_the_id_over_a_restart_until_a_final_answer() {
        let mut it = Device::new([("me_souls", "9")]);
        start(&mut it);
        it.turn(|core| gift_send(core, 1, offer(), offer(), "hello"));
        let id = it.core.money.gifts.busy.clone().unwrap();
        assert!(!it.kept(PENDING).contains("hello"));
        let first = it.asked.last().unwrap().ticket;
        it.answer(first, None);
        assert_eq!(it.core.money.gifts.busy.as_ref(), Some(&id));
        let second = it.asked.last().unwrap().ticket;
        assert_ne!(first, second);
        it.answer(second, None);
        assert!(it.core.money.gifts.busy.is_none());
        it.open_again();
        start(&mut it);
        it.turn(|core| gift_send(core, 2, offer(), offer(), "again"));
        assert_eq!(it.core.money.gifts.busy.as_ref(), Some(&id));
        it.turn(|core| {
            Sending { number: 2, shown: offer(), id: id.clone(), note: String::new() }.heard(core, Err(Fault::Refused("not_enough".into())), true)
        });
        assert!(it.kept(PENDING).contains(&id));
        it.turn(|core| gift_send(core, 3, offer(), offer(), ""));
        assert_eq!(it.core.money.gifts.busy.as_ref(), Some(&id));
        it.turn(|core| {
            Sending { number: 3, shown: offer(), id: id.clone(), note: String::new() }.heard(core, Err(Fault::Refused("failed".into())), true)
        });
        assert_eq!(it.kept(PENDING), "[]");
        it.turn(|core| gift_send(core, 4, offer(), offer(), ""));
        assert_ne!(it.core.money.gifts.busy.as_ref(), Some(&id));
    }

    #[test]
    fn gift_reference_follows_the_final_answer() {
        for code in ["paused", "off", "rate_limited", "no_wallet", "not_enough"] {
            let mut it = Device::new([("me_souls", "20")]);
            start(&mut it);
            let send = |it: &mut Device, number| {
                it.turn(|core| gift_send(core, number, offer(), offer(), "hello"));
                it.core.money.gifts.busy.clone().unwrap()
            };
            let id = send(&mut it, 1);
            for (number, why) in [(1, "unreachable"), (2, code), (3, "id_used")] {
                it.turn(|core| {
                    let one = Sending { number, shown: offer(), id: id.clone(), note: String::new() };
                    one.end(core, Err((MoneyNo::Stardust, why.into())));
                });
                it.open_again();
                start(&mut it);
                assert_eq!(send(&mut it, number + 1) == id, why != "id_used", "{why}");
            }
        }
    }

    #[test]
    fn the_friend_and_the_wallet_still_match() {
        let mut it = Device::new([("me_souls", "9")]);
        start(&mut it);
        for current in [GiftReview { to: "other".into(), ..offer() }, GiftReview { wallet: Some("new".into()), ..offer() }] {
            it.turn(|core| gift_send(core, 1, offer(), current, ""));
            assert!(it.core.money.gifts.busy.is_none());
        }
    }

    #[test]
    fn released_receipt_order_survives_a_second_confirmation() {
        let mut device = Device::new([]);
        start(&mut device);
        let first = Claim::new(&"a".repeat(32), 7, "me", "friend");
        let second = Claim::new(&"b".repeat(32), 4, "me", "friend");
        device.turn(|core| confirm(core, &first));
        device.turn(|core| confirm(core, &second));
        let kept = device.kept(RECEIPTS).to_owned();
        device.turn(|core| confirm(core, &first));
        assert_eq!(device.kept(RECEIPTS), kept);
        assert_eq!(device.core.money.gifts.receipts[0].0, first.id);
    }

    #[test]
    fn all_four_fields_of_a_receipt_must_agree() {
        let id = "a".repeat(32);
        let claim = Claim::new(&id, 7, "me", "friend");
        let receipt = json!({"id": id.as_str(), "at": 1i64, "from": "me", "to": "friend", "souls": 7i64});
        let answer = json!({"receipt": receipt});
        assert!(claim.agrees(&answer));
        for other in [Claim::new(&id, 8, "me", "friend"), Claim::new(&id, 7, "friend", "me"), Claim::new(&"b".repeat(32), 7, "me", "friend")] {
            assert!(!other.agrees(&answer));
        }
        let mut it = Device::new([]);
        start(&mut it);
        it.turn(|core| confirm(core, &claim));
        assert_eq!(it.kept(RECEIPTS), format!(r#"{{"{id}":"me,friend,7"}}"#));
        it.open_again();
        start(&mut it);
        assert_eq!(it.core.money.gifts.state(&claim), GiftState::Confirmed);
        assert_eq!(gift_state(&it.core, &id, 9, "me", "friend"), GiftState::Refused);
    }
}

#[test]
fn receipt_and_send_round_trip_on_the_old_transport() {
    let cases: serde_json::Value = serde_json::from_str(include_str!("../../vectors/device_adapters_v1.json")).unwrap();
    let request = gift_request("/souls/send", "id", Some("b"), 3, 7, 8);
    assert_eq!(request.body, cases["body"].as_str().unwrap().as_bytes());
    assert_eq!(request.time, cases["time"].as_i64().unwrap());
    let claim = GiftClaim { from: "a", to: "b", count: 3, id: "id" };
    for row in cases["receipts"].as_array().unwrap() {
        let read = gift_receipt(&row[0].to_string());
        assert_eq!(read.map(|r| gift_agrees(claim.clone(), r)), row[1].as_bool());
        let body = serde_json::json!({"ok":true,"n":1,"receipt":row[0]}).to_string();
        let answer = gift_answer(200, body.as_bytes(), Some(claim.clone()));
        assert_eq!(answer.error.is_none(), row[1].as_bool() == Some(true));
    }
    let proof = gift_receipt(&cases["receipts"][0][0].to_string()).unwrap();
    let kept = gift_keep("{}", proof.clone()).unwrap();
    assert!(gift_keep(&kept, proof).is_none());
    assert_eq!(gift_lookup(&kept, claim.clone(), false, false, None, 0).state, GiftState::Confirmed);
    assert!(!gift_lookup("", claim.clone(), false, false, Some(0), 59_999_999).ask);
    assert!(gift_lookup("", claim, false, false, Some(0), 60_000_000).ask);
    assert_eq!(gift_route("wss", vec!["root".into(), "hub".into()], "send").parts, ["root", "souls", "send"]);
}
