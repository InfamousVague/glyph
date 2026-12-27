//! A device's VPN lease. The authority grants a lease, a node takes it and the device starts
//! WireGuard. A reconnect uses the existing lease without asking the wallet again.
use super::spending::{SpendReference, finish_order, reserve};
use crate::crypto::{self, curve25519::shared_public, random};
use crate::files::hex;
use crate::json::{Json, Map};
use crate::relays::request::words_to_sign;
use crate::running::{self, Core, Engine};
use crate::text::{base64, units};
use crate::time::{DAY, MINUTE, day};
use crate::{calls, json, names, wire};
use zeroize::Zeroizing;

const POLL: &str = "vpn:usage";
names! {
    pub enum VpnPhase {
        Off,
        Connecting,
        Signing,
        On,
    }
}

wire! {
    pub struct VpnNode {
        pub code: String,
        pub city: String,
        pub endpoint: String,
        pub server: String,
        pub api: String,
        pub full: bool,
        pub lat: Option<f64>,
        pub lon: Option<f64>,
    }
    pub struct VpnUsage {
        pub used: i64,
        pub free: i64,
        pub extra: i64,
        pub limit: i64,
        pub resets_at: i64,
        pub mbit: i64,
        pub wallet: Option<String>,
        pub lease: Option<String>,
        pub used_free: i64,
        pub used_bought: i64,
        pub left: i64,
        pub spent: bool,
    }
    pub struct VpnProblem {
        pub code: String,
        pub message: Option<String>,
        pub reconnect: bool,
    }
    pub struct VpnPack {
        pub gb: i64,
        pub price: i64,
    }
    pub struct VpnNow {
        pub phase: VpnPhase,
        pub wanted: bool,
        pub chosen: Option<String>,
        pub node: Option<String>,
        pub selected: Option<u32>,
        pub sizes: Vec<i64>,
        pub nodes_asked: bool,
        pub nodes: Vec<VpnNode>,
        pub usage: Option<VpnUsage>,
        pub problem: Option<VpnProblem>,
        pub lease: Option<String>,
        pub buying: bool,
        pub buy_problem: Option<VpnProblem>,
        pub per_gb: i64,
        pub packs: Vec<VpnPack>,
    }
    pub struct VpnResponse {
        pub status: u32,
        pub body: Vec<u8>,
    }
    pub struct VpnSigned {
        pub value: String,
        pub problem: Option<VpnProblem>,
    }
}

fn no(code: &str) -> VpnProblem {
    VpnProblem { code: code.into(), message: None, reconnect: false }
}

impl VpnNode {
    fn read(it: &Json) -> Option<Self> {
        let text = |name| it.get_str(name).map(str::to_owned);
        let code = text("code")?;
        if code.is_empty() || code.len() > 24 || !code.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
            return None;
        }
        let city = text("city")?;
        let endpoint = text("endpoint").filter(|s| s.contains(':') && one_line(s))?;
        let server = text("server").filter(|s| vpn_key(s))?;
        let api = text("api").filter(|s| (s.starts_with("https://") || s.starts_with("http://")) && one_line(s))?;
        let full = it.get("full").and_then(Json::bool) == Some(true);
        let coordinate = |name| it.get(name).and_then(Json::real).filter(|n| n.is_finite());
        Some(Self { code, city, server, endpoint, api, full, lat: coordinate("lat"), lon: coordinate("lon") })
    }
}

impl VpnUsage {
    fn read(it: &Json) -> Option<Self> {
        let n = |key| it.get(key).and_then(Json::int);
        let (used, free, extra, limit) = (n("used")?, n("free")?, n("extra").unwrap_or(0), n("limit")?);
        let resets_at = n("resetsAt").filter(|at| at.unsigned_abs() <= 8_640_000_000_000_000)?;
        let mbit = n("mbit").unwrap_or(20);
        let wallet = it.get_str("wallet").map(str::to_owned);
        let lease = it.get_str("lease").map(str::to_owned);
        Some(Self {
            used,
            free,
            extra,
            limit,
            resets_at,
            mbit,
            wallet,
            lease,
            used_free: used.min(free),
            used_bought: used.saturating_sub(free).min(extra).max(0),
            left: limit.saturating_sub(used).max(0),
            spent: used >= limit,
        })
    }
}

fn one_line(s: &str) -> bool {
    !s.contains(['\n', '\r', '\0'])
}

struct Lease {
    signed: Json,
    key: Zeroizing<String>,
    node: String,
    id: String,
    until: i64,
}

impl Lease {
    fn read(signed: &Json, key: &str) -> Option<Self> {
        signed.get_str("sig")?;
        let lease = signed.get("lease")?;
        lease.get_str("wallet")?;
        if !vpn_key(key) {
            return None;
        }
        Some(Self {
            signed: signed.clone(),
            key: Zeroizing::new(key.to_owned()),
            node: lease.get_str("node")?.into(),
            id: lease.get_str("id")?.into(),
            until: lease.get("until")?.int()?,
        })
    }

    fn good(&self, now: i64) -> bool {
        self.until.saturating_sub(now) > MINUTE
    }

    fn config(&self, node: &VpnNode, reply: &Json) -> Option<Zeroizing<String>> {
        let address = reply.get_str("address").filter(|s| one_line(s))?;
        let dns = reply.get_str("dns").unwrap_or("");
        let server = reply.get_str("server").filter(|s| vpn_key(s)).unwrap_or(&node.server);
        let endpoint = reply.get_str("endpoint").filter(|s| s.contains(':')).unwrap_or(&node.endpoint);
        let allowed = reply.get_str("allowed").filter(|s| !s.is_empty()).unwrap_or("0.0.0.0/0, ::/0");
        if ![dns, endpoint, allowed].into_iter().all(one_line) {
            return None;
        }
        let dns = if dns.is_empty() { String::new() } else { format!("DNS = {dns}\n") };
        Some(Zeroizing::new(format!(
            "[Interface]\nPrivateKey = {}\nAddress = {address}\n{dns}\n[Peer]\nPublicKey = {server}\nAllowedIPs = {allowed}\nEndpoint = {endpoint}\nPersistentKeepalive = 25\n",
            self.key.as_str()
        )))
    }
}

#[allow(clippy::derivable_impls, reason = "names! defines the wire enum and has no default variant annotation")]
impl Default for VpnPhase {
    fn default() -> Self {
        Self::Off
    }
}

#[derive(Default)]
pub struct Vpn {
    epoch: u32,
    authority: String,
    offered: bool,
    interval: i64,
    last: i64,
    chosen: Option<String>,
    lease: Option<Lease>,
    wanted: bool,
    phase: VpnPhase,
    problem: Option<VpnProblem>,
    nodes_asked: bool,
    nodes: Vec<VpnNode>,
    usage: Option<VpnUsage>,
    per_gb: i64,
    packs: Vec<VpnPack>,
    buying: bool,
    signing: Option<(u32, LeaseOrder, String)>,
    spend: Option<Order>,
    buy_problem: Option<VpnProblem>,
    attempt: u32,
    number: u32,
}
impl Engine for Vpn {}

impl Vpn {
    fn restore(&mut self, kept: &str) {
        let Some(record) = Json::read(kept) else { return };
        self.chosen = record.get_str("node").map(str::to_owned);
        self.lease = record.get("lease").and_then(|j| Lease::read(j.get("signed")?, j.get_str("key")?));
        self.wanted = self.lease.is_some() && record.get("on") == Some(&Json::Bool(true));
    }

    fn kept(&self) -> Zeroizing<String> {
        let mut map = Map::default();
        if let Some(code) = &self.chosen {
            map.set("node", code.as_str());
        }
        if let Some(l) = &self.lease {
            map.set("lease", json!({"signed":l.signed.clone(),"key":l.key.as_str()}));
        }
        if self.wanted {
            map.set("on", true);
        }
        Zeroizing::new(Json::Map(map)).secret()
    }

    fn node(&self) -> Option<&VpnNode> {
        self.nodes.iter().find(|n| Some(&n.code) == self.chosen.as_ref()).or_else(|| self.nodes.iter().find(|n| !n.full))
    }

    fn usage(&mut self, body: &Json) -> bool {
        let Some(u) = body.get("usage").and_then(VpnUsage::read) else { return false };
        self.usage = Some(u);
        true
    }

    fn nodes(&mut self, now: i64, body: &Json) {
        self.nodes = body.get("nodes").and_then(Json::list).unwrap_or_default().iter().filter_map(VpnNode::read).collect();
        self.per_gb = body.get("stardustPerGb").and_then(Json::int).unwrap_or(0).max(0);
        self.packs = body
            .get("packs")
            .and_then(Json::list)
            .unwrap_or_default()
            .iter()
            .filter_map(|p| {
                let gb = p.int()?;
                let price = self.per_gb.checked_mul(gb)?;
                (gb > 0 && price > 0).then_some(VpnPack { gb, price })
            })
            .collect();
        if self.usage.is_none()
            && let Some(free) = body.get("free").and_then(Json::int)
        {
            let mut end = now.div_euclid(DAY) * DAY;
            for _ in 0..31 {
                end += DAY;
                if day(end).ends_with("-01") {
                    break;
                }
            }
            let mbit = body.get("mbit").and_then(Json::int).unwrap_or(20);
            self.usage = VpnUsage::read(&json!({"used":0_i64,"free":free,"limit":free,"resetsAt":end,"mbit":mbit}));
        }
    }
}

names! {
    pub enum VpnDeviceState { Off, Connecting, On, Error }
    pub enum VpnOffer { Hidden, Channel, Library }
    pub enum VpnPortError { Proxy, Address, Other }
}
wire! {
    pub struct VpnRequest {
        pub method: String,
        pub headers: Vec<VpnHeader>,
        pub body: Vec<u8>,
        pub most: u32,
        pub wait_ms: i64,
    }
    pub struct VpnHeader {
        pub key: String,
        pub value: String,
    }
    pub struct VpnTransportPlan {
        pub body: bool,
        pub tunnel: bool,
        pub connect_ms: i64,
    }
    pub struct VpnTimers {
        pub watch_ms: i64,
        pub usage_ms: i64,
        pub connect_ms: i64,
    }
}

calls! {
    now {
        pub fn vpn_authority(backend: &str) -> String {
            format!("{backend}/vpn")
        }
        /// Lease requests must reach the authority even when the current
        /// tunnel cannot carry any traffic.
        pub fn vpn_transport_plan(method: &str) -> VpnTransportPlan {
            VpnTransportPlan { body: method != "GET", tunnel: false, connect_ms: vpn_timers().connect_ms }
        }
        pub fn vpn_device_up(state: VpnDeviceState) -> bool {
            state == VpnDeviceState::On
        }
        pub fn vpn_accept_chunk(read: i64, piece: i64, most: i64) -> bool {
            read >= 0 && piece >= 0 && read.checked_add(piece).is_some_and(|n| n <= most)
        }
        pub fn vpn_prepared(granted: Option<bool>, code: Option<&str>) -> String {
            match granted {
                Some(true) => "",
                Some(false) => "permission",
                None => code.unwrap_or("tunnel"),
            }.into()
        }
        pub fn vpn_account(ready: bool, addresses: Vec<Option<String>>) -> VpnSigned {
            if !ready {
                return VpnSigned { value: String::new(), problem: Some(no("no_wallet")) };
            }
            // The first chain determines the address even if it has no account.
            VpnSigned { value: addresses.into_iter().next().flatten().unwrap_or_default(), problem: None }
        }
        pub fn vpn_wallet_failure(message: Option<String>, reconnect: bool) -> VpnSigned {
            VpnSigned { value: String::new(), problem: Some(VpnProblem { message, reconnect, ..no("wallet") }) }
        }
        pub fn vpn_spend_failure(code: Option<&str>, message: Option<String>) -> VpnProblem {
            VpnProblem { message, ..no(code.unwrap_or("stardust")) }
        }
        pub fn vpn_timers() -> VpnTimers {
            VpnTimers { watch_ms: 1000, usage_ms: MINUTE, connect_ms: 15_000 }
        }
        pub fn vpn_device_state(code: Option<i64>, state: Option<String>) -> VpnDeviceState {
            use VpnDeviceState::*;
            match (code, state.as_deref()) {
                (Some(1), _) | (None, Some("connecting")) => Connecting,
                (Some(2), _) | (None, Some("on")) => On,
                (Some(3), _) | (None, Some("error")) => Error,
                _ => Off,
            }
        }
        pub fn vpn_offer(store: bool, page: bool, ios: bool) -> VpnOffer {
            if store || page {
                VpnOffer::Hidden
            } else if ios {
                VpnOffer::Channel
            } else {
                VpnOffer::Library
            }
        }
        pub fn vpn_user() -> String {
            hex(&random::<24>())
        }
        pub fn vpn_port_error(port: i64) -> Option<VpnPortError> {
            match port {
                1..=65535 => None,
                -2 => Some(VpnPortError::Proxy),
                -4 => Some(VpnPortError::Address),
                _ => Some(VpnPortError::Other),
            }
        }
        pub fn vpn_resume_check(offered: bool, wanted: bool) -> bool {
            offered && wanted
        }
        pub fn vpn_follow(phase: VpnPhase) -> bool {
            phase == VpnPhase::On
        }
        pub fn vpn_price(packs: Vec<VpnPack>, gb: i64) -> i64 {
            packs.iter().find(|p| p.gb == gb).map_or(0, |p| p.price)
        }
        pub fn vpn_request(body: Option<String>, time: i64, signature: &[u8], key: &[u8]) -> VpnRequest {
            let mut headers = vec![];
            let mut header = |key: &str, value: String| headers.push(VpnHeader { key: key.into(), value });
            let method = if body.is_some() {
                header("content-type", "application/json; charset=utf-8".into());
                "POST"
            } else {
                "GET"
            };
            if !signature.is_empty() {
                for (name, value) in crate::relays::request::headers(key, time, signature) {
                    header(name, value);
                }
            }
            VpnRequest { method: method.into(), headers, body: body.unwrap_or_default().into_bytes(), most: 64 * 1024, wait_ms: 20_000 }
        }
        pub fn vpn_key(key: &str) -> bool {
            key.len() == 44 && key.ends_with('=') && base64::exactly::<32>(key).is_some()
        }
        pub fn vpn_wallet_words(wallet: &str, node: &str, device: &str, hub_id: &str, nonce: &str) -> String {
            format!(
                "Uplink VPN\n\nConnect this device to the {node} relay.\n\nWallet: {wallet}\nDevice: {device}\nUplink id: {hub_id}\nNonce: {nonce}"
            )
        }
        pub fn vpn_app_words(path: &str, time: i64, sha: &str) -> Vec<u8> {
            words_to_sign("vpn", "POST", path, time, sha)
        }
    }
    turn {
        /// The device's vault item under vpn, read again after any restart.
        pub fn vpn_begin(core: &mut Core, authority: &str, offered: bool, kept: &str, interval: i64) {
            core.not_later(POLL);
            *core.vpn = Vpn {
                epoch: core.vpn.epoch.wrapping_add(1),
                authority: authority.trim_end_matches('/').into(),
                offered,
                interval: interval.max(1),
                ..Vpn::default()
            };
            core.vpn.restore(kept);
        }
        pub fn vpn_nodes(core: &mut Core, number: u32) {
            nodes(core, Box::new(move |core| done(core, number, true)));
        }
        pub fn vpn_usage(core: &mut Core, number: u32, poll: bool) {
            usage(core, number, poll);
        }
        pub fn vpn_choose(core: &mut Core, number: u32, code: &str) {
            if core.vpn.chosen.as_deref() == Some(code) {
                return done(core, number, true);
            }
            core.vpn.chosen = Some(code.into());
            if core.vpn.wanted {
                off(core, number, None, true);
            } else {
                save(core, move |core| done(core, number, true));
            }
        }
        pub fn vpn_on(core: &mut Core, number: u32) {
            if matches!(core.vpn.phase, VpnPhase::Connecting | VpnPhase::Signing) {
                return done(core, number, false);
            }
            let attempt = begin(core, number);
            if !core.vpn.offered {
                return fail(core, no("not_offered"));
            }
            running::vpn_prepare(core, move |core, result| {
                if !live(core, attempt) {
                    return;
                }
                match result.as_deref() {
                    Some("") => connect(core, attempt, false),
                    Some("permission") => fail(core, no("permission")),
                    Some("not_offered") => fail(core, no("not_offered")),
                    _ => fail(core, no("tunnel")),
                }
            });
        }
        /// An answer from a wallet is for one attempt only.
        pub fn vpn_signed(core: &mut Core, ticket: u32, reply: VpnSigned) {
            let Some((_, order, nonce)) = core.vpn.signing.take_if(|(id, ..)| *id == ticket) else { return };
            if !live(core, order.attempt) {
                return;
            }
            if let Some(e) = reply.problem {
                return fail(core, e);
            }
            core.vpn.phase = VpnPhase::Connecting;
            order.ask(core, &nonce, Some(reply.value));
        }
        pub fn vpn_spent(core: &mut Core, id: &str, problem: Option<VpnProblem>) {
            let Some(order) = core.vpn.spend.take_if(|order| order.id == id) else { return };
            finish_order(core, &order.scope, &order.id, problem.as_ref().map(|e| e.code.as_str()));
            if let Some(mut e) = problem.filter(|e| e.code != "id_used") {
                if !matches!(e.code.as_str(), "pack" | "buy_cap" | "not_enough") {
                    e.code = "stardust".into();
                }
                return bought(core, order.number, Err(e));
            }
            order.refresh(core);
        }
        pub fn vpn_off(core: &mut Core, number: u32, why: Option<VpnProblem>) {
            off(core, number, why, false);
        }
        /// A resume never asks for a new lease.
        pub fn vpn_resume(core: &mut Core, number: u32, up: bool) {
            if !core.vpn.wanted || !core.vpn.offered {
                return done(core, number, false);
            }
            let attempt = begin(core, number);
            if !core.vpn.lease.as_ref().is_some_and(|l| l.good(core.now)) {
                return fail(core, no("no_lease"));
            }
            if up {
                on(core);
            } else {
                connect(core, attempt, true);
            }
        }
        pub fn vpn_state_changed(core: &mut Core, state: VpnDeviceState) {
            if matches!(state, VpnDeviceState::Off | VpnDeviceState::Error) {
                vpn_dropped(core);
            }
        }
        pub fn vpn_dropped(core: &mut Core) {
            if core.vpn.phase == VpnPhase::On && core.vpn.wanted {
                vpn_resume(core, 0, false);
            }
        }
        /// The price is the one the person saw, even if the list changed meanwhile.
        pub fn vpn_buy(core: &mut Core, number: u32, gb: i64, price: i64, chain: bool) {
            if core.vpn.buying {
                return done(core, number, false);
            }
            core.vpn.buy_problem = None;
            if !core.vpn.packs.iter().any(|p| p.gb == gb && p.price == price) {
                return bought(core, number, Err(no("pack")));
            }
            core.vpn.buying = true;
            let authority = core.vpn.authority.clone();
            let SpendReference { scope, id } = reserve(core, "vpn", &authority, gb, price, "");
            let order = Order { number, gb, price, scope, id };
            if chain {
                order.spend(core);
            } else {
                order.buy(core, true);
            }
        }
    }
    watch {
        pub fn vpn_now(core: &Core) -> VpnNow {
            let it = &core.vpn;
            let node = it.node().map(|n| n.code.clone());
            VpnNow {
                phase: it.phase,
                wanted: it.wanted,
                chosen: it.chosen.clone(),
                selected: selected(&it.nodes, node.as_deref()),
                node,
                sizes: it.packs.iter().map(|p| p.gb).collect(),
                nodes_asked: it.nodes_asked,
                nodes: it.nodes.clone(),
                usage: it.usage.clone(),
                problem: it.problem.clone(),
                lease: it.lease.as_ref().map(|l| l.id.clone()),
                buying: it.buying,
                buy_problem: it.buy_problem.clone(),
                per_gb: it.per_gb,
                packs: it.packs.clone(),
            }
        }
    }
}

fn selected(nodes: &[VpnNode], code: Option<&str>) -> Option<u32> {
    let code = code?;
    nodes.iter().position(|n| n.code == code).map(|index| index as u32)
}

type Result<T> = std::result::Result<T, VpnProblem>;
type Then = Box<dyn FnOnce(&mut Core, Result<Json>) + Send>;

fn done(core: &mut Core, number: u32, ok: bool) {
    if number != 0 {
        running::vpn_done(core, number, ok);
    }
}

fn save(core: &mut Core, then: impl FnOnce(&mut Core) + Send + 'static) {
    let kept = core.vpn.kept();
    let epoch = core.vpn.epoch;
    running::vpn_save(core, &kept, move |core, _| {
        if core.vpn.epoch == epoch {
            then(core)
        }
    });
}

fn decode(result: Option<VpnResponse>) -> Result<Json> {
    let r = result.ok_or_else(|| no("unreachable"))?;
    let raw = super::reply_bytes(&r.body);
    let Some(reply) = std::str::from_utf8(raw).ok().and_then(Json::read).filter(|it| it.get("ok").and_then(Json::bool).is_some()) else {
        return Err(no(if r.status >= 500 { "unreachable" } else { "not_here" }));
    };
    if r.status == 200 && reply.get("ok") == Some(&Json::Bool(true)) {
        return Ok(reply);
    }
    let mut why = no(reply.get_str("error").filter(|s| !s.is_empty()).unwrap_or("refused"));
    why.message = reply.get_str("message").map(units::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    Err(why)
}

fn request(core: &mut Core, url: &str, body: Option<&str>, time: i64, signature: &[u8], then: Then) {
    let epoch = core.vpn.epoch;
    running::vpn_http(core, url, body, time, signature, move |core, said| {
        if epoch == core.vpn.epoch {
            then(core, decode(said));
        }
    });
}

fn signed(core: &mut Core, what: &str, body: Json, then: Then) {
    let now = core.now.max(core.vpn.last.saturating_add(1));
    core.vpn.last = now;
    let epoch = core.vpn.epoch;
    let url = format!("{}/{what}", core.vpn.authority);
    let path = url.split_once("://").and_then(|(_, s)| s.find('/').map(|i| &s[i..])).unwrap_or("/");
    let body = body.to_string();
    let words = vpn_app_words(path, now, &hex(&crypto::sha256(body.as_bytes())));
    running::vpn_sign(core, &words, move |core, signature| {
        if core.vpn.epoch != epoch {
            return;
        }
        let Some(signature) = signature.filter(|s| s.len() == 64) else { return then(core, Err(no("no_identity"))) };
        request(core, &url, Some(&body), now, &signature, then);
    });
}

fn nodes(core: &mut Core, then: running::Next) {
    let url = format!("{}/nodes", core.vpn.authority);
    request(
        core,
        &url,
        None,
        0,
        &[],
        Box::new(move |core, result| {
            core.vpn.nodes_asked = true;
            match result {
                Ok(body) => core.vpn.nodes(core.now, &body),
                Err(e) if core.vpn.nodes.is_empty() => core.vpn.problem = Some(e),
                _ => {}
            }
            then(core);
        }),
    );
}

fn usage(core: &mut Core, number: u32, poll: bool) {
    let attempt = core.vpn.attempt;
    if poll && core.vpn.phase != VpnPhase::On {
        return done(core, number, false);
    }
    signed(
        core,
        "usage",
        json!({}),
        Box::new(move |core, result| {
            if core.vpn.attempt != attempt {
                return done(core, number, false);
            }
            if let Ok(body) = result
                && core.vpn.usage(&body)
                && poll
                && let Some(u) = &core.vpn.usage
            {
                if u.spent {
                    return off(core, number, Some(no("out_of_data")), false);
                }
                if core.vpn.lease.as_ref().is_some_and(|l| Some(&l.id) != u.lease.as_ref()) {
                    return off(core, number, Some(no("ended_elsewhere")), false);
                }
            }
            done(core, number, true);
        }),
    );
}

fn poll(core: &mut Core) {
    if core.vpn.phase == VpnPhase::On {
        core.later(POLL, core.vpn.interval, poll);
        usage(core, 0, true);
    }
}

type Attempt = (u32, u32);

fn begin(core: &mut Core, number: u32) -> Attempt {
    let old = core.vpn.number;
    if old != number {
        done(core, old, false);
    }
    let vpn = &mut core.vpn;
    vpn.attempt = vpn.attempt.wrapping_add(1);
    vpn.signing = None;
    vpn.number = number;
    vpn.wanted = true;
    vpn.phase = VpnPhase::Connecting;
    vpn.problem = None;
    (vpn.epoch, vpn.attempt)
}

fn live(core: &Core, attempt: Attempt) -> bool {
    (core.vpn.epoch, core.vpn.attempt) == attempt && core.vpn.wanted
}

fn on(core: &mut Core) {
    core.vpn.phase = VpnPhase::On;
    core.vpn.problem = None;
    let number = std::mem::take(&mut core.vpn.number);
    core.later(POLL, core.vpn.interval, poll);
    save(core, move |core| done(core, number, true));
}

fn fail(core: &mut Core, why: VpnProblem) {
    core.vpn.wanted = false;
    core.vpn.phase = VpnPhase::Off;
    if why.code == "no_lease" {
        core.vpn.lease = None;
    }
    core.vpn.problem = (why.code != "cancelled").then_some(why);
    let number = std::mem::take(&mut core.vpn.number);
    save(core, move |core| done(core, number, false));
}

fn off(core: &mut Core, number: u32, why: Option<VpnProblem>, again: bool) {
    if core.vpn.phase == VpnPhase::Signing {
        running::vpn_stop_waiting(core);
    }
    core.not_later(POLL);
    let attempt = begin(core, number);
    let vpn = &mut core.vpn;
    vpn.wanted = false;
    vpn.phase = VpnPhase::Off;
    let held = vpn.lease.take().filter(|_| why.as_ref().is_none_or(|p| p.code != "ended_elsewhere"));
    vpn.problem = why;
    save(core, move |core| {
        if (core.vpn.epoch, core.vpn.attempt) != attempt {
            return;
        }
        running::vpn_down(core, move |core, _| {
            if (core.vpn.epoch, core.vpn.attempt) != attempt {
                return;
            }
            let complete = move |core: &mut Core, result: Result<Json>| {
                if (core.vpn.epoch, core.vpn.attempt) != attempt {
                    return;
                }
                if let Ok(body) = result {
                    core.vpn.usage(&body);
                }
                core.vpn.number = 0;
                if again {
                    vpn_on(core, number);
                } else {
                    done(core, number, true);
                }
            };
            if let Some(l) = held {
                signed(core, "end", json!({"lease":l.id}), Box::new(complete));
            } else {
                complete(core, Ok(Json::Null));
            }
        });
    });
}

fn connect(core: &mut Core, attempt: Attempt, resume: bool) {
    let next = move |core: &mut Core| {
        if !live(core, attempt) {
            return;
        }
        let vpn = &core.vpn;
        let node = if resume { vpn.nodes.iter().find(|n| vpn.lease.as_ref().is_some_and(|l| l.node == n.code)) } else { vpn.node() };
        let Some(node) = node.cloned() else { return fail(core, vpn.problem.clone().unwrap_or_else(|| no("no_node"))) };
        if vpn.lease.as_ref().is_some_and(|l| l.node == node.code && l.good(core.now)) {
            return join(core, attempt, node);
        }
        if resume {
            return fail(core, no("no_lease"));
        }
        running::vpn_wallet(core, move |core, account| {
            if !live(core, attempt) {
                return;
            }
            let Some(account) = account else {
                return fail(core, no("no_wallet"));
            };
            if let Some(e) = account.problem {
                return fail(core, e);
            }
            let address = account.value.to_lowercase();
            if address.is_empty() {
                return fail(core, no("no_evm"));
            }
            signed(
                core,
                "challenge",
                json!({}),
                Box::new(move |core, result| {
                    if !live(core, attempt) {
                        return;
                    }
                    let body = match result {
                        Ok(body) => body,
                        Err(e) => return fail(core, e),
                    };
                    let Some(nonce) = body.get_str("nonce") else {
                        return fail(core, no("not_here"));
                    };
                    let hub = body.get_str("id").filter(|s| !s.is_empty()).unwrap_or(&core.me).to_owned();
                    let private = Zeroizing::new(random::<32>());
                    let device = base64::encode(&shared_public(&private));
                    let order = LeaseOrder { attempt, node, address, hub, private, device };
                    let bound = core.vpn.usage.as_ref().is_none_or(|u| u.wallet.as_ref().is_some_and(|w| w.eq_ignore_ascii_case(&order.address)));
                    if bound {
                        order.ask(core, nonce, None);
                    } else {
                        order.sign(core, nonce);
                    }
                }),
            );
        });
    };
    if core.vpn.nodes.is_empty() {
        nodes(core, Box::new(next));
    } else {
        next(core);
    }
}

struct LeaseOrder {
    attempt: Attempt,
    node: VpnNode,
    address: String,
    hub: String,
    private: Zeroizing<[u8; 32]>,
    device: String,
}

impl LeaseOrder {
    fn sign(self, core: &mut Core, nonce: &str) {
        core.vpn.phase = VpnPhase::Signing;
        let words = vpn_wallet_words(&self.address, &self.node.code, &self.device, &self.hub, nonce);
        let ticket = u32::from_le_bytes(random());
        core.vpn.signing = Some((ticket, self, nonce.to_owned()));
        running::vpn_wallet_sign(core, ticket, &words);
    }

    fn ask(self, core: &mut Core, nonce: &str, signature: Option<String>) {
        let need = signature.is_none();
        let body = json!({"nonce":nonce,"node":self.node.code.as_str(),"device":self.device.as_str(),"wallet":self.address.as_str()})
            .and("walletSig", signature);
        signed(
            core,
            "lease",
            body,
            Box::new(move |core, result| {
                if !live(core, self.attempt) {
                    return;
                }
                let body = match result {
                    Ok(body) => body,
                    Err(e) if need && matches!(e.code.as_str(), "wallet_sign" | "bad_request") => {
                        return signed(
                            core,
                            "challenge",
                            json!({}),
                            Box::new(move |core, result| {
                                if !live(core, self.attempt) {
                                    return;
                                }
                                let body = match result {
                                    Ok(body) => body,
                                    Err(e) => return fail(core, e),
                                };
                                let Some(nonce) = body.get_str("nonce") else {
                                    return fail(core, no("not_here"));
                                };
                                self.sign(core, nonce);
                            }),
                        );
                    }
                    Err(e) => return fail(core, e),
                };
                core.vpn.usage(&body);
                let key = Zeroizing::new(base64::encode(&self.private[..]));
                let Some(lease) = body.get("lease").and_then(|l| Lease::read(l, &key)) else { return fail(core, no("not_here")) };
                core.vpn.lease = Some(lease);
                save(core, move |core| {
                    if live(core, self.attempt) {
                        join(core, self.attempt, self.node)
                    }
                });
            }),
        );
    }
}

fn join(core: &mut Core, attempt: Attempt, node: VpnNode) {
    let Some(lease) = core.vpn.lease.as_ref() else {
        return fail(core, no("no_lease"));
    };
    let url = format!("{}/join", node.api.trim_end_matches('/'));
    let body = lease.signed.secret();
    request(
        core,
        &url,
        Some(&body),
        0,
        &[],
        Box::new(move |core, result| {
            if !live(core, attempt) {
                return;
            }
            let body = match result {
                Ok(body) => body,
                Err(e) => return fail(core, e),
            };
            let Some(config) = core.vpn.lease.as_ref().and_then(|l| l.config(&node, &body)) else {
                return fail(core, no("not_here"));
            };
            running::vpn_up(core, &config, move |core, ok| {
                if !live(core, attempt) {
                    return;
                }
                if ok == Some(true) {
                    on(core);
                } else {
                    fail(core, no("tunnel"));
                }
            });
        }),
    );
}

struct Order {
    number: u32,
    gb: i64,
    price: i64,
    scope: String,
    id: String,
}

impl Order {
    fn refresh(self, core: &mut Core) {
        signed(
            core,
            "usage",
            json!({}),
            Box::new(move |core, result| {
                if let Ok(body) = result {
                    core.vpn.usage(&body);
                }
                bought(core, self.number, Ok(()));
            }),
        );
    }

    fn buy(self, core: &mut Core, retry: bool) {
        let account = core.me.clone();
        let body = json!({"gb":self.gb,"id":self.id.as_str()});
        signed(
            core,
            "buy",
            body,
            Box::new(move |core, result| match result {
                _ if account != core.me => bought(core, self.number, Err(no("no_identity"))),
                Ok(body) => {
                    finish_order(core, &self.scope, &self.id, None);
                    core.vpn.usage(&body);
                    let left = body.get("stardust").and_then(Json::int);
                    if let Some(count) = left
                        && core.money.shop.started
                        && core.money.shop.me == account
                    {
                        super::shop::count(core, count);
                    }
                    running::vpn_balance(core, left);
                    bought(core, self.number, Ok(()));
                }
                Err(e) if e.code == "chain" && retry => self.spend(core),
                Err(e) if e.code == "id_used" => {
                    finish_order(core, &self.scope, &self.id, Some(&e.code));
                    self.refresh(core);
                }
                Err(e) if e.code == "unreachable" && retry => self.buy(core, false),
                Err(e) => {
                    finish_order(core, &self.scope, &self.id, Some(&e.code));
                    bought(core, self.number, Err(e));
                }
            }),
        );
    }

    fn spend(self, core: &mut Core) {
        running::vpn_spend(core, self.gb, self.price, &self.id);
        core.vpn.spend = Some(self);
    }
}

fn bought(core: &mut Core, number: u32, result: Result<()>) {
    core.vpn.buying = false;
    core.vpn.buy_problem = result.err().map(|mut e| {
        if e.code == "no_wallet" {
            e.code = "buy_no_wallet".into();
        }
        e
    });
    done(core, number, core.vpn.buy_problem.is_none());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(code: &str, full: bool) -> Json {
        json!({"code":code,"city":"Here","server":base64::encode(&[7;32]),"endpoint":"example.test:1000","api":"https://example.test","full":full})
    }

    #[test]
    fn recorded_authority_responses() {
        let cases = Json::read(include_str!("../../vectors/vpn_responses_v9.json")).unwrap();
        for row in cases.list().unwrap() {
            let row = row.list().unwrap();
            let status = row[0].int().unwrap() as u32;
            let body = row[1].str().unwrap().as_bytes().to_vec();
            let got = match decode(Some(VpnResponse { status, body })) {
                Ok(data) => data,
                Err(problem) => Json::List(vec![problem.code.into(), problem.message.into()]),
            };
            assert_eq!(got, row[2]);
        }
    }

    #[test]
    fn a_choice_beats_room_and_only_listed_packs_can_be_bought() {
        let mut vpn = Vpn::default();
        vpn.nodes(0,&json!({"nodes":vec![node("a",true),node("b",false),node("bad!",false)],"packs":vec![1_i64,0,-1,10,i64::MAX],"stardustPerGb":3_i64,"free":42_i64}));
        assert_eq!(vpn.nodes.len(), 2);
        assert_eq!(vpn.node().unwrap().code, "b");
        vpn.chosen = Some("a".into());
        assert_eq!(vpn.node().unwrap().code, "a");
        assert_eq!(vpn.packs, vec![VpnPack { gb: 1, price: 3 }, VpnPack { gb: 10, price: 30 }]);
        assert_eq!(vpn.usage.as_ref().unwrap().resets_at, 31 * DAY);
    }

    #[test]
    fn the_vault_record_and_a_join() {
        let key = base64::encode(&[9; 32]);
        let signed = json!({"lease":json!({"id":"record","node":"b","wallet":"w","until":90000_i64}),"sig":"test"});
        let kept = json!({"node":"b","lease":json!({"signed":signed,"key":key.as_str()}),"on":true}).to_string();
        let mut vpn = Vpn::default();
        vpn.restore(&kept);
        assert_eq!(vpn.kept().as_str(), kept);
        let lease = vpn.lease.unwrap();
        assert!(lease.good(29_999));
        assert!(!lease.good(30_000));
        let node = VpnNode::read(&node("b", false)).unwrap();
        let config = lease.config(&node, &json!({"address":"10.1.1.1/32","dns":"10.1.1.2"})).unwrap();
        assert!(config.contains("Address = 10.1.1.1/32\nDNS = 10.1.1.2\n\n[Peer]\n"));
        assert!(config.ends_with("PersistentKeepalive = 25\n"));
    }

    #[test]
    fn usage_spends_free_data_first() {
        let usage = VpnUsage::read(&json!({"used":13_i64,"free":10_i64,"limit":20_i64,"extra":10_i64,"resetsAt":3000_i64})).unwrap();
        assert_eq!((usage.used_free, usage.used_bought, usage.left, usage.spent), (10, 3, 7, false));
        assert_eq!(vpn_app_words("/vpn/buy", 123, "abc"), b"ghost-vpn v1\nPOST\n/vpn/buy\n123\nabc");
        assert_eq!(
            vpn_wallet_words("w", "b", "d", "i", "n"),
            "Uplink VPN\n\nConnect this device to the b relay.\n\nWallet: w\nDevice: d\nUplink id: i\nNonce: n"
        );
    }

    #[test]
    fn a_late_prepare_cannot_start_a_cancelled_connection() {
        use crate::running::{QUESTIONS, tests::Device};
        let mut d = Device::new([]);
        d.turn(|c| vpn_begin(c, "https://example.test/vpn", true, "", MINUTE));
        d.turn(|c| vpn_on(c, 1));
        let prepare = d.asked.pop().unwrap();
        assert_eq!(QUESTIONS[prepare.question as usize].name, "vpn_prepare");
        d.turn(|c| vpn_off(c, 2, None));
        d.answer(prepare.ticket, Some(&crate::net::tests::bytes(String::new())));
        assert!(d.asked.iter().all(|q| QUESTIONS[q.question as usize].name != "vpn_http"));
        let view = vpn_now(&d.core);
        assert_eq!(view.phase, VpnPhase::Off);
        assert!(!view.wanted);
    }

    #[test]
    fn loading_an_expired_lease_never_asks_a_wallet() {
        use crate::running::{QUESTIONS, tests::Device};
        let mut d = Device::new([]);
        let key = base64::encode(&[8; 32]);
        let signed = json!({"lease":json!({"id":"record","node":"a","wallet":"w","until":61000_i64}),"sig":"test"});
        let kept = json!({"lease":json!({"signed":signed,"key":key}),"on":true}).to_string();
        d.now = 1000;
        d.turn(|c| vpn_begin(c, "https://example.test/vpn", true, &kept, MINUTE));
        d.turn(|c| vpn_resume(c, 1, true));
        assert_eq!(vpn_now(&d.core).problem.unwrap().code, "no_lease");
        assert!(d.asked.iter().all(|q| QUESTIONS[q.question as usize].name == "vpn_save"));
    }

    #[test]
    fn a_second_tap_or_a_different_price_cannot_start_a_purchase() {
        use crate::running::{QUESTIONS, tests::Device};
        let mut d = Device::new([]);
        d.turn(|c| {
            c.vpn.packs = vec![VpnPack { gb: 2, price: 8 }];
            vpn_buy(c, 1, 2, 7, false);
            assert_eq!(vpn_now(c).buy_problem.unwrap().code, "pack");
            c.vpn.buying = true;
            vpn_buy(c, 2, 2, 8, false);
        });
        assert!(d.asked.iter().all(|q| QUESTIONS[q.question as usize].name == "vpn_done"));
    }

    #[test]
    fn resuming_a_data_order_uses_its_original_reference() {
        use crate::net::tests::bytes;
        use crate::running::{QUESTIONS, tests::Device};
        use crate::wire::{In, Take};
        let mut d = Device::new([]);
        d.turn(|c| {
            vpn_begin(c, "https://unit.test/vpn", true, "", MINUTE);
            c.vpn.packs = vec![VpnPack { gb: 2, price: 8 }];
        });
        let mut orders = vec![];
        for number in [1, 2] {
            d.turn(|c| vpn_buy(c, number, 2, 8, false));
            for _ in 0..2 {
                let q = d.asked.pop().unwrap();
                assert_eq!(QUESTIONS[q.question as usize].name, "vpn_sign");
                d.answer(q.ticket, Some(&bytes(vec![0u8; 64])));
                let q = d.asked.pop().unwrap();
                assert_eq!(QUESTIONS[q.question as usize].name, "vpn_http");
                let input = &mut In::new(&q.given);
                assert_eq!(String::take(input).as_deref(), Some("https://unit.test/vpn/buy"));
                let body = <Option<String> as Take>::take(input).flatten().unwrap();
                let purchase = Json::read(&body).unwrap();
                assert_eq!(purchase.get("gb").and_then(Json::int), Some(2));
                orders.push(purchase.get_text("id").unwrap());
                d.answer(q.ticket, None);
            }
            assert_eq!(vpn_now(&d.core).buy_problem.unwrap().code, "unreachable");
            assert_eq!(QUESTIONS[d.asked.pop().unwrap().question as usize].name, "vpn_done");
        }
        assert_eq!(orders.len(), 4);
        assert!(orders.iter().all(|id| id.len() == 32 && id == &orders[0]));
    }

    #[test]
    fn a_wallet_data_order_follows_the_selected_pack_and_price() {
        use crate::running::tests::Device;
        let mut d = Device::new([]);
        let mut order = |number, gb, price, problem| {
            d.turn(|c| {
                c.vpn.packs = vec![VpnPack { gb, price }];
                vpn_buy(c, number, gb, price, true);
                let id = c.vpn.spend.as_ref().unwrap().id.clone();
                vpn_spent(c, &id, Some(no(problem)));
                id
            })
        };
        let original = order(1, 2, 8, "unreachable");
        assert_ne!(order(2, 3, 8, "not_enough"), original);
        assert_ne!(order(3, 2, 9, "not_enough"), original);
        assert_eq!(order(4, 2, 8, "not_enough"), original);
        assert_eq!(order(5, 2, 8, "failed"), original);
        assert_ne!(order(6, 2, 8, "not_enough"), original);
    }

    #[test]
    fn a_completed_data_order_refreshes_usage() {
        use crate::running::{QUESTIONS, tests::Device};
        let mut d = Device::new([]);
        d.turn(|c| {
            vpn_begin(c, "https://unit.test/vpn", true, "", MINUTE);
            c.vpn.packs = vec![VpnPack { gb: 2, price: 8 }];
            vpn_buy(c, 1, 2, 8, true);
            let id = c.vpn.spend.as_ref().unwrap().id.clone();
            vpn_spent(c, &id, Some(no("id_used")));
        });
        let last = d.asked.last().unwrap();
        assert_eq!(QUESTIONS[last.question as usize].name, "vpn_sign");
    }

    #[test]
    fn a_missing_reply_retries_the_same_order_once() {
        use crate::net::tests::bytes;
        use crate::running::{QUESTIONS, tests::Device};
        use crate::wire::{In, Take};
        let mut d = Device::new([]);
        d.turn(|c| {
            vpn_begin(c, "https://unit.test/vpn", true, "", MINUTE);
            c.vpn.packs = vec![VpnPack { gb: 2, price: 8 }];
            vpn_buy(c, 1, 2, 8, false);
        });
        let mut bodies = vec![];
        for time in [1, 2] {
            // A stand-in supplies a fixed block, with no account or key.
            let q = d.asked.pop().unwrap();
            assert_eq!(QUESTIONS[q.question as usize].name, "vpn_sign");
            d.answer(q.ticket, Some(&bytes(vec![0u8; 64])));
            let q = d.asked.pop().unwrap();
            assert_eq!(QUESTIONS[q.question as usize].name, "vpn_http");
            let input = &mut In::new(&q.given);
            assert_eq!(String::take(input).as_deref(), Some("https://unit.test/vpn/buy"));
            bodies.push(<Option<String> as Take>::take(input).flatten().unwrap());
            assert_eq!(i64::take(input), Some(time));
            d.answer(q.ticket, None);
        }
        assert_eq!(bodies[0], bodies[1]);
        assert_eq!(Json::read(&bodies[0]).unwrap().get_str("id").unwrap().len(), 32);
        let view = vpn_now(&d.core);
        assert!(!view.buying);
        assert_eq!(view.buy_problem.unwrap().code, "unreachable");
        assert_eq!(d.asked.len(), 1);
        assert_eq!(QUESTIONS[d.asked[0].question as usize].name, "vpn_done");
    }
}

#[cfg(test)]
mod device_answers {
    use super::*;

    #[test]
    fn wallet_and_permission_replies_match_dart() {
        let dart: serde_json::Value = serde_json::from_str(include_str!("../../vectors/network_device_v1.json")).unwrap();
        for row in dart["account"].as_array().unwrap() {
            let answer = vpn_account(row[0].as_bool().unwrap(), serde_json::from_value(row[1].clone()).unwrap());
            assert_eq!(row[2], answer.value);
            assert_eq!(row[3].as_str(), answer.problem.as_ref().map(|p| p.code.as_str()));
        }
        for row in dart["prepared"].as_array().unwrap() {
            assert_eq!(row[2], vpn_prepared(row[0].as_bool(), row[1].as_str()));
        }
        assert_eq!(vpn_spend_failure(None, None).code, "stardust");
        let problem = vpn_wallet_failure(Some("cancelled".into()), true).problem.unwrap();
        assert!(problem.reconnect);
        assert_eq!(problem.code, "wallet");
        assert_eq!(problem.message.as_deref(), Some("cancelled"));
    }

    #[test]
    fn duplicate_codes_and_overlong_responses_match_dart() {
        let dart: serde_json::Value = serde_json::from_str(include_str!("../../vectors/network_device_v1.json")).unwrap();
        let nodes = [("ams", "Amsterdam"), ("ams", "Second"), ("sfo", "San Francisco")].map(|(code, city)| VpnNode {
            code: code.into(),
            city: city.into(),
            endpoint: String::new(),
            server: String::new(),
            api: String::new(),
            full: false,
            lat: None,
            lon: None,
        });
        for row in dart["nodes"].as_array().unwrap() {
            let city = selected(&nodes, row[0].as_str()).map(|n| nodes[n as usize].city.as_str());
            assert_eq!(row[1].as_str(), city);
        }
        for row in dart["fits"].as_array().unwrap() {
            assert_eq!(row[2], vpn_accept_chunk(row[0].as_i64().unwrap(), row[1].as_i64().unwrap(), 64));
        }
        assert!(!vpn_accept_chunk(i64::MAX, 1, i64::MAX));
    }
}
