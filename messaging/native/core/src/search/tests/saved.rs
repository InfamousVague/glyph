use super::*;
use crate::search::SearchNamed;
use crate::search::query::{SearchKind, id};
use crate::search::saved::*;

fn spec(it: &Json) -> Spec {
    let scope = it.get_str("s").map(Into::into);
    let kind = SearchKind::named(it.get_str("k").unwrap()).unwrap();
    Spec::new(it.get_str("q").unwrap(), filters(it.get("f").unwrap()), kind, is(it.get("d").unwrap()), scope)
}
fn effect(it: &Json) -> Option<Effect> {
    it.str().and_then(Effect::named)
}
fn targets(it: &Json) -> Vec<Target> {
    list(it).iter().map(|it| Target { id: text(&list(it)[0]).into(), at: int(&list(it)[1]), place: maybe(&list(it)[2]) }).collect()
}

#[test]
fn what_is_saved_changes_and_is_kept_as_before() {
    for steps in list(recorded("library")) {
        let mut library = Library::read("");
        let mut kept = String::new();
        for (n, step) in list(steps).iter().enumerate() {
            let (now, day) = (int(step.get("now").unwrap()), of(step, "today"));
            let nines = list(&day[1]);
            let today = Today { weekday: int(&day[0]) as u32, nines: [int(&nines[0]), int(&nines[1]), 0, 0], ..Today::default() };
            let did = of(step, "do");
            let place = did.get(1).and_then(Json::int).unwrap_or(0) as usize;
            let search = &library.searches.get(place).map_or_else(String::new, |it| it.name.clone());
            let mut said = None;
            match text(&did[0]) {
                "wait" => {}
                "save" => assert_eq!(library.save(text(&did[1]), spec(&did[2])), SearchNamed::Saved),
                "set" => library.set(search, Trigger::named(text(&did[2])).unwrap(), effect(&did[3])),
                "since" => library.begin(search, did[2].int()),
                "tag" => library.tag(text(&did[1]), text(&did[2]), did[3].str()),
                "drop" => library.drop(text(&did[1]), effect(&did[2]).unwrap()),
                "undo" => library.undo(),
                "delete" => library.delete(search),
                // Before, it was kept once more first, also where nothing ever was.
                "again" if kept.is_empty() => continue,
                "again" => library = Library::read(&kept),
                "run" if is(&did[3]) => said = Some(library.run(search, &targets(&did[2]), now, &today)),
                "run" => said = Some(library.searches[place].effect.map_or(0, |effect| library.apply(effect, &targets(&did[2]), &today))),
                other => unreachable!("{other}"),
            }
            assert_eq!(said.map(|it| it as i64), step.get("said").unwrap().int(), "{n} {step}");
            if let Some(now) = library.changed() {
                kept = now;
            }
            match step.get_str("kept") {
                // Starting again keeps nothing that was not kept.
                Some(expected) if expected.starts_with('{') => assert_eq!(kept, expected, "{n}"),
                Some(expected) => assert_eq!(id(crate::json!([&*kept])), expected, "{n} {kept}"),
                None => {}
            }
            assert_eq!(library.can_undo(), is(step.get("undo").unwrap()), "{n} {step}");
            assert_eq!(
                library.searches.iter().map(|it| it.is_due(now, &today)).collect::<Vec<_>>(),
                of(step, "due").iter().map(is).collect::<Vec<_>>()
            );
            let open = [Effect::Review, Effect::Remind, Effect::Digest].map(|effect| library.is_open_to(step.get_str("ref").unwrap(), effect));
            assert_eq!(open.to_vec(), of(step, "eligible").iter().map(is).collect::<Vec<_>>());
            assert_eq!(library.labels(), of(step, "tags").iter().map(text).collect::<Vec<_>>());
        }
    }
}

#[test]
fn what_was_kept_is_read_as_before_or_left_as_it_is() {
    for it in list(recorded("unreadable")) {
        let [raw, readable, kept] = list(it) else { unreachable!() };
        let mut library = Library::read(text(raw));
        assert_eq!(library.is_unreadable, !is(readable), "{raw}");
        library.undo();
        let now = library.changed();
        // What a newer version wrote was dropped before.
        if !text(raw).contains("more\":[") && !text(raw).contains("later") {
            assert_eq!(now.as_deref(), kept.str(), "{raw}");
        }
    }
}

const NOW: i64 = 1_000_000_000;
/// A Friday.
const TODAY: Today = Today {
    weekday: 5,
    tomorrow: NOW + 100,
    today: NOW - 100,
    yesterday: NOW - 200,
    monday: NOW - 500,
    seven: NOW - 700,
    thirty: NOW - 3000,
    nines: [NOW - 60, NOW + 140, NOW + 240, NOW + 340],
};

fn target(id: &str, at: i64) -> Target {
    Target { id: id.into(), at, place: Some("chat".into()) }
}

fn library(trigger: Trigger, effect: Effect) -> Library {
    let mut library = Library::default();
    assert_eq!(library.save(" Mine ", Spec::new("plan", vec![], SearchKind::All, false, None)), SearchNamed::Saved);
    library.set("Mine", trigger, Some(effect));
    library
}

#[test]
fn what_a_newer_version_wrote_is_kept() {
    let kept = r#"{"searches":[{"name":"A","spec":{"q":"x","f":[],"k":"all","d":false,"s":null,"e":[2]},"trigger":"manual","effect":null,"since":null,"last":null,"seen":{},"f":1.5}],"tags":{},"threads":{},"reminders":{"a":7},"digest":[],"g":{"h":null}}"#;
    let mut library = Library::read(kept);
    library.drop("b", Effect::Remind);
    assert_eq!(library.changed().unwrap(), kept);
}

#[test]
fn the_place_of_a_message_is_let_go_of_with_it() {
    let mut library = Library::default();
    library.tag("a", "Later", Some("here"));
    assert!(library.changed().unwrap().contains(r#""threads":{"a":"here"}"#));
    library.tag("a", " LATER ", Some("here"));
    assert_eq!(library.changed().unwrap(), r#"{"searches":[],"tags":{},"threads":{},"reminders":{},"digest":[]}"#);
}

#[test]
fn a_search_has_a_name_of_its_own_and_looks_everywhere_to_run_on_its_own() {
    let mut library = library(Trigger::Arrival, Effect::Digest);
    assert_eq!((&*library.searches[0].name, library.searches[0].trigger), ("Mine", Trigger::Arrival));
    let spec = |is_deep, scope: Option<&str>| Spec::new("", vec![], SearchKind::All, is_deep, scope.map(Into::into));
    let longest = &*"é".repeat(80);
    let names = ["", "  ", "MINE", &"é".repeat(81), longest, "There"];
    let said = names.map(|name| library.save(name, spec(name == longest, (name == "There").then_some("harbor"))));
    use SearchNamed::*;
    assert_eq!(said, [Empty, Empty, Taken, Long, Saved, Saved]);
    for name in ["There", longest, "Mine", "mine"] {
        library.set(name, Trigger::Weekday, None);
    }
    assert_eq!(library.searches.iter().map(|it| it.trigger).collect::<Vec<_>>(), [Trigger::Manual, Trigger::Manual, Trigger::Weekday]);
}

#[test]
fn a_search_on_its_own_takes_what_is_new_once_and_all_of_it_can_be_taken_back() {
    let mut library = library(Trigger::Arrival, Effect::Digest);
    let found = || vec![target("old", NOW - 1), target("new", NOW + 1)];
    assert_eq!(library.run("Mine", &found(), NOW, &TODAY), 0);
    library.begin("Mine", Some(NOW));
    assert_eq!(library.run("Mine", &found(), NOW, &TODAY), 1);
    assert!(library.has("new") && !library.has("old"));
    library.undo();
    assert!(library.is_empty() && !library.can_undo());
    // It was seen, also by the app that starts later.
    assert_eq!(library.run("Mine", &found(), NOW, &TODAY), 0);
    let mut library = Library::read(&library.changed().unwrap());
    assert_eq!(library.run("Mine", &found(), NOW, &TODAY), 0);
    assert_eq!(library.changed(), None);
    // By hand it takes everything.
    assert_eq!(library.apply(Effect::Digest, &found(), &TODAY), 2);
    assert_eq!(library.apply(Effect::Digest, &found(), &TODAY), 0);
    assert!(library.can_undo(), "a run that does nothing leaves the last one to be taken back");
}

#[test]
fn a_weekdays_search_runs_once_after_nine() {
    let mut library = library(Trigger::Weekday, Effect::Remind);
    library.begin("Mine", Some(NOW - 1000));
    assert!(!library.searches[0].is_due(NOW - 61, &TODAY));
    assert!(!library.searches[0].is_due(NOW, &Today { weekday: 6, ..TODAY }));
    assert_eq!(library.run("Mine", &[target("a", 5)], NOW, &TODAY), 1);
    assert_eq!(library.run("Mine", &[target("b", 5)], NOW, &TODAY), 0);
    // On Monday at nine, and the reminder at nine tomorrow.
    assert_eq!(TODAY.next_weekday(NOW), NOW + 340);
    assert_eq!(library.wake(NOW, &TODAY), Some(NOW + 140));
    assert_eq!((library.ring(NOW + 139), library.ring(NOW + 140), library.ring(NOW + 140)), (0, 1, 0));
    assert_eq!(library.reminders.get("a"), Some(&-(NOW + 140)));
    assert_eq!(library.wake(NOW + 140, &TODAY), Some(NOW + 340));
    library.begin("Mine", None);
    assert_eq!(library.wake(NOW, &TODAY), None);
}

#[test]
fn nothing_kept_is_too_odd() {
    let whole = library(Trigger::Arrival, Effect::Review).changed().unwrap();
    let mut chance = Chance(3);
    for _ in 0..3000 {
        let mut kept = whole.clone();
        for _ in 0..1 + chance.below(3) {
            let at = chance.below(kept.len());
            if kept.is_char_boundary(at) {
                kept.replace_range(
                    at..at + usize::from(chance.below(2) == 0 && kept.is_char_boundary(at + 1)),
                    chance.one(&["\"", "{", "[", "9", "null", ",", ":", "\\ud800", "🚀", ""]),
                );
            }
        }
        let mut library = Library::read(&kept);
        library.begin("Mine", Some(0));
        library.run("Mine", &[target("a", 5)], NOW, &TODAY);
        assert!(library.changed().is_none_or(|it| !Library::read(&it).is_unreadable), "{kept}");
    }
}
