//! Checks a catalog before a single package is fetched. The device keeps the approved copies and the marks.
use super::asks::{self, MarketOp, MarketSigner};
use super::market::{Market, Own, needs_newer_app};
use crate::json::Json;
use crate::running::Core;
use crate::{calls, wire};
use std::collections::HashSet;

wire! {
    pub struct MarketHeader {
        pub key:String,
        pub value:String,
    }
    pub struct MarketRequest {
        pub method:String,
        pub url:String,
        pub headers:Vec<MarketHeader>,
        pub sign:Option<String>,
        pub most:u32,
        pub wait:i64,
    }
    pub struct MarketFailure {
        pub relay:bool,
        pub status:u32,
        pub code:String,
        pub words:String,
        pub issues:String,
    }

    pub struct MarketResponse {
        pub said: Option<String>,
        pub same: bool,
        pub failure: Option<MarketFailure>,
    }

    pub struct MarketPlan {
        pub hashes: Vec<String>,
        pub workers: u32,
        pub omitted: Vec<MarketOmitted>,
        pub verified: Vec<String>,
        pub checked: u32,
        pub problem: Option<String>,
    }
    pub struct MarketOmitted {
        pub id: String,
        pub reason: String,
    }
    pub struct MarketListing {
        pub id: String,
        pub sha256: String,
        pub version: String,
        pub newer: bool,
    }
    pub struct MarketNews {
        pub what: String,
        pub plugin: String,
        pub name: String,
        pub version: String,
    }
    pub struct MarketHeard {
        pub kept: String,
        pub news: Vec<MarketNews>,
    }
}

fn mine(kept: &str) -> Own {
    Own::open(Json::read(kept).as_ref())
}

fn as_hub(hub: &str) -> String {
    let hub = hub.trim();
    hub.strip_prefix("http").map_or_else(|| hub.to_owned(), |end| format!("ws{end}"))
}

fn ask_again(core: &mut Core) {
    crate::running::market_due(core);
    core.later("market", super::market::EVERY, ask_again);
}

calls! {
    now {
        /// The same host over HTTPS, or HTTP on this device only.
        pub fn market_place(hub: &str) -> Option<String> {
            asks::place(&as_hub(hub))
        }
        pub fn market_home(hub: &str) -> bool {
            crate::relays::choice::is_home(&as_hub(hub))
        }
        pub fn market_code(code: &str) -> bool {
            crate::files::is_hex(code, 32)
        }
        /// The words of a submission, report, or decision.
        pub fn market_words(typed: &str) -> String {
            asks::words(typed)
        }
        pub fn market_problem(words: &str, most: u32) -> Option<String> {
            asks::check_words(words, most as usize).err().map(Into::into)
        }
        pub fn market_cut(words: &str, most: u32) -> String {
            asks::cut(words, most as usize).into()
        }
        /// Does the developer have any submissions or listings to ask about?
        pub fn market_wanted(kept: &str) -> bool {
            mine(kept).is_wanted()
        }
        /// The developer sent a submission just now.
        pub fn market_submitted(kept: &str, id: &str, status: &str) -> String {
            let mut own = mine(kept);
            own.sent(id, status);
            own.to_keep()
        }
        /// What became of the developer's own submissions and listings.
        pub fn market_heard(kept: &str, said: &str) -> MarketHeard {
            let mut own = mine(kept);
            let news = own
                .hear(&Json::read(said).unwrap_or_default().into_map())
                .into_iter()
                .map(|it| MarketNews { what: it.what.into(), plugin: it.plugin, name: it.name, version: it.version })
                .collect();
            MarketHeard { kept: own.to_keep(), news }
        }
    }
    aside {
        /// Sign the exact bytes passed to the transport, including the path of a relay mounted below the root.
        pub fn market_request(
            op: MarketOp,
            hub: &str,
            id: &str,
            number: u32,
            body: Option<Vec<u8>>,
            mark: Option<&str>,
            signer: MarketSigner,
        ) -> Option<MarketRequest> {
            let got = op.request(&as_hub(hub), id, number, body, mark, signer)?;
            let headers = got.headers.into_iter().map(|(key, value)| MarketHeader { key: key.into(), value }).collect();
            Some(MarketRequest {
                method: got.method.into(),
                url: got.url,
                headers,
                sign: got.to_sign,
                most: got.most as u32,
                wait: got.wait,
            })
        }
        /// A file stays on the host. JSON answers cross once, after applying the operation's limits.
        pub fn market_response(op: MarketOp, status: u32, body: Vec<u8>, review: bool) -> MarketResponse {
            let mut response = MarketResponse { said: None, same: false, failure: None };
            match op.read(status.try_into().unwrap_or_default(), body, review) {
                Ok(asks::Answer::Same) => response.same = true,
                Ok(asks::Answer::File(_)) => (),
                Ok(asks::Answer::Said(data)) => response.said = Some(super::models::response(op,data).to_string()),
                Err(no) => {
                    let status = match (no.relay, no.code.as_str()) {
                        (false, "too_large") => 0,
                        (false, "review_denied") => 403,
                        _ => status,
                    };
                    response.failure = Some(MarketFailure { relay: no.relay, status, code: no.code, words: no.words, issues: Json::List(no.issues).to_string() });
                }
            }
            response
        }
    }
    turn {
        /// After startup, and again every six hours, ask the host to fetch the marketplace.
        pub fn market_follow(core: &mut Core, enabled: bool) {
            if enabled {
                core.later("market", super::market::FIRST, ask_again);
            } else {
                core.not_later("market");
            }
        }
        /// Checks approvals, skipping only signatures this device has checked itself.
        pub fn market_look(core: &mut Core, catalog: &str, verified: Vec<String>, team: Option<Vec<String>>) -> MarketPlan {
            super::turns::reviewers(core, team, None);
            let packs = &mut *core.packs;
            let list = Json::read(catalog).unwrap_or_default().into_map();
            let mut market = Market::default();
            market.listed(Ok(Some((list, None))), core.now);
            let mut known: HashSet<_> = verified.into_iter().collect();
            let mut checked = 0;
            let mut verified = Vec::new();
            let mut omitted = Vec::new();
            let hashes = market.look_with(
                &packs.installed,
                |entry| {
                    let mark = entry.approval.mark();
                    if known.contains(&mark) {
                        return true;
                    }
                    checked += 1;
                    if !entry.approval.is_signed() {
                        return false;
                    }
                    known.insert(mark.clone());
                    verified.push(mark);
                    true
                },
                |entry, code| omitted.push(MarketOmitted { id: entry.id.clone(), reason: code.into() }),
            );
            let problem = market.problem.map(Into::into);
            packs.store.pending = hashes.len() as u32;
            packs.store.fetching = hashes.iter().cloned().collect();
            packs.market = market;
            let workers = super::market_device::market_workers(packs.store.pending);
            MarketPlan { hashes, workers, omitted, verified, checked, problem }
        }
        /// Whether this package belongs on the shelf and in the cache.
        pub fn market_take(core: &mut Core, sha256: &str, package: Option<&[u8]>) -> bool {
            core.packs.market.take(sha256, package)
        }
        /// Only listings whose package was checked. The app draws them from the same bytes.
        pub fn market_listings(core: &mut Core, app: &str) -> Vec<MarketListing> {
            let packs = &mut *core.packs;
            packs.changed = true;
            packs
                .market
                .listings()
                .filter(|(entry, _)| {
                    !packs.installed.is_revoked(&entry.id, &entry.sha256) && entry.approval.is_by(&packs.installed.trusted)
                })
                .map(|(entry, pack)| MarketListing {
                    id: entry.id.clone(),
                    sha256: entry.sha256.clone(),
                    version: entry.version.clone(),
                    newer: needs_newer_app(pack, app),
                })
                .collect()
        }
    }
}
