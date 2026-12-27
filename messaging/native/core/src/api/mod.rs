//! The version-one API. The same methods are offered on the device, over HTTP and inside a sealed relay link.
//! A call carries only the arguments a client can supply. The identity of an agent comes from the connection.
pub mod device;
pub mod export;
pub mod link;
pub mod settings;

use crate::crypto::{random, same};
use crate::files::hex;
use crate::json::{Json, Map};
use crate::running::{Core, Engine};
use crate::text::units;
use crate::{calls, json, names, wire};
use std::collections::HashMap;
use std::sync::LazyLock;

const ALLOWED: [&str; 6] = ["api.ping", "agent.me", "agent.spaces.list", "agent.spaces.messages", "agent.spaces.poll", "agent.spaces.send"];
const INTERNAL: &str = "__uplink_authenticated_agent__";
const MAX_CALLS: usize = 50;
static METHODS: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("methods.json")).expect("the methods of API v1"));

#[derive(Default)]
pub struct Api {
    calls: Vec<ApiLog>,
    current: u32,
    requests: HashMap<u32, Waiting>,
    link: link::Link,
}
impl Engine for Api {}

struct Waiting {
    request: ApiRoute,
    via: String,
    at: i64,
}

names! {
    pub enum ApiAccess { Master, Agent, LocalOnly, Denied }
}

wire! {
    /// The checks for an HTTP request, before the host reads its body.
    pub struct ApiServing {
        pub local: bool,
        pub agents: bool,
        pub lan: bool,
        pub remote: bool,
        pub port: i64,
        pub binding: Option<String>,
    }
    /// Only a call without an answer has work for the device.
    pub struct ApiRoute {
        pub id: Option<String>,
        pub method: String,
        pub params: String,
        pub answer: Option<String>,
        pub status: u32,
    }
    pub struct ApiStep {
        pub number: u32,
        pub request: ApiRoute,
    }
    pub struct ApiLog {
        pub method: String,
        pub via: String,
        pub at: i64,
        pub ok: bool,
        pub ms: i64,
        pub error: Option<String>,
    }
}

calls! {
    now {
        pub fn api_serving(store: bool, local: bool, agents: bool, lan: bool, remote: bool, port: &str) -> ApiServing {
            let port = units::trim(port).parse().unwrap_or(8765);
            let lan = !store && local && lan;
            ApiServing { local: !store && local, agents: !store && agents, lan, remote: !store && remote, port,
                binding: (!store && (local || agents)).then(|| format!("{lan}:{port}")) }
        }
        pub fn api_token(kept: &str) -> String {
            if units::length(kept) >= 32 { kept.into() } else { hex(&random::<24>()) }
        }
        pub fn api_same(one: &str, other: &str) -> bool { same(one.as_bytes(), other.as_bytes()) }
        /// Agent means that the bearer must still resolve to an active delegation.
        pub fn api_access(auth: &str, token: &str, local: bool, agents: bool, loopback: bool) -> ApiAccess {
            if local && !token.is_empty() && auth.strip_prefix("Bearer ").is_some_and(|value| api_same(value, token)) {
                return ApiAccess::Master;
            }
            if agents && auth.starts_with("Bearer ") {
                return if loopback { ApiAccess::Agent } else { ApiAccess::LocalOnly };
            }
            ApiAccess::Denied
        }
        pub fn api_methods(store: bool) -> String {
            let dev = device::api_plugin_plan(store, "{}").available;
            let list = METHODS.list().unwrap_or_default().iter().filter(|m| dev || !matches!(m.get_str("name"), Some("plugins.devInstall" | "plugins.devRemove")));
            Json::List(list.cloned().collect()).to_string()
        }
        /// Only methods registered on this device are advertised. The desktop may run just the agent gateway.
        pub fn api_describe(registry: &str, agent: bool) -> String {
            describe(&registry_of(registry), agent).to_string()
        }
        /// Authenticated HTTP, a call in Settings, or an opened relay request. The caller supplies the decoded path.
        pub fn api_route(verb: &str, path: &str, body: &str, registry: &str, agent: bool) -> ApiRoute {
            route(verb, path, body, &registry_of(registry), agent, false)
        }
        /// The part of the host response that belongs on the wire.
        pub fn api_result(method: &str, params: &str, raw: &str) -> String {
            let params = Json::read(params).unwrap_or_default();
            let data = device::rows(method, Json::read(raw).unwrap_or_default());
            let number = |k: &str| params.get(k).and_then(Json::int);
            match method {
                "networks.list" => device::networks(data),
                "app.info" => device::info(data),
                "plugins.devInstall" => device::installed(&params,data),
                "app.log" | "networks.chats" => {
                    let limit = number("limit").unwrap_or(if method == "app.log" {100} else {50});
                    let items = data.list().unwrap_or_default();
                    let page = device::api_window(method,items.len() as u32,limit);
                    let mut values = items[page.start as usize..page.end as usize].to_vec();
                    if method == "app.log" { values.reverse(); }
                    Json::List(values)
                }
                "agent.spaces.poll" => poll(data, number("after").unwrap_or(0), params.get_str("afterId"), number("limit").unwrap_or(50)),
                "app.prefs.get" => {
                    let mut result = Map::default();
                    if let Some(key) = params.get_str("key") {
                        result.set(key, data.get_str(key).unwrap_or_default());
                    } else {
                        let prefix = params.get_str("prefix").unwrap_or_default();
                        for (key,value) in data.into_map().0 { if key.starts_with(prefix) { result.set(&key,value); } }
                    }
                    Json::Map(result)
                }
                _ => data,
            }.to_string()
        }
        pub fn api_host_error(error: &str) -> String {
            for name in ["Bad state","Exception","StateError","PlatformException"] {
                if let Some(rest) = error.strip_prefix(name).and_then(|it| it.strip_prefix([':', '('])) {
                    return rest.trim_start().to_string();
                }
            }
            error.to_owned()
        }
        pub fn api_agent_error(error: &str) -> String {
            if error.contains("not authorized") || error.contains("no longer authorized") { "unauthorized" } else { "failed" }.into()
        }
        pub fn api_check_network(id: &str, name: Option<&str>, ready: bool) -> Option<ApiRoute> {
            match name {
                None => Some(error(None, "not_found", &format!("No network called \"{id}\". networks.list gives them."))),
                Some(name) if !ready => Some(error(None, "failed", &format!("{name} is not signed in."))),
                _ => None,
            }
        }
        pub fn api_dev_pack(developer: bool, remove: bool, pack: Option<&str>, text: Option<&str>) -> ApiRoute {
            if !developer { return error(None,"failed","Turn on developer mode first: tap Settings › About › Version twelve times.") }
            if remove { return answer(None,Json::Null) }
            let Some(bytes) = text.or(pack) else { return error(None,"bad_params","Give the plugin as pack (its JSON) or text (its words).") };
            let id = pack.or(text).and_then(Json::read).and_then(|it| it.get_str("id").map(String::from));
            answer(None, json!({"text":bytes, "id":id}))
        }
        /// A result or a refusal, with the request's id where it had one.
        pub fn api_answer(id: Option<&str>, result: &str, code: Option<&str>, message: &str) -> ApiRoute {
            let id = id.and_then(Json::read);
            match code {
                Some(code) => error(id, code, message),
                None => answer(id, Json::read(result).unwrap_or_default()),
            }
        }
        /// One page of a poll across all the spaces the agent can read.
        pub fn api_poll(messages: &str, after: i64, after_id: Option<&str>, limit: i64) -> String {
            poll(Json::read(messages).unwrap_or_default(), after, after_id, limit).to_string()
        }
    }
    turn {
        /// Begins a call. The host sees a job only where a method needs the device. Nothing about
        /// an open job is written to choices. Its method, parameters and client id stay bound together.
        pub fn api_start(core: &mut Core, verb: &str, path: &str, body: &str, registry: &str, agent: bool, via: &str) -> ApiStep {
            let request = route(verb, path, body, &registry_of(registry), agent, via == "relay");
            if request.answer.is_some() {
                if verb == "POST" {
                    let why = request.answer.as_deref().and_then(Json::read)
                        .and_then(|value|value.get("error")?.get_str("code").map(String::from));
                    api_logged(core, &request.method, via, core.now, why.as_deref());
                }
                return ApiStep {number: 0, request};
            }
            let api = &mut core.api;
            loop {
                api.current = api.current.wrapping_add(1).max(1);
                if !api.requests.contains_key(&api.current) { break }
            }
            let number = api.current;
            api.requests.insert(number, Waiting {request:request.clone(), via:via.into(), at:core.now});
            ApiStep {number, request}
        }
        /// Complete only the original call, even when clients used the same id and answers came out of order.
        pub fn api_finish(core: &mut Core, number: u32, raw: &str, code: Option<&str>, message: &str) -> ApiRoute {
            let Some(Waiting {request,via,at}) = core.api.requests.remove(&number) else {
                return error(None, "failed", "The request is no longer active.");
            };
            let result = if code.is_none() { api_result(&request.method, &request.params, raw) } else { String::new() };
            let response = api_answer(request.id.as_deref(), &result, code, message);
            api_logged(core, &request.method, &via, at, code);
            response
        }
        /// No arguments, messages, credentials or provider errors are kept in the log.
        pub fn api_logged(core: &mut Core, method: &str, via: &str, at: i64, error: Option<&str>) {
            let name = (!method.is_empty() && method.len() <= 64 && method.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'.')).then_some(method);
            let log = ApiLog { method: name.unwrap_or("unknown").into(), via: via.into(), at, ms: core.now.saturating_sub(at).max(0),
                ok: error.is_none(), error: error.map(|it| match it { "not_found" => "no such method".into(), "bad_params" | "unauthorized" => it.into(), _ => "failed".into() }) };
            core.api.calls.insert(0, log);
            core.api.calls.truncate(MAX_CALLS);
        }
    }
    watch {
        pub fn api_log(core: &Core) -> Vec<ApiLog> { core.api.calls.clone() }
    }
}

fn registry_of(registry: &str) -> Json {
    if registry.is_empty() { METHODS.clone() } else { Json::read(registry).unwrap_or_default() }
}

fn describe(registry: &Json, agent: bool) -> Json {
    let mut methods: Vec<_> = registry
        .list()
        .unwrap_or_default()
        .iter()
        .filter(|it| it.get_str("name").is_some_and(|name| !agent || ALLOWED.contains(&name)))
        .cloned()
        .collect();
    methods.sort_by(|a, b| a.get_str("name").cmp(&b.get_str("name")));
    json!({"api":"ghost-messaging","version":1i64,"methods":methods})
}

fn answer(id: Option<Json>, result: Json) -> ApiRoute {
    reply(id, Ok(result))
}
fn error(id: Option<Json>, code: &str, message: &str) -> ApiRoute {
    reply(id, Err((code, message)))
}
fn reply(id: Option<Json>, result: Result<Json, (&str, &str)>) -> ApiRoute {
    let mut body = Map::default();
    if let Some(id) = id.filter(|it| !it.is_null()) {
        body.set("id", id);
    }
    body.set("ok", result.is_ok());
    let status = match result {
        Ok(value) => {
            body.set("result", value);
            200
        }
        Err((code, message)) => {
            body.set("error", json!({"code": code, "message": message}));
            match code {
                "unauthorized" => 403,
                "not_found" => 404,
                "bad_params" => 400,
                _ => 500,
            }
        }
    };
    ApiRoute { id: None, method: String::new(), params: String::new(), answer: Some(Json::Map(body).to_string()), status }
}

fn route(verb: &str, path: &str, body: &str, registry: &Json, agent: bool, relay: bool) -> ApiRoute {
    let name = match path {
        "/api" | "/api/" => None,
        _ => match path.strip_prefix("/api/") {
            Some(name) => Some(name),
            None => return error(None, "not_found", "Everything is under /api."),
        },
    };
    let method = |name: &str| registry.list().unwrap_or_default().iter().find(|it| it.get_str("name") == Some(name));
    if verb == "GET" {
        let Some(name) = name else { return answer(None, describe(registry, agent)) };
        if agent && !ALLOWED.contains(&name) {
            return error(None, "unauthorized", "Agent tokens can only inspect agent.* methods.");
        }
        return match method(name) {
            Some(it) => answer(None, it.clone()),
            None => error(None, "not_found", &format!("No method called \"{name}\".")),
        };
    }
    if verb != "POST" {
        return ApiRoute { status: 405, ..error(None, "bad_params", "GET to read the documentation, POST to call.") };
    }
    // The relay expects a JSON request object, including when the frame is
    // empty. Only HTTP treats an empty body as a call without arguments.
    let text = if relay {
        body.strip_prefix('\u{feff}').unwrap_or(body)
    } else if units::trim(body).is_empty() {
        "{}"
    } else {
        body
    };
    let input = match Json::read(text) {
        Some(input @ Json::Map(_)) => input,
        _ if relay => return error(None, "bad_params", "The request is not JSON."),
        None => return error(None, "bad_params", "The body is not JSON."),
        Some(_) => return error(None, "bad_params", "The body should be a JSON object."),
    };
    let (name, id, mut params) = match name {
        Some(name) => (name, None, input.clone().into_map()),
        None => {
            let id = input.get("id").cloned();
            let Some(name) = input.get_str("method") else { return error(id, "bad_params", "\"method\" is needed") };
            (name, id, input.get("params").cloned().unwrap_or_default().into_map())
        }
    };
    let run = || {
        if agent && !ALLOWED.contains(&name) {
            return error(id, "unauthorized", &format!("Agent tokens can only call {}.", ALLOWED.join(", ")));
        }
        let Some(spec) = method(name) else {
            return error(id, "not_found", &format!("There is no method called \"{name}\". GET /api lists them."));
        };
        params.remove(INTERNAL);
        if let Err(why) = checked(spec, &mut params) {
            return error(id, "bad_params", &why);
        }
        match name {
            "api.ping" => answer(id, json!({"pong":true,"version":1i64})),
            "api.describe" => answer(id, describe(registry, false)),
            _ => {
                ApiRoute { id: id.as_ref().map(Json::to_string), method: name.into(), params: Json::Map(params).to_string(), answer: None, status: 0 }
            }
        }
    };
    let mut result = run();
    result.method = name.into();
    result
}

fn checked(spec: &Json, params: &mut Map) -> Result<(), String> {
    for param in spec.get("params").and_then(Json::list).unwrap_or_default() {
        let Some(key) = param.get_str("name") else { continue };
        let Some(v) = params.get(key).filter(|v| !v.is_null()) else {
            if param.get("required").and_then(Json::bool) == Some(true) {
                return Err(format!("\"{key}\" is needed: {}", param.get_str("doc").unwrap_or_default()));
            }
            continue;
        };
        let kind = param.get_str("type").unwrap_or_default();
        let actual = match v {
            Json::Bool(_) => "bool",
            Json::Int(_) => "int",
            Json::Real(_) => "double",
            Json::Text(_) | Json::Halves(_) => "String",
            Json::List(_) => "List<dynamic>",
            Json::Map(_) => "_Map<String, dynamic>",
            Json::Null => "Null",
        };
        let fits = match kind {
            "string" => v.text().is_some(),
            "int" => v.real().is_some_and(|n| n.is_finite() && n.fract() == 0.),
            "list" => v.list().is_some(),
            "object" => v.map().is_some(),
            "bool" => v.bool().is_some(),
            _ => true,
        };
        if !fits {
            return Err(format!("\"{key}\" should be a {kind}, not {actual}."));
        }
        if kind == "int"
            && let Some(n) = v.whole()
        {
            params.set(key, n);
        }
    }
    let name = spec.get_str("name").unwrap_or_default();
    let mut fallback = |key: &str, value: Json| {
        if params.get(key).is_none_or(Json::is_null) {
            params.set(key, value)
        }
    };
    match name {
        "app.prefs.get" => fallback("prefix", "".into()),
        "conversations.list" => {
            fallback("offset", Json::Int(0));
            fallback("archived", Json::Bool(false));
        }
        "agents.create" => {
            fallback("kind", "custom".into());
            fallback("hue", "purple".into());
        }
        "filters.classify" => {
            fallback("from", "+15555550100".into());
            fallback("contact", Json::Bool(false));
        }
        "networks.react" => fallback("remove", Json::Bool(false)),
        "agent.spaces.send" => fallback("cards", Json::List(vec![])),
        _ => {}
    }
    let num = |key| params.get(key).and_then(Json::int);
    match name {
        "agent.spaces.poll" | "agent.spaces.messages" => {
            let cap = num("limit").unwrap_or(50).clamp(1, 200);
            params.set("limit", cap);
            if name == "agent.spaces.poll" {
                if params.get("after").is_none_or(Json::is_null) {
                    params.set("after", 0);
                }
                if params.get("excludeSelf").is_none_or(Json::is_null) {
                    params.set("excludeSelf", true);
                }
            }
        }
        "agents.create" => {
            if num("ttlHours").is_some_and(|n| n <= 0) {
                return Err("\"ttlHours\" must be a positive integer.".into());
            }
            for key in ["circles", "spaces"] {
                if let Some(items) = params.get(key).and_then(Json::list) {
                    if items.is_empty() {
                        return Err(format!("\"{key}\" cannot be an empty list; omit it or set \"allCircles\": true for global scope."));
                    }
                    if items.iter().any(|it| it.str().is_none()) {
                        return Err(format!("Every entry in \"{key}\" must be a string."));
                    }
                } else if params.get(key).is_none_or(Json::is_null) {
                    params.set(key, Json::List(vec![]));
                }
            }
        }
        "conversations.threadFor" | "messages.send" => {
            if let Some(addresses) = params.get("addresses").and_then(Json::list) {
                let addresses: Vec<_> = addresses.iter().map(Json::displayed).collect();
                params.set("addresses", addresses);
            }
        }
        "circles.setAgentMode" => {
            let mode = match params.get("mode").and_then(Json::str).unwrap_or_default().trim().to_lowercase().as_str() {
                "h" | "human" => "human",
                "m" | "mixed" => "mixed",
                "a" | "agents" => "agents",
                _ => return Err("\"mode\" must be human, mixed, or agents.".into()),
            };
            params.set("mode", mode);
        }
        "app.log" | "conversations.list" | "conversations.messages" | "networks.chats" => {
            let fallback = if matches!(name, "app.log" | "conversations.messages") { 100 } else { 50 };
            let limit = num("limit").unwrap_or(fallback);
            params.set("limit", limit);
        }
        _ => {}
    }
    Ok(())
}

fn poll(input: Json, after: i64, after_id: Option<&str>, limit: i64) -> Json {
    let cap = limit.clamp(1, 200) as usize;
    let cursor = |it: &Json| Some((it.get("at")?.int()?, it.get_str("id")?.to_owned()));
    let mut all: Vec<_> = input
        .list()
        .unwrap_or_default()
        .iter()
        .filter_map(|it| {
            let (at, id) = cursor(it)?;
            (at > after || at == after && after_id.is_some_and(|last| !last.is_empty() && units::order(&id, last).is_gt())).then_some((at, id, it))
        })
        .collect();
    all.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| units::order(&a.1, &b.1)));
    let more = all.len() > cap;
    all.truncate(cap);
    let (at, id) = all.last().map_or((after, after_id), |(at, id, _)| (*at, Some(id.as_str())));
    json!({"cursor":at, "cursorId":id, "hasMore":more, "messages":all.iter().map(|it| it.2.clone()).collect::<Vec<_>>()})
}

#[cfg(test)]
mod tests;
