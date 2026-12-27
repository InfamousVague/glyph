//! The HTTP host owns its sockets, pack loader and agent records. Everything
//! needed to decide what can run, and the replies on either transport, lives here.
use super::link::ApiPhase;
use super::{ApiAccess, ApiRoute, api_access, error};
use crate::json::Json;
use crate::text::units;
use crate::{calls, json, wire};

wire! {
    pub struct ApiWindow {
        pub start: u32,
        pub end: u32,
        pub refusal: Option<ApiRoute>,
    }
    pub struct ApiPluginPlan {
        pub available: bool,
        pub dry: bool,
        pub enabled: bool,
    }
    pub struct ApiGroupEdits {
        pub add: Vec<String>,
        pub remove: Vec<String>,
        pub admin: Vec<String>,
        pub unadmin: Vec<String>,
        pub timer: Option<i64>,
    }
    pub struct ApiDialPlan {
        pub close: bool,
        pub dial: bool,
        pub wait_seconds: i64,
        pub ping_seconds: i64,
    }
    pub struct ApiTarget {
        pub space: Option<String>,
        pub refusal: Option<ApiRoute>,
    }
    pub struct ApiIndex {
        pub methods: Vec<String>,
        pub groups: Vec<String>,
    }
    pub struct ApiGate {
        pub bearer: Option<String>,
        /// Used unless the host finds an active record for the bearer.
        pub refusal: Option<ApiRoute>,
        pub via: String,
        pub body: bool,
    }

}

calls! {
    now {
        /// Only these rows need to cross the bridge. A network failure or
        /// device read error still takes precedence over a bad range.
        pub fn api_window(method: &str, count: u32, limit: i64) -> ApiWindow {
            if limit < 0 {
                let why = format!("RangeError (end): Invalid value: Not greater than or equal to 0: {limit}");
                return ApiWindow { start: 0, end: 0, refusal: Some(error(None, "failed", &why)) };
            }
            let size = limit.min(i64::from(count)) as u32;
            let start = if method == "app.log" { count - size } else { 0 };
            ApiWindow { start, end: start + size, refusal: None }
        }
        pub fn api_plugin_plan(store: bool, options: &str) -> ApiPluginPlan {
            let opt = Json::read(options).unwrap_or_default();
            ApiPluginPlan {
                available: !store,
                dry: opt.get("dryRun").and_then(Json::bool) == Some(true),
                enabled: opt.get("on").and_then(Json::bool) == Some(true),
            }
        }
        pub fn api_group_edits(raw: &str) -> ApiGroupEdits {
            let change = Json::read(raw).unwrap_or_default();
            let ids = |key| change.get(key).and_then(Json::list).unwrap_or_default().iter().map(Json::displayed).collect();
            ApiGroupEdits {
                add: ids("add"), remove: ids("remove"), admin: ids("admin"), unadmin: ids("unadmin"),
                timer: change.get("timer").and_then(Json::whole),
            }
        }
        pub fn api_dial_plan(phase: ApiPhase, same: bool) -> ApiDialPlan {
            ApiDialPlan {
                close: matches!(phase,ApiPhase::Off | ApiPhase::Retry),
                dial: phase == ApiPhase::Connecting && !same,
                wait_seconds: 15,
                ping_seconds: 25,
            }
        }
        pub fn api_poll_target(id: Option<&str>, available: bool) -> ApiTarget {
            let space = id.filter(|it| !it.is_empty()).map(String::from);
            let refusal = (space.is_some() && !available).then(|| error(None,"unauthorized","Space is not accessible to this agent."));
            ApiTarget { space, refusal }
        }
        pub fn api_send_result(why: Option<&str>, sent: bool) -> Option<ApiRoute> {
            match (why,sent) {
                (None,true) => None,
                _ => Some(error(None,&super::api_agent_error(why.unwrap_or_default()),why.unwrap_or("Failed to send agent message."))),
            }
        }
        pub fn api_host_refusal(operation: &str, ok: bool) -> Option<ApiRoute> {
            if ok { return None }
            let (code,why) = match operation {
                "space" => ("unauthorized","Space is not accessible to this agent (it may be human-only, read-only, paid, or outside delegation scope)."),
                "circle" => ("not_found","Circle not found."),
                "mode" => ("failed","Could not update space participation mode."),
                _ => ("failed","The app's screens are not open."),
            };
            Some(error(None,code,why))
        }

        pub fn api_group(method: &str) -> String {
            method.split_once('.').map_or(method, |(name, _)| name).into()
        }
        pub fn api_index(names: Vec<String>) -> ApiIndex {
            let mut groups = vec![];
            for name in &names {
                let group = api_group(name);
                if !groups.contains(&group) {
                    groups.push(group);
                }
            }
            let mut methods = names;
            methods.sort_by(|a, b| units::order(a, b));
            ApiIndex { methods, groups }
        }
        pub fn api_intro(path: &str) -> Option<String> {
            (path.is_empty() || path == "/")
                .then(|| "Uplink API. GET /api with \"Authorization: Bearer <token>\" (Settings › API) lists every method.\n".to_owned())
        }
        pub fn api_addresses(port: i64, lan: bool, addresses: Vec<String>) -> Vec<String> {
            let mut values = vec![format!("127.0.0.1:{port}")];
            if lan {
                values.extend(
                    addresses
                        .into_iter()
                        .filter_map(|text| text.parse::<std::net::Ipv4Addr>().ok())
                        .filter(|a| !a.is_loopback())
                        .map(|a| format!("{a}:{port}")),
                );
            }
            values
        }
        pub fn api_gate(verb: &str, auth: &str, token: &str, local: bool, agents: bool, loopback: bool) -> ApiGate {
            let mut gate = ApiGate { bearer: None, refusal: None, via: "http".into(), body: false };
            let kind = api_access(auth, token, local, agents, loopback);
            if kind == ApiAccess::Agent {
                gate.bearer = auth.strip_prefix("Bearer ").map(|v| units::trim(v).to_owned());
                gate.via = "agent-http".into();
            }
            gate.refusal = match kind {
                ApiAccess::Master => None,
                ApiAccess::LocalOnly => Some(error(None, "unauthorized", "Agent tokens are only accepted over local loopback (127.0.0.1).")),
                _ => Some(ApiRoute {
                    status: 401,
                    ..error(None, "unauthorized", "A valid API token (Settings › API) or delegated agent token (Settings › Agents) is needed.")
                }),
            };
            gate.body = verb == "POST" && matches!(kind, ApiAccess::Agent | ApiAccess::Master);
            gate
        }

        pub fn api_check_agent(id: Option<&str>, active: bool) -> Option<ApiRoute> {
            match id {
                None | Some("") => Some(error(None, "bad_params", "Authenticate with an agent token or pass \"agentId\".")),
                Some(id) if !active => Some(error(None, "unauthorized", &format!("No active delegated agent with id \"{id}\"."))),
                _ => None,
            }
        }

        pub fn api_check_plugin(id: &str, dev: bool, present: bool) -> Option<ApiRoute> {
            if present {
                return None;
            }
            let why = if dev {
                format!("No plugin in development called \"{id}\". plugins.list gives them, without their x.")
            } else {
                format!("No plugin called \"{id}\". plugins.list gives them.")
            };
            Some(error(None, "not_found", &why))
        }

        /// An invalid pack is an answer containing issues. A refused operation is an error.
        pub fn api_pack_error(ok: bool, code: &str, message: &str, remove: bool) -> Option<ApiRoute> {
            (!ok && (remove || code != "invalid")).then(|| error(None, "failed", message))
        }

    }
}

pub(super) fn networks(data: Json) -> Json {
    let Json::List(values) = data else { return data };
    Json::List(
        values
            .into_iter()
            .filter_map(|item| {
                let mut value = item.into_map();
                if value.remove("soon").and_then(|v| v.bool()).unwrap_or(false) {
                    return None;
                }
                if value.get("chats").is_some() && value.get("state").and_then(Json::str) != Some("ready") {
                    value.set("chats", 0i64);
                }
                Some(Json::Map(value))
            })
            .collect(),
    )
}

pub(super) fn info(data: Json) -> Json {
    if data.get("networks").is_none() {
        return data;
    }
    let mut value = data.into_map();
    let items = value.get("networks").cloned().unwrap();
    value.set("networks", networks(items));
    Json::Map(value)
}

pub(super) fn installed(params: &Json, data: Json) -> Json {
    let Some(ok) = data.get("ok").and_then(Json::bool) else {
        return data;
    };
    let pack = data.get_str("loaded").and_then(|id| id.strip_prefix('x'));
    let id = pack.or_else(|| data.get_str("id"));
    let on = pack.is_some() && data.get("on").and_then(Json::bool) == Some(true);
    let mut value = json!({"ok":ok,"id":id,"plugin":id.map(crate::packs::listed),"on":on}).into_map();
    if params.get("on").and_then(Json::bool) == Some(true) && pack.is_some() && !on {
        value.set("needs", "consent on the phone");
    }
    value.set("issues", data.get("issues").cloned().unwrap_or_else(|| Json::List(vec![])));
    Json::Map(value)
}

/// Fields that were absent in the published API stay absent. Other nullable
/// fields (for example an agent's principal name) are copied unmodified.
pub(super) fn rows(method: &str, mut data: Json) -> Json {
    let (optional, nested): (&[&str], bool) = match method {
        "conversations.messages" => (&["why", "via"], false),
        "networks.messages" => (&["replyTo"], false),
        "agent.me" | "agents.list" | "agents.create" => (&["expiresAt", "revokedAt", "lastUsedAt"], false),
        "agent.spaces.messages" | "agent.spaces.poll" | "agent.spaces.send" => (&["thread", "replyTo", "edited"], false),
        "agent.spaces.list" => (&["section"], false),
        "circles.list" => (&["section"], true),
        _ => return data,
    };
    let clean = |row: &mut Json| {
        if let Json::Map(map) = row {
            map.0.retain(|(key, value)| {
                if optional.contains(&key.as_str()) && value.is_null() {
                    return false;
                }
                if method == "conversations.messages" && key == "reactions" {
                    return !matches!(value,Json::List(v) if v.is_empty()) && !matches!(value,Json::Map(m) if m.0.is_empty());
                }
                !matches!(method, "agent.me" | "agents.list") || key != "token"
            });
        }
    };
    match &mut data {
        Json::List(list) if nested => {
            for circle in list {
                if let Json::Map(m) = circle {
                    for (key, value) in &mut m.0 {
                        if key == "spaces"
                            && let Json::List(list) = value
                        {
                            list.iter_mut().for_each(clean);
                        }
                    }
                }
            }
        }
        Json::List(list) => list.iter_mut().for_each(clean),
        row => clean(row),
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_order_matches_settings() {
        let cases = Json::read(include_str!("../../vectors/api_games_v1.json")).unwrap();
        for row in cases.list().unwrap() {
            let data = row.list().unwrap();
            if data[0].str() != Some("registry") {
                continue;
            }
            let names = data[1].list().unwrap().iter().map(|it| it.str().unwrap().to_owned()).collect();
            let result = api_index(names);
            assert_eq!(Json::from(result.methods), data[2]);
            assert_eq!(Json::from(result.groups), data[3]);
        }
    }

    #[test]
    fn captured_http_bindings_and_device_results() {
        // ApiServer.apply and the previous methods.dart handlers, recorded with local stand-ins.
        let cases = Json::read(include_str!("../../vectors/api_device_v1.json")).unwrap();
        for case in cases.get("bindings").unwrap().list().unwrap() {
            let row = case.list().unwrap();
            let settings = super::super::api_serving(false, row[0].bool().unwrap(), row[1].bool().unwrap(), row[2].bool().unwrap(), false, "8765");
            assert_eq!(settings.binding.as_deref(), row[3].str());
        }
        let mut rows = vec![];
        for state in ["ready", "gone"] {
            for soon in [true, false] {
                rows.push(json!({"id":"net","name":"Name","state":state,"account":"","soon":soon,"chats":2i64}));
            }
        }
        assert_eq!(Some(&networks(Json::List(rows))), cases.get("networks"));
        let mut rows = vec![];
        for wanted in [false, true] {
            for enabled in [true, false] {
                for loaded in [false, true] {
                    rows.push(installed(
                        &json!({"on":wanted}),
                        json!({"ok":loaded,"id":"example","loaded":loaded.then_some("xpresent"),"on":enabled}),
                    ));
                }
            }
        }
        assert_eq!(Some(&Json::List(rows)), cases.get("plugins"));
    }

    #[test]
    fn no_device_lookup_or_body_for_a_remote_agent() {
        assert!(api_intro("/").is_some());
        let gate = api_gate("POST", "Bearer agt_name", "", false, true, false);
        assert!(gate.bearer.is_none() && !gate.body);
        assert_eq!(gate.refusal.unwrap().status, 403);
        let gate = api_gate("POST", "Bearer  agt_name ", "", false, true, true);
        assert_eq!(gate.bearer.as_deref(), Some("agt_name"));
        assert_eq!(gate.refusal.unwrap().status, 401);
        assert_eq!(api_addresses(1, true, vec!["127.0.0.1".into(), "192.0.2.1".into()]), ["127.0.0.1:1", "192.0.2.1:1"]);
    }
}

#[cfg(test)]
mod host_tests {
    use super::*;
    #[test]
    fn answers_before_the_switch() {
        let data = Json::read(include_str!("../../vectors/market_host_v1.json")).unwrap();
        for row in data.list().unwrap() {
            let r = row.list().unwrap();
            match r[0].str().unwrap() {
                "link" => {
                    let it = api_dial_plan(ApiPhase::named(r[1].str().unwrap()).unwrap(), r[2].bool().unwrap());
                    assert_eq!(json!([it.close, it.dial, it.wait_seconds, it.ping_seconds]), Json::List(r[3..].to_vec()));
                }
                "target" => {
                    let it = api_poll_target(r[1].str(), r[2].bool().unwrap());
                    assert_eq!(json!([it.space.is_some(), it.refusal.is_some()]), Json::List(r[3..].to_vec()));
                }
                "sent" => {
                    let result = api_send_result(r[1].str(), r[2].bool().unwrap());
                    let why = result.and_then(|it| Json::read(it.answer.as_deref()?)).and_then(|it| it.get("error")?.get_text("message"));
                    assert_eq!(Json::from(why), r[3]);
                }
                "message" => assert_eq!(rows("conversations.messages", r[1].clone()), r[2]),
                _ => {}
            }
        }
    }

    #[test]
    fn agent_record_has_a_token_only_when_made() {
        let row = json!({"id":"a","token":"fixture","lastUsedAt":Json::Null});
        assert_eq!(rows("agent.me", row.clone()), json!({"id":"a"}));
        assert_eq!(rows("agents.create", row), json!({"id":"a","token":"fixture"}));
    }
}
