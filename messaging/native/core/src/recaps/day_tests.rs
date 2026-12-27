//! The day, the week, the page and the widgets as the app's Dart made them (vectors/recaps_day_v1.json).
use super::day::{self, Card, Chat, File, Line, Of, Said};
use super::layout::{Layout, Options};
use super::shown::{self, Filter, Item};
use super::tests::{n, s, yes};
use super::widgets::{self, Around, Draft, Space};
use super::{front, week};
use crate::json;
use crate::json::{Json, Map};
use crate::text::units;
use std::collections::HashMap;
use std::sync::LazyLock;

static RECORDED: LazyLock<Json> = LazyLock::new(|| Json::read(include_str!("../../vectors/recaps_day_v1.json")).unwrap());

fn recorded(name: &str) -> &'static [Json] {
    RECORDED.get(name).unwrap().list().unwrap()
}
fn all(it: &Json) -> &[Json] {
    it.list().unwrap()
}
fn int(it: &Json) -> i64 {
    it.int().unwrap()
}
fn text(it: &Json) -> Option<String> {
    it.str().map(str::to_owned)
}

/// A world that was recorded: its chats, and what was made of them.
struct World {
    now: i64,
    cards: Vec<Card>,
    quiet: Vec<Card>,
    drafts: Vec<Draft>,
    spaces: Vec<Space>,
    is: &'static [Json],
}

fn said(rows: &Json, now: i64) -> Vec<Said> {
    let row = |row: &Json| {
        let row = all(row);
        let file = |it: &Json| File { kind: s(&all(it)[0]).into(), name: s(&all(it)[1]).into(), drawn: yes(&all(it)[2]) };
        let flags = row.get(5).map_or(0, int);
        let line = Line {
            id: text(&row[0]),
            at: now + int(&row[1]),
            mine: yes(&row[2]),
            who: s(&row[3]).into(),
            text: s(&recorded("texts")[n(&row[4])]).into(),
            bare: flags & 8 > 0,
            tagged: flags & 1 > 0,
            reply_to: row.get(7).and_then(text),
            thread: row.get(8).and_then(text),
            files: row.get(6).and_then(Json::list).unwrap_or(&[]).iter().map(file).collect(),
            space: None,
        };
        Said { line, blocked: flags & 2 > 0, unread: flags & 4 > 0 }
    };
    all(rows).iter().map(row).collect()
}

fn row(it: &Json, at: i64) -> Option<Line> {
    let [who, text, mine @ ..] = all(it) else { panic!() };
    let line = Line { at, who: s(who).into(), text: units::trim(s(text)).into(), mine: mine.first().is_some_and(yes), ..Line::default() };
    (!line.text.is_empty()).then_some(line)
}

pub fn chat(source: String, title: &str) -> Chat {
    Chat {
        source,
        network: "uplink".into(),
        of: Of::Chat,
        title: title.into(),
        place: String::new(),
        known: true,
        pinned: false,
        photo: None,
        at: 0,
        row: None,
        unread: 0,
        mentions: 0,
    }
}

fn space(it: &Json, source: Option<&str>, now: i64) -> (Option<Card>, Space) {
    let [room, name, place, unread, whole, rows] = all(it) else { panic!() };
    let own = format!("space:{}", s(room));
    let of = Chat { unread: n(unread), place: s(place).into(), ..chat(own.clone(), s(name)) };
    let there = Space { room: s(room).into(), name: s(name).into(), unread: n(whole), source: source.unwrap_or(&own).into(), place: s(place).into() };
    (day::space(&of, &said(rows, now), now - day::SPAN), there)
}

fn world(it: &'static Json) -> World {
    let [now, texts, linked, spaces, circles, is @ ..] = all(it) else { panic!() };
    let now = int(now);
    let from = now - day::SPAN;
    let (mut cards, mut quiet, mut drafts, mut there) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let of = |group: &Json| if yes(group) { Of::Chat } else { Of::Dm };
    for it in all(texts) {
        let [id, title, group, known, pinned, photo, at, unread, last, draft, rows] = all(it) else { panic!() };
        let chat = Chat {
            network: "text".into(),
            of: of(group),
            known: yes(known),
            pinned: yes(pinned),
            photo: text(photo),
            at: int(at),
            row: row(last, int(at)),
            unread: n(unread),
            ..chat(format!("text:{}", int(id)), s(title))
        };
        // Only one with something in the day, or something missed, is read at all.
        let card = (chat.unread > 0 || chat.at >= from).then(|| day::text(&chat, &said(rows, now), from)).flatten();
        drafts.extend(text(draft).map(|text| Draft { source: chat.source.clone(), space: None, text, copy: None }));
        match card {
            Some(card) => cards.push(card),
            None => quiet.push(Card::quiet(Chat { row: None, ..chat })),
        }
    }
    for it in all(linked) {
        let [network, name, id, title, group, known, pinned, at, unread, last, rows] = all(it) else { panic!() };
        let chat = Chat {
            network: s(network).into(),
            of: of(group),
            place: s(name).into(),
            known: yes(known),
            pinned: yes(pinned),
            at: int(at),
            row: row(last, int(at)),
            unread: n(unread),
            ..chat(format!("inbox:{}:{}", s(network), s(id)), s(title))
        };
        let made = if chat.unread > 0 || chat.at >= from { day::linked(&chat, &said(rows, now), s(network) == "slack", from) } else { Vec::new() };
        if made.iter().all(|it| it.thread.is_some()) {
            quiet.push(Card::quiet(chat));
        }
        cards.extend(made);
    }
    for it in all(spaces) {
        let (card, space) = space(it, None, now);
        cards.extend(card.clone());
        if card.is_none() {
            quiet.push(Card::quiet(Chat { ..chat(format!("space:{}", space.room), s(&all(it)[1])) }));
        }
        there.push(space);
    }
    let mut clubs = Vec::new();
    for it in all(circles) {
        let source = format!("circle:{}", s(&all(it)[0]));
        let (made, spaces): (Vec<_>, Vec<_>) = all(&all(it)[2]).iter().map(|it| space(it, Some(&source), now)).unzip();
        there.extend(spaces);
        if made.iter().all(Option::is_none) {
            quiet.push(Card::quiet(Chat { of: Of::Circle, ..chat(source.clone(), s(&all(it)[1])) }));
        }
        clubs.push((source, s(&all(it)[1]).to_owned(), made.into_iter().flatten().collect()));
    }
    cards.extend(day::circles(clubs));
    day::order(&mut cards);
    World { now, cards, quiet, drafts, spaces: there, is }
}

fn worlds() -> impl Iterator<Item = World> {
    recorded("worlds").iter().map(world)
}

fn room(card: &Card) -> Option<&str> {
    card.opens.strip_prefix("space:")
}

#[test]
fn a_day_has_the_cards_it_had() {
    for (i, world) in worlds().enumerate() {
        let made: Vec<Json> = world
            .cards
            .iter()
            .map(|card| {
                let kind = ["dm", "chat", "circle"][card.chat.of as usize];
                let mention = card.mention.as_ref().map(|it| json!([it.at, it.text.as_str()]));
                let transcript = card.lines[card.lines.len().saturating_sub(20)..].iter().map(|it| super::asked::line(it.mine, &it.who, &it.text));
                let name = super::asked::name(super::asked::Kind::Day, &transcript.collect::<Vec<_>>().join("\n"), "");
                let linked = ["slack", "discord"].contains(&card.chat.network.as_str());
                Json::List(vec![
                    card.key().into(),
                    kind.into(),
                    card.name().into(),
                    (card.chat.of == Of::Circle).then(|| card.chat.place.clone()).into(),
                    card.lines.iter().map(|it| it.id.clone().unwrap_or_else(|| it.text.clone())).collect::<Vec<_>>().into(),
                    (card.count as i64).into(),
                    (card.unread as i64).into(),
                    i64::from(card.mentioned).into(),
                    mention.into(),
                    card.last.into(),
                    room(card).into(),
                    (card.answered().count() as i64).into(),
                    name[..16].into(),
                    card.writers().join("|").into(),
                    card.newest.clone().filter(|_| linked).into(),
                ])
            })
            .collect();
        for (made, was) in made.iter().zip(all(&world.is[0])) {
            assert_eq!(made.to_string(), was.to_string(), "{i}");
        }
        assert_eq!(made.len(), all(&world.is[0]).len(), "{i}");
    }
}

#[test]
fn a_page_shows_of_the_day_what_it_did() {
    for (i, world) in worlds().enumerate() {
        let place: HashMap<_, _> =
            world.cards.iter().flat_map(|it| &it.lines).enumerate().map(|(i, it)| (std::ptr::from_ref(it), i as i64)).collect();
        let number = |it: &Item| place[&std::ptr::from_ref(it.line)];
        let list = |all: &[Item]| Json::from(all.iter().map(number).collect::<Vec<_>>());
        for part in all(&world.is[2]) {
            let [chosen, was @ ..] = all(part) else { panic!() };
            let [hours, networks, people, keywords, exclude] = all(chosen) else { panic!() };
            let options = Options {
                hours: int(hours),
                networks: all(networks).iter().map(|it| s(it).into()).collect(),
                people: s(people).into(),
                keywords: s(keywords).into(),
                exclude: s(exclude).into(),
                ..Options::default()
            };
            let items = Filter::new(&options, world.now).of(&world.cards);
            let hours = if options.hours == 0 { 24 } else { options.hours };
            let mentions = shown::mentions(&items);
            let named = |all: Vec<(String, Vec<Item>)>| all.iter().map(|(name, all)| json!([name.as_str(), list(all)])).collect::<Vec<_>>();
            let tree = |it: &shown::Tree| Json::List([number(&it.root).into()].into_iter().chain(it.branches.iter().map(|it| list(it))).collect());
            let tide = |(name, parts): &(String, Vec<Vec<Item>>)| {
                Json::List([name.as_str().into()].into_iter().chain(parts.iter().map(|it| Json::from(it.len() as i64))).collect())
            };
            let mut last = items[..items.len().min(20)].to_vec();
            last.reverse();
            let decided: Vec<_> = shown::decided(&last, None).iter().rev().map(|it| last.iter().position(|one| one == it).unwrap() as i64).collect();
            let made: [Json; 11] = [
                list(&items),
                list(&shown::unanswered(&items)),
                named(shown::top(&items)).into(),
                shown::activity(&items, world.now, hours).iter().map(|it| *it as i64).collect::<Vec<_>>().into(),
                mentions.iter().map(|it| json!([number(&it.chat[it.after]), it.after as i64, it.chat.len() as i64])).collect::<Vec<_>>().into(),
                list(&shown::around(&mentions, 2)),
                named(shown::links(&items)).into(),
                shown::trees(&items).iter().map(tree).collect::<Vec<_>>().into(),
                shown::tides(&items, world.now, hours).iter().take(4).map(tide).collect::<Vec<_>>().into(),
                shown::across(&items, |it| Some(it.name())).iter().map(|it| list(it)).collect::<Vec<_>>().into(),
                decided.into(),
            ];
            for (k, (made, was)) in made.iter().zip(was).enumerate() {
                assert_eq!(made.to_string(), was.to_string(), "{i} {k} {chosen}");
            }
        }
    }
}

fn sentences(world: &World) -> HashMap<String, String> {
    world.is[1].map().unwrap().0.iter().map(|(key, text)| (key.clone(), s(text).to_owned())).collect()
}

#[test]
fn a_page_leads_with_what_it_did() {
    for (i, world) in worlds().enumerate() {
        let said = sentences(&world);
        let [led, was] = all(&world.is[3]) else { panic!() };
        let page = front::page(&world.cards, |it| said.get(&it.key()).cloned(), world.now, s(led));
        let made: Vec<Json> = page
            .iter()
            .map(|it| {
                let picture = it.picture.map(|(line, file)| line.files[file].name.clone());
                json!([it.card.key(), it.headline.as_str(), it.line.as_str(), it.by.map(|it| it.at), picture])
            })
            .collect();
        for (made, was) in made.iter().zip(all(was)) {
            assert_eq!(made.to_string(), was.to_string(), "{i}");
        }
        assert_eq!(made.len(), all(was).len(), "{i}");
    }
}

#[test]
fn an_hour_of_a_day_is_read_as_it_was() {
    for one in recorded("plans") {
        let [text, sent, at] = all(one) else { panic!() };
        assert_eq!(front::plan(s(text), int(sent), &|_| 0), at.int(), "{text}");
    }
}

#[test]
fn words_for_large_type_are_picked_and_cut_as_they_were() {
    for one in recorded("large") {
        let [text, short, long, cut] = all(one) else { panic!() };
        assert_eq!(front::sentences(s(text)), all(cut).iter().map(s).collect::<Vec<_>>(), "{text}");
        assert_eq!((front::quotable(s(text), 6), front::quotable(s(text), 14)), (yes(short), yes(long)), "{text}");
    }
}

#[test]
fn a_page_is_laid_out_as_it_was() {
    for (i, run) in recorded("runs").iter().enumerate() {
        let mut page = Layout::usual(i % 2 == 1);
        assert_eq!(page.written(), s(&recorded("usual")[i % 2]));
        for step in all(run) {
            let [did, was] = all(step) else { panic!() };
            let did = all(did);
            let key = s(&did[1]);
            page = match s(&did[0]) {
                "add" => {
                    assert_eq!(page.takes(key), yes(&did[2]));
                    page.add(key);
                    page
                }
                "remove" => {
                    page.remove(key);
                    page
                }
                "reorder" => page.reorder(key, int(&did[2])),
                "resize" => page.resize(key, int(&did[2]), int(&did[3]), int(&did[4])),
                _ => page.shift(key, int(&did[2]), int(&did[3])),
            };
            assert_eq!(page.written(), was.to_string(), "{i} {did:?}");
            assert_eq!(Layout::read(&page.written()).as_ref(), Some(&page));
        }
    }
    for one in recorded("kept") {
        let [text, was] = all(one) else { panic!() };
        // What a later version adds to a part's choices was dropped, and is kept now.
        let made = Layout::read(s(text)).map(|it| it.written().replace(r#","new":1"#, ""));
        assert_eq!(made.as_deref(), was.str(), "{text}");
    }
    for one in recorded("parts") {
        let mut page = Layout(Vec::new());
        page.add(s(&all(one)[0]));
        assert_eq!(page.written(), s(&all(one)[1]));
        let least = page.resize(s(&all(one)[0]), 0, -99, 3).0[0].h;
        assert_eq!(least, int(&all(one)[2]));
    }
}

/// The same with no regard to order, and without what is not as it was: the colour of a bar, and a gap at the end.
fn alike(it: &Json) -> Json {
    match it {
        Json::Map(all) => {
            let mut all: Vec<_> = all.0.iter().map(|(key, it)| (key.clone(), if key == "bars" { lengths(it) } else { alike(it) })).collect();
            all.sort_by(|a, b| a.0.cmp(&b.0));
            Json::Map(Map(all))
        }
        Json::List(all) => Json::List(all.iter().map(alike).collect()),
        Json::Text(text) => text.trim_end().into(),
        _ => it.clone(),
    }
}

fn lengths(bars: &Json) -> Json {
    all(bars).iter().map(|it| json!([int(&all(it)[0]), i64::from(int(&all(it)[1]) > 0)])).collect::<Vec<_>>().into()
}

#[test]
fn the_widgets_are_given_what_they_were() {
    let mut count = 0;
    for (i, world) in worlds().enumerate() {
        let Some([owner, follow, was]) = world.is[4].list() else { continue };
        count += 1;
        let follow_ups = all(follow).iter().map(|it| (s(&all(it)[0]).into(), s(&all(it)[1]).into(), int(&all(it)[2]))).collect();
        let networks = [("uplink", "Uplink"), ("signal", "Signal"), ("slack", "Slack"), ("text", "Texts")];
        let texts = world.cards.iter().chain(&world.quiet).any(|it| it.chat.network == "text");
        let around = Around {
            owner: Some(s(owner)),
            now: world.now,
            here: &|_| 0,
            layout: None,
            day: &world.cards,
            quiet: &world.quiet,
            said: sentences(&world),
            drafts: world.drafts,
            rooms: Vec::new(),
            spaces: world.spaces,
            later: Vec::new(),
            follow_ups,
            changed: Vec::new(),
            calls: Vec::new(),
            networks: networks[..if texts { 4 } else { 3 }].iter().map(|(id, name)| ((*id).into(), (*name).into())).collect(),
            words: ("Scheduled message", "Open thread"),
        };
        let was = was.map().unwrap();
        let sheet = widgets::sheet(&around, &was.0.iter().map(|(kind, _)| kind.clone()).collect());
        for (kind, was) in &was.0 {
            // The spaces that nothing was said in came in any order.
            let rows = |it: &Json| {
                let (said, mut silent): (Vec<Json>, Vec<Json>) = all(it).iter().map(alike).partition(|it| kind != "space" || it.get("at").is_some());
                silent.sort_by_key(|it| it.get_str("tap").map(str::to_owned));
                [said, silent].concat()
            };
            let (made, was) = (rows(sheet.is.get(kind).unwrap()), rows(was));
            for (made, was) in made.iter().zip(&was) {
                assert_eq!(made.to_string(), was.to_string(), "{i} {kind}");
            }
            assert_eq!(made.len(), was.len(), "{i} {kind}");
        }
    }
    assert!(count > 5);
}

#[test]
fn a_history_is_read_back_as_it_was() {
    for (i, one) in recorded("histories").iter().enumerate() {
        let [threads, roots, asked, found, broken] = all(one) else { panic!() };
        let from = int(&recorded("until")[0]) - week::SPAN;
        let roots: Vec<String> = all(roots).iter().map(|it| s(it).into()).collect();
        let chat = if yes(threads) { "100-C" } else { "guild:100:1" };
        let mut history = week::History::new(chat, from, yes(threads).then_some(roots));
        let mut read = Vec::new();
        for (k, one) in all(asked).iter().enumerate() {
            let [of, args, page] = all(one) else { panic!() };
            let (is, with) = history.pages.next().unwrap();
            assert_eq!((is, alike(&with).to_string()), (s(of), alike(args).to_string()), "{i} {k}");
            read.extend(history.page(page).iter().map(|it| it.get("id").unwrap().str().unwrap().to_owned()));
        }
        assert!(history.pages.next().is_none(), "{i}");
        assert_eq!(read, all(found).iter().map(s).collect::<Vec<_>>(), "{i}");
        assert_eq!(history.pages.broken, yes(broken), "{i}");
    }
}

#[test]
fn a_week_has_what_it_had() {
    let until = int(&recorded("until")[0]);
    for one in recorded("weeks") {
        let [chats, was] = all(one) else { panic!() };
        let mut it = week::Week::new(until);
        for one in all(chats) {
            let [number, rows] = all(one) else { panic!() };
            let row = |row: &Json| {
                let [id, at, mine, text, picture] = all(row) else { panic!() };
                let text = units::trim(s(&recorded("words")[n(text)])).to_owned();
                let bare = text.is_empty() && yes(picture);
                let line = Line {
                    id: Some(format!("{:03}", int(id))),
                    at: int(at),
                    mine: yes(mine),
                    who: if yes(mine) { "You".into() } else { format!("Person {}", int(number)) },
                    text: if bare { "Picture".into() } else { crate::text::recap::tidy(&text) },
                    bare,
                    ..Line::default()
                };
                Said { line, ..Said::default() }
            };
            it.add(&chat(format!("text:{}", int(number)), ""), all(rows).iter().map(row).collect());
        }
        let part = |it: &super::asked::Batch| json!([it.first as i64, it.last as i64, i64::from(it.worth), units::length(&it.text) as i64]);
        let made = it.chats.iter().map(|it| {
            Json::List(
                [it.card.key().into(), Json::from(it.card.count as i64), it.card.last.into()].into_iter().chain(it.parts.iter().map(part)).collect(),
            )
        });
        assert_eq!(Json::List(made.collect()).to_string(), was.to_string());
    }
}
