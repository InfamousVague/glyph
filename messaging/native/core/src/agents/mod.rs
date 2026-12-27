//! What writes in a space for a person: an agent, such as a coding assistant, with a key of its own and the paper by which
//! the person lets it speak in their name ([`papers`]), and the agents that were made on this device ([`book`]). And what a
//! person tells those who look after the app: whom they report, and what they think of it ([`reports`]).

mod book;
mod papers;
pub mod reports;
#[cfg(test)]
mod tests;

pub use papers::{Proof, Said};

use crate::circles::Record;
use crate::files::is_hex;
use crate::json::Json;
use crate::running::{Core, Engine, agent_forget, agent_tell};
use crate::text::units;
use crate::{calls, names, wire};
pub use book::Agents;
use book::{Do, Line, Place, Reading};
use papers::{Paper, Revocation, Wish, circle_handle, space_handle};
use zeroize::Zeroizing;

impl Engine for Agents {}

const RECORDS: &str = "agents_records_v2";
const REVOKED: &str = "agents_revoked_v2";

names! {
    pub enum AgentSend {
        Prepare, Resolve, CheckRate, ReadKey, Connect, Recheck, Visibility, Bind, CheckAgain, Deliver, Record,
        Empty, Denied, Limited, NoKey, NoRoom, LostAccess, NoReply, NoThread, Refused
    }
    pub enum AgentPostFault { ReplyUnknown, ThreadUnknown }
}

wire! {
    pub struct AgentStyles {
        pub hues: Vec<String>, pub kinds: Vec<String>,
    }
    pub struct AgentWriters {
        pub writers: crate::circles::SpaceWriters, pub humans: bool, pub agents: bool,
    }
    pub struct AgentNotice {
        pub agent: String, pub person: String, pub key: String, pub at: i64, pub signature: String,
    }
    pub struct AgentOptions {
        pub person: String, pub ends: Option<i64>,
    }
    pub struct AgentSecretSlot {
        pub name: String, pub token: bool,
    }
    pub struct AgentSecrets {
        pub key: String, pub token: String,
    }
    pub struct AgentTarget {
        pub space: String,
        pub circle: String,
    }
    pub struct AgentSummary {
        pub id: String,
        pub revoked: bool,
    }
    pub struct AgentRecord {
        pub id: String,
        pub metadata: String,
        pub credential: Option<String>,
        pub paper: String,
        pub created: i64,
        pub revoked: bool,
        pub revoked_at: Option<i64>,
        pub used: Option<i64>,
    }
    pub struct AgentPost {
        pub fault: Option<AgentPostFault>,
        pub keep: Vec<String>,
        pub quote: Option<String>,
    }
    pub struct AgentOriginal {
        pub id: String,
        pub text: String,
        pub inside: bool,
    }

    pub struct AgentGrant<'a> {
        pub agent_key: &'a [u8],
        pub person_key: &'a [u8],
        pub name: &'a str,
        pub person: &'a str,
        pub kind: &'a str,
        pub hue: &'a str,
        pub everywhere: Option<bool>,
        pub circles: Vec<&'a str>,
        pub spaces: Vec<&'a str>,
        pub at: i64,
        pub ends: Option<i64>,
    }
    pub struct AgentMessageContext<'a> {
        pub by: &'a str,
        pub circle: &'a str,
        pub space: &'a str,
        pub at: Option<i64>,
        pub room: Option<&'a str>,
        pub id: Option<&'a str>,
        pub now: Option<i64>,
    }
    pub struct AgentIssue {
        pub paper:String,
        pub words:Vec<u8>,
    }
    pub struct AgentBook {
        pub agents:Vec<AgentRecord>,
        pub revoked:Vec<String>,
    }
    pub struct AgentScope {
        pub circle: u32, pub space: u32,
    }
    pub struct AgentAvailability {
        pub revoked: bool, pub token: bool, pub ends: Option<i64>,
    }
    pub struct AgentCursor<'a> {
        pub most: i64, pub after: Option<i64>, pub after_id: Option<&'a str>, pub ahead: bool,
        pub thread: Option<&'a str>, pub exclude_self: bool, pub agent: &'a str,
    }
    pub struct AgentQuote {
        pub id: String, pub text: String, pub by: String, pub name: String, pub inside: bool,
    }
    pub struct AgentDraft {
        pub keep: Vec<String>, pub fault: Option<AgentPostFault>, pub reply: Option<AgentQuote>,
    }
    pub struct AgentLine {
        pub id:String,
        pub by:String,
        pub at:i64,
        pub thread:Option<String>,
    }
    pub struct AgentCircle {
        pub seed:String,
        pub record:String,
        pub person_out:bool,
        pub agent_out:bool,
        pub spaces:Vec<String>,
    }
}

fn paper(text: &str) -> Option<Paper> {
    Paper::read(&Json::read(text)?)
}

fn agent_is_handle(text: &str) -> bool {
    is_hex(text, 32)
}

calls! {
    now {
        /// The agent editor's display order differs from that of the circle editor.
        pub fn agent_styles() -> AgentStyles {
            AgentStyles {
                hues: ["purple", "amber", "blue", "cyan", "green", "coral", "indigo", "orange", "rose", "mint", "magenta", "slate"].map(String::from).into(),
                kinds: ["claude", "codex", "custom"].map(String::from).into(),
            }
        }
        pub fn agent_mode_wire(writers: crate::circles::SpaceWriters) -> String {
            use crate::circles::SpaceWriters;
            match writers { SpaceWriters::People => "h", SpaceWriters::Both => "m", SpaceWriters::Agents => "a" }.into()
        }
        pub fn agent_room_refresh(same_channel: bool, same_web: bool) -> bool {
            !same_channel || !same_web
        }
        /// Stop each identity once in connection order, including any with rooms but no longer a hub.
        pub fn agent_stop_order(hubs: Vec<String>, rooms: Vec<String>) -> Vec<String> {
            let mut seen = std::collections::HashSet::new();
            hubs.into_iter().chain(rooms).filter(|id| seen.insert(id.clone())).collect()
        }
        pub fn agent_join_within() -> i64 {
            15_000
        }
        /// Sleep in milliseconds, testing the deadline at the host clock's microsecond precision.
        pub fn agent_join_delay(reached: bool, remaining_us: i64) -> Option<i64> {
            (!reached && remaining_us > 0).then_some(150)
        }
        pub fn agent_writers(mode: Option<&str>) -> AgentWriters {
            use crate::circles::SpaceWriters;
            let writers = SpaceWriters::from_wire(mode);
            AgentWriters { writers, humans: writers != SpaceWriters::Agents, agents: writers != SpaceWriters::People }
        }
        pub fn agent_badge(text: &str) -> Option<String> {
            // Include the defaults in the display copy only, keeping signed text (including split UTF-16 names) intact.
            let it = paper(text)?;
            let mut fields = it.to_json().into_map();
            fields.set("all", it.is_everywhere());
            fields.set("c", it.circles);
            fields.set("sp", it.spaces);
            fields.set("k", it.kind);
            fields.set("h", it.hue);
            Some(Json::from(fields).to_string())
        }
        pub fn agent_pair(person: &str, agent: &str) -> String {
            format!("{person}:{agent}")
        }
        /// Read the envelope; verifying the signature is a separate operation.
        pub fn agent_notice(text: &str) -> Option<AgentNotice> {
            let it = Revocation::read(&Json::read(text)?)?;
            Some(AgentNotice { agent: it.agent, person: it.person, key: it.key, at: it.at, signature: it.signature })
        }
        pub fn agent_notice_text(it: AgentNotice) -> String {
            Revocation { agent: it.agent, person: it.person, key: it.key, at: it.at, signature: it.signature }.to_json().to_string()
        }
        pub fn agent_proof_text(text: &str, signature: Option<&str>) -> Option<String> {
            Some(Proof { paper: paper(text)?, over: signature.map(String::from) }.to_json().to_string())
        }
        pub fn agent_options(name: Option<&str>, shown: &str, username: Option<&str>, now: i64, micros: Option<i64>) -> Option<AgentOptions> {
            if micros.is_some_and(|it| it <= 0) { return None; }
            let name = units::trim(name.unwrap_or(shown));
            let person = if name.is_empty() { username.unwrap_or("Member") } else { name };
            let ends = micros.map(|it| now.wrapping_add(it / 1000));
            Some(AgentOptions { person: person.into(), ends })
        }
        pub fn agent_secrets(agent: &str) -> AgentSecrets {
            AgentSecrets { key: format!("agent_key_{agent}"), token: format!("agent_tok_{agent}") }
        }
        /// Store the key before the bearer token. Forget in the same order when revoked or a save fails.
        pub fn agent_storage(agent: &str) -> Vec<AgentSecretSlot> {
            let slots = agent_secrets(agent);
            vec![AgentSecretSlot { name: slots.key, token: false }, AgentSecretSlot { name: slots.token, token: true }]
        }
        pub fn agent_private_key(text: Option<&str>) -> Option<Vec<u8>> {
            let key = units::trim(text?);
            if !is_hex(key, 64) { return None; }
            crate::files::unhex(key)
        }
        pub fn agent_loaded_token(text: Option<&str>) -> Option<String> {
            text.map(units::trim).filter(|token| !token.is_empty()).map(String::from)
        }
        pub fn agent_may_revoke(signer: Option<&str>, person: &str) -> bool {
            signer == Some(person)
        }
        pub fn agent_notify_room(mode: &str, opened: bool) -> bool {
            opened && agent_writers(Some(mode)).agents
        }
        pub fn agent_is_revoked(person: &str, owner: Option<&str>, revoked: bool, when: Option<i64>, heard: Option<i64>, at: Option<i64>) -> bool {
            agent_revoked(revoked && owner == Some(person), when, heard, at)
        }
        /// Resolve again after opening a room and after the asynchronous signer, before handing it the message.
        pub fn agent_send_step(after: Option<AgentSend>, ok: bool, fault: Option<AgentPostFault>) -> AgentSend {
            use AgentSend::*;
            match after {
                None => Prepare,
                Some(Prepare) => if ok { Resolve } else { Empty },
                Some(Resolve) => if ok { CheckRate } else { Denied },
                Some(CheckRate) => if ok { ReadKey } else { Limited },
                Some(ReadKey) => if ok { Connect } else { NoKey },
                Some(Connect) => if ok { Recheck } else { NoRoom },
                Some(Recheck) => if ok { Visibility } else { LostAccess },
                Some(Visibility) => match fault {
                    Some(AgentPostFault::ReplyUnknown) => NoReply,
                    Some(AgentPostFault::ThreadUnknown) => NoThread,
                    None => Bind,
                },
                Some(Bind) => CheckAgain,
                Some(CheckAgain) => if ok { Deliver } else { LostAccess },
                Some(Deliver) => if ok { Record } else { Refused },
                Some(done) => done,
            }
        }
        pub fn agent_preferences() -> Vec<String> {
            vec![RECORDS.into(), REVOKED.into()]
        }
        /// Last use changes only the agent screen. Adding, removing or revoking one changes Settings too.
        pub fn agent_usage_only(name: &str, text: &str, shown: Vec<AgentSummary>) -> bool {
            if name != RECORDS { return false; }
            let Some(Json::List(rows)) = Json::read(text) else { return false };
            rows.len() == shown.len()
                && rows.iter().zip(shown).all(|(row, old)| {
                    row.get("del").and_then(|d| d.get_str("aid")) == Some(&old.id) && (row.get("rev") == Some(&Json::Bool(true))) == old.revoked
                })
        }
        pub fn agent_active(revoked: bool, token: bool, ends: Option<i64>, now: i64) -> bool {
            !revoked && token && !agent_expired(ends, now)
        }
        pub fn agent_available(agents: Vec<AgentAvailability>, now: i64) -> Vec<u32> {
            agents.into_iter().enumerate().filter_map(|(i, it)| agent_active(it.revoked, it.token, it.ends, now).then_some(i as u32)).collect()
        }
        pub fn agent_expired(ends: Option<i64>, now: i64) -> bool {
            ends.is_some_and(|end| now >= end)
        }
        /// Local records can predate signed notices. The notice and the local record have independent dates.
        pub fn agent_revoked(local: bool, when: Option<i64>, heard: Option<i64>, at: Option<i64>) -> bool {
            let since = |then: Option<i64>| at.is_none_or(|at| then.is_none_or(|then| at >= then));
            (local && since(when)) || (heard.is_some() && since(heard))
        }
        pub fn agent_limit() -> u32 {
            book::MOST_A_MINUTE as u32
        }
        pub fn agent_display(agent: &str, person: &str) -> String {
            let (agent, person) = (units::trim(agent), units::trim(person));
            let agent = if agent.is_empty() { "Agent" } else { agent };
            if person.is_empty() { format!("{agent} (Agent)") } else { format!("{agent} (via {person})") }
        }
        pub fn agent_target(space: &str, circle: Option<&str>, allowed: Vec<AgentTarget>) -> Option<u32> {
            let circle = circle.filter(|id| !id.is_empty());
            if !agent_is_handle(space) || circle.is_some_and(|id| !agent_is_handle(id)) {
                return None;
            }
            allowed.iter().position(|p| p.space == space && circle.is_none_or(|id| id == p.circle)).map(|i| i as u32)
        }
        pub fn agent_message(text: &str, cards: bool) -> Option<String> {
            let text = units::trim(text);
            (!text.is_empty() || cards).then(|| text.to_owned())
        }
        /// Resolve visibility before starting a post. Only the local room knows whether the root was public.
        pub fn agent_post(
            open: bool,
            local: bool,
            reply: Option<&str>,
            thread: Option<&str>,
            original: Option<AgentOriginal>,
            root: Option<AgentOriginal>,
        ) -> AgentPost {
            let reply = reply.filter(|s| !s.is_empty());
            let thread = thread.filter(|s| !s.is_empty());
            let original = original.filter(|m| Some(m.id.as_str()) == reply);
            let root = root.filter(|m| Some(m.id.as_str()) == thread);
            let mut plan = AgentPost { fault: None, keep: vec![], quote: None };
            if open && reply.is_some() && (!local || original.is_none()) {
                plan.fault = Some(AgentPostFault::ReplyUnknown);
            } else if open && thread.is_some() && (!local || root.is_none()) {
                plan.fault = Some(AgentPostFault::ThreadUnknown);
            } else {
                if open {
                    plan.keep = original.iter().chain(root.iter()).filter(|m| m.inside).map(|m| m.id.clone()).collect();
                }
                plan.quote = original.map(|m| units::start(&m.text, 140));
            }
            plan
        }
        pub fn agent_message_id() -> String {
            crate::files::hex(&crate::crypto::random::<8>())
        }
        /// Prefer the local copy of a quoted message. The visibility of the thread root always belongs to the local room.
        pub fn agent_draft(open: bool, local: bool, reply: Option<&str>, thread: Option<&str>, here: Option<AgentQuote>, there: Option<AgentQuote>, root: Option<AgentOriginal>) -> AgentDraft {
            let quoted = here.or(there);
            let original = quoted.as_ref().map(|m| AgentOriginal { id: m.id.clone(), text: m.text.clone(), inside: m.inside });
            let plan = agent_post(open, local, reply, thread, original, root);
            let reply = quoted.zip(plan.quote).map(|(m, text)| AgentQuote { text, ..m });
            AgentDraft { keep: plan.keep, fault: plan.fault, reply }
        }
        /// Make a scoped paper and the exact bytes for the person's signer.
        pub fn agent_issue(grant: AgentGrant) -> Option<AgentIssue> {
            let wish = Wish {
                name: grant.name,
                person: grant.person,
                kind: grant.kind,
                hue: grant.hue,
                everywhere: grant.everywhere.unwrap_or(grant.circles.is_empty() && grant.spaces.is_empty()),
                circles: &grant.circles,
                spaces: &grant.spaces,
                ends: grant.ends,
            };
            let it = Paper::unsigned(grant.agent_key, grant.person_key, &wish, grant.at)?;
            Some(AgentIssue { paper: it.to_json().to_string(), words: it.words_to_sign() })
        }
        /// Finish the exact document we gave the platform signer, retaining legacy UTF-16 names.
        pub fn agent_signed(draft: &str, signature: &[u8]) -> Option<String> {
            let mut fields = Json::read(draft)?.into_map();
            fields.set("s", crate::files::hex(signature));
            Some(Paper::read(&fields.into())?.to_json().to_string())
        }
        pub fn agent_handle(seed: &str, circle: bool) -> String {
            if circle { circle_handle(seed) } else { space_handle(seed) }
        }
        pub fn agent_paper(text: &str) -> Option<String> {
            Some(paper(text)?.to_json().to_string())
        }
        pub fn agent_verify(text: &str, at: Option<i64>) -> bool {
            paper(text).is_some_and(|it| at.is_none_or(|at| it.is_on(at)) && it.holds())
        }
        pub fn agent_covers(text: &str, circle: &str, space: &str) -> bool {
            paper(text).is_some_and(|it| it.covers(circle, space))
        }
        pub fn agent_words(text: &str, room: &str, id: &str, at: i64) -> Option<Vec<u8>> {
            Some(paper(text)?.words_for(room, id, at))
        }
        pub fn agent_proof(text: &str) -> Option<String> {
            Some(Proof::read(&Json::read(text)?)?.to_json().to_string())
        }
        pub fn agent_said(text: &str, context: AgentMessageContext) -> bool {
            let Some(it) = Json::read(text).and_then(|j| Proof::read(&j)) else { return false };
            if context.now.is_some_and(|at| !it.paper.is_on(at)) {
                return false;
            }
            let (by, circle, space) = (context.by, context.circle, context.space);
            match (context.at, context.room, context.id) {
                (Some(at), Some(room), Some(id)) => it.is_of(&Said { by, room, id, at }, circle, space),
                _ => by == it.paper.agent && it.paper.covers(circle, space) && it.paper.holds(),
            }
        }
        pub fn agent_revocation_words(agent: &str, key: &[u8], at: i64) -> Option<Vec<u8>> {
            Some(Revocation::unsigned(agent, key, at)?.words_to_sign())
        }
        pub fn agent_notice_holds(text: &str) -> bool {
            Json::read(text).and_then(|j| Revocation::check(&j)).is_some()
        }
        pub fn agent_new_token() -> String {
            Agents::new_token().to_string()
        }
        /// Where this paper lets its holder read and write, in the order of the circles and spaces given.
        pub fn agent_spaces(text: &str, circles: Vec<AgentCircle>, now: i64, active: bool, revoked: bool) -> Vec<AgentScope> {
            if !active || revoked { return vec![]; }
            let Some(paper) = paper(text).filter(|it| it.is_on(now) && it.holds()) else { return vec![] };
            let mut places = Vec::new();
            for (i, circle) in circles.into_iter().enumerate() {
                if circle.agent_out || circle.person_out { continue; }
                let Some(record) = Json::read(&circle.record).and_then(|it| Record::read(&it)) else { continue };
                let allowed: std::collections::BTreeSet<_> = record.spaces.iter().filter_map(|space| {
                    let place = Place { circle: &circle.seed, record: &record, space };
                    place.for_agent(&paper, &paper.person, |_| false).then_some(space.seed.as_str())
                }).collect();
                for (j, seed) in circle.spaces.iter().enumerate() {
                    if allowed.contains(seed.as_str()) {
                        places.push(AgentScope { circle: i as u32, space: j as u32 });
                    }
                }
            }
            places
        }
        /// Page after filtering by thread, writer and cursor. Return handles into the original room order.
        pub fn agent_read(messages: Vec<AgentLine>, cursor: AgentCursor) -> Vec<u32> {
            let reading = Reading {
                most: cursor.most.clamp(1, 200) as usize,
                after: cursor.after.map(|at| (at, cursor.after_id.unwrap_or_default())),
                ahead: cursor.ahead, thread: cursor.thread, but: cursor.exclude_self.then_some(cursor.agent),
            };
            reading.select(
                messages.iter().map(|it| Line { id: &it.id, by: &it.by, at: it.at, thread: it.thread.as_deref() }),
                |index, _| index as u32,
            )
        }
    }
    turn {
        /// Begin with the public book. These agents want tokens from the device store.
        pub fn agents_begin(core: &mut Core) -> Vec<String> {
            *core.agents = Agents::read(core.kept(RECORDS), core.kept(REVOKED));
            circles_ready(core);
            core.agents.without_token().map(str::to_owned).collect()
        }
        pub fn agent_token(core: &mut Core, agent: &str, token: &str) {
            core.agents.token_is(agent, token)
        }
        pub fn agent_by_token(core: &mut Core, token: &str) -> Option<String> {
            let it = core.agents.by_token(token, core.now)?;
            (!core.agents.is_revoked(&it.paper.agent, &it.paper.person, None)).then(|| it.paper.agent.clone())
        }
        /// The device has kept the agent's key and token.
        pub fn agent_add(core: &mut Core, text: &str, token: &str) -> bool {
            let Some(it) = paper(text).filter(Paper::holds) else { return false };
            if core.agents.get(&it.agent).is_some() || core.agents.is_revoked(&it.agent, &it.person, None) || token.is_empty() {
                return false;
            }
            let at = it.at;
            core.agents.insert(it, Zeroizing::new(token.into()), at);
            run(core);
            true
        }
        pub fn agent_revoke(core: &mut Core, agent: &str) -> Option<i64> {
            let at = core.agents.revoke(agent, core.now).map(|it| it.at);
            run(core);
            at
        }
        pub fn agent_remove(core: &mut Core, agent: &str) -> bool {
            let removed = core.agents.remove(agent, core.now);
            run(core);
            removed
        }
        pub fn agent_hear(core: &mut Core, text: &str, mine: bool) -> bool {
            let Some(it) = Json::read(text).and_then(|j| Revocation::check(&j)) else { return false };
            let mut me = owner(core);
            if mine && me.is_empty() {
                me.clone_from(&it.person);
            }
            let known = |id: &str| core.circles.knows_person(id);
            let news = if mine { core.agents.notice(it, &me, known) } else { core.agents.hear(it, &me, known) };
            run(core);
            news
        }
        pub fn agent_told(core: &mut Core) -> Vec<String> {
            core.agents.told(|id| id == core.me || core.circles.knows_person(id)).iter().map(Json::to_string).collect()
        }
        pub fn agent_may_send(core: &mut Core, agent: &str) -> bool {
            core.agents.get(agent).is_some_and(|it| it.is_active(core.now) && !core.agents.is_revoked(agent, &it.paper.person, None))
                && core.agents.may_send(agent, core.now)
        }
        pub fn agent_sent(core: &mut Core, agent: &str) {
            core.agents.has_sent(agent, core.now);
            run(core)
        }
    }
    watch {
        pub fn agent_book(core: &Core) -> AgentBook {
            AgentBook {
                agents: core.agents.all().iter().map(|it| AgentRecord {
                    id: it.paper.agent.clone(), metadata:it.json().to_string(), paper:it.paper.to_json().to_string(),
                    credential: (!it.revoked).then(|| it.paper.agent.clone()),
                    created:it.made, revoked:it.revoked, revoked_at:it.revoked_at, used:it.used,
                }).collect(),
                revoked: core.agents.revoked().map(|it| it.to_json().to_string()).collect(),
            }
        }
    }
}

fn owner(core: &Core) -> String {
    if core.me.is_empty() { crate::circles::my_id(core) } else { core.me.clone() }
}

/// The book, the account and the circles may be ready in any order.
pub(crate) fn circles_ready(core: &mut Core) {
    if core.agents.needs_room() && core.circles.people_loaded() {
        let me = owner(core);
        if core.agents.keep_for(&me, |id| core.circles.knows_person(id)) {
            run(core);
        }
    }
}

fn run(core: &mut Core) {
    for job in core.agents.todo() {
        match job {
            Do::KeepAgents(text) => core.keep(RECORDS, text),
            Do::KeepRevoked(text) => core.keep(REVOKED, text),
            Do::Forget(id) => agent_forget(core, &id),
            Do::Tell(notice) => agent_tell(core, &notice.to_string()),
            #[cfg(test)]
            Do::KeepSecrets { .. } => unreachable!(),
        }
    }
}
