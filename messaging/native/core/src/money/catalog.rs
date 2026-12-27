//! The wallet choices common to all clients. Device keys and opening a pairing link belong to the host.
use super::chain::{Asset, BUILT_IN, CONNECTED, Chain, MONAD, STARDUST, TESTNET, USDC};
use super::payments::PaymentStands;
use crate::{calls, names, wire};

names! {
    /// The states a payment card can show, independent of which wallet sent it.
    pub enum WalletCardState { Confirmed, Pending, Failed, Unmatched, Missing, Unknown }
}

impl From<PaymentStands> for WalletCardState {
    fn from(it: PaymentStands) -> Self {
        match it {
            PaymentStands::Confirmed => Self::Confirmed,
            PaymentStands::Awaited | PaymentStands::There => Self::Pending,
            PaymentStands::Failed | PaymentStands::Replaced => Self::Failed,
            PaymentStands::Unmatched => Self::Unmatched,
            PaymentStands::Missing => Self::Missing,
            PaymentStands::Unknown => Self::Unknown,
        }
    }
}

wire! {
    pub struct WalletTarget {
        pub name: String,
        pub universal: String,
    }
    pub struct WalletCatalog {
        pub monad: i64,
        pub testnet: i64,
        pub stardust: String,
        pub usdc: String,
        pub chains: Vec<i64>,
        pub connected: Vec<String>,
        pub built_in: Vec<String>,
        pub apps: Vec<WalletTarget>,
        pub works_with: Vec<String>,
    }
    pub struct WalletReceiving {
        pub name: String,
        pub symbols: Vec<String>,
    }
    pub struct WalletSharing {
        pub address: String,
        pub chains: Vec<i64>,
    }
}

calls! {
    now {
        /// Public derivation path used by the device, m/44'/60'/0'/0/1.
        pub fn wallet_key_path() -> Vec<u32> {
            vec![0x8000002c, 0x8000003c, 0x80000000, 0, 1]
        }
        pub fn wallet_catalog() -> WalletCatalog {
            let mut chains = Vec::new();
            for asset in CONNECTED {
                if !chains.contains(&asset.chain.id) {
                    chains.push(asset.chain.id);
                }
            }
            let apps = [
                ("MetaMask", "https://metamask.app.link"),
                ("Trust Wallet", "https://link.trustwallet.com"),
                ("Rainbow", "https://rnbwapp.com"),
            ].into_iter().map(|(name, universal)| WalletTarget { name: name.into(), universal: universal.into() }).collect();
            let works_with = ["Coinbase Wallet", "MetaMask", "Phantom", "Trust Wallet", "Binance Wallet", "Kraken Wallet", "OKX Wallet",
                              "Rainbow", "Ledger Live"].map(String::from).into();
            WalletCatalog { monad: MONAD.id, testnet: TESTNET.id, stardust: STARDUST.id(), usdc: USDC.id(), chains,
                connected: CONNECTED.map(Asset::id).into(), built_in: BUILT_IN.map(Asset::id).into(), apps, works_with }
        }
        pub fn wallet_tx_page(chain: i64, hash: &str) -> Option<String> {
            Some(format!("{}/tx/{hash}", Chain::of(chain)?.explorer))
        }
        pub fn wallet_address_page(chain: i64, address: &str) -> Option<String> {
            Some(format!("{}/address/{address}", Chain::of(chain)?.explorer))
        }
        /// Preserve the order in the card, including when the built-in wallet comes first.
        pub fn wallet_receiving(chains: Vec<i64>) -> Vec<WalletReceiving> {
            chains.into_iter().filter_map(Chain::of).map(|chain| WalletReceiving {
                name: chain.name.into(),
                symbols: Asset::all().filter(|it| it.chain.id == chain.id).map(|it| it.symbol.into()).collect(),
            }).collect()
        }
        pub fn wallet_card_address(address: &str, chains: Vec<i64>, chain: i64) -> Option<String> {
            chains.contains(&chain).then(|| address.to_owned())
        }
        pub fn wallet_sharing(chain: Option<i64>, address: Option<&str>) -> Option<WalletSharing> {
            Some(WalletSharing { address: address?.into(), chains: vec![Chain::of(chain?)?.id] })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{json, json::Json};

    #[test]
    fn released_choices_and_address_cards() {
        // The choices, addresses and links from v0.16.6 lib/wallet/{wallet,own_wallet,chains,pay_card}.dart.
        let old = Json::read(include_str!("../../vectors/wallet_catalog_v1.json")).unwrap();
        let c = wallet_catalog();
        let networks = super::super::wallet::money_chains()
            .into_iter()
            .map(|it| json!([it.id, it.native_coin, it.symbol, it.explorer_name, wallet_tx_page(it.id, "value"), wallet_address_page(it.id, "to")]))
            .collect::<Vec<_>>();
        let cards = old
            .get("cards")
            .unwrap()
            .list()
            .unwrap()
            .iter()
            .map(|row| {
                let ids: Vec<_> = row.list().unwrap()[0].list().unwrap().iter().map(|id| id.int().unwrap()).collect();
                let details = wallet_receiving(ids.clone());
                let names = details.iter().map(|it| it.name.as_str()).collect::<Vec<_>>().join(" and ");
                let accepts = details.iter().map(|it| format!("{} on {}", it.symbols.join(" and "), it.name)).collect::<Vec<_>>().join(" · ");
                let addresses = [c.monad, c.testnet].map(|id| wallet_card_address("a", ids.clone(), id)).to_vec();
                json!([ids, names, accepts, addresses])
            })
            .collect::<Vec<_>>();
        let apps = c.apps.into_iter().map(|app| json!([app.name, app.universal])).collect::<Vec<_>>();
        assert_eq!(
            old,
            json!({
                "path": wallet_key_path().into_iter().map(i64::from).collect::<Vec<_>>(),
                "links": apps, "works": c.works_with, "chains": c.chains, "connected": c.connected, "builtIn": c.built_in,
                "networks": networks, "cards": cards
            })
        );
        assert_eq!(wallet_sharing(Some(c.monad), Some("a")).unwrap().chains, [c.monad]);
        assert!(wallet_sharing(None, Some("a")).is_none());
        assert!(wallet_sharing(Some(c.monad), None).is_none());
        assert!(wallet_sharing(Some(-1), Some("a")).is_none());
    }

    #[test]
    fn card_state_matches_the_dart_adapter() {
        let old = Json::read(include_str!("../../vectors/wallet_card_state_v1.json")).unwrap();
        for key in ["unknown", "awaited", "there", "confirmed", "failed", "unmatched", "missing", "replaced"] {
            let state = WalletCardState::from(PaymentStands::named(key).unwrap());
            assert_eq!(state, WalletCardState::named(old.get(key).unwrap().str().unwrap()).unwrap());
        }
    }
}
