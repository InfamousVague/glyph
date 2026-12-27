//! What money asks of whoever runs the core: a chain's servers, the relay that keeps Stardust, and a signature. Where each
//! is found and what its answer says is worked out here.
use super::chain::{Fault, Question, Way, read_reply};
use super::stardust::Request;
use super::told::Ask;
use crate::crypto::sha256;
use crate::files::hex;
use crate::json::Json;
use crate::money::tx::hexed;
use crate::relays::request::{Base, headers, words_to_sign};
use crate::running::{Core, chain_ask, money_relay, sign, wallet_sign, web_ask};
use crate::{calls, wire};

wire! {
    pub struct MoneyRead {
        pub most: u32,
        pub ms: u32,
    }

    /// What a server on the web answered.
    pub struct WebSaid {
        pub status: u32,
        pub body: Vec<u8>,
        /// Its header `x-relay-pass`, by which a relay says that it handed the question on.
        pub passed: Option<String>,
    }
    pub struct WebHeader {
        pub name: String,
        pub value: String,
    }
    /// The relay that keeps an account's Stardust, and whom it knows the account by.
    pub struct MoneyRelay {
        pub hub: String,
        /// Empty with no account.
        pub id: String,
        pub key: Vec<u8>,
    }
}

calls! {
    now {
        /// A direct lookup can include a whole block. A payment must use the relay.
        pub fn chain_read_limit(straight: bool) -> MoneyRead {
            MoneyRead { most: if straight { 512 * 1024 } else { 256 * 1024 }, ms: 10_000 }
        }
        /// A transfer and its receipt only need a small answer.
        pub fn stardust_read(path: &str) -> MoneyRead {
            let small = ["/souls/send", "/souls/receipt"].iter().any(|suffix| path.ends_with(suffix));
            MoneyRead { most: if small { 16 * 1024 } else { 64 * 1024 }, ms: 20_000 }
        }
    }
}

impl WebSaid {
    fn status(&self) -> u16 {
        self.status.try_into().unwrap_or(0)
    }
}

type Then = Box<dyn FnOnce(&mut Core, Result<Json, Fault>) + Send>;

/// Asks, and does `then` with the answer. What the person is asked is not asked here.
pub fn ask(core: &mut Core, what: Ask, by: Option<&str>, then: Then) {
    match what {
        Ask::Chain(question, server) => ask_chain(core, &question, server, then),
        Ask::Relay(request) => ask_relay(core, "stardust", request, then),
        Ask::Sign(hash) => {
            let said = |it: Vec<u8>| Json::from(hexed(&it));
            wallet_sign(core, by.unwrap_or_default(), &hash, move |core, it| then(core, it.map(said).ok_or(Fault::Silent)));
        }
        Ask::Agree(_) => then(core, Err(Fault::Silent)),
    }
}

fn ask_chain(core: &mut Core, question: &Question, server: &str, then: Then) {
    let way = question.way;
    let direct = way == Way::Straight;
    core.ask_within(chain_read_limit(direct).ms, |core| {
        chain_ask(core, server, direct, &question.body(), move |core, said| {
            let read = |it: WebSaid| read_reply(way, it.status(), it.passed.as_deref(), &it.body);
            then(core, said.map_or(Err(Fault::Silent), read));
        });
    });
}

pub(super) fn gift_body(to: Option<(&str, i64)>, id: &str) -> Json {
    match to {
        Some((to, count)) => crate::json!({"to":to,"souls":count,"id":id}),
        None => crate::json!({"id":id}),
    }
}

pub(super) fn gift(core: &mut Core, to: Option<(&str, i64)>, id: &str, time: i64, then: Then) {
    let path = if to.is_some() { "/send" } else { "/receipt" };
    let body = gift_body(to, id);
    ask_relay(core, "souls", Request { path: path.into(), body: Some(body.to_string()), time }, then);
}

fn ask_relay(core: &mut Core, service: &'static str, request: Request, then: Then) {
    let me = core.me.clone();
    money_relay(core, move |core, relay| {
        let Some((relay, base)) = relay.and_then(|it| Some((Base::service(&it.hub, service)?, it)).map(|(base, it)| (it, base))) else {
            return then(core, Err(Fault::Silent));
        };
        if service == "souls" && (me.is_empty() || relay.id != me || core.me != me) {
            return then(core, Err(Fault::Refused("no_identity".into())));
        }
        let path = format!("{}{}", base.path, request.path);
        let url = format!("{}{path}", base.origin);
        let Some(body) = request.body.clone() else { return post(core, &url, vec![], request, then) };
        if relay.id.is_empty() {
            return then(core, Err(Fault::Refused("no_identity".into())));
        }
        let time = request.time;
        let words = words_to_sign(service, "POST", &path, time, &hex(&sha256(body.as_bytes())));
        sign(core, &relay.id, &words, move |core, signature| {
            if core.me != me {
                return then(core, Err(Fault::Silent));
            }
            let Some(signature) = signature.filter(|it| it.len() == 64) else { return then(core, Err(Fault::Silent)) };
            let mut all = vec![WebHeader { name: "content-type".into(), value: "application/json; charset=utf-8".into() }];
            all.extend(headers(&relay.key, time, &signature).map(|(name, value)| WebHeader { name: name.into(), value }));
            post(core, &url, all, request, then);
        });
    });
}

fn post(core: &mut Core, url: &str, headers: Vec<WebHeader>, request: Request, then: Then) {
    let body = request.body.clone();
    core.ask_within(stardust_read(url).ms, |core| {
        web_ask(core, url, headers, body.as_deref(), move |core, said| {
            then(core, said.map_or(Err(Fault::Silent), |it| request.read_answer(it.status(), &it.body)));
        });
    });
}

pub(super) fn seen(core: &mut Core, ids: Vec<&str>) {
    crate::running::money_say(core, &crate::json!({"dir": "souls-seen", "ids": ids}).to_string());
}

pub(super) fn ask_balance(core: &mut Core) {
    crate::running::money_say(core, r#"{"dir":"souls?"}"#);
}

pub(super) fn showcase(core: &mut Core, badge: &str, then: impl FnOnce(&mut Core, Option<String>) + Send + 'static) {
    crate::running::money_directory(core, &crate::json!({"dir": "showcase", "badge": badge}).to_string(), "souls", then);
}

pub(super) fn buy(core: &mut Core, item: &str, then: impl FnOnce(&mut Core, Option<String>) + Send + 'static) {
    crate::running::money_directory(core, &crate::json!({"dir": "shop-buy", "item": item}).to_string(), "shop-buy", then);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_answer_deadline_includes_the_body() {
        use crate::money::chain::MONAD;
        use crate::running::tests::Device;
        let mut device = Device::new([]);
        let question = Question { way: Way::Relay, chain: &MONAD, method: "eth_blockNumber", params: Json::List(vec![]) };
        let record = |name: &'static str| -> Then {
            Box::new(move |core, reply| {
                assert_eq!(reply, Err(Fault::Silent));
                core.keep(name, core.now.to_string());
            })
        };
        device.turn(|core| {
            ask_chain(core, &question, "test", record("chain"));
            let request = Request { path: "/receipt".into(), body: None, time: 0 };
            post(core, "test", vec![], request, record("directory"));
        });
        for (now, chain, directory) in [(9999, "", ""), (10000, "10000", ""), (19999, "10000", ""), (20000, "10000", "20000")] {
            device.now = now;
            device.turn(|core| {
                assert_eq!(core.kept("chain"), chain);
                assert_eq!(core.kept("directory"), directory);
            });
        }
    }

    #[test]
    fn the_existing_relay_and_chain_read_limit_limits() {
        let paths = ["/stardust/souls", "/souls/send", "/p/souls/receipt", "/other/receipt", "/souls/send/", "/souls/send-me"];
        assert_eq!(paths.map(|path| stardust_read(path).most), [65536, 16384, 16384, 65536, 65536, 65536]);
        assert_eq!(stardust_read("/souls/send").ms, 20000);
        assert_eq!([false, true].map(|direct| chain_read_limit(direct).most), [262144, 524288]);
        assert_eq!(chain_read_limit(true).ms, 10000);
    }
}
