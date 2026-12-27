//! What a person can pay, what a confirmation was for, and the cards, tips and passes a screen can show.
use super::amount::{Amount, coins_about, parse_coins};
use super::cards::{Card, Payment};
use super::chain::{Asset, OWN, STARDUST, read_payee};
use super::gifts::gift_read;
use super::passes::{PassAccount, PassBack, pass_back};
use super::stardust::relay::Hold;
use super::stardust::tips::Paid;
use super::wallet::{MoneyNo, payment_amount};
use crate::circles::pay::{CONTRACT, Terms};
use crate::crypto::random;
use crate::files::hex;
use crate::json::Json;
use crate::text::units;
use crate::time::DAY;
use crate::{calls, json, names, wire};
use std::collections::{HashMap, HashSet};

names! {
    pub enum SpendProblem { Asking, Off, Empty, Amount, TooMany, TooMuch, Link }
    pub enum PassProblem { Price, Days, Post, Free, Owner }
    pub enum AccessPrice { Free, Once, Period }
}

wire! {
    pub struct WalletDisplayInput {
        pub chains: Vec<i64>,
        pub deposit: Option<i64>,
        pub own: bool,
        pub loaded: bool,
        pub on_chain: bool,
        pub spends: bool,
        pub locked: i64,
        pub waiting: i64,
    }
    pub struct WalletDisplay {
        pub chains:Vec<i64>,
        pub coins:Vec<String>,
        pub deposit:Option<i64>,
        pub test:bool,
        pub own:bool,
        pub moves:bool,
        pub locked:i64,
    }
    pub struct StardustGuideTabs { pub available: bool, pub wallet: bool }
    pub struct StardustGuide {
        pub link:bool,
        pub withdraw:bool,
    }
    pub struct StardustClaims {
        pub link:bool,
        pub claims:bool,
    }
    pub struct WalletPageInput<'a> {
        pub chains: Vec<i64>,
        pub theirs: Option<Vec<i64>>,
        pub coins: Vec<String>,
        pub chosen: Option<&'a str>,
        pub requested: Option<&'a str>,
        pub deposit: Option<i64>,
        pub own: bool,
        pub loaded: bool,
        pub on_chain: bool,
        pub spends: bool,
    }
    pub struct WalletPage {
        pub chains: Vec<i64>,
        pub coins: Vec<String>,
        pub chosen: Option<String>,
        pub chain: Option<i64>,
        pub moves: bool,
        pub test: bool,
    }
    pub struct PayReview {
        pub coin: String,
        pub amount: String,
        pub from: String,
        pub to: String,
        pub friend: String,
        pub chat: String,
        pub request: Option<String>,
        pub note: String,
    }
    /// Newest first. Notices and messages with files cannot pay a request.
    pub struct MoneyLine {
        pub words: String,
        pub mine: bool,
        pub plain: bool,
    }
    pub struct CardMark {
        pub index: u32,
        pub repeated: bool,
        pub paid: bool,
    }
    pub struct TipDraft {
        pub picked: Option<i64>,
        pub count: Option<i64>,
        pub problem: Option<SpendProblem>,
        pub received: Option<i64>,
    }
    pub struct TipAttempt {
        pub count: i64,
        pub id: String,
    }
    pub struct TipClaim {
        pub id: String,
        pub by: String,
        pub of: String,
        pub paid: Option<Paid>,
    }
    pub struct TipFrom {
        pub id: String,
        pub count: i64,
    }
    pub struct TipTotal {
        pub count: i64,
        pub by: Vec<TipFrom>,
        pub ask: Vec<String>,
    }
    pub struct ReferralInfo {
        pub join: i64,
        pub phone: i64,
        pub active: i64,
        pub total: i64,
        pub days: i64,
        pub within: i64,
        pub earned: i64,
        pub locked: i64,
        pub can_claim: bool,
        pub claimed: bool,
        pub by: Option<String>,
        pub code: Option<String>,
    }
    pub struct PassDraft {
        pub price: String,
        pub days: i64,
        pub post: String,
        pub no: Option<PassProblem>,
    }
    pub struct MemberAccess {
        pub until: Option<i64>,
        pub active: bool,
        pub reads: bool,
        pub days: i64,
        pub expiring: bool,
        pub checking: bool,
        pub billed: bool,
        pub leaving: bool,
        pub checking_price: bool,
        pub price_changed: bool,
        pub can_post: bool,
        pub posts: Option<String>,
        pub refund: Option<PassBack>,
        pub attention: bool,
    }
    pub struct PassGate {
        pub exempt: bool,
        pub reads: bool,
        pub bills: bool,
    }
    pub struct PassView {
        pub pay: Option<String>,
        pub exempt: bool,
        pub until: Vec<Option<i64>>,
        pub bills: bool,
        pub here: bool,
        pub wallet: bool,
        pub account: Option<PassAccount>,
        pub channel: bool,
        pub confirmed: Option<String>,
        pub now: i64,
    }
    pub struct LockTotals {
        pub grown: i64,
        pub friends: i64,
    }
}

calls! {
    now {
        /// The balances tab keeps Stardust separate. Until the selected wallet is read, use the built-in network.
        pub fn wallet_display(input: WalletDisplayInput) -> WalletDisplay {
            let WalletDisplayInput { chains, deposit, own, loaded, on_chain, spends, locked, waiting } = input;
            let page=wallet_page(WalletPageInput{chains,theirs:None,coins:vec![],chosen:None,requested:None,deposit,own,loaded,on_chain,spends});
            let own=own||!loaded;
            let assets=if own{&super::chain::BUILT_IN[..]}else{&super::chain::CONNECTED[..]};
            let coins=assets.iter().filter(|a|a.id()!=STARDUST.id()).map(|a|a.id()).collect();
            WalletDisplay{
                chains:if loaded{page.chains}else{vec![OWN.id]},
                deposit:page.chain,coins,own,test:page.test,moves:page.moves,locked:locked.saturating_add(waiting),
            }
        }
        pub fn wallet_coins_on(coins:Vec<String>,chain:i64)->Vec<String>{
            coins.into_iter().filter(|id|Asset::of(id).is_some_and(|a|a.chain.id==chain)).collect()
        }
        pub fn wallet_other_tokens(id:&str)->Vec<String>{
            let Some(coin)=Asset::of(id)else{return vec![];};
            Asset::all().filter(|a|a.symbol==coin.symbol&&a.chain.id!=coin.chain.id).map(Asset::id).collect()
        }
        pub fn wallet_visible_asset(coins:Vec<&str>,chosen:Option<&str>)->Option<String>{
            chosen.filter(|id|coins.contains(id)).or_else(||coins.first().copied()).map(String::from)
        }
        pub fn wallet_entry(text:&str)->Option<String>{
            let trimmed=units::trim(text);
            (!trimmed.is_empty()).then(||trimmed.into())
        }
        pub fn wallet_paste(clipboard:Option<&str>,same_revision:bool,sending:bool,same_asset:bool,same_text:bool)->Option<String>{
            if !same_revision||sending||!same_asset||!same_text{return None;}
            wallet_entry(clipboard?)
        }
        pub fn stardust_linkable(own:bool,linked:bool,other:bool)->bool {own&&(!linked||other)}
        pub fn stardust_pending(ready:i64,now:i64)->bool {ready>now}
        pub fn stardust_guide_tabs(web: bool, ios: bool, store: bool, requested: bool) -> StardustGuideTabs {
            let available = !web && !ios && !store;
            StardustGuideTabs { available, wallet: requested && available }
        }
        pub fn stardust_guide(address:bool,read:bool,linked:bool,on_chain:bool)->StardustGuide{
            StardustGuide{link:address&&read&&!linked,withdraw:linked&&!on_chain}
        }
        pub fn stardust_claims(deposit:bool,standing:bool,linked:bool,vouchers:bool)->StardustClaims{
            StardustClaims{link:!deposit&&standing&&!linked,claims:!deposit&&vouchers}
        }
        pub fn money_request_paid(lines:Vec<MoneyLine>)->bool{
            let count=lines.len();
            marks(lines).iter().any(|m|m.index as usize+1==count&&m.paid)
        }
        pub fn money_repeated(lines:Vec<MoneyLine>)->bool{
            marks(lines).iter().any(|m|m.index==0&&m.repeated)
        }
        /// Chains that both parties use, and the coins the wallet can send there.
        pub fn wallet_page(input: WalletPageInput) -> WalletPage {
            let WalletPageInput { chains, theirs, coins, chosen, requested, deposit, own, loaded, on_chain, spends } = input;
            let chains: Vec<_> = chains.into_iter().filter(|c| theirs.as_ref().is_none_or(|it| it.contains(c))).collect();
            let chain = deposit.filter(|c| chains.contains(c)).or_else(|| chains.first().copied());
            let coins: Vec<_> = coins.into_iter().filter(|id| requested.is_none_or(|it| it == id) && Asset::of(id).is_some_and(|a| chains.contains(&a.chain.id))).collect();
            let chosen = coins.iter().find(|id| Some(id.as_str()) == chosen).or_else(|| coins.first()).cloned();
            WalletPage { chains, coins, chosen, chain, moves: own && !on_chain && spends, test: (own || !loaded) && OWN == &super::chain::TESTNET }
        }
        /// Rechecks a connected wallet's confirmation against the session and the fields still on screen.
        pub fn pay_check(shown: PayReview, current: PayReview, same_session: bool, ready: bool, own: bool, valid: bool) -> bool {
            same_session && ready && !own && valid && shown == current
        }
        pub fn money_grouped(value: &str, places: u32, most: u32) -> String {
            let (sign, digits) = value.strip_prefix('-').map_or(("", value), |it| ("-", it));
            let places = places.min(78);
            let all = coins_about(Amount::read(digits).unwrap_or_default(), places as usize, most.min(places) as usize);
            let whole = all.find('.').unwrap_or(all.len());
            let mut text = sign.to_string();
            for (at, c) in all.chars().enumerate() {
                if at > 0 && at < whole && (whole-at).is_multiple_of(3) { text.push(','); }
                text.push(c);
            }
            text
        }
        pub fn stardust_count(n: i64) -> String {
            if n < 10_000 { return money_grouped(&n.to_string(), 0, 0) }
            if n >= 100_000 { return format!("{}k", (i128::from(n) + 500) / 1000) }
            let tenths = (n + 50) / 100;
            if tenths % 10 == 0 { format!("{}k", tenths/10) } else { format!("{}.{}k", tenths/10, tenths%10) }
        }
        pub fn stardust_move_problem(count: i64, deposit: bool, linked: bool, free: Option<i64>, tokens: Option<&str>) -> Option<SpendProblem> {
            if count < 1 { return Some(SpendProblem::Amount) }
            if deposit {
                let typed = payment_amount(&STARDUST.id(), &count.to_string(), tokens);
                return (typed.no == Some(MoneyNo::TooMuch)).then_some(SpendProblem::TooMuch);
            }
            if !linked { return Some(SpendProblem::Link) }
            free.is_some_and(|it| count > it).then_some(SpendProblem::TooMuch)
        }
        pub fn tip_id() -> String { hex(&random::<16>()) }
        pub fn tip_choices() -> Vec<i64> { vec![5, 25, 100, 500] }
        pub fn first_message_choices() -> Vec<i64> { vec![0, 5, 25, 100, 250] }
        pub fn tip_problem(hold: Option<Hold>, asked: bool, have: i64, count: i64) -> Option<SpendProblem> {
            let Some(hold) = hold else { return Some(if asked { SpendProblem::Off } else { SpendProblem::Asking }) };
            match () {
                _ if have < 1 => Some(SpendProblem::Empty),
                _ if count < hold.least_tip => Some(SpendProblem::Amount),
                _ if count > hold.most_tip => Some(SpendProblem::TooMany),
                _ if count > have => Some(SpendProblem::TooMuch),
                _ => None,
            }
        }
        /// A typed amount replaces the preset, including when the new text is invalid.
        pub fn tip_draft(hold: Option<Hold>, asked: bool, have: i64, picked: Option<i64>, typed: &str) -> TipDraft {
            let picked = picked.filter(|_| units::trim(typed).is_empty());
            let count = picked.or_else(|| units::integer(typed));
            let problem = tip_problem(hold.clone(), asked, have, count.unwrap_or_default());
            let received = hold.zip(count).filter(|_| problem.is_none()).map(|(h, n)| h.after_fee(n));
            TipDraft { picked, count, problem, received }
        }
        /// Only an uncertain reply can leave a receipt to reuse. Changing the amount starts a new tip.
        pub fn tip_attempt(prior: Option<TipAttempt>, count: i64) -> TipAttempt {
            prior.filter(|old| old.count == count).unwrap_or_else(|| TipAttempt { count, id: tip_id() })
        }
        pub fn tip_refused(attempt: TipAttempt, reason: &str) -> Option<TipAttempt> {
            (reason == "unreachable").then_some(attempt)
        }
        /// Each approved receipt counts once, for the author and message it names.
        pub fn tip_total(claims: Vec<TipClaim>, author: &str, me: &str) -> TipTotal {
            let mut seen = HashSet::new();
            let mut ask = vec![];
            let mut by: Vec<TipFrom> = vec![];
            let mut rows = HashMap::new();
            let mut count = 0i64;
            for claim in claims {
                let Some(tip) = claim.paid else {
                    if seen.insert(claim.id.clone()) { ask.push(claim.id); }
                    continue;
                };
                let from = if claim.by.is_empty() { me } else { &claim.by };
                if tip.id != claim.id || tip.to != author || tip.from != from || tip.of.as_deref() != Some(&claim.of) ||
                    tip.count <= 0 || !seen.insert(claim.id) { continue }
                let index = *rows.entry(tip.from.clone()).or_insert_with(|| {
                    by.push(TipFrom { id: tip.from, count: 0 });
                    by.len()-1
                });
                by[index].count = by[index].count.saturating_add(tip.count);
                count = count.saturating_add(tip.count);
            }
            by.sort_by(|a,b| b.count.cmp(&a.count));
            TipTotal { count, by, ask }
        }
        pub fn referral_info(frame: &str) -> ReferralInfo {
            let s = Json::read(frame).unwrap_or(Json::Null);
            let n = |key, fallback| s.get("amounts").and_then(|it| it.get(key)).and_then(Json::int).unwrap_or(fallback);
            let (join, phone, active) = (n("join",50), n("phone",500), n("active",200));
            ReferralInfo {
                join, phone, active, total: join.saturating_add(phone).saturating_add(active), days: n("days",15), within: n("within",90),
                earned: s.get("earned").and_then(Json::int).unwrap_or(0), locked: s.get("locked").and_then(Json::int).unwrap_or(0),
                can_claim: s.get("canClaim").and_then(Json::bool) == Some(true), claimed: s.get("claimed").and_then(Json::bool) == Some(true),
                by: s.get_str("by").map(Into::into), code: s.get_str("code").map(Into::into),
            }
        }
        pub fn stardust_locked(frame: &str) -> LockTotals {
            let mut totals = LockTotals { grown: 0, friends: 0 };
            if let Some(list) = Json::read(frame).and_then(|s| s.get("list").cloned()) {
                for part in list.list().unwrap_or_default() {
                    let n = part.get("n").and_then(Json::int).unwrap_or_default();
                    let total = if part.get_str("until") == Some("friend") { &mut totals.friends } else { &mut totals.grown };
                    *total = total.saturating_add(n);
                }
            }
            totals
        }
        pub fn stardust_days_left(since: i64, now: i64, age: i64) -> i64 {
            age.saturating_sub(now.saturating_sub(since) / DAY).max(0)
        }
        /// The owner's price fields, with days only for a recurring charge.
        pub fn pass_draft(access: AccessPrice, price: &str, days: &str, post: &str) -> PassDraft {
            let units = |s: &str| parse_coins(s,18).and_then(|n| n.digits().parse::<u128>().ok()).filter(|n| *n <= 10u128.pow(30));
            let price = if access == AccessPrice::Free { Some(0) } else { units(price).filter(|n| *n > 0) };
            let days = if access == AccessPrice::Period { units::trim(days).parse().ok().filter(|n| (1..=3650).contains(n)) } else { Some(0) };
            let post = if units::trim(post).is_empty() { Some(0) } else { units(post) };
            let no = match (price, days, post) {
                (None, _, _) => Some(PassProblem::Price),
                (_, None, _) => Some(PassProblem::Days),
                (_, _, None) => Some(PassProblem::Post),
                (Some(0), _, Some(0)) => Some(PassProblem::Free),
                _ => None,
            };
            PassDraft { price: price.unwrap_or_default().to_string(), days: days.unwrap_or_default(), post: post.unwrap_or_default().to_string(), no }
        }
        /// Keeps the tag only while the same wallet owns the pass.
        pub fn pass_make(owner: &str, previous: Option<&str>, given: Option<&str>, price: &str, days: i64, post: &str) -> Option<String> {
            let owner = read_payee(owner)?;
            let old = previous.and_then(Json::read).and_then(|it| Terms::read(&it)).filter(|it| it.owner.eq_ignore_ascii_case(&owner));
            let tag = old.map(|it| it.tag).or_else(||given.map(str::to_string)).unwrap_or_else(||format!("0x{}", hex(&random::<32>())));
            let value = json!({"o": owner, "t": tag, "c": OWN.id, "a": CONTRACT, "p": price, "d": days, "pp": post});
            Some(Terms::read(&value)?.write().to_string())
        }
        /// Whether the account and its previous id are covered by the circle's signed terms.
        pub fn pass_gate(record: &str, ids: Vec<String>, until: Vec<Option<i64>>, now: i64, space: bool, blend: bool, read_only: bool) -> PassGate {
            let Some(record)=Json::read(record).and_then(|it|crate::circles::Record::read(&it)) else {
                return PassGate {exempt:false,reads:false,bills:false};
            };
            let comped=record.comped();
            let exempt=ids.iter().any(|id|record.can_sign(id) || comped.contains(id.as_str()));
            let terms=record.terms();
            let covered=until.into_iter().flatten().any(|end|end==-1 || end>now);
            let reads=exempt || (!record.terms_broken() && (terms.is_none_or(|it|!it.sells_access()) || covered));
            let bills=!exempt && space && !blend && !read_only && terms.is_some_and(Terms::bills_posts);
            PassGate {exempt,reads,bills}
        }
        pub fn pass_post_id(room: &str, id: &str) -> String { format!("{room}/{id}") }
        pub fn pass_reads(pay: &str, until: Option<i64>, now: i64) -> bool {
            Json::read(pay).and_then(|it| Terms::read(&it)).is_some_and(|it| !it.sells_access() || until.is_some_and(|end|end == -1 || end > now))
        }
        pub fn pass_post(pay: &str, account: Option<PassAccount>, confirmed: Option<&str>) -> bool {
            let Some(it) = Json::read(pay).and_then(|it| Terms::read(&it)) else { return false };
            confirmed == Some(it.post_price.to_string().as_str()) &&
                account.is_some_and(|a| a.leaving_at == 0 && a.left.parse::<u128>().is_ok_and(|n|n>=it.post_price))
        }
        pub fn member_access(view: PassView) -> MemberAccess { access(view) }
    }
}

fn access(view: PassView) -> MemberAccess {
    let pay = view.pay.as_deref().and_then(Json::read).and_then(|it| Terms::read(&it));
    let now = view.now / 1000;
    let sells = !view.exempt && pay.as_ref().is_some_and(Terms::sells_access);
    let until = if !sells {
        None
    } else if view.until.contains(&Some(-1)) {
        Some(-1)
    } else {
        view.until.iter().flatten().copied().max()
    };
    let active = until.is_some_and(|end| end == -1 || end > now);
    let reads = view.exempt || pay.as_ref().is_some_and(|terms| !terms.sells_access() || active);
    let span = until.unwrap_or(0).saturating_sub(now);
    let days = span.div_euclid(86400) + i64::from(span.rem_euclid(86400) != 0);
    let expiring = active && until != Some(-1) && days <= 7;
    let checking = sells && !active && view.until.contains(&None);
    let price = pay.as_ref().map_or(0, |it| it.post_price);
    let billed = !view.exempt && view.bills && price > 0;
    let account = view.account.filter(|_| billed && view.wallet && view.here);
    let leaving = account.as_ref().is_some_and(|a| a.leaving_at != 0);
    let posts = account.as_ref().and_then(|it| it.left.parse::<u128>().ok()?.checked_div(price));
    let matching = view.channel && account.is_some();
    let checking_price = matching && view.confirmed.is_none();
    let price_changed = matching && view.confirmed.is_some_and(|it| it != price.to_string());
    let can_post = matching && !checking_price && !price_changed && !leaving && posts.is_some_and(|n| n > 0);
    let refund = account.and_then(|it| pass_back(it, view.now));
    let attention =
        !reads || expiring || refund.as_ref().is_some_and(|it| it.ready) || (billed && !leaving && (!view.wallet || posts.is_some_and(|n| n < 3)));
    MemberAccess {
        until,
        active,
        reads,
        days,
        expiring,
        checking,
        billed,
        leaving,
        checking_price,
        price_changed,
        can_post,
        posts: posts.map(|n| n.to_string()),
        refund,
        attention,
    }
}

fn marks(lines: Vec<MoneyLine>) -> Vec<CardMark> {
    let mut payments: HashMap<(bool, String), Vec<Payment>> = HashMap::new();
    let mut marks = vec![];
    let mut last = HashMap::new();
    for (index, line) in lines.into_iter().enumerate() {
        if !line.plain {
            continue;
        }
        let mut mark = CardMark { index: index as u32, repeated: false, paid: false };
        let id = match Card::read(&line.words) {
            Some(Card::Payment(payment)) => {
                let id = payment.hash.clone();
                if let Some(request) = &payment.request {
                    payments.entry((line.mine, request.clone())).or_default().push(payment);
                }
                Some(id)
            }
            Some(Card::Request(request)) => {
                mark.paid = payments.get(&(!line.mine, request.id.clone())).is_some_and(|all| all.iter().any(|p| request.is_paid_by(p)));
                None
            }
            Some(_) => None,
            None => match gift_read(&line.words) {
                Some(gift) => Some(gift.id),
                None => continue,
            },
        };
        if let Some(id) = id
            && let Some(previous) = last.insert(id, marks.len())
        {
            let older: &mut CardMark = &mut marks[previous];
            older.repeated = true;
        }
        marks.push(mark);
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_price_of_a_pass_must_be_complete() {
        let period = |days| pass_draft(AccessPrice::Period, "1", days, "");
        assert_eq!(period("3650").no, None);
        assert_eq!(period("3651").no, Some(PassProblem::Days));
        assert_eq!(period("0").no, Some(PassProblem::Days));
        assert_eq!(pass_draft(AccessPrice::Free, "", "", "").no, Some(PassProblem::Free));
        assert_eq!(pass_draft(AccessPrice::Once, "1", "", "two").no, Some(PassProblem::Post));
    }

    #[test]
    fn recorded_tip_amounts_and_retries() {
        let cases = Json::read(include_str!("../../vectors/tip_sheet_v9.json")).unwrap();
        let hold = Hold { wallet: String::new(), fee: 500, days: 7, least_tip: 5, most_tip: 1000, least_price: 5, most_price: 1000 };
        for row in cases.get("amounts").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let draft = tip_draft(Some(hold.clone()), true, r[2].int().unwrap(), r[0].int(), r[1].str().unwrap());
            assert_eq!(draft.picked, r[3].int());
            assert_eq!(draft.count, r[4].int());
            assert_eq!(draft.problem, r[5].str().and_then(SpendProblem::named));
            assert_eq!(draft.received, r[6].int());
        }
        for row in cases.get("retry").unwrap().list().unwrap() {
            let r = row.list().unwrap();
            let attempt = TipAttempt { count: r[0].int().unwrap(), id: "first".into() };
            let kept = tip_refused(attempt, r[1].str().unwrap());
            assert_eq!(kept.as_ref().map(|a| a.id.as_str()), r[3].str());
            let next = tip_attempt(kept, r[2].int().unwrap());
            assert_eq!(next.id == "first", r[4].str() == Some("first"));
            assert_eq!(Some(next.count), r[2].int());
        }
    }

    #[test]
    fn a_tip_counts_once_for_the_message_it_was_paid_for() {
        let paid = Paid { id: "a".into(), from: "me".into(), to: "friend".into(), count: 10, of: Some("one".into()) };
        let first = TipClaim { id: "a".into(), by: String::new(), of: "one".into(), paid: Some(paid) };
        let second = TipClaim { of: "two".into(), ..first.clone() };
        assert_eq!(tip_total(vec![second.clone()], "friend", "me").count, 0);
        assert_eq!(tip_total(vec![first.clone(), second, first], "friend", "me").count, 10);
    }

    #[test]
    fn a_changed_wallet_or_amount_needs_a_new_review() {
        let it = PayReview {
            coin: "MON".into(),
            amount: "100".into(),
            from: "a".into(),
            to: "b".into(),
            friend: "x".into(),
            chat: "y".into(),
            request: None,
            note: String::new(),
        };
        assert!(pay_check(it.clone(), it.clone(), true, true, false, true));
        assert!(!pay_check(it.clone(), PayReview { from: "c".into(), ..it.clone() }, true, true, false, true));
        assert!(!pay_check(it.clone(), PayReview { amount: "101".into(), ..it }, true, true, false, true));
    }
}

#[cfg(test)]
mod panel_tests {
    use super::*;

    #[test]
    fn wallet_choices_from_the_screens() {
        for i in 0..16 {
            let tabs = stardust_guide_tabs(i & 1 != 0, i & 2 != 0, i & 4 != 0, i & 8 != 0);
            assert_eq!(tabs.available, i == 0 || i == 8);
            assert_eq!(tabs.wallet, i == 8);
        }
        let examples = Json::read(include_str!("../../vectors/market_wallet_v1.json")).unwrap();
        for sample in examples.list().unwrap() {
            let r = sample.list().unwrap();
            let bit = |n: i64| r[1].int().unwrap() & n != 0;
            let answer = match r[0].str().unwrap() {
                "overview" => {
                    let page = wallet_display(WalletDisplayInput {
                        chains: vec![if bit(1) { 10143 } else { 143 }],
                        deposit: None,
                        own: bit(1),
                        loaded: bit(2),
                        on_chain: bit(4),
                        spends: bit(8),
                        locked: 0,
                        waiting: 0,
                    });
                    json!([page.test, page.moves, page.chains[0], stardust_linkable(bit(1), bit(16), bit(32)), page.coins])
                }
                "stardust" => {
                    let claims = stardust_claims(bit(1), bit(2), bit(4), bit(8));
                    let guide = stardust_guide(bit(16), bit(2), bit(4), bit(8));
                    json!([claims.link, claims.claims, guide.link, guide.withdraw])
                }
                "choice" => Json::from(wallet_visible_asset(r[1].list().unwrap().iter().map(|v| v.str().unwrap()).collect(), r[2].str())),
                "ready" => Json::from(stardust_pending(r[1].int().unwrap(), 1000)),
                "request" => Json::from(match payment_amount("143:usdc", r[1].str().unwrap(), None).no {
                    None => "",
                    Some(MoneyNo::NoAmount) => "empty",
                    _ => "invalid",
                }),
                other => panic!("{other}"),
            };
            assert_eq!(answer, *r.last().unwrap(), "{sample}");
        }
        assert!(wallet_paste(Some("new"), false, false, true, true).is_none());
        assert_eq!(wallet_paste(Some(" new "), true, false, true, true).as_deref(), Some("new"));
        assert_eq!(wallet_other_tokens("143"), ["10143"]);
        assert_eq!(wallet_coins_on(vec!["143".into(), "10143".into()], 143), ["143"]);
        assert!(!money_repeated(vec![]));
        assert!(!money_request_paid(vec![]));
    }
}
