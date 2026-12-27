//! Confirmed chat totals and open requests, from the ledger snapshot already on screen.
use super::amount::Amount;
use super::chain::Asset;
use super::payments::PaymentStands;
use crate::{calls, wire};
use std::collections::{HashMap, HashSet};

wire! {
    pub struct DrawerPayment {
        pub claim: String,
        pub coin: String,
        pub amount: String,
        pub mine: bool,
        pub stands: PaymentStands,
    }
    pub struct DrawerRequest { pub mine: bool, pub paid: bool }
    pub struct DrawerTotal { pub coin: String, pub amount: String }
    pub struct WalletDrawer {
        pub sent: Vec<DrawerTotal>,
        pub received: Vec<DrawerTotal>,
        pub waiting: u32,
        pub open: Vec<u32>,
        pub mine: Vec<u32>,
    }
}

fn totals(mut amounts: HashMap<String, Amount>) -> Vec<DrawerTotal> {
    Asset::all()
        .filter_map(|asset| {
            let coin = asset.id();
            let amount = amounts.remove(&coin)?.digits();
            Some(DrawerTotal { coin, amount })
        })
        .collect()
}

calls! {
    now {
        /// The first occurrence of a claim fixes its direction. A pending
        /// transfer counts once as waiting, never as part of a balance.
        pub fn wallet_drawer(payments: Vec<DrawerPayment>, requests: Vec<DrawerRequest>) -> WalletDrawer {
            let mut sent = HashMap::<String, Amount>::new();
            let mut received = HashMap::new();
            let mut waiting = 0;
            let mut seen = HashSet::new();
            for row in payments {
                if !seen.insert(row.claim) { continue; }
                match row.stands {
                    PaymentStands::Confirmed => {
                        // Cards carry at most 41 digits. Even u32::MAX cards
                        // cannot overflow a chain amount.
                        if row.amount.len() > super::cards::CARD_DIGITS { continue; }
                        let Some(value) = Amount::read(&row.amount) else { continue };
                        let side = if row.mine { &mut sent } else { &mut received };
                        let total = side.entry(row.coin).or_default();
                        *total = total.plus(value).expect("sum of card amounts");
                    }
                    PaymentStands::Unknown | PaymentStands::Awaited | PaymentStands::There => waiting += 1,
                    _ => {}
                }
            }
            let mut open = vec![];
            let mut mine = vec![];
            for (i, row) in requests.into_iter().enumerate() {
                if !row.paid {
                    let side = if row.mine { &mut mine } else { &mut open };
                    side.push(i as u32);
                }
            }
            WalletDrawer { sent: totals(sent), received: totals(received), waiting, open, mine }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;
    use crate::money::pages::{PayReview, pay_check};

    #[test]
    fn recorded_drawer() {
        let file = Json::read(include_str!("../../vectors/money_drawer_v9.json")).unwrap();
        let rows = |key| file.get(key).unwrap().list().unwrap();
        let payments = rows("payments")
            .iter()
            .map(|row| {
                let row = row.list().unwrap();
                let stands = match row[4].str().unwrap() {
                    "confirmed" => PaymentStands::Confirmed,
                    "pending" => PaymentStands::There,
                    "unknown" => PaymentStands::Unknown,
                    "failed" => PaymentStands::Failed,
                    "missing" => PaymentStands::Missing,
                    "unmatched" => PaymentStands::Unmatched,
                    _ => unreachable!(),
                };
                DrawerPayment {
                    claim: row[0].str().unwrap().into(),
                    coin: row[1].str().unwrap().into(),
                    amount: row[2].str().unwrap().into(),
                    mine: row[3].bool().unwrap(),
                    stands,
                }
            })
            .collect();
        let requests = rows("requests")
            .iter()
            .map(|row| {
                let row = row.list().unwrap();
                DrawerRequest { mine: row[0].bool().unwrap(), paid: row[1].bool().unwrap() }
            })
            .collect();
        let result = wallet_drawer(payments, requests);
        assert_eq!(result.waiting as i64, file.get("waiting").unwrap().int().unwrap());
        for (side, totals) in [("sent", result.sent), ("received", result.received)] {
            let wanted = file.get(side).unwrap();
            assert_eq!(totals.len(), wanted.members().len());
            for total in totals {
                assert_eq!(wanted.get_str(&total.coin), Some(total.amount.as_str()));
            }
        }
        for (key, indexes) in [("open", result.open), ("own", result.mine)] {
            assert_eq!(indexes, rows(key).iter().map(|it| it.int().unwrap() as u32).collect::<Vec<_>>());
        }
    }

    #[test]
    fn recorded_external_confirmation() {
        let file = Json::read(include_str!("../../vectors/money_drawer_v9.json")).unwrap();
        let approved = file.get("approvals").unwrap().list().unwrap();
        let shown = PayReview {
            coin: "143".into(),
            amount: "40".into(),
            from: "here".into(),
            to: "there".into(),
            friend: String::new(),
            chat: String::new(),
            request: None,
            note: String::new(),
        };
        for mask in 0..256i64 {
            let mut current = shown.clone();
            if mask & 8 != 0 {
                current.from = "elsewhere".into();
            }
            if mask & 16 != 0 {
                current.coin = "143:usdc".into();
            }
            if mask & 64 != 0 {
                current.to = "other".into();
            }
            if mask & 128 != 0 {
                current.amount = "20".into();
            }
            assert_eq!(
                pay_check(shown.clone(), current, mask & 4 == 0, mask & 2 == 0, mask & 1 != 0, mask & 32 == 0),
                approved.iter().any(|value| value.int() == Some(mask))
            );
        }
    }
}
