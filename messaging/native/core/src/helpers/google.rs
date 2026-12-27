//! Google Messages. Android can receive a message before Flutter has started, so the small reading state
//! travels with each request. The helper process, the futures it answers and the files remain on the host.
pub mod bridge;
pub mod business;
pub mod messages;
#[cfg(test)]
mod tests;
pub mod threads;
pub mod views;

use super::line::{MOST_ASKED, MOST_HEARD};
use crate::json::{Json, Map};
use crate::linked::{cookies_in, flag, whole, word};
use crate::{calls, json, wire};

const COOKIES: &[&str] = &["SID", "HSID", "SSID", "OSID", "APISID", "SAPISID", "__Secure-1PSIDTS"];

wire! {
    pub struct GmLogin {
        pub kept: String,
        pub missing: Vec<String>,
        pub ready: bool,
        pub empty: bool,
    }
    pub struct GmReading {
        pub previous: i64,
        pub covered: i64,
        pub answered: bool,
    }
    pub struct GmReadPlan {
        pub conversations: i32,
        pub refresh:Option<i32>,
        pub messages: i32,
        pub newest: i32,
        pub watch_ms: i32,
        pub restart_ms: i32,
    }
}

fn restart_ms(restarts: i32) -> i32 {
    (1i32 << restarts.clamp(0, 6)).min(60) * 1_000
}

fn event(one: &Json, phone: bool) -> Option<Json> {
    let ev = one.get_str("ev")?;
    let clear_pairing = json!({"qr":Json::Null,"emoji":Json::Null});
    let mut actions = match ev {
        "ready" => json!({"reset":true,"refresh":true}),
        "connected" => json!({"connected":true,"problem":Json::Null,"refresh":true}),
        "qr" => json!({"qr":one.get_str("url")?}),
        "emoji" => json!({"emoji":one.get_str("emoji")?}),
        "paired" => clear_pairing.and("paired", Some(true)).and("problem", Some(Json::Null)).and("refresh", Some(true)).and("watch", Some(true)),
        "pair_failed" => clear_pairing.and("problem", Some(word(one.get("why")))),
        "unpaired" => json!({"paired":false,"connected":false,"clear":true,"problem":word(one.get("why")),"changed":true}),
        "inactive" => json!({"inactive":true,"changed":!phone}),
        "active" => json!({"inactive":false,"refresh":true}),
        "phone" => {
            let problem = (!flag(one.get("responding"))).then_some(if phone {
                "Google Messages on this phone isn't answering"
            } else {
                "Your phone isn't answering Google Messages"
            });
            json!({"problem":problem})
        }
        "conversation" | "message" => {
            let data = one.get("data")?;
            if word(data.get(if ev == "message" { "conv" } else { "id" })).is_empty() {
                return None;
            }
            json!({"data":data.clone(),"changed":ev=="conversation" || !phone})
        }
        _ => return None,
    }
    .into_map();
    actions.set("ev", ev);
    Some(Json::Map(actions))
}

fn incoming(line: &str, phone: bool) -> Option<Json> {
    if line.len() > MOST_HEARD {
        return None;
    }
    let one = Json::read(line)?;
    if one.get("id").is_some() {
        let id = whole(one.get("id"))?;
        let answer = if let Some(error) = one.get("error").filter(|e| !e.is_null()) {
            json!({"id":id,"error":word(Some(error))})
        } else {
            let ok = one.get("ok").cloned().unwrap_or_default();
            json!({"id":id,"ok":if phone {Json::Map(ok.into_map())}else{ok}})
        };
        return Some(answer);
    }
    event(&one, phone)
}

calls! {
    now {
        /// Required pairs in browser order, plus the optional timestamp when requested.
        pub fn gm_cookie_names(optional: bool) -> Vec<String> {
            let names=if optional {COOKIES} else {&COOKIES[..6]};
            names.iter().map(|s|(*s).to_owned()).collect()
        }
        /// Pairing waits until each required name has a non-empty value.
        pub fn gm_login(pasted: &str) -> GmLogin {
            let found=cookies_in(pasted,COOKIES.to_vec());
            let missing:Vec<_>=gm_cookie_names(false).into_iter().filter(|name| !found.iter().any(|c|c.name==*name)).collect();
            let empty=found.is_empty();
            let kept=found.into_iter().map(|cookie| (cookie.name, Json::from(cookie.value))).collect();
            GmLogin{kept:Json::Map(Map(kept)).to_string(),ready:missing.is_empty(),missing,empty}
        }
        /// Keep only Google Messages' cookies from the pasted browser request.
        pub fn gm_cookies(pasted: &str) -> String {gm_login(pasted).kept}
        /// The required cookie names that the sign-in lacks.
        pub fn gm_missing(pasted: &str) -> Vec<String> {gm_login(pasted).missing}
        /// One request, without the newline the host writes.
        pub fn gm_request(id: i64, op: &str, args: &str) -> Option<String> {
            if args.len() >= MOST_ASKED || op.is_empty() || op.len() > 128 {
                return None;
            }
            let Json::Map(mut values) = Json::read(args)? else { return None };
            values.set("op", op);
            values.set("id", id);
            let line = Json::Map(values).to_string();
            (line.len() < MOST_ASKED).then_some(line)
        }
        /// An answer to one question, or the changes to make for one event. Absent keys leave the local value alone.
        pub fn gm_line(line: &str, phone: bool) -> Option<String> {
            incoming(line, phone).map(|answer|answer.to_string())
        }
        /// The helper's page sizes, restart backoff and the remaining wait after pairing. Zero ends polling.
        pub fn gm_read_plan(phone: bool, requested: i32, restarts: i32, polls: i32, paired: bool, connected: bool) -> GmReadPlan {
            let conversations=if phone {100} else {200};
            GmReadPlan {
                conversations, refresh:paired.then_some(conversations),
                messages: if phone { 30 } else { requested.clamp(1, 200) },
                newest: if phone { 25 } else { 0 },
                watch_ms: if paired && !connected && (0..8).contains(&polls) { 15_000 } else { 0 },
                restart_ms: restart_ms(restarts),
            }
        }
        /// After taking the phone's reading lock, skip requests covered by an earlier successful reading.
        pub fn gm_begin(covered: i64, mine: i64, asked: i64) -> Option<GmReading> {
            (covered < mine).then_some(GmReading { previous: covered, covered: asked, answered: false })
        }
        /// Before the first answer, a retried question can cover later requests too.
        pub fn gm_question(reading: GmReading, asked: i64) -> GmReading {
            if reading.answered { reading } else { GmReading { covered: asked, ..reading } }
        }
        /// A failed read leaves the other requests pending.
        pub fn gm_finished(reading: GmReading, complete: bool) -> i64 {
            if complete { reading.covered } else { reading.previous }
        }
        /// Distinct changed threads in order of discovery, including partial progress when the reading stops.
        pub fn gm_changed(threads: Vec<i64>) -> Vec<i64> {
            let mut seen = std::collections::HashSet::new();
            threads.into_iter().filter(|t| seen.insert(*t)).collect()
        }
    }
}
