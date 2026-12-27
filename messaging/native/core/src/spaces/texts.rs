//! A space shared with people by text. The phone reads threads and sends individual messages. This engine
//! decides what to forward, remembers STOP and the read marks, and keeps each run's number key here alone.
use crate::crypto::{derive, is_key, new_key, p256::conversation_key, public_key, seal, unseal};
use crate::files::{hex, unhex};
use crate::json::Json;
use crate::running::{Core, Engine};
use crate::text::{base64, units::trim};
use crate::{calls, json, names, wire};
use std::collections::{HashMap, HashSet};
use zeroize::Zeroizing;

const MARK: &str = "📱 ";
const CAP: usize = 20;
names! {
    pub enum TextRoute { Sms, Post, Signal }
}

wire! {
    pub struct TextSignalInput<'a> {
        pub space: TextSpace<'a>,
        pub from: &'a str,
        pub said: &'a str,
        pub own: Option<&'a str>,
        pub name: &'a str,
        pub username: &'a str,
        pub fallback: &'a str,
    }
    pub struct TextMember {
        pub number: String,
        pub name: String,
        pub seen: i64,
        pub member: Option<String>,
    }
    pub struct TextRoster {
        pub people: Vec<TextMember>,
        pub stopped: Vec<String>,
    }
    pub struct TextLink<'a> {
        pub seed: &'a str,
        pub texter: Option<&'a str>,
    }
    pub struct TextRoomHolds {
        pub open: Vec<u32>,
        pub release: Vec<String>,
    }
    pub struct TextKeys {
        pub people: String,
        pub stopped: String,
    }
    pub struct TextSpace<'a> {
        pub seed: &'a str,
        pub name: &'a str,
        pub circle: Option<&'a str>,
        pub me: &'a str,
        pub texter: Option<&'a str>,
    }
    pub struct TextLine<'a> {
        pub author: &'a str,
        pub at: i64,
        pub name: &'a str,
        pub text: &'a str,
        pub sticker: bool,
        pub files: Vec<&'a str>,
        pub voice: bool,
    }
    pub struct ReceivedText<'a> {
        pub at: i64,
        pub body: &'a str,
        pub outgoing: bool,
    }
    /// A phone sends to each recipient separately. A post or signal stays in the room.
    pub struct TextStep {
        pub route: TextRoute,
        pub to: Vec<Vec<String>>,
        pub body: String,
    }
    pub struct TextActions {
        pub steps: Vec<TextStep>,
    }
}
#[derive(Default)]
pub struct Texts {
    key: Option<Zeroizing<Vec<u8>>>,
    asked: HashMap<String, HashSet<String>>,
    answered: HashMap<String, HashSet<String>>,
}
impl Engine for Texts {}
impl TextStep {
    fn sms(numbers: Vec<String>, body: String) -> Self {
        Self { route: TextRoute::Sms, to: numbers.into_iter().map(|n| vec![n]).collect(), body }
    }
}

impl TextActions {
    fn empty() -> Self {
        Self { steps: vec![] }
    }
    fn tell(&mut self, n: &str, body: String) {
        self.steps.push(TextStep::sms(vec![n.to_owned()], body));
    }
    fn post(&mut self, body: String) {
        self.steps.push(TextStep { route: TextRoute::Post, to: vec![], body });
    }
}
fn people_key(seed: &str) -> String {
    format!("sms_space_{seed}")
}
fn stop_key(seed: &str) -> String {
    format!("sms_space_stopped_{seed}")
}
fn list(s: &str) -> Vec<Json> {
    match Json::read(s) {
        Some(Json::List(a)) => a,
        _ => vec![],
    }
}
fn member(p: &Json) -> Option<TextMember> {
    Some(TextMember {
        number: p.get_text("n")?,
        name: p.get_text("m")?,
        seen: p.get("s").and_then(Json::whole).unwrap_or(0),
        member: p.get_text("i"),
    })
}
fn write(p: &TextMember) -> Json {
    json!({"n":p.number.as_str(),"m":p.name.as_str(),"s":p.seen}).and("i", p.member.as_deref())
}
fn read(people: &str, stopped: &str) -> TextRoster {
    let people = list(people).iter().filter_map(member).collect();
    let stopped = list(stopped).iter().map(super::said).collect();
    TextRoster { people, stopped }
}
impl TextRoster {
    fn load(core: &Core, seed: &str) -> Self {
        read(core.kept(&people_key(seed)), core.kept(&stop_key(seed)))
    }
    fn keep(&self, core: &mut Core, seed: &str) {
        let people = self.people.iter().map(write).collect();
        core.keep(&people_key(seed), Json::List(people).to_string());
        core.keep(&stop_key(seed), Json::List(self.stopped.iter().cloned().map(Json::Text).collect()).to_string());
    }
    fn room(&mut self, id: &str, n: &str) -> bool {
        if self.stopped.iter().any(|s| s == n) || self.people.iter().any(|p| p.number == n) {
            return false;
        }
        let had = self.people.len();
        self.people.retain(|p| p.member.as_deref() != Some(id));
        had != self.people.len() || self.people.iter().filter(|p| p.member.is_some()).count() < CAP
    }
    fn welcome(&mut self, at: i64, s: &TextSpace, name: &str, number: &str, id: Option<&str>) -> Option<TextActions> {
        let n = trim(number);
        if n.is_empty() || self.people.iter().any(|p| p.number == n) {
            return None;
        }
        if let Some(id) = id {
            if !self.room(id, n) {
                return None;
            }
        } else {
            self.stopped.retain(|p| p != n);
        }
        let name = if trim(name).is_empty() { n } else { trim(name) };
        self.people.push(TextMember { number: n.into(), name: name.into(), seen: at, member: id.map(str::to_owned) });
        let circle = s.circle.map_or(String::new(), |c| format!(" in {c}"));
        let role = if id.is_some() { ", as a member whose number is on Uplink" } else { "" };
        let mut actions = TextActions::empty();
        actions.tell(n,format!("You're in {}{circle} by text{role}: what people write there comes to you here, and what you text back goes to all of them. Text STOP to leave.",s.name));
        actions.post(format!("{MARK}{name} is in this space by text now."));
        Some(actions)
    }
    fn remove(&mut self, actions: &mut TextActions, s: &TextSpace, n: &str, tell: bool) {
        let Some(name) = self.people.iter().find(|p| p.number == n).map(|p| p.name.clone()) else { return };
        self.people.retain(|p| p.number != n);
        if !self.stopped.iter().any(|p| p == n) {
            self.stopped.push(n.into());
        }
        if tell {
            actions.tell(n, format!("You've left {}. You won't get its messages by text any more.", s.name));
        }
        actions.post(format!("{MARK}{name} left this space."));
    }
}
fn number_key(mine: &[u8], theirs: &str) -> Option<Zeroizing<Vec<u8>>> {
    if !is_key(theirs) {
        return None;
    }
    let pair = Zeroizing::new(conversation_key(mine, &unhex(theirs)?)?);
    Some(derive(&pair, "sms space number"))
}
fn answer(theirs: &str, number: &str, name: &str) -> Option<Json> {
    let mine = Zeroizing::new(new_key());
    let key = number_key(&mine, theirs)?;
    let clear = json!({"n":number,"m":name}).secret();
    let sealed = seal(&key, crate::crypto::BOUND, clear.as_bytes());
    Some(json!({"t":"sms#","k":hex(&public_key(&mine)?),"s":base64::encode(&sealed)}))
}
fn open(key: &[u8], said: &Json) -> Option<(String, String)> {
    let pair = number_key(key, said.get_str("k")?)?;
    let clear = Zeroizing::new(unseal(&pair, crate::crypto::BOUND, &base64::decode(said.get_str("s")?)?)?);
    let got = Json::read(std::str::from_utf8(&clear).ok()?)?;
    Some((got.get_text("n")?, got.get_text("m").unwrap_or_default()))
}
fn tidy(written: &str) -> Option<String> {
    let s = trim(written);
    let rest = s.strip_prefix('+').unwrap_or(s);
    if !rest.bytes().all(|b| b.is_ascii_digit() || b" ().-".contains(&b)) {
        return None;
    }
    let mut digits: String = rest.chars().filter(char::is_ascii_digit).collect();
    if !s.starts_with('+') {
        if digits.len() == 10 {
            digits.insert(0, '1');
        } else if digits.len() != 11 || !digits.starts_with('1') {
            return None;
        }
    }
    if !(8..=15).contains(&digits.len()) || digits.starts_with('0') || digits.starts_with('1') && (digits.len() != 11 || digits.as_bytes()[1] < b'2')
    {
        return None;
    }
    Some(format!("+{digits}"))
}
fn text_for(m: &TextLine) -> String {
    let mut parts = vec![];
    if !trim(m.text).is_empty() {
        parts.push(trim(m.text).to_owned());
    }
    if m.sticker {
        parts.push("(a sticker)".into());
    }
    if !m.files.is_empty() {
        parts.push(if m.voice {
            "(a voice message)".into()
        } else if m.files.len() == 1 {
            format!("(a file: {})", m.files[0])
        } else {
            format!("({} files)", m.files.len())
        });
    }
    let who = if trim(m.name).is_empty() { "Someone" } else { trim(m.name) };
    format!("{who}: {}", parts.join(" "))
}
fn outward(m: &TextLine) -> bool {
    !m.text.starts_with(MARK) && (!trim(m.text).is_empty() || m.sticker || !m.files.is_empty())
}

calls! {
    now {
        pub fn space_text_mine(me: Option<&str>, spaces: Vec<TextLink>) -> Vec<u32> {
            let Some(me) = me else { return vec![] };
            spaces.into_iter().enumerate().filter(|(_,s)| s.texter == Some(me)).map(|(i,_)| i as u32).collect()
        }
        /// Decide while the manifest is current. A queued turn could return after
        /// someone else was named texter and open a room the phone has left.
        pub fn space_text_hold(held: Vec<&str>, seeds: Vec<&str>) -> TextRoomHolds {
            let prior: HashSet<_> = held.iter().copied().collect();
            let mut wanted = HashSet::new();
            let open = seeds.into_iter().enumerate().filter_map(|(i, seed)| {
                (wanted.insert(seed) && !prior.contains(seed)).then_some(i as u32)
            }).collect();
            let release = held.into_iter().filter(|seed| !wanted.contains(*seed)).map(str::to_owned).collect();
            TextRoomHolds { open, release }
        }
        pub fn space_text_keys(seed: &str) -> TextKeys {
            TextKeys { people: people_key(seed), stopped: stop_key(seed) }
        }
        pub fn space_text_can_take(asked: bool, answered: bool) -> bool {
            asked && !answered
        }
        pub fn space_text_member(text: &str) -> Option<TextMember> {member(&Json::read(text)?)}
        pub fn space_text_entry(person: TextMember) -> String {write(&person).to_string()}
        pub fn space_text_inbox(thread: i64, received: i64) -> Option<u32> {
            (received == -1 || received == thread).then_some(20)
        }
        pub fn space_text_people(people: &str, stopped: &str) -> TextRoster {
            read(people, stopped)
        }
        pub fn space_text_room(roster: TextRoster, id: &str, number: &str) -> Option<Vec<TextMember>> {
            let mut list = roster;
            list.room(id, number).then_some(list.people)
        }
        pub fn space_text_out(line: TextLine) -> bool {
            outward(&line)
        }
        pub fn space_text_body(line: TextLine) -> String {
            text_for(&line)
        }
        pub fn space_text_in(name: &str, body: &str) -> String {
            format!("{MARK}{name}: {}", trim(body))
        }
        pub fn space_text_stop(body: &str) -> bool {
            matches!(trim(body).to_ascii_lowercase().as_str(), "stop" | "stop all" | "unsubscribe" | "quit" | "end" | "cancel")
        }
        pub fn space_text_answer(theirs: &str, number: &str, name: &str) -> Option<String> {
            Some(answer(theirs, number, name)?.to_string())
        }
        pub fn space_text_open(key: &[u8], said: &str) -> Option<TextMember> {
            let (number, name) = open(key, &Json::read(said)?)?;
            Some(TextMember { number, name, seen: 0, member: None })
        }
    }
    turn {
        /// Forget the run's key and outstanding requests across account changes.
        pub fn space_text_end(core: &mut Core) {
            *core.text_spaces = Texts::default();
        }
        pub fn space_text_add(core: &mut Core, space: TextSpace, name: &str, number: &str, member: Option<&str>) -> Option<TextActions> {
            let mut list = TextRoster::load(core, space.seed);
            let actions = list.welcome(core.now, &space, name, number, member)?;
            list.keep(core, space.seed);
            Some(actions)
        }
        pub fn space_text_remove(core: &mut Core, space: TextSpace, number: &str, tell: bool) -> TextActions {
            let mut actions = TextActions::empty();
            let mut list = TextRoster::load(core, space.seed);
            list.remove(&mut actions, &space, number, tell);
            if !actions.steps.is_empty() {
                list.keep(core, space.seed);
            }
            actions
        }
        pub fn space_text_ask(core: &mut Core, space: TextSpace, present: Vec<&str>) -> Vec<String> {
            if space.texter != Some(space.me) {
                return vec![];
            }
            let texts = &mut *core.text_spaces;
            let asked = texts.asked.entry(space.seed.to_owned()).or_default();
            let mut signals = vec![];
            for id in present {
                if id == space.me || !asked.insert(id.into()) {
                    continue;
                }
                let key = texts.key.get_or_insert_with(|| Zeroizing::new(new_key()));
                if let Some(k) = public_key(key) {
                    signals.push(json!({"t":"sms?","to":id,"k":hex(&k)}).to_string());
                }
            }
            signals
        }
        /// Only the named phone may ask; only a person asked in this space may give it a number, once per run.
        pub fn space_text_signal(core: &mut Core, input: TextSignalInput) -> Option<TextActions> {
            let TextSignalInput { space, from, said, own, name, username, fallback } = input;
            let texter = space.texter?;
            let said = Json::read(said)?;
            if said.get_str("to").is_some_and(|id| id != space.me) {
                return None;
            }
            match said.get_str("t")? {
                "sms?" if from == texter && from != space.me => {
                    let n = own.filter(|n| !n.is_empty())?;
                    let display = if trim(name).is_empty() { username } else { trim(name) };
                    let message = answer(said.get_str("k")?, n, display)?.and("to", Some(from));
                    let mut actions = TextActions::empty();
                    actions.steps.push(TextStep { route: TextRoute::Signal, to: vec![], body: message.to_string() });
                    Some(actions)
                }
                "sms#" if texter == space.me => {
                    let texts = &mut *core.text_spaces;
                    let asked = texts.asked.get(space.seed)?.contains(from);
                    let answered = texts.answered.entry(space.seed.into()).or_default();
                    if !space_text_can_take(asked, answered.contains(from)) {
                        return None;
                    }
                    let (n, who) = open(texts.key.as_ref()?, &said)?;
                    let n = tidy(&n)?;
                    if own == Some(n.as_str()) {
                        return None;
                    }
                    answered.insert(from.into());
                    space_text_add(core, space, if trim(&who).is_empty() { fallback } else { trim(&who) }, &n, Some(from))
                }
                _ => None,
            }
        }
        /// Start one independent phone send for each fresh line in order.
        /// The recipients of each line are texted one after the other.
        pub fn space_text_forward(core: &mut Core, space: TextSpace, fresh: Vec<TextLine>) -> Vec<TextStep> {
            if space.texter != Some(space.me) {
                return vec![];
            }
            let list = TextRoster::load(core, space.seed);
            fresh
                .iter()
                .filter(|m| outward(m) && core.now.saturating_sub(m.at) <= 600_000)
                .filter_map(|m| {
                    let numbers: Vec<_> = list.people.iter().filter(|p| p.member.as_deref() != Some(m.author)).map(|p| p.number.clone()).collect();
                    (!numbers.is_empty()).then(|| TextStep::sms(numbers, text_for(m)))
                })
                .collect()
        }
        pub fn space_text_receive(core: &mut Core, space: TextSpace, number: &str, got: Vec<ReceivedText>) -> Option<TextActions> {
            if space.texter != Some(space.me) {
                return None;
            }
            let mut list = TextRoster::load(core, space.seed);
            let p = list.people.iter_mut().find(|p| p.number == number)?;
            let mut fresh: Vec<_> = got.iter().filter(|m| !m.outgoing && m.at > p.seen && !trim(m.body).is_empty()).collect();
            fresh.sort_by_key(|m| m.at);
            p.seen = fresh.last()?.at;
            let name = p.name.clone();
            let mut actions = TextActions::empty();
            for m in fresh {
                if space_text_stop(m.body) {
                    list.remove(&mut actions, &space, number, true);
                    break;
                }
                actions.post(space_text_in(&name, m.body));
            }
            list.keep(core, space.seed);
            Some(actions)
        }
    }
}

#[test]
fn circle_phone_keeps_only_its_own_spaces_once_per_run() {
    let old = Json::read(include_str!("../../vectors/circle_phone_v3.json")).unwrap();
    let links =
        [("b", Some("me")), ("c", Some("sam")), ("d", None), ("e", Some("me")), ("e", Some("me"))].map(|(seed, texter)| TextLink { seed, texter });
    assert!(space_text_mine(None, links.to_vec()).is_empty());
    let mine = space_text_mine(Some("me"), links.to_vec());
    let ids = |v: &[u32]| Json::from(v.iter().copied().map(i64::from).collect::<Vec<_>>());
    assert_eq!(ids(&mine), *old.get("mine").unwrap());
    let seeds: Vec<_> = mine.iter().map(|i| links[*i as usize].seed).collect();
    let plan = space_text_hold(vec!["b"], seeds.clone());
    let first: Vec<_> = plan.open.into_iter().map(|i| mine[i as usize]).collect();
    assert_eq!(ids(&first), *old.get("heldNow").unwrap());
    assert!(plan.release.is_empty());
    assert!(space_text_hold(vec!["b", "e"], seeds).open.is_empty());
    // A new manifest takes b off this phone and adds c. Keep e open just once.
    let change = space_text_hold(vec!["b", "e"], vec!["e", "c", "e", "c"]);
    assert_eq!(change.release, ["b"]);
    assert_eq!(change.open, [1]);
    let reset = space_text_hold(vec!["e", "c"], vec![]);
    assert!(reset.open.is_empty());
    assert_eq!(reset.release, ["e", "c"]);
    assert!(space_text_can_take(true, false));
    assert!(!space_text_can_take(false, false));
    assert!(!space_text_can_take(true, true));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn number_is_for_the_asking_phone() {
        let mine = new_key();
        let said = answer(&hex(&public_key(&mine).unwrap()), "+447700900000", "A").unwrap();
        assert_eq!(open(&mine, &said), Some(("+447700900000".into(), "A".into())));
        assert!(open(&new_key(), &said).is_none());
        assert!(tidy("+123").is_none());
    }
    fn recorded(row: usize) -> Vec<serde_json::Value> {
        serde_json::from_str(include_str!("../../vectors/rooms_text_v1.jsonl").lines().nth(row).unwrap()).unwrap()
    }

    #[test]
    fn forwarding_keeps_each_lines_recipients_separate() {
        let mut core = Core::default();
        let space = TextSpace { seed: "seed", name: "chat", circle: None, me: "me", texter: Some("me") };
        for (name, number) in [("B", "1"), ("C", "2")] {
            space_text_add(&mut core, space.clone(), name, number, None).unwrap();
        }
        let lines =
            ["hi", "again"].map(|text| TextLine { author: "a", at: 1, name: "A", text, sticker: false, files: vec![], voice: false }).to_vec();
        let jobs = space_text_forward(&mut core, space, lines);
        assert_eq!(jobs.len(), 2);
        let mut issued = vec![];
        // Both sends start before the first phone result. A failed first
        // recipient does not skip the second recipient on either line.
        for recipient in 0..2 {
            for job in &jobs {
                assert_eq!(job.route, TextRoute::Sms);
                assert_eq!(job.to.len(), 2);
                issued.push(serde_json::json!(["sms", job.to[recipient], job.body]));
            }
        }
        assert_eq!(issued, recorded(1));
    }

    #[test]
    fn stop_ends_forwarding() {
        let mut core = Core::default();
        let space = TextSpace { seed: "seed", name: "chat", circle: None, me: "me", texter: Some("me") };
        space_text_add(&mut core, space.clone(), "A", "1", Some("a")).unwrap();
        let got =
            ["before", " STOP ", "after"].into_iter().enumerate().map(|(i, body)| ReceivedText { at: i as i64 + 1, body, outgoing: false }).collect();
        let result = space_text_receive(&mut core, space.clone(), "1", got).unwrap();
        let rows: Vec<_> = result
            .steps
            .iter()
            .map(|step| {
                let route = match step.route {
                    TextRoute::Post => "post",
                    TextRoute::Sms => "sms",
                    TextRoute::Signal => "signal",
                };
                assert!(step.to.len() <= 1);
                serde_json::json!([route, step.to.first().cloned().unwrap_or_default(), step.body])
            })
            .collect();
        assert_eq!(rows, recorded(0));
        assert!(space_text_add(&mut core, space, "A", "1", Some("a")).is_none());
    }
}
