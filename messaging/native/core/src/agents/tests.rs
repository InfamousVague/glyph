//! What agents' papers, reports and feedback were when they were recorded, replayed (`vectors/agents_v1.json`), and each
//! rule by itself.
use super::book::{Agent, Agents, Do, Line, Place, Reading};
use super::papers::*;
use super::reports::*;
use crate::circles::Record;
use crate::crypto::tests::fix;
use crate::crypto::{name_of, new_key, public_key, sha256, sign};
use crate::files::hex;
use crate::json;
use crate::json::{Json, Map};
use crate::locks::tests::{Dice, bytes, recorded, row};
use crate::relays::request::{self, Base};
use crate::text::base64;
use std::sync::LazyLock;

static FILE: LazyLock<Json> = LazyLock::new(|| recorded(include_str!("../../vectors/agents_v1.json")));

const NOW: i64 = 1_797_000_000_000;

fn rows(what: &str) -> &'static [Json] {
    row(FILE.get(what).unwrap())
}
fn own(who: &str) -> Vec<u8> {
    bytes(FILE.get("keys").unwrap().get(who).unwrap())
}
fn public(who: &str) -> Vec<u8> {
    public_key(&own(who)).unwrap()
}
fn word<'a>(it: &'a Json, key: &str) -> &'a str {
    it.get_str(key).unwrap()
}
fn int(it: &Json) -> i64 {
    it.int().unwrap()
}
fn or_null(it: Option<Json>) -> Json {
    it.unwrap_or(Json::Null)
}
fn sha(text: &str) -> Json {
    hex(&sha256(text.as_bytes())).into()
}

/// A paper as a person signs it.
fn signed(agent: &[u8], person: &[u8], wish: &Wish, at: i64) -> Option<Paper> {
    let mut it = Paper::unsigned(&public_key(agent).unwrap(), &public_key(person).unwrap(), wish, at)?;
    it.signature = hex(&sign(person, &it.words_to_sign()).unwrap());
    Some(it)
}
fn proof(paper: &Paper, agent: &[u8], room: &str, id: &str, at: i64) -> Proof {
    Proof { paper: paper.clone(), over: Some(hex(&sign(agent, &paper.words_for(room, id, at)).unwrap())) }
}
const WISH: Wish = Wish { name: "Claude", kind: "claude", hue: "amber", person: "Marco", everywhere: true, circles: &[], spaces: &[], ends: None };

#[test]
fn a_paper_is_signed_as_ever() {
    for one in rows("handles") {
        let [seed, circle, space] = row(one) else { panic!() };
        assert_eq!((circle_handle(seed.str().unwrap()).into(), space_handle(seed.str().unwrap()).into()), (circle.clone(), space.clone()));
    }
    let mut cut = 0;
    for one in rows("issued") {
        let places = |key: &str| -> Vec<&str> { row(one.get(key).unwrap()).iter().map(|it| it.str().unwrap()).collect() };
        let (circles, spaces) = (places("circles"), places("spaces"));
        let name = one.get_text("name").unwrap();
        let person = one.get_text("person").unwrap();
        let wish = Wish {
            name: &name,
            kind: word(one, "kind"),
            hue: word(one, "hue"),
            person: &person,
            everywhere: one.get("all") == Some(&true.into()),
            circles: &circles,
            spaces: &spaces,
            ends: one.get("ends").unwrap().int(),
        };
        let paper = signed(&own("agent"), &own("person"), &wish, int(one.get("at").unwrap()));
        let issue = super::agent_issue(super::AgentGrant {
            agent_key: &public("agent"),
            person_key: &public("person"),
            name: wish.name,
            person: wish.person,
            kind: wish.kind,
            hue: wish.hue,
            everywhere: Some(wish.everywhere),
            circles: circles.clone(),
            spaces: spaces.clone(),
            at: int(one.get("at").unwrap()),
            ends: wish.ends,
        });
        assert_eq!(issue.is_some(), paper.is_some());
        if let (Some(issue), Some(signed)) = (issue, &paper) {
            assert_eq!(issue.words, signed.words_to_sign());
            let signature = sign(&own("person"), &issue.words).unwrap();
            assert_eq!(super::agent_signed(&issue.paper, &signature), Some(signed.to_json().to_string()));
            assert!(super::agent_signed(&issue.paper, &signature[..12]).is_none());
        }
        let was = one.get("paper").unwrap();
        // A name cut in the middle of a letter, or right after a gap, is the one thing that is done otherwise: the second
        // could never be read again.
        let is_half = |key| was.get(key).is_some_and(|it| it.str().is_none());
        if is_half("an") || is_half("pn") || one.get("reads") == Some(&false.into()) {
            cut += 1;
            let first = |it: &str| Json::from(it.chars().take(39).collect::<String>());
            let paper = paper.unwrap();
            assert_eq!((paper.agent_name, paper.person_name), (first(&name), first(&person)));
            continue;
        }
        assert_eq!(or_null(paper.as_ref().map(Paper::to_json)), *was, "{one}");
        assert!(paper.is_none_or(|it| it.holds() && Paper::read(&it.to_json()) == Some(it)));
    }
    assert_eq!(cut, 4);
}

#[test]
fn a_paper_is_read_as_ever() {
    for one in rows("read") {
        let [text, said, holds] = row(one) else { panic!() };
        let paper = Paper::read(text);
        assert_eq!(or_null(paper.as_ref().map(Paper::to_json)), *said, "{text}");
        assert_eq!(or_null(paper.map(|it| it.holds().into())), *holds, "{text}");
    }
    let papers: Vec<_> = rows("timed").iter().map(|it| Paper::read(it).unwrap()).collect();
    for one in rows("times") {
        let [which, at, on, over] = row(one) else { panic!() };
        let paper = &papers[usize::from(which.bool().unwrap())];
        assert_eq!((paper.is_on(int(at)).into(), paper.is_over(int(at)).into()), (on.clone(), over.clone()), "{one}");
    }
}

#[test]
fn a_message_is_an_agents_as_ever() {
    for one in rows("proofs") {
        let proof = Proof::read(one.get("proof").unwrap()).unwrap();
        assert_eq!(proof.to_json(), *one.get("proof").unwrap());
        let said = Said { by: word(one, "by"), room: word(one, "room"), id: word(one, "id"), at: int(one.get("at").unwrap()) };
        let holds = proof.is_of(&said, word(one, "circle"), word(one, "space"));
        assert_eq!(Json::from(holds), *one.get("any").unwrap(), "{one}");
        assert_eq!(Json::from(holds && proof.paper.is_on(said.at)), *one.get("then").unwrap(), "{one}");
    }
    for one in rows("names") {
        let (name, person) = (row(one)[0].str().unwrap(), row(one)[1].str().unwrap());
        let paper = signed(&own("agent"), &own("person"), &Wish { name, person, ..WISH }, NOW).unwrap();
        assert_eq!(Json::from(paper.shown_name()), row(one)[2]);
    }
    for one in rows("revocations") {
        let was = Revocation::check(&row(one)[0]);
        assert_eq!(or_null(was.as_ref().map(Revocation::to_json)), row(one)[1], "{one}");
        if let Some(was) = was {
            let mut again = Revocation::unsigned(&was.agent, &public("person"), was.at).unwrap();
            again.signature = hex(&sign(&own("person"), &again.words_to_sign()).unwrap());
            assert_eq!(again, was);
        }
    }
}

/// A device with its agents: what it keeps, and the secrets by the ids of the agents they are of.
#[derive(Default)]
struct Device {
    agents: Agents,
    kept: [String; 2],
    secrets: Vec<(String, String, String)>,
    told: Vec<Json>,
}

impl Device {
    fn start(&mut self) {
        self.agents = Agents::read(&self.kept[0], &self.kept[1]);
        let wanted: Vec<_> = self.agents.without_token().map(str::to_owned).collect();
        for agent in wanted {
            if let Some((.., token)) = self.secrets.iter().find(|it| it.0 == agent) {
                self.agents.token_is(&agent, &format!(" {token}\n"));
            }
        }
    }
    fn work(&mut self) {
        for one in self.agents.todo() {
            match one {
                Do::KeepAgents(text) => self.kept[0] = text,
                Do::KeepRevoked(text) => self.kept[1] = text,
                Do::KeepSecrets { agent, key, token } => self.secrets.push((agent, key.to_string(), token.to_string())),
                Do::Forget(agent) => self.secrets.retain(|it| it.0 != agent),
                Do::Tell(notice) => self.told.push(notice),
            }
        }
    }
}

#[test]
fn a_devices_agents_are_kept_as_ever() {
    let me = name_of(&public("person")).unwrap();
    for day in rows("days") {
        let mut it = Device::default();
        for step in row(day.get("steps").unwrap()) {
            let (op, now) = (row(step.get("op").unwrap()), int(step.get("now").unwrap()));
            let mut gave = Json::Null;
            match op[0].str().unwrap() {
                "add" => {
                    let token = op[3].str().unwrap();
                    fix(&crate::files::unhex(token.strip_prefix("agt_").unwrap()).unwrap());
                    assert!(it.agents.add(Paper::read(&op[1]).unwrap(), &bytes(&op[2]), now));
                    assert_eq!(it.agents.all()[0].token(), token);
                }
                "revoke" => {
                    let notice = it.agents.revoke(op[1].str().unwrap(), now);
                    gave = notice.is_some().into();
                    if let Some(mut notice) = notice {
                        notice.signature = hex(&sign(&own("person"), &notice.words_to_sign()).unwrap());
                        assert!(it.agents.notice(notice, &me, |_| true));
                    }
                }
                "remove" => gave = it.agents.remove(op[1].str().unwrap(), now).into(),
                "hear" => gave = Revocation::check(&op[1]).is_some_and(|notice| it.agents.hear(notice, &me, |_| true)).into(),
                "start" => it.start(),
                _ => gave = it.agents.by_token(op[1].str().unwrap(), now).map(|it| it.paper.agent.clone()).into(),
            }
            it.work();
            assert_eq!(gave, or_null(step.get("gave").cloned()), "{step}");
            // An empty list was kept as one, where nothing is kept now.
            for (text, was) in it.kept.iter().zip(row(step.get("kept").unwrap())) {
                assert!(*was == sha(text) || text.is_empty() && *was == sha("[]"), "{step}");
            }
            let of = |fits: &dyn Fn(&&Agent) -> bool| it.agents.all().iter().filter(fits).map(|it| it.paper.agent.clone()).collect::<Vec<_>>();
            assert_eq!(Json::from(of(&|one| one.is_active(now))), *step.get("active").unwrap(), "{step}");
            let secrets: Vec<_> = it.agents.all().iter().map(|one| it.secrets.iter().any(|had| had.0 == one.paper.agent)).collect();
            assert_eq!(Json::from(secrets), *step.get("secrets").unwrap(), "{step}");
            let [agent, at, person, other] = row(step.get("asks").unwrap()) else { panic!() };
            let is_revoked = |by: &str| Json::from(it.agents.is_revoked(agent.str().unwrap(), by, at.int()));
            assert_eq!((is_revoked(&name_of(&public("person")).unwrap()), is_revoked("someone else")), (person.clone(), false.into()));
            assert!(other.bool().is_some());
        }
        assert_eq!(it.kept, [word(day, "agents"), word(day, "revoked")]);
    }
}

#[test]
fn an_agent_writes_where_its_person_lets_it() {
    for one in rows("may") {
        let record = Record::read(one.get("record").unwrap()).unwrap();
        let space = record.spaces.iter().find(|it| it.seed == word(one, "space")).unwrap();
        let place = Place { circle: word(one, "circle"), record: &record, space };
        assert_eq!(Json::from(place.takes_agents()), *one.get("takes").unwrap(), "{one}");
        let proof = Proof::read(one.get("proof").unwrap()).unwrap();
        let said = Said { by: &proof.paper.agent, room: word(one, "room"), id: "m", at: int(one.get("at").unwrap()) };
        let agents = Agents::read("[]", word(one, "revoked"));
        let now = (one.get("history") == Some(&false.into())).then(|| int(one.get("now").unwrap()));
        let out = row(one.get("out").unwrap());
        let may = agents.lets(&proof, &said, &place, &proof.paper.person, |id| out.iter().any(|it| it.str() == Some(id)), now);
        assert_eq!(Json::from(may), *one.get("may").unwrap(), "{one}");
    }
}

#[test]
fn a_report_is_written_and_fitted_as_ever() {
    for one in rows("around") {
        let [count, at, said] = row(one) else { panic!() };
        let message = |at: i64| Message { at, text: "x".repeat(if at == 0 { 1005 } else { 1 }), ..Message::default() };
        let all: Vec<_> = (0..int(count)).map(message).collect();
        let some = around(&all, usize::try_from(int(at)).unwrap_or(usize::MAX));
        let some: Vec<_> = some.iter().map(|it| json!([it.at, it.text.len() as i64, it.is_reported])).collect();
        assert_eq!(Json::from(some), *said, "{one}");
    }
    for one in rows("reports") {
        let report = Report::read(&row(one)[0]);
        assert_eq!(report.map(|it| it.text()).as_deref(), Some(&*row(one)[1].to_string()).filter(|it| *it != "null"), "{one}");
    }
    for one in rows("fitted") {
        let report = Report::read(&row(one)[0]).unwrap().fitted().unwrap();
        assert_eq!(report.text(), row(one)[1].to_string());
        assert!(report.text().len() <= 34_000);
    }
}

#[test]
fn a_report_is_sealed_byte_for_byte() {
    for one in rows("sealed") {
        let [to, report, random, envelope] = row(one) else { panic!() };
        let to: Vec<_> = row(to).iter().map(|it| it.str().unwrap()).collect();
        let text = report.to_string();
        let signature = sign(&own("person"), &words_to_sign(text.as_bytes())).unwrap().try_into().unwrap();
        if random.str().is_some() {
            fix(&bytes(random));
        }
        let sealed = seal_report(&text, &public("person").try_into().unwrap(), &signature, &to);
        assert_eq!(sealed.as_deref(), envelope.str(), "{to:?}");
    }
    let reviewers: Vec<_> = rows("reviewers").iter().map(bytes).collect();
    for one in rows("opened") {
        let [sealed, who, report, signed, by] = row(one) else { panic!() };
        let opened = open_report(sealed.str().unwrap(), &reviewers[int(who) as usize]);
        let seen = opened.map(|it| (it.report.text(), it.is_signed.into(), name_of(&it.key).into()));
        assert_eq!(seen, (!report.is_null()).then(|| (report.to_string(), signed.clone(), by.clone())), "{one}");
    }
    for one in rows("made") {
        let [had, new, text, count] = row(one) else { panic!() };
        let had = had.str().unwrap();
        assert_eq!(made(had).len() as i64, int(count));
        if !new.is_null() {
            let new = made(&Json::from(vec![new.clone()]).to_string()).remove(0);
            assert_eq!(sha(&with_made(had, &new)), *text);
        }
    }
}

#[test]
fn feedback_is_sent_as_ever() {
    for one in rows("feedback") {
        let shots: Vec<_> = row(one.get("shots").unwrap()).iter().map(|it| vec![0; int(it) as usize]).collect();
        let shots: Vec<_> = shots.iter().map(|bytes| Shot { name: "a.png", mime: "image/png", bytes }).collect();
        let (kind, title, text, username) = (word(one, "kind"), word(one, "title"), word(one, "text"), one.get_str("username"));
        let said = Feedback { kind, title, text, username, platform: "mac", version: "0.16.6", shots: &shots }.body();
        let why = said.as_ref().err().map(|it| match it {
            Unfit::TooManyShots => "Up to 3 screenshots go with feedback.",
            Unfit::ShotTooLarge => "A screenshot is larger than 3 MB.",
            Unfit::Empty => "Say what happened first.",
            Unfit::TooLong => "That's more than 5000 characters.",
            Unfit::TooLarge => "The screenshots are too large together.",
        });
        assert_eq!((why, said.as_deref().ok()), (one.get_str("why"), one.get_str("body")), "{one}");
        let Ok(body) = said else { continue };
        // The request it goes in is signed as the relay asks for it.
        let base = Base::service("wss://relay.example/x/hub", "feedback").unwrap();
        assert_eq!(format!("POST {}{}", base.origin, base.path), word(one, "to"));
        let sent = Json::read(word(one, "signed")).unwrap();
        let time: i64 = word(&sent, "x-ghost-time").parse().unwrap();
        let words = request::words_to_sign("feedback", "POST", &base.path, time, &hex(&sha256(body.as_bytes())));
        for (name, value) in request::headers(&public("person"), time, &sign(&own("person"), &words).unwrap()) {
            assert_eq!(value, word(&sent, name), "{name}");
        }
    }
    for one in rows("answers") {
        let [status, body, id, why, none] = row(one) else { panic!() };
        let came = answer(int(status), body.str().unwrap().as_bytes());
        let words = came.as_ref().err().map(|words| words.clone().unwrap_or_else(|| format!("The server said {status}.")));
        assert_eq!((came.ok().as_deref(), words.as_deref()), (id.str(), why.str()), "{one}");
        assert!(none.bool().is_none_or(|none| none == takes_none(int(status))));
    }
    for one in rows("urls") {
        let base = Base::service(row(one)[0].str().unwrap(), "feedback").unwrap();
        assert_eq!(base.origin + &base.path, row(one)[1].str().unwrap());
    }
}

#[test]
fn a_paper_or_a_proof_is_for_nothing_else() {
    let (agent, person) = (new_key(), new_key());
    let paper = signed(&agent, &person, &WISH, NOW).unwrap();
    assert!(paper.holds());
    // Whatever is changed of it, it holds no more.
    for (key, one) in [("an", "Evil"), ("pn", "Admin"), ("k", "codex"), ("h", "blue"), ("aid", "00112233445566778899aabbccddeeff")] {
        let mut it = paper.to_json().into_map();
        it.set(key, one);
        assert!(!Paper::read(&it.into()).unwrap().holds(), "{key}");
    }
    // Its id is that of its own key, though the person signs otherwise.
    let mut other = Paper { agent: "ab".repeat(16), ..paper.clone() };
    other.signature = hex(&sign(&person, &other.words_to_sign()).unwrap());
    assert!(!other.holds());
    // Nobody is their own agent, and nobody but the person signs.
    assert!(signed(&person, &person, &WISH, NOW).is_none());
    let mut theirs = paper.clone();
    theirs.signature = hex(&sign(&agent, &paper.words_to_sign()).unwrap());
    assert!(!theirs.holds());

    let is_of = |proof: &Proof, by: &str, room: &str, id: &str, at: i64| proof.is_of(&Said { by, room, id, at }, "c", "s");
    let good = proof(&paper, &agent, "room", "m", NOW);
    assert!(is_of(&good, &paper.agent, "room", "m", NOW));
    assert!(!is_of(&good, &paper.person, "room", "m", NOW));
    assert!(
        !is_of(&good, &paper.agent, "else", "m", NOW)
            && !is_of(&good, &paper.agent, "room", "n", NOW)
            && !is_of(&good, &paper.agent, "room", "m", NOW + 1)
    );
    assert!(!is_of(&Proof { over: None, ..good.clone() }, &paper.agent, "room", "m", NOW));
    assert!(!is_of(&proof(&paper, &person, "room", "m", NOW), &paper.agent, "room", "m", NOW));
    // The seeds that let people in stand nowhere in it.
    let seed = "ab".repeat(32);
    let named = signed(&agent, &person, &Wish { everywhere: false, circles: &[&seed], spaces: &[&seed], ..WISH }, NOW).unwrap();
    assert!(!named.to_json().to_string().contains(&seed) && named.covers(&seed, &seed) && !named.covers(&seed, "s") && !named.covers("c", &seed));
}

#[test]
fn an_agent_is_stopped_at_once_and_for_what_it_says_from_then_on() {
    let (agent, person, stranger) = (new_key(), new_key(), new_key());
    let paper = signed(&agent, &person, &WISH, NOW).unwrap();
    let notice = |key: &[u8], at| {
        let mut it = Revocation::unsigned(&paper.agent, &public_key(key).unwrap(), at).unwrap();
        it.signature = hex(&sign(key, &it.words_to_sign()).unwrap());
        it
    };
    let mut it = Device::default();
    assert!(!it.agents.add(paper.clone(), &stranger, NOW), "a key of another");
    assert!(it.agents.add(paper.clone(), &agent, NOW));
    it.work();
    // A stranger's word on it says nothing of its person's.
    assert!(it.agents.hear(notice(&stranger, NOW + 5), &paper.person, |_| true));
    assert!(!it.agents.is_revoked(&paper.agent, &paper.person, None) && it.agents.all()[0].is_active(NOW));
    assert!(it.agents.hear(notice(&person, NOW + 5), &paper.person, |_| true));
    assert!(!it.agents.hear(notice(&person, NOW + 5), &paper.person, |_| true), "it is no news");
    it.work();
    let is_revoked = |at| it.agents.is_revoked(&paper.agent, &paper.person, at);
    assert!(is_revoked(None) && is_revoked(Some(NOW + 5)) && !is_revoked(Some(NOW + 4)));
    assert!(it.secrets.is_empty() && it.agents.all()[0].token().is_empty());
    assert!(
        !Revocation { at: NOW + 9, ..notice(&person, NOW) }.holds()
            && !it.agents.notice(Revocation { at: NOW + 9, ..notice(&person, NOW) }, &paper.person, |_| true)
    );

    // One revoked here is told of in every space, once its person has signed that.
    let mut it = Device::default();
    assert!(it.agents.add(paper.clone(), &agent, NOW));
    assert!(!it.agents.remove(&paper.agent, NOW), "it still writes");
    let unsigned = it.agents.revoke(&paper.agent, NOW + 1).unwrap();
    assert!(it.agents.is_revoked(&paper.agent, &paper.person, None), "at once, signed or not");
    assert_eq!((unsigned.at, &unsigned.person), (NOW + 1, &paper.person));
    assert!(it.agents.notice(notice(&person, NOW + 1), &paper.person, |_| true));
    it.work();
    assert_eq!(it.told, [notice(&person, NOW + 1).to_json()]);
    it.start();
    assert!(it.agents.is_revoked(&paper.agent, &paper.person, None) && it.agents.remove(&paper.agent, NOW));
    assert!(it.agents.is_revoked(&paper.agent, &paper.person, None), "the word stays when the agent is gone");
}

#[test]
fn what_is_heard_of_strangers_makes_way() {
    let mut agents = Agents::default();
    assert!(agents.hear(record_for(0, "ann"), "ann", |_| true));
    for i in 1..4500 {
        assert!(agents.hear(record_for(i, &format!("stranger {i}")), "ann", |it| it == "ann"));
    }
    assert_eq!(agents.todo().len(), 1, "it is kept once for all that came together");
    assert!(agents.is_revoked(&format!("{:032x}", 0), "ann", None));
    assert!(agents.is_revoked(&format!("{:032x}", 4499), "stranger 4499", None));
    assert!(!agents.is_revoked(&format!("{:032x}", 1), "stranger 1", None));
    assert_eq!(agents.told(|it| it == "ann").len(), 1);
    let told = agents.told(|_| true);
    assert_eq!((told.len(), told[0].get_str("p")), (100, Some("ann")));
    assert_eq!(told[1].get_str("p"), Some("stranger 405"));
}

#[test]
fn an_agent_of_ones_own_reaches_the_spaces_it_may_write_in() {
    let (agent, person) = (new_key(), new_key());
    let paper = signed(&agent, &person, &Wish { ends: Some(NOW + 100), ..WISH }, NOW).unwrap();
    let mut agents = Agents::default();
    assert!(agents.add(paper.clone(), &agent, NOW));
    let mut record = Record::blank(&hex(&public_key(&new_key()).unwrap()), "Book club", "blue");
    let space = |more: &str| {
        let text = format!(r#"{{"b":"{{\"o\":\"\",\"v\":1,\"n\":\"x\",\"sp\":[{{\"s\":\"{}\",\"n\":\"Chat\"{more}}}]}}"}}"#, "ab".repeat(32));
        Record::read(&Json::read(&text).unwrap()).unwrap().spaces.remove(0)
    };
    for (more, reaches) in [
        ("", true),
        (r#",\"k\":\"text\""#, true),
        (r#",\"k\":\"files\""#, false),
        (r#",\"agm\":\"h\""#, false),
        (r#",\"agm\":\"a\""#, true),
        (r#",\"rdo\":true"#, false),
    ] {
        record.spaces = vec![space(more)];
        let place = Place { circle: "c", record: &record, space: &record.spaces[0] };
        let it = &agents.all()[0];
        let at = |now, out: &str| agents.reaches(it, &place, &paper.person, |id| id == out, now);
        assert_eq!(at(NOW, ""), reaches, "{more}");
        assert!(!at(NOW + 100, "") && !at(NOW, &paper.person) && !at(NOW, &paper.agent), "{more}");
    }
    record.spaces = vec![space("")];
    // Who may write but not let others, and a circle that is paid for.
    for (key, one) in [("re", json!(["w"])), ("re", json!(["d"])), ("pay", json!({"x": 1}))] {
        let mut other = record.clone();
        other.rest.set(key, one);
        let place = Place { circle: "c", record: &other, space: &other.spaces[0] };
        assert!(!agents.reaches(&agents.all()[0], &place, &paper.person, |_| false, NOW), "{key}");
    }
    agents.revoke(&paper.agent, NOW);
    let place = Place { circle: "c", record: &record, space: &record.spaces[0] };
    assert!(!agents.reaches(&agents.all()[0], &place, &paper.person, |_| false, NOW));
}

#[test]
fn an_agent_sends_thirty_messages_a_minute() {
    let mut agents = Agents::default();
    assert_eq!((0..40).filter(|_| agents.may_send("a", NOW)).count(), 30);
    assert!(agents.may_send("b", NOW) && !agents.may_send("a", NOW + 60_000) && agents.may_send("a", NOW + 60_001));
    assert!(agents.may_send("a", 5), "a clock that was set back holds nobody up");
}

#[test]
fn an_agent_misses_no_message_as_it_reads_on() {
    let all = [("a", "ann", 1, None), ("b", "me", 2, None), ("c", "ann", 3, Some("a")), ("d", "ann", 3, None), ("e", "bob", 5, Some("a"))];
    let read = |ask: Reading| ask.of(all.iter().map(|&(id, by, at, thread)| Line { id, by, at, thread })).concat();
    assert_eq!(read(Reading { most: 2, ..Reading::default() }), "de");
    assert_eq!(read(Reading::default()), "e", "one at the least");
    assert_eq!(read(Reading { most: 2, after: Some((1, "")), ..Reading::default() }), "bc");
    assert_eq!(read(Reading { most: 2, after: Some((1, "")), ahead: true, ..Reading::default() }), "bcd");
    assert_eq!(read(Reading { most: 9, after: Some((3, "c")), ..Reading::default() }), "de");
    assert_eq!(read(Reading { most: 9, after: Some((3, "")), ..Reading::default() }), "e");
    assert_eq!(read(Reading { most: 9, thread: Some("a"), ..Reading::default() }), "ace");
    assert_eq!(read(Reading { most: 1, after: Some((1, "")), but: Some("me"), ..Reading::default() }), "c");
    let many: Vec<_> = (0..500).map(|i| format!("{i:03}")).collect();
    let lines = || many.iter().zip(0..).map(|(id, at)| Line { id, by: "x", at, thread: None });
    assert_eq!(Reading { most: 900, ..Reading::default() }.of(lines()).len(), 200);
    assert_eq!(Reading { most: 900, after: Some((-1, "")), ahead: true, ..Reading::default() }.of(lines()).len(), 201);
}

#[test]
fn a_report_holds_no_more_than_its_reader_takes() {
    let long = |n| "🚀".repeat(n);
    let message = Message { from: long(99), name: long(20_000), text: long(700), ..Message::default() };
    let report = Report {
        reason: "spam".into(),
        name: long(9000),
        note: long(900),
        place: "chat".into(),
        messages: vec![message; 30],
        at: NOW,
        ..Report::default()
    };
    let fitted = report.fitted().unwrap();
    assert_eq!((fitted.name, fitted.note, fitted.messages.len()), (long(40), long(500), 11));
    assert_eq!((&fitted.messages[0].name, &fitted.messages[0].text), (&long(40), &long(500)));
    // One byte over, a message goes: the first, where the one that is reported is as far from both ends.
    let said = |at| Message { at, text: "\u{1}".repeat(500), is_reported: at == 5, ..Message::default() };
    let mut near = Report { name: "x".into(), note: String::new(), messages: (0..11).map(said).collect(), ..report.clone() };
    near.note = "x".repeat(34_000 - near.text().len() - r#""note":"","#.len());
    assert_eq!((near.text().len(), near.fitted().unwrap().messages.len()), (34_000, 11));
    near.note.push('x');
    assert_eq!(near.fitted().unwrap().messages.iter().map(|it| it.at).collect::<Vec<_>>(), (1..11).collect::<Vec<_>>());
    // For no reason, or one that is none, there is no report.
    assert!(Report { reason: "boring".into(), ..report }.fitted().is_none());
}

#[test]
fn what_a_later_version_keeps_of_them_stays() {
    let (agent, person) = (new_key(), new_key());
    let paper = signed(&agent, &person, &WISH, NOW).unwrap();
    let kept = Json::from(vec![json!({"later": json!([1]), "del": paper.to_json(), "at": 5})]).to_string();
    let mut it = Agents::read(&kept, "");
    it.token_is(&paper.agent, "t");
    it.has_sent(&paper.agent, 9);
    let [Do::KeepAgents(text)] = &it.todo()[..] else { panic!() };
    assert!(text.ends_with(r#""at":5,"lu":9,"later":[1]}]"#));
    let new = Made { id: "r".into(), kind: "person".into(), reason: "spam".into(), who: "x".into(), place: "y".into(), at: 1, blocked: false };
    assert!(with_made(r#"[{"id":"q","why":"a later reason"}]"#, &new).ends_with(r#",{"id":"q","why":"a later reason"}]"#));
}

/// Whatever comes from others, nothing falls over, and nothing is believed that wasn't signed.
#[test]
fn nothing_that_comes_breaks_it() {
    let mut dice = Dice(11);
    let good = Proof::read(rows("proofs")[0].get("proof").unwrap()).unwrap();
    let sealed = base64::decode(row(&rows("sealed")[1])[3].str().unwrap()).unwrap();
    let reviewer = bytes(&rows("reviewers")[0]);
    let keys = [
        "aid", "ak", "an", "k", "h", "pid", "pk", "pn", "all", "c", "sp", "at", "ex", "s", "d", "ms", "a", "p", "v", "why", "who", "where", "msgs",
        "note", "f", "n", "t", "i", "u", "error", "id", "ok",
    ];
    for _ in 0..800 {
        let odd = dice.json(&keys, 2);
        _ = (Proof::read(&odd), Revocation::check(&odd), Report::read(&odd).and_then(|it| it.fitted()), made(&odd.to_string()));
        _ = (answer(200, &dice.bytes(60)), answer(200, odd.to_string().as_bytes()), Agents::read(&odd.to_string(), &odd.to_string()).todo());
        let mut paper = good.paper.to_json().into_map();
        let was = Json::from(paper.clone());
        for (key, one) in odd.into_map().0 {
            paper.set(&key, one);
        }
        let paper = Map(paper.0.into_iter().filter(|(key, _)| was.get(key).is_some() || key == "ex").collect());
        if let Some(it) = Paper::read(&paper.into()) {
            assert!(!it.holds() || it.to_json() == was);
        }
        let mut envelope = sealed.clone();
        let (at, long) = (dice.below(envelope.len()), dice.below(envelope.len() + 1));
        envelope[at] = envelope[at].wrapping_add(1);
        // What was sealed to the other reviewer is nothing to this one.
        assert!((128..221).contains(&at) || open_report(&base64::encode(&envelope), &reviewer).is_none());
        _ = open_report(&base64::encode(&envelope[..long]), &reviewer);
        _ = open_report(&base64::encode(&dice.bytes(300)), &reviewer);
    }
}

#[test]
fn the_book_reopens_without_tokens_and_a_revoked_agent_stays_out() {
    use super::{RECORDS, agent_add, agent_by_token, agent_revoke, agent_token, agents_begin};
    use crate::running::tests::Device;
    let mut device = Device::new([]);
    device.now = NOW;
    let paper = signed(&own("agent"), &own("person"), &WISH, NOW).unwrap();
    let token = super::agent_new_token();
    assert!(device.turn(|core| agent_add(core, &paper.to_json().to_string(), &token)));
    assert!(!device.kept(RECORDS).contains(&token));
    device.open_again();
    assert_eq!(device.turn(agents_begin), vec![paper.agent.clone()]);
    assert!(device.turn(|core| agent_by_token(core, &token)).is_none());
    device.turn(|core| agent_token(core, &paper.agent, &token));
    assert_eq!(device.turn(|core| agent_by_token(core, &token)), Some(paper.agent.clone()));
    assert_eq!(device.turn(|core| agent_revoke(core, &paper.agent)), Some(NOW));
    assert!(device.turn(|core| agent_by_token(core, &token)).is_none());
    device.open_again();
    assert!(device.turn(agents_begin).is_empty());
}

#[test]
fn an_open_space_needs_the_original_and_the_thread_in_the_local_view() {
    let msg = || Some(super::AgentOriginal { id: "reply".into(), text: "a".repeat(200), inside: true });
    let post = |local, thread| super::agent_post(true, local, Some("reply"), thread, msg(), None);
    assert_eq!(post(false, None).fault, Some(super::AgentPostFault::ReplyUnknown));
    assert_eq!(post(true, Some("root")).fault, Some(super::AgentPostFault::ThreadUnknown));
    let got = post(true, None);
    assert_eq!(got.keep, ["reply"]);
    assert_eq!(got.quote, Some("a".repeat(140)));
    assert!(super::agent_message("  ", false).is_none());
    assert_eq!(super::agent_message("  ", true).as_deref(), Some(""));
}

#[test]
fn historical_revocations_use_the_first_available_notice() {
    assert!(!super::agent_revoked(true, Some(8), Some(5), Some(4)));
    assert!(super::agent_revoked(true, Some(8), Some(5), Some(5)));
    assert!(super::agent_revoked(true, None, None, Some(4)));
    assert!(!super::agent_active(false, true, Some(10), 10));
    assert_eq!(super::agent_display(" agent ", " Pat "), "agent (via Pat)");
}

#[test]
fn a_delegation_expires_at_its_deadline() {
    assert_eq!([None, Some(1), Some(2), Some(3)].map(|end| super::agent_expired(end, 2)), [false, true, true, false]);
}

#[test]
fn mode_and_notice_views_keep_old_wire_readers() {
    use super::{agent_notice, agent_notice_text, agent_pair, agent_writers};
    let trace = Json::read(include_str!("../../vectors/agent_views_v1.json")).unwrap();
    for case in row(&trace) {
        match row(case) {
            [wire, mode, humans, agents] => {
                let view = agent_writers(wire.str());
                assert_eq!(view.writers, agent_writers(mode.str()).writers);
                assert_eq!(Some(view.humans), humans.bool());
                assert_eq!(Some(view.agents), agents.bool());
            }
            [notice, pair] => {
                let got = agent_notice(&notice.to_string());
                assert_eq!(got.as_ref().map(|it| agent_pair(&it.person, &it.agent)).as_deref(), pair.str());
                if let Some(got) = got {
                    // The reader accepts any key order. The original Dart writer always
                    // emitted the timestamp before the signature, even for reordered input.
                    let encoded = agent_notice_text(got);
                    assert_eq!(encoded, r#"{"a":"first","p":"last","k":"key","at":3,"s":"sig"}"#);
                    assert_eq!(agent_notice(&encoded), agent_notice(&notice.to_string()));
                }
            }
            _ => panic!(),
        }
    }
}

#[test]
fn posting_rechecks_access_before_and_after_signing() {
    use super::AgentSend::*;
    use super::{AgentPostFault, agent_options, agent_private_key, agent_send_step};
    let mut next = agent_send_step(None, true, None);
    for expected in [Prepare, Resolve, CheckRate, ReadKey, Connect, Recheck, Visibility, Bind, CheckAgain, Deliver, Record] {
        assert_eq!(next, expected);
        next = agent_send_step(Some(next), true, None);
    }
    for check in [Recheck, CheckAgain] {
        assert_eq!(agent_send_step(Some(check), false, None), LostAccess);
    }
    assert_eq!(agent_send_step(Some(Visibility), true, Some(AgentPostFault::ReplyUnknown)), NoReply);
    assert_eq!(agent_send_step(Some(Visibility), true, Some(AgentPostFault::ThreadUnknown)), NoThread);
    assert_eq!(agent_send_step(Some(Deliver), false, None), Refused);
    assert_eq!(agent_private_key(Some(&"A".repeat(64))), None);
    assert_eq!(agent_private_key(Some(&format!(" {} ", "a".repeat(64)))), Some(vec![0xaa; 32]));
    assert!(agent_options(None, "name", None, 1, Some(0)).is_none());
    let options = agent_options(Some(" "), "shown", Some("member"), 1, Some(3900)).unwrap();
    assert_eq!((options.person.as_str(), options.ends), ("member", Some(4)));
}

#[test]
fn room_handles_follow_the_filtered_order_and_prefer_local_quotes() {
    use super::{AgentAvailability, AgentCursor, AgentLine, AgentQuote, agent_available, agent_draft, agent_read};
    let all = ["me", "ann", "ben"]
        .into_iter()
        .enumerate()
        .map(|(i, by)| AgentLine { id: i.to_string(), by: by.to_string(), at: i as i64, thread: None })
        .collect();
    let cursor = AgentCursor { most: 1, after: Some(-1), after_id: None, ahead: true, thread: None, exclude_self: true, agent: "me" };
    assert_eq!(agent_read(all, cursor), [1, 2]);
    let one = |revoked, ends| AgentAvailability { revoked, token: true, ends };
    assert_eq!(agent_available(vec![one(true, None), one(false, Some(2)), one(false, None)], 2), [2]);
    let quote = |text: &str| Some(AgentQuote { id: "id".into(), by: "ann".into(), name: "Ann".into(), text: text.into(), inside: true });
    let draft = agent_draft(true, true, Some("id"), None, quote("local"), quote("remote"), None);
    assert_eq!(draft.keep, ["id"]);
    assert_eq!(draft.reply.unwrap().text, "local");
}

#[test]
fn keychain_write_order_is_stable() {
    let slots = super::agent_storage("one");
    assert_eq!(slots.len(), 2);
    assert_eq!((slots[0].name.as_str(), slots[0].token), ("agent_key_one", false));
    assert_eq!((slots[1].name.as_str(), slots[1].token), ("agent_tok_one", true));
}

#[test]
fn room_waits_match_the_host_clock() {
    let trace = Json::read(include_str!("../../vectors/host_gates_v1.json")).unwrap();
    assert_eq!(trace.get("joinMs").unwrap().int(), Some(super::agent_join_within()));
    for case in row(trace.get("waits").unwrap()) {
        let [reached, now, answer] = row(case) else { panic!() };
        let remaining = 123 - now.int().unwrap();
        assert_eq!(super::agent_join_delay(reached.bool().unwrap(), remaining), answer.int(), "{case}");
    }
}

#[test]
fn released_room_choices_and_cursor_positions() {
    use super::{AgentCursor, AgentLine, agent_mode_wire, agent_read, agent_room_refresh, agent_stop_order, agent_styles, agent_writers};
    use crate::circles::SpaceWriters;
    use crate::{json, json::Json};

    // Dart v0.16.6 readSpace with repeated identifiers, an excluded author and two threads.
    let page = |most, after, exclude_self, ahead, thread| {
        let all = [("a", "me", 1, None), ("a", "other", 2, Some("t")), ("b", "other", 3, Some("t")), ("b", "other", 4, None)];
        let messages = all
            .into_iter()
            .map(|(id, by, at, root)| AgentLine { id: id.to_owned(), by: by.to_owned(), at, thread: root.map(String::from) })
            .collect();
        let cursor = AgentCursor { most, after, after_id: None, ahead, thread, exclude_self, agent: "me" };
        agent_read(messages, cursor).into_iter().map(i64::from).collect::<Vec<_>>()
    };
    let pages = vec![
        page(1, None, false, false, None),
        page(1, Some(0), true, false, None),
        page(1, Some(0), true, true, None),
        page(2, None, false, false, Some("t")),
    ];
    let modes = SpaceWriters::ALL
        .iter()
        .map(|mode| {
            let wire = agent_mode_wire(*mode);
            let writers = agent_writers(Some(&wire));
            assert_eq!(writers.writers, *mode);
            json!([wire, writers.agents, writers.humans])
        })
        .collect::<Vec<_>>();
    let styles = agent_styles();
    assert!(styles.hues.iter().all(|hue| crate::circles::HUES.contains(&hue.as_str())));
    let order = agent_stop_order(vec!["a".into(), "b".into()], vec!["b".into(), "c".into()]);
    let refresh = [(false, false), (false, true), (true, false), (true, true)].map(|(a, b)| agent_room_refresh(a, b)).to_vec();
    let actual = json!({"modes": modes, "hues": styles.hues, "kinds": styles.kinds, "order": order, "refresh": refresh, "pages": pages});
    assert_eq!(actual, Json::read(include_str!("../../vectors/agents_adapter_v1.json")).unwrap());
}

fn record_for(i: usize, person: &str) -> Revocation {
    Revocation { agent: format!("{i:032x}"), person: person.into(), key: String::new(), at: NOW, signature: String::new() }
}

#[test]
fn records_keep_circle_members() {
    let mut book = Agents::default();
    let known = |who: &str| who == "ann";
    for i in 0..4096 {
        assert!(book.hear(record_for(i, "ann"), "ann", known));
    }
    assert!(!book.hear(record_for(4096, "sam"), "ann", known));
    assert_eq!(book.revoked().count(), 4096);
    assert!(book.is_revoked(&record_for(0, "ann").agent, "ann", None));
    assert!(!book.is_revoked(&record_for(4096, "sam").agent, "sam", None));
}

#[test]
fn records_follow_book_order() {
    let mut book = Agents::default();
    let known = |who: &str| who == "ann";
    for i in 0..101 {
        assert!(book.hear(record_for(i, "ann"), "ann", known));
    }
    let sent = book.told(known);
    assert_eq!(sent.len(), 100);
    for (i, record) in sent.iter().enumerate() {
        assert_eq!(*record, record_for(i, "ann").to_json());
    }
}

#[test]
fn records_follow_the_circles_on_this_device() {
    use super::{agent_hear, agent_told, agents_begin};
    use crate::circles::circles_begin;
    use crate::running::tests::Device;

    let owner = hex(&public("person"));
    let record = Record::blank(&owner, "Book club", "blue");
    let circles = json!([json!({"s": "ab".repeat(32), "o": owner, "m": record.write()})]).to_string();
    let mut device = Device::new([("circles", circles.as_str())]);
    device.now = NOW;
    let notice = |who: &str| {
        let mut one = Revocation::unsigned(&"cd".repeat(16), &public(who), NOW).unwrap();
        one.signature = hex(&sign(&own(who), &one.words_to_sign()).unwrap());
        one.to_json().to_string()
    };
    let member = notice("person");
    let other = notice("agent");
    device.turn(agents_begin);
    device.turn(|core| circles_begin(core, None, "test", false));
    assert!(device.turn(|core| agent_hear(core, &other, false)));
    assert!(device.turn(|core| agent_hear(core, &member, false)));
    assert_eq!(device.turn(agent_told), std::slice::from_ref(&member));
    device.open_again();
    device.turn(|core| circles_begin(core, None, "test", false));
    device.turn(agents_begin);
    assert_eq!(device.core.agents.revoked().count(), 2);
    assert_eq!(device.turn(agent_told), [member]);
}

#[test]
fn records_from_an_earlier_book_keep_their_places() {
    let records = (0..4100).map(|i| record_for(i, if i % 2 == 0 { "ann" } else { "sam" }));
    let mut book = Agents::from_records(vec![], records);
    assert!(book.needs_room());
    book.make_room("ann", |who| who == "ann");
    assert_eq!(book.revoked().count(), 4096);
    assert_eq!(book.revoked().next(), Some(&record_for(0, "ann")));
    assert_eq!(book.revoked().nth(5), Some(&record_for(9, "sam")));
}

#[test]
fn record_limits_apply_to_new_entries() {
    use super::agent_hear;
    use crate::circles::circles_begin;
    use crate::running::tests::Device;

    let owner = hex(&public("person"));
    let record = Record::blank(&owner, "Book club", "blue");
    let circles = json!([json!({"s": "ab".repeat(32), "o": owner, "m": record.write()})]).to_string();
    let mut device = Device::new([("circles", circles.as_str())]);
    device.turn(|core| circles_begin(core, None, "test", false));
    device.core.me = "ann".into();
    let member = name_of(&public("person")).unwrap();
    *device.core.agents = Agents::from_records(vec![], (0..100).map(|i| record_for(i, &member)));
    let signed = |i| {
        let mut one = Revocation::unsigned(&record_for(i, &member).agent, &public("person"), NOW + 1).unwrap();
        one.signature = hex(&sign(&own("person"), &one.words_to_sign()).unwrap());
        one.to_json().to_string()
    };
    assert!(device.turn(|core| agent_hear(core, &signed(0), false)));
    assert!(!device.turn(|core| agent_hear(core, &signed(100), false)));
    assert_eq!(device.core.agents.revoked().count(), 100);
    assert_eq!(device.core.agents.revoked().next().unwrap().at, NOW + 1);
}

#[test]
fn record_limits_apply_when_opening_an_earlier_book() {
    use crate::circles::circles_begin;
    use crate::running::tests::Device;

    let mut device = Device::new([]);
    device.core.me = "ann".into();
    let entries = (0..202).map(|i| record_for(i, if i % 2 == 0 { "ann" } else { "sam" }));
    *device.core.agents = Agents::from_records(vec![], entries);
    device.turn(|core| circles_begin(core, None, "test", false));
    assert_eq!(device.core.agents.revoked().filter(|one| one.person == "ann").count(), 101);
    assert_eq!(device.core.agents.revoked().filter(|one| one.person == "sam").count(), 100);
    assert_eq!(device.core.agents.revoked().last(), Some(&record_for(200, "ann")));
}

#[test]
fn record_limits_keep_this_accounts_whole_book() {
    use crate::circles::circles_begin;
    use crate::running::tests::Device;

    let mut device = Device::new([]);
    device.core.me = "ann".into();
    *device.core.agents = Agents::from_records(vec![], (0..4097).map(|i| record_for(i, "ann")));
    device.turn(|core| circles_begin(core, None, "test", false));
    assert_eq!(device.core.agents.revoked().count(), 4097);
    assert!(device.core.agents.hear(record_for(4097, "ann"), "ann", |_| true));
    assert!(!device.core.agents.hear(record_for(4098, "sam"), "ann", |_| true));
    assert_eq!(device.core.agents.revoked().count(), 4098);
    assert_eq!(device.core.agents.revoked().next(), Some(&record_for(0, "ann")));
}

#[test]
fn record_limits_share_room_among_people() {
    let records = (0..4096).map(|i| match i {
        0 => record_for(i, "ann"),
        2..=4 => record_for(i, "sue"),
        _ => record_for(i, &format!("member {i}")),
    });
    let mut book = Agents::from_records(vec![], records);
    let known = |id: &str| id != "outsider";
    assert!(!book.hear(record_for(4096, "outsider"), "ann", known));
    assert!(book.hear(record_for(4096, "pat"), "ann", known));
    assert_eq!(book.revoked().count(), 4096);
    assert_eq!(book.revoked().next(), Some(&record_for(0, "ann")));
    assert_eq!(book.revoked().nth(1), Some(&record_for(1, "member 1")));
    assert_eq!(book.revoked().nth(2), Some(&record_for(3, "sue")));
    assert!(book.hear(record_for(4097, "ann"), "ann", known));
    assert_eq!(book.revoked().nth(2), Some(&record_for(4, "sue")));
    assert_eq!(book.revoked().last(), Some(&record_for(4097, "ann")));
}

#[test]
fn record_limits_wait_for_the_account_and_circles() {
    use super::{REVOKED, agents_begin};
    use crate::circles::circles_begin;
    use crate::running::{signed_in, tests::Device};

    let private = own("person");
    let key = public("person");
    let records = (0..101).map(|i| {
        let mut one = Revocation::unsigned(&format!("{i:032x}"), &key, NOW).unwrap();
        one.signature = hex(&sign(&private, &one.words_to_sign()).unwrap());
        one.to_json()
    });
    let saved = Json::List(records.collect()).to_string();
    let mut device = Device::new([(REVOKED, saved.as_str())]);
    device.turn(|core| circles_begin(core, None, "test", false));
    device.turn(agents_begin);
    assert_eq!(device.core.agents.revoked().count(), 101);
    device.turn(|core| signed_in(core, &name_of(&key).unwrap()));
    assert_eq!(device.core.agents.revoked().count(), 101);

    let mut device = Device::new([(REVOKED, saved.as_str())]);
    device.turn(|core| signed_in(core, "ann"));
    device.turn(|core| circles_begin(core, None, "test", false));
    device.turn(agents_begin);
    assert_eq!(device.core.agents.revoked().count(), 100);
    assert_eq!(Json::read(device.kept(REVOKED)).unwrap().list().unwrap().len(), 100);
    device.open_again();
    device.turn(agents_begin);
    device.turn(|core| signed_in(core, "ann"));
    device.turn(|core| circles_begin(core, None, "test", false));
    assert_eq!(device.core.agents.revoked().count(), 100);
}
