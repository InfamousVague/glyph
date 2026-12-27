//! A paid circle's member screens. Plans are computed solely from the signed
//! record and the facts already on the device. Only the host opens the approval sheet.
use super::pages::{AccessPrice, MemberAccess};
use super::passes::PassOnChain;
use super::wallet::coins_said;
use crate::circles::pay::Terms;
use crate::json::Json;
use crate::text::units;
use crate::{calls, names, wire};

names! {
    pub enum PassAction { Details, View, Manage, Add, Extend }
    pub enum PassReading { Exempt, Unknown, Free, Checking, Lifetime, Needed, Expired, Today, Days }
    pub enum PassPosting { Reclaim, Paused, Unavailable, Wallet, Checking, Changed, Balance, One, Posts }
    pub enum PassInvite { Hidden, Waiting, Exempt, Unknown, Price }
}
wire! {
    pub struct PassEditor {
        pub access: AccessPrice,
        pub price: String,
        pub days: String,
        pub post: String,
    }
    pub struct PassLookup {
        pub until: bool,
        pub bills: bool,
        pub account: bool,
        pub price: bool,
    }
    pub struct PassOption {
        pub count: u32,
        pub cost: String,
        pub days: i64,
        pub quiet: bool,
    }
    pub struct PassOptions {
        pub buy: bool,
        pub offers: Vec<PassOption>,
    }
    pub struct PassSummary {
        pub locked: bool,
        pub reading: PassReading,
        pub posting: PassPosting,
        pub action: PassAction,
        pub show_reading: bool,
        pub show_posts: bool,
        pub show_price: bool,
        pub verify: bool,
    }
    pub struct PassButtons {
        pub changed: bool,
        pub allowed: bool,
        pub refresh: bool,
        pub access: bool,
        pub deposit: bool,
        pub add: bool,
    }
    pub struct PassIndex {
        pub total: u32,
        pub attention: u32,
        pub visible: Vec<u32>,
        pub invites: bool,
    }
    pub struct PassPerson {
        pub owner: bool,
        pub admin: bool,
        pub guest: bool,
        pub name: String,
    }
    pub struct PassPeople {
        pub any: bool,
        pub matches: Vec<u32>,
    }
}

fn options(pay: &Terms, reading: bool) -> PassOptions {
    let buy = !reading && pay.sells_access();
    let counts: &[u32] = match (buy, pay.days) {
        (false, _) => &[10, 50, 200],
        (true, 0) => &[1],
        _ => &[1, 3, 12],
    };
    let unit = if buy { pay.price } else { pay.post_price };
    // Terms::read bounds each unit to 10^30 and its duration to 3650 days.
    let offers = counts
        .iter()
        .enumerate()
        .map(|(index, &count)| PassOption {
            count,
            quiet: index != 0,
            cost: (unit * u128::from(count)).to_string(),
            days: if buy { pay.days * i64::from(count) } else { 0 },
        })
        .collect();
    PassOptions { buy, offers }
}

fn action(known: bool, s: &MemberAccess, here: bool, wallet: bool) -> PassAction {
    use PassAction::*;
    match () {
        _ if !known || s.checking || s.checking_price || s.price_changed || !here => Details,
        _ if !s.reads => View,
        _ if s.billed && (!wallet || s.leaving || s.posts.is_none()) => Manage,
        _ if s.billed && !s.can_post => Add,
        _ if s.expiring => Extend,
        _ if s.billed => Add,
        _ => Manage,
    }
}

fn needs_price(pay: &Terms, s: &MemberAccess, here: bool, wallet: bool) -> bool {
    here && wallet && (pay.bills_posts() || (s.until != Some(-1) && (!s.active || pay.days != 0)))
}

fn locked(s: &MemberAccess) -> bool {
    !s.reads || (s.billed && !s.can_post)
}

fn buttons(pay: &Terms, s: &MemberAccess, here: bool, wallet: bool, verify: bool, left: Option<&str>, confirmed: Option<PassOnChain>) -> PassButtons {
    let changed = confirmed.as_ref().is_some_and(|it| {
        !it.payee.eq_ignore_ascii_case(&pay.owner)
            || it.price != pay.price.to_string()
            || it.post_price != pay.post_price.to_string()
            || it.days != pay.days
    });
    let allowed = !verify || (confirmed.is_some() && !changed);
    PassButtons {
        changed,
        allowed,
        refresh: !allowed || s.checking || (s.billed && left.is_none() && wallet && here),
        access: allowed && (wallet || !here) && pay.sells_access() && !s.checking && s.until != Some(-1) && (!s.active || pay.days != 0),
        deposit: allowed && s.reads && s.billed && (left.is_some() || !here),
        add: left != Some("0"),
    }
}

calls! {
    now {
        /// New prices start at thirty days. A lifetime or post-only price
        /// remembers that default if the owner switches to a recurring charge.
        pub fn pass_editor(pay: Option<&str>) -> PassEditor {
            let terms = pay.and_then(Json::read).and_then(|v| Terms::read(&v));
            let (price, days, post) = terms.map(|p| (p.price, p.days, p.post_price)).unwrap_or_default();
            let access = match (price, days) {
                (0, _) => AccessPrice::Free,
                (_, 0) => AccessPrice::Once,
                _ => AccessPrice::Period,
            };
            let words = |n: u128| if n == 0 { String::new() } else { coins_said(&n.to_string(), 18) };
            PassEditor { access, price: words(price), days: if days == 0 { "30".into() } else { days.to_string() }, post: words(post) }
        }
        pub fn pass_lookup(pay: Option<&str>, exempt: bool, channel: bool, charged: bool, wallet: bool, here: bool) -> PassLookup {
            let terms = pay.and_then(Json::read).and_then(|v| Terms::read(&v));
            let until = !exempt && terms.as_ref().is_some_and(Terms::sells_access);
            let bills = !exempt && terms.as_ref().is_some_and(Terms::bills_posts) && (!channel || charged);
            let account = bills && wallet && here;
            PassLookup { until, bills, account, price: account && channel }
        }
        pub fn pass_owner(owner: &str, member: Option<&str>) -> bool {
            member == Some(owner)
        }
        pub fn pass_guest(owner: &str, member: Option<&str>, free: bool, remove: bool, shown: Option<&str>, current: Option<&str>) -> bool {
            pass_owner(owner,member) && free == remove && shown == current
        }
        pub fn pass_available(store: bool, restricted: bool) -> bool { !store && !restricted }
        pub fn pass_options(pay: &str, reading: bool) -> Option<PassOptions> {
            Some(options(&Terms::read(&Json::read(pay)?)?, reading))
        }
        pub fn pass_invite(store: bool, asks: bool, waiting: bool, exempt: bool, known: bool) -> PassInvite {
            if store || (!asks && !waiting) { return PassInvite::Hidden; }
            if waiting { return PassInvite::Waiting; }
            if exempt { return PassInvite::Exempt; }
            if known { PassInvite::Price } else { PassInvite::Unknown }
        }
        pub fn pass_summary(pay: Option<&str>, state: MemberAccess, exempt: bool, here: bool, wallet: bool) -> PassSummary {
            let terms = pay.and_then(Json::read).and_then(|v| Terms::read(&v));
            let s = &state;
            let reading = match () {
                _ if exempt => PassReading::Exempt,
                _ if terms.is_none() => PassReading::Unknown,
                _ if !terms.as_ref().is_some_and(Terms::sells_access) => PassReading::Free,
                _ if s.checking => PassReading::Checking,
                _ if s.until == Some(-1) => PassReading::Lifetime,
                _ if !s.active && s.until.unwrap_or(0) == 0 => PassReading::Needed,
                _ if !s.active => PassReading::Expired,
                _ if s.days == 1 => PassReading::Today,
                _ => PassReading::Days,
            };
            let posting = match () {
                _ if s.leaving && s.refund.as_ref().is_some_and(|r| r.ready) => PassPosting::Reclaim,
                _ if s.leaving => PassPosting::Paused,
                _ if !here => PassPosting::Unavailable,
                _ if !wallet => PassPosting::Wallet,
                _ if s.checking_price => PassPosting::Checking,
                _ if s.price_changed => PassPosting::Changed,
                _ if s.posts.is_none() => PassPosting::Balance,
                _ if s.posts.as_deref() == Some("1") => PassPosting::One,
                _ => PassPosting::Posts,
            };
            let verify = !exempt && terms.as_ref().is_some_and(|p| needs_price(p,s,here,wallet));
            PassSummary { locked: locked(s), reading, posting, action: action(terms.is_some(),s,here,wallet),
                show_reading: terms.as_ref().is_none_or(Terms::sells_access), show_posts: s.reads && terms.as_ref().is_some_and(Terms::bills_posts),
                show_price: !s.price_changed && !s.checking_price, verify }
        }
        pub fn pass_buttons(pay: &str, state: MemberAccess, here: bool, wallet: bool, left: Option<&str>, confirmed: Option<PassOnChain>) -> PassButtons {
            let Some(terms) = Json::read(pay).and_then(|v| Terms::read(&v)) else {
                return PassButtons { changed: false, allowed: false, refresh: true, access: false, deposit: false, add: false };
            };
            let verify = needs_price(&terms,&state,here,wallet);
            buttons(&terms,&state,here,wallet,verify,left,confirmed)
        }
        pub fn pass_index(attention: Vec<bool>, invites: u32, filter: &str) -> PassIndex {
            let total = (attention.len() as u32).saturating_add(invites);
            let visible = attention.iter().enumerate().filter(|(_,due)| match filter {
                "attention" => **due, "invites" => false, _ => true,
            }).map(|(index,_)|index as u32).collect();
            PassIndex { total, attention: attention.iter().filter(|it| **it).count() as u32, visible, invites: filter != "attention" }
        }
        pub fn pass_people(people: Vec<PassPerson>, query: &str) -> PassPeople {
            let query = units::trim(query).to_lowercase();
            let mut any = false;
            let mut matches = vec![];
            for (index,p) in people.iter().enumerate() {
                if p.owner || p.admin || p.guest { continue; }
                any = true;
                if p.name.to_lowercase().contains(&query) { matches.push(index as u32); }
            }
            PassPeople { any, matches }
        }
        /// Compare the same opaque record and account values before and after review.
        pub fn pass_current(wallet: &str, member: &str, pay: Option<&str>, now_wallet: Option<&str>, now_member: Option<&str>, now_pay: Option<&str>) -> bool {
            now_wallet == Some(wallet) && now_member == Some(member) && now_pay == pay
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> MemberAccess {
        MemberAccess {
            until: Some(0),
            active: false,
            reads: true,
            days: 0,
            expiring: false,
            checking: false,
            billed: true,
            leaving: false,
            checking_price: false,
            price_changed: false,
            can_post: false,
            posts: None,
            refund: None,
            attention: false,
        }
    }
    fn terms() -> Terms {
        Terms { owner: "0xab".into(), tag: String::new(), chain: 0, contract: String::new(), price: 10, days: 30, post_price: 2, signature: None }
    }
    #[test]
    fn owner_editor_defaults_and_precise_prices() {
        let recorded = Json::read(include_str!("../../vectors/rooms_editor_v1.json")).unwrap();
        for row in recorded.list().unwrap() {
            let [price, days, post, mode, expected_price, expected_days, expected_post] = row.list().unwrap() else { panic!() };
            let text = price.str().map(|price| {
                Terms {
                    owner: format!("0x{}", "ab".repeat(20)),
                    tag: format!("0x{}", "cd".repeat(32)),
                    contract: crate::circles::pay::CONTRACT.into(),
                    chain: 10143,
                    price: price.parse().unwrap(),
                    days: days.int().unwrap(),
                    post_price: post.str().unwrap().parse().unwrap(),
                    signature: None,
                }
                .write()
                .to_string()
            });
            let edit = pass_editor(text.as_deref());
            let access = match edit.access {
                AccessPrice::Free => "free",
                AccessPrice::Once => "once",
                AccessPrice::Period => "period",
            };
            assert_eq!(mode.str(), Some(access));
            assert_eq!(expected_price.str(), Some(edit.price.as_str()));
            assert_eq!(expected_days.str(), Some(edit.days.as_str()));
            assert_eq!(expected_post.str(), Some(edit.post.as_str()));
        }
    }

    #[test]
    fn the_selected_offer_determines_the_action_including_post_only_circles() {
        let recording = Json::read(include_str!("../../vectors/rooms_pay_v1.json")).unwrap();
        for row in recording.get("passes").unwrap().list().unwrap() {
            let [reading, sells_access, action, _old_handler] = row.list().unwrap() else { panic!() };
            let pay = Terms { price: if sells_access.bool().unwrap() { 10 } else { 0 }, ..terms() };
            let plan = options(&pay, reading.bool().unwrap());
            let unit = if plan.buy { pay.price } else { pay.post_price };
            assert_eq!(action.str(), Some(if plan.buy { "buy" } else { "deposit" }));
            for option in plan.offers {
                assert_eq!(option.cost, (unit * u128::from(option.count)).to_string());
            }
        }
    }

    #[test]
    fn recorded_pass_choices() {
        // Extracted from PaidCircleCard, CircleChatAccess and MemberPassPage before switching the app.
        let examples = Json::read(include_str!("../../vectors/pass_page_v1.json")).unwrap();
        for row in examples.list().unwrap() {
            let data = row.list().unwrap();
            let flags = data[1].int().unwrap();
            let bit = |position: u32| flags & (1i64 << position) != 0;
            let (wallet, here) = (bit(0), bit(1));
            match data[0].str().unwrap() {
                "offer" => {
                    let price = Terms { price: 10u128.pow(30), post_price: 98765432101234567890, days: flags, ..terms() };
                    let plan = options(&price, !data[2].bool().unwrap());
                    let rows = plan
                        .offers
                        .into_iter()
                        .map(|item| Json::List(vec![i64::from(item.count).into(), item.cost.into(), item.days.into()]))
                        .collect();
                    assert_eq!(Json::List(rows), data[3]);
                }
                "chat" => {
                    let s = MemberAccess {
                        reads: bit(3),
                        billed: bit(4),
                        can_post: bit(5),
                        checking: bit(6),
                        checking_price: bit(7),
                        price_changed: bit(8),
                        leaving: bit(9),
                        posts: (!bit(10)).then(|| "1".into()),
                        expiring: bit(11),
                        ..sample()
                    };
                    let label = match action(!bit(2), &s, here, wallet) {
                        PassAction::Details => "Details",
                        PassAction::View => "View pass",
                        PassAction::Manage => "Manage",
                        PassAction::Add => "Add posts",
                        PassAction::Extend => "Extend pass",
                    };
                    assert_eq!(Some(label), data[3].str());
                    assert_eq!(Some(locked(&s)), data[2].bool());
                }
                "member" => {
                    let p = terms();
                    let s = sample();
                    let observed = data[2].int().unwrap();
                    let verify = needs_price(&p, &s, here, wallet);
                    let confirmation = (observed != 0 && verify).then(|| PassOnChain {
                        pass: String::new(),
                        payee: "0xAB".into(),
                        price: "10".into(),
                        days: 30,
                        post_price: if observed == 1 { "2" } else { "3" }.into(),
                    });
                    let result = buttons(&p, &s, here, wallet, verify, (!bit(2)).then_some("1"), confirmation);
                    let got = [verify, result.changed, result.allowed, result.refresh, result.access, result.deposit];
                    assert_eq!(got.map(Json::Bool).as_slice(), &data[3..]);
                }
                _ => panic!("unexpected pass recording"),
            }
        }
    }

    #[test]
    fn stale_reviews_and_people() {
        assert!(pass_current("own", "id", Some("terms"), Some("own"), Some("id"), Some("terms")));
        assert!(!pass_current("own", "id", Some("terms"), Some("own"), Some("id"), None));
        assert!(!pass_current("own", "id", Some("terms"), Some("other"), Some("id"), Some("terms")));
        assert!(!pass_current("own", "id", Some("terms"), Some("own"), Some("other"), Some("terms")));
        assert!(pass_guest("a", Some("a"), true, true, Some("terms"), Some("terms")));
        assert!(!pass_guest("a", Some("b"), true, true, Some("terms"), Some("terms")));
        assert!(!pass_guest("a", Some("a"), false, true, Some("terms"), Some("terms")));
        let person = |owner, admin, guest| PassPerson { owner, admin, guest, name: "Someone".into() };
        let entries = vec![person(true, false, false), person(false, true, false), person(false, false, true), person(false, false, false)];
        assert_eq!(pass_people(entries, " SOME ").matches, [3]);
        assert_eq!(pass_index(vec![false, true, true], 2, "attention").visible, [1, 2]);
    }
}
