//! What the app's own packs did with texts, tools, forms and signatures, and each rule in words.
use super::format::{Asked, Does, Pack, read};
use super::parts::Unwritten;
use super::review::{Approval, Retirement, Revocation, Trusted};
use super::rules::Verb;
use super::run::*;
use super::tool::{Open, Playing, Pressed};
use super::{names, reach};
use crate::json::{Json, Map};
use std::sync::LazyLock;

/// The recording, or a larger one that is not in the repository.
static RECORDED: LazyLock<Json> = LazyLock::new(|| {
    let more = std::env::var("PACKS_RUN").map(|path| std::fs::read_to_string(path).unwrap());
    Json::read(more.as_deref().unwrap_or(include_str!("../../vectors/packs_run_v1.json")).trim()).unwrap()
});

fn part(name: &str) -> &'static [Json] {
    RECORDED.get(name).and_then(Json::list).unwrap()
}
fn list(it: &Json) -> &[Json] {
    it.list().unwrap()
}
fn text(it: &Json) -> &str {
    it.str().unwrap()
}
fn is_so(it: &Json) -> bool {
    *it == Json::Bool(true)
}
fn all_same(wrong: Vec<String>) {
    assert!(wrong.is_empty(), "{} are not as recorded:\n{}", wrong.len(), wrong[..wrong.len().min(8)].join("\n"));
}
/// Long texts are recorded by their hashes.
fn short(text: &str) -> Json {
    if crate::text::units::length(text) > 220 { super::installed::hash(text.as_bytes()).into() } else { text.into() }
}
fn pack(json: &Json) -> Pack {
    read(json.to_string().as_bytes(), Asked { app: "0.16.6", to_send: false }).pack.expect("a pack")
}

fn facts(it: &Json) -> Facts {
    let [thread, senders, body, contact, by_name, readable, own, group, encrypted, network, code] = list(it) else { panic!() };
    Facts {
        thread: thread.int().unwrap(),
        senders: list(senders).iter().map(|one| text(one).into()).collect(),
        text: body.text().unwrap().into(),
        is_contact: is_so(contact),
        knows_contacts: !is_so(by_name) || is_so(readable),
        is_own: (!own.is_null()).then(|| is_so(own)),
        is_group: is_so(group),
        is_encrypted: is_so(encrypted),
        network: network.str().map(Into::into),
        has_code_waiting: is_so(code),
    }
}

#[test]
fn texts_are_tagged_sorted_drawn_and_acted_on_as_in_the_app() {
    let packs: Vec<_> = part("packs").iter().map(pack).collect();
    let mut wrong = Vec::new();
    for case in part("runs") {
        let [which, given, own, was @ ..] = list(case) else { panic!() };
        let (pack, facts) = (&packs[which.int().unwrap() as usize], facts(given));
        let chosen = Chosen::of(pack, |key| own.get_text(key));
        let tags = tags(pack, &facts, &chosen);
        let label = |id: &str| rules(pack).actions.iter().find(|action| action.id == id).unwrap().label.clone();
        let section = section(pack, &facts, &tags, &chosen);
        let id = section.map(|section| names::section_of(&pack.id, &section.key));
        let look = section.and_then(|section| look(pack, &section.key, &facts, &tags, &chosen));
        let place = Some(id.as_deref().unwrap_or_default());
        let menus = [("list.conversation.menu", place), ("conversation.header", place), ("conversation.message.menu", None)];
        let menus = menus.map(|(slot, place)| buttons(pack, slot, &facts, &tags, &chosen, place));
        let offers: Vec<_> = look.iter().flat_map(|look| [&look.end, &look.word, &look.tap]).flatten().chain(menus.iter().flatten()).collect();
        let (mut lately, mut now) = (Lately::default(), 0);
        let presses = list(was.last().unwrap()).iter().map(|one| {
            let [after, which, _] = list(one) else { panic!() };
            now += after.int().unwrap();
            let press = press(pack, offers[which.int().unwrap() as usize], &facts, &mut lately, now).map(|press| match press {
                Press::Say(words) => format!("say {words}"),
                Press::Copy(words, say) => format!("copy {words}|{}", say.as_deref().unwrap_or("Copied")),
                Press::Write(words) => format!("write {words}"),
                Press::MarkRead => "markread".into(),
                Press::Move(to) => format!("move {to}"),
                Press::Open(url) => format!("link {url}"),
            });
            Json::List(vec![after.clone(), which.clone(), press.into()])
        });
        let presses = Json::List(presses.collect());
        let button = |offer: &Option<Offer>| Json::from(offer.as_ref().map(|offer| label(&offer.action)));
        let row = look.as_ref().map(|it| {
            let face = it.face.as_ref().map(|(name, colour)| format!("{name} {colour:x}"));
            Json::List(vec![it.value.clone().into(), it.caption.clone().into(), face.into(), button(&it.end), button(&it.word), button(&it.tap)])
        });
        let tagged = tags
            .listed(pack)
            .into_iter()
            .map(|(tag, detail)| Json::List([Some(Json::from(tag)), detail.map(|detail| short(&detail))].into_iter().flatten().collect()));
        let coming = id.as_ref().map(|id| coming(pack, &facts, &tags, id, &chosen)).unwrap_or_default();
        let coming = [(coming.marks_read, "markread"), (coming.mutes, "mute")].into_iter().filter(|(is_so, _)| *is_so);
        let labels = menus.iter().map(|menu| Json::List(menu.iter().map(|offer| label(&offer.action).into()).collect()));
        let now = [
            Json::List(tagged.collect()),
            id.clone().into(),
            row.into(),
            card(pack, &facts, &tags).map(str::to_owned).into(),
            Json::List(labels.collect()),
            Json::List(coming.map(|(_, name)| name.into()).collect()),
            presses,
        ];
        for (at, (now, was)) in now.iter().zip(was).enumerate() {
            if now != was {
                wrong.push(format!("part {at} of pack {which}, {given}, {own}\n  was {was}\n  now {now}"));
            }
        }
    }
    all_same(wrong);
}

fn rules(pack: &Pack) -> &super::rules::Rules {
    pack.rules().unwrap()
}

#[test]
fn a_pack_that_slows_the_app_down_is_paused_when_it_was() {
    for (at, case) in part("strain").iter().enumerate() {
        let [steps, was] = list(case) else { panic!() };
        let (mut strain, mut now, mut times) = (Strain::default(), 5, 0);
        for step in list(steps) {
            assert!(!strain.is_too_much(), "case {at}: paused before its time");
            let step: Vec<_> = list(step).iter().map(|it| it.int().unwrap()).collect();
            now += step[0];
            let start = now;
            now += step[1];
            let is_again = strain.took(start, step[1]);
            assert_eq!(is_again, step.len() == 3, "case {at}, step {times}");
            if is_again {
                strain.took_again(start, now, step[2]);
                now += step[2];
            }
            times += 1;
        }
        assert_eq!(Json::from(i64::from(strain.is_too_much())), *was, "case {at}");
    }
}

#[test]
fn tools_answer_as_in_the_app() {
    let mut wrong = Vec::new();
    for case in part("tools") {
        let [json, steps] = list(case) else { panic!() };
        let pack = pack(json);
        let Does::Tool(tool) = &pack.does else { panic!() };
        let mut open = Open::new(tool);
        for step in list(steps) {
            let [did, was] = list(step) else { panic!() };
            match did.list() {
                None => {}
                Some([what, waiting, live]) if what.str() == Some("music") => open.hear(Playing {
                    title: "Song".into(),
                    artist: "x".repeat(2100),
                    is_playing: true,
                    waiting: waiting.int().unwrap(),
                    is_live: is_so(live),
                }),
                Some([what, field, typed]) if what.str() == Some("edit") => open.edit(text(field), text(typed)),
                Some([_, button, done]) => {
                    let now = match open.press(button.int().unwrap() as usize) {
                        Some(Pressed::Copy(words)) => format!("copy {}", text(&short(&words))),
                        Some(Pressed::Queue(words)) => format!("queue {}", text(&short(&words))),
                        Some(Pressed::Kept) | None => String::new(),
                    };
                    if now != text(done) {
                        wrong.push(format!("{did}\n  now {now}"));
                    }
                }
                _ => panic!(),
            }
            let lines = Json::Map(Map(open.lines().into_iter().map(|(label, words)| (label.into(), short(&words))).collect()));
            if lines != *was {
                wrong.push(format!("after {did}\n  was {was}\n  now {lines}"));
            }
        }
    }
    all_same(wrong);
}

#[test]
fn forms_are_written_as_in_the_app() {
    let [json, filled] = part("form") else { panic!() };
    let pack = pack(json);
    let Does::Form(form) = &pack.does else { panic!() };
    for one in list(filled) {
        let [answers, was] = list(one) else { panic!() };
        assert_eq!(Json::from(form.write(|id| answers.get_str(id).unwrap()).ok()), *was, "{answers}");
    }
}

#[test]
fn a_form_says_which_answer_is_wrong() {
    let [json, _] = part("form") else { panic!() };
    let pack = pack(json);
    let Does::Form(form) = &pack.does else { panic!() };
    let write = |when: &'static str, many: &'static str| {
        form.write(|id| match id {
            "when" => when,
            "how_many" => many,
            _ => "",
        })
    };
    assert_eq!(write("Never", "3"), Err(Unwritten::Answer(0)));
    assert_eq!(write("Today", "three"), Err(Unwritten::Answer(1)));
}

#[test]
fn a_pack_asks_again_where_the_app_did() {
    let all: Vec<_> = part("others").iter().chain(&part("packs")[..if part("packs").len() > 100 { 120 } else { 12 }]).map(pack).collect();
    for (here, on_phone) in [("phone", true), ("computer", false)] {
        let lines: Vec<_> = all.iter().map(|pack| reach::lines(pack, on_phone)).collect();
        let was = list(RECORDED.get("consent").unwrap().get(here).unwrap());
        for (one, (agreed, was)) in lines.iter().zip(was).enumerate() {
            for (other, (lines, was)) in lines.iter().zip(text(was).bytes()).enumerate() {
                assert_eq!(reach::are_all_in(lines, agreed), was == b'1', "{here}, {other} beside {one}: {lines:#?} {agreed:#?}");
            }
        }
    }
}

#[test]
fn signatures_hold_as_in_the_app() {
    let review = RECORDED.get("review").unwrap();
    let texts = |name: &str| list(review.get(name).unwrap()).iter().map(|one| text(one).to_owned());
    let trusted = Trusted { keys: texts("keys").collect(), team: Some(texts("team").collect()), retired: texts("retired").collect() };
    let sha = "ab".repeat(32);
    let approved = |it: &Json| Approval::read(it).is_some_and(|it| it.is_for("bills", "1.0.0", &sha) && it.is_by(&trusted) && it.is_signed());
    let revoked = |it: &Json| Revocation::read(it).is_some_and(|it| it.holds(&trusted));
    let retired = |it: &Json| Retirement::read(it).is_some();
    for (name, holds) in [("approvals", &approved as &dyn Fn(&Json) -> bool), ("revocations", &revoked), ("retirements", &retired)] {
        for case in list(review.get(name).unwrap()) {
            let [it, was] = list(case) else { panic!() };
            assert_eq!(holds(it), is_so(was), "{name}: {it}");
        }
    }
}

#[test]
fn what_is_signed_is_said_in_these_words() {
    assert_eq!(Approval::words("bills", "1.0.0", "ab"), "ghost-market approve v1\nbills\n1.0.0\nab");
    assert_eq!(Revocation::words("bills", "ab", 5, "It broke"), "ghost-market revoke v1\nbills\nab\n5\nIt broke");
    assert_eq!(Retirement::words("key"), "ghost-market retire v1\nkey");
}

#[test]
fn a_button_that_moves_does_nothing_to_a_text_with_a_code() {
    let pack = pack(&part("packs")[0]);
    let moves = rules(&pack).actions.iter().find(|action| matches!(action.does, Verb::Move(_))).unwrap();
    let offer = Offer { action: moves.id.clone(), copies: None };
    let of = |text: &str| Facts { senders: vec!["72975".into()], text: text.into(), knows_contacts: true, is_own: Some(false), ..Facts::default() };
    assert!(press(&pack, &offer, &of("Your bill is ready"), &mut Lately::default(), 0).is_some());
    assert!(press(&pack, &offer, &of("Your code is 482913"), &mut Lately::default(), 0).is_none());
}
