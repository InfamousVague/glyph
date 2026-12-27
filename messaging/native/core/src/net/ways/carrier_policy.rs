//! Requests for relay rewards, and the phone's metered data-text route.
use super::RewardRules;
use crate::json::Json;
use crate::money::outside::WebHeader;
use crate::net::board::RouteIs;
use crate::time::SECOND;
use crate::{names, wire};

names! {
    pub enum SmsPacketProblem { NoNumber, TooLong }
}

wire! {
    pub struct RewardService {
        pub base: String,
        pub list_method: String,
        pub claim_method: String,
        pub most: u32,
        pub timeout: i64,
        pub connect: i64,
    }
}

pub(super) const POST: &str = "POST";

pub(super) fn service(browser: bool, site: &str, backend: &str) -> RewardService {
    RewardService {
        base: if browser { format!("https://{site}/rewards") } else { format!("{backend}/rewards") },
        list_method: "GET".into(),
        claim_method: POST.into(),
        most: 256 * 1024,
        timeout: 20 * SECOND,
        connect: 15 * SECOND,
    }
}

pub(super) fn headers(key: &[u8], time: i64, signature: &[u8]) -> Vec<WebHeader> {
    let mut headers = vec![WebHeader { name: "content-type".into(), value: "application/json".into() }];
    headers.extend(crate::relays::request::headers(key, time, signature).map(|(name, value)| WebHeader { name: name.into(), value }));
    headers
}

pub(super) fn rules(row: &Json) -> RewardRules {
    let n = |key| row.get(key).and_then(Json::whole);
    RewardRules {
        daily: n("daily").unwrap_or(20),
        per_step: n("perStep").unwrap_or(1),
        step: n("step").unwrap_or(10 << 20),
        most: n("most").unwrap_or(200),
        up: row.get("up").and_then(Json::real).unwrap_or(0.9),
        every: n("every").unwrap_or(10),
        proofs: row.get("proofs") == Some(&Json::Bool(true)),
        quorum: n("quorum"),
    }
}

/// A data text holds 140 bytes less the seven-byte application header.
pub(super) const SMS: RouteIs<'static> = RouteIs {
    id: "sms",
    link: None,
    up: false,
    max_packet: 133,
    max_parts: 6,
    metered: true,
    live: false,
    answer_within: 4 * SECOND,
    links: false,
    wakes: true,
    named: false,
};

#[cfg(test)]
mod tests {
    use super::super::*;
    use crate::net::fallback::{CircleHop, circle_fallback_direct, circle_hop_for};
    use serde_json::{Value, json};

    fn recorded() -> Value {
        serde_json::from_str(include_str!("../../../vectors/carrier_policy_v1.json")).unwrap()
    }

    #[test]
    fn reward_claim_headers_paths_limits_and_default_rules() {
        let trace = recorded();
        for row in trace["bases"].as_array().unwrap() {
            let service = reward_service(row[0].as_bool().unwrap(), "satellite.im", "https://deepspaceshipping.co");
            assert_eq!(service.base, row[1].as_str().unwrap());
            assert_eq!(service.list_method, "GET");
            assert_eq!(service.claim_method, "POST");
            assert_eq!(json!([service.most, service.timeout, service.connect]), trace["limits"]);
        }
        for row in trace["claims"].as_array().unwrap() {
            assert_eq!(reward_claim_path(row[0].as_str().unwrap()), row[1].as_str().unwrap());
        }
        let mut headers = json!({});
        for pair in reward_headers(&[7, 11, 255, 123], 449, &[248, 255, 12, 5]) {
            headers[pair.name] = pair.value.into();
        }
        assert_eq!(headers, trace["headers"]);
        let d = reward_defaults();
        assert_eq!(reward_list(200, b"{}").rules, d);
        assert_eq!(json!([d.daily, d.per_step, d.step, d.most, d.up, d.every, d.proofs, d.quorum]), trace["defaults"]);
    }

    #[test]
    fn data_text_traits_reach_and_one_packet_limit() {
        let trace = recorded();
        let t = sms_text_route();
        assert_eq!(t.id, "sms");
        assert_eq!(json!([t.max_packet, t.max_parts, t.metered, t.live, t.wakes, t.answer_within, t.named]), trace["traits"]);
        for row in trace["packets"].as_array().unwrap() {
            let number = row[1].as_str();
            assert_eq!(sms_text_reaches(row[0].as_bool().unwrap(), number), row[3]);
            let result = match sms_packet_problem(number, row[2].as_u64().unwrap() as u32) {
                Some(SmsPacketProblem::NoNumber) => "no number is known for them",
                Some(SmsPacketProblem::TooLong) => "too long for a text",
                None => "passed",
            };
            assert_eq!(result, row[4]);
        }
    }

    #[test]
    fn direct_requires_consent_and_a_live_transport_and_only_uses_the_matching_hop() {
        let trace = recorded();
        for row in trace["direct"].as_array().unwrap() {
            assert_eq!(circle_fallback_direct(row[0].as_bool().unwrap(), row[1].as_bool().unwrap(), row[2].as_bool()), row[3]);
        }
        for row in trace["hops"].as_array().unwrap() {
            let hop = row[1].as_str().map(|url| CircleHop {
                url: url.into(),
                circle: "here".into(),
                via: "a".into(),
                relay: "b".into(),
                target: "there".into(),
            });
            assert_eq!(circle_hop_for(hop, row[0].as_str().unwrap()).is_some(), row[2]);
        }
    }
}
