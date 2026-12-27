use super::*;
use crate::database::Database;
use crate::search::SearchKind;
use crate::search::index::*;
use crate::search::query::id;
use crate::search::saved::{Effect, Library, Target};
use crate::search::shelf::{About, Here, Source::*};
use std::sync::LazyLock;
use std::time::Instant;

/// One over a database and one over memory, which answer alike.
fn both() -> [Index; 2] {
    [Index::in_database(Database::open(None, 0, false).unwrap()), Index::default()]
}

fn all(index: &mut Index, wanted: Wanted) -> Vec<String> {
    find(index, wanted, &Library::default(), &Today::default(), usize::MAX).1.into_iter().map(|it| it.key).collect()
}
fn find(index: &mut Index, wanted: Wanted, library: &Library, today: &Today, most: usize) -> (usize, Vec<Found>) {
    let mut look = index.find(wanted, library, today, most);
    assert!(index.go_on(&mut look, usize::MAX));
    look.found()
}
fn typed(text: &str) -> Wanted<'_> {
    static NOBODY: LazyLock<Blocked> = LazyLock::new(Blocked::new);
    let (filters, scope, after, own_after, among) = (&[], None, None, None, None);
    Wanted { text, filters, scope, kind: SearchKind::All, after, own_after, is_for_keeping: false, among, blocked: &NOBODY }
}
fn said<'a>(key: &'a str, text: &'a str) -> Message<'a> {
    Message { key: key.into(), text, at: 5, ..Message::default() }
}

#[test]
fn messages_are_found_and_counted_as_before() {
    let recorded = recorded("messages");
    let today = today(recorded.get("today").unwrap());
    let mut library = Library::default();
    for (id, labels) in &recorded.get("tags").unwrap().map().unwrap().0 {
        list(labels).iter().for_each(|label| library.tag(id, text(label), None));
    }
    let chats: Vec<_> = of(recorded, "chats").iter().map(list).collect();
    let rows: Vec<_> = of(recorded, "rows").iter().map(list).collect();
    let message = |it: &&'static [Json]| Message {
        key: text(&it[1]).into(),
        at: int(&it[5]),
        who: text(&it[4]),
        // What is shown for a draft where a name would be.
        name: it[3].str().unwrap_or("Draft"),
        text: text(&it[2]),
        files: text(&it[6]).into(),
        has_file: is(&it[7]),
        has_image: is(&it[8]),
        is_draft: is(&it[9]),
        ..Message::default()
    };
    for mut index in both() {
        for (n, chat) in chats.iter().enumerate() {
            let about = About {
                title: text(&chat[1]).into(),
                place: text(&chat[8]).into(),
                network: text(&chat[2]).into(),
                account: maybe(&chat[4]),
                tag: chat[5].str().map(|tag| format!("auto:{tag}")),
                read_to: int(&chat[9]),
                by_words: is(&chat[7]),
            };
            index.chat(Friends, text(&chat[0]), about, Here::default());
            let here: Vec<_> = rows.iter().filter(|it| int(&it[0]) == n as i64).map(message).collect();
            index.put(Friends, text(&chat[0]), &here, &library);
        }
        let place = |it: &Found| rows.iter().position(|row| text(&row[1]) == it.key).unwrap();
        let (_, found) = find(&mut index, typed(""), &library, &today, usize::MAX);
        assert_eq!(found.len(), rows.len());
        for it in found.iter().filter(|it| place(it) < 30) {
            assert_eq!(index.id_of(it, text(&rows[place(it)][2])).as_deref(), of(recorded, "refs")[place(it)].str());
        }
        for it in of(recorded, "asked") {
            let [query, narrowed, total, found, field, counts] = list(it) else { unreachable!() };
            let narrowed = filters(narrowed);
            let wanted = || Wanted { filters: &narrowed, ..typed(text(query)) };
            // Some at a time, as a turn has room for.
            let mut look = index.find(wanted(), &library, &today, 60);
            while !index.go_on(&mut look, 50) {}
            let (count, best) = look.found();
            assert_eq!((count as i64, best.iter().map(place).collect()), (int(total), places(found)), "{query} {narrowed:?}");
            let mut look = index.count(wanted(), Field::named(text(field)).unwrap(), &library, &today);
            while !index.go_on(&mut look, 70) {}
            let mut counted: Vec<_> = look.counts().into_iter().filter(|it| it.count > 0).map(|it| (it.id, it.count as i64)).collect();
            counted.sort();
            let mut expected: Vec<_> = counts.map().unwrap().0.iter().map(|(id, count)| (id.clone(), int(count))).collect();
            expected.sort();
            assert_eq!(counted, expected, "{query} {field} {narrowed:?}");
        }
    }
}

/// The list on the screen is held to the same (test/ui/command_palette/command_search_v1_test.dart).
#[test]
fn the_best_come_first_and_all_are_counted() {
    let recorded = Json::read(include_str!("../../../vectors/search_v1.json")).unwrap();
    let library = Library::default();
    for snapshot in of(&recorded, "snapshots") {
        for mut index in both() {
            let copies = |row: &'_ Json| 0..row.get("copies").map_or(1, int);
            let rows = of(snapshot, "rows").iter().flat_map(|row| copies(row).map(move |n| (row, n)));
            // No more than thirty of a chat are there.
            for (n, (row, copy)) in rows.enumerate() {
                let chat = (n / 30).to_string();
                index.chat(Handed, &chat, About { title: "Harbor".into(), ..About::default() }, Here::default());
                let get = |name| row.get(name).unwrap();
                let (at, name) = (int(get("atMs")), row.get("sender").map_or("", text));
                index.put(Handed, &chat, &[Message { at, name, ..said(&(int(get("id")) + copy).to_string(), text(get("title"))) }], &library);
            }
            for query in of(snapshot, "queries") {
                let (total, found) = find(&mut index, typed(text(query.get("typed").unwrap())), &library, &Today::default(), 60);
                let ids: Vec<_> = found.iter().map(|it| it.key.parse().unwrap()).collect();
                assert_eq!((total as i64, ids), (int(query.get("total").unwrap()), places(query.get("ids").unwrap())), "{query:?}");
            }
        }
    }
}

#[test]
fn a_message_is_found_as_it_is_now_and_no_more_once_it_is_gone() {
    for mut index in both() {
        let library = Library::default();
        index.chat(Friends, "a", About { title: "Harbor".into(), ..About::default() }, Here::default());
        // The same name in another source is another chat.
        index.chat(Rooms, "a", About::default(), Here::default());
        index.put(Friends, "a", &[said("1", "The Plan"), said("2", "no plan"), said("3", "lunch")], &library);
        index.put(Rooms, "a", &[said("1", "a plan of theirs")], &library);
        assert_eq!(all(&mut index, typed("PLAN")), ["1", "2", "1"]);
        assert_eq!(all(&mut index, typed("harbor lunch")), ["3"]);
        index.put(Friends, "a", &[said("1", "dinner"), said("2", " \n")], &library);
        assert_eq!(all(&mut index, typed("plan")), ["1"]);
        assert_eq!(all(&mut index, typed("dinner")), ["1"]);
        index.chat(Friends, "a", About { title: "Beach".into(), ..About::default() }, Here::default());
        assert_eq!((all(&mut index, typed("harbor")).len(), all(&mut index, typed("beach")).len()), (0, 2));
        index.take_out(Friends, "a", "3");
        assert_eq!(all(&mut index, typed("beach")), ["1"]);
    }
}

#[test]
fn a_chat_that_may_not_be_found_leaves_nothing_and_takes_nothing() {
    let path = std::env::temp_dir().join(format!("uplink-core-{}-search.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let library = Library::default();
    let open = || Index::in_database(Database::open(Some(&path), 0, false).unwrap());
    let mut index = open();
    for chat in ["open", "hidden"] {
        index.chat(Friends, chat, About { title: format!("{chat} zebra"), ..About::default() }, Here::default());
        let (text, name) = (format!("{chat} walrus"), format!("{chat} badger"));
        let messages = (0..50).map(|n| n.to_string()).collect::<Vec<_>>();
        let messages: Vec<_> = messages.iter().map(|key| Message { who: "x", name: &name, ..said(key, &text) }).collect();
        index.read(Friends, chat, &messages, None, &library);
    }
    index.commit();
    // What a turn that fails did is not there after it.
    index.forget(Friends, "hidden");
    drop(index);
    let mut index = open();
    ["open", "hidden"].iter().for_each(|it| index.chat(Friends, it, About { title: format!("{it} zebra"), ..About::default() }, Here::default()));
    assert_eq!(all(&mut index, typed("hidden walrus")).len(), 50);
    index.forget(Friends, "hidden");
    index.put(Friends, "hidden", &[said("9", "late walrus")], &library);
    index.read(Friends, "hidden", &[said("9", "late walrus")], Some("on"), &library);
    index.commit();
    assert_eq!((all(&mut index, typed("hidden")).len(), all(&mut index, typed("walrus")).len()), (0, 50));
    assert_eq!((index.chats(Friends).collect::<Vec<_>>(), index.to_read(None)), (vec!["open"], None));
    drop(index);
    let file = std::fs::read(&path).unwrap();
    let has = |word: &str| memchr::memmem::find(&file, word.as_bytes()).is_some();
    assert!(has("open walrus") && !has("hidden") && !has("late"));
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn messages_from_before_are_read_some_at_a_time_and_from_there_on_after_a_start() {
    let path = std::env::temp_dir().join(format!("uplink-core-{}-search-again.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let library = Library::default();
    let before: Vec<_> = (0..1000).map(|n| format!("{n:04}")).collect();
    let mut index = Index::in_database(Database::open(Some(&path), 0, false).unwrap());
    let tell = |index: &mut Index| {
        ["b", "a"].iter().for_each(|it| index.chat(Friends, it, About { place: format!("place {it}"), ..About::default() }, Here::default()))
    };
    tell(&mut index);
    // One that comes meanwhile is there at once.
    index.put(Friends, "a", &[said("9999", "new")], &library);
    assert_eq!(all(&mut index, typed("new")), ["9999"]);
    let mut turns = Vec::new();
    // Those of the place that is searched come before all others.
    while let Some((source, chat, after)) = index.to_read(Some("place a").filter(|_| turns.len() > 1)) {
        let (chat, after) = (chat.to_owned(), after.to_owned());
        turns.push(format!("{chat}{after}"));
        let some: Vec<_> = before.iter().filter(|it| ***it > *after).take(300).collect();
        let messages: Vec<_> = some.iter().map(|key| said(key, "old")).collect();
        // Its source says where it is, also at the end, and that is how the end is known.
        index.read(source, &chat, &messages, Some(some.last().map_or(&after, |it| it)), &library);
        index.commit();
        if turns.len() == 3 {
            drop(index);
            index = Index::in_database(Database::open(Some(&path), 0, false).unwrap());
            // Nothing is read, or found, of what nobody told is there.
            assert!(index.to_read(None).is_none() && all(&mut index, typed("")).is_empty());
            tell(&mut index);
        }
        assert_eq!((index.is_read(Some("place a")), index.is_read(None)), (turns.len() > 6, turns.len() == 10));
    }
    assert_eq!(turns, ["b", "b0299", "a", "a0299", "a0599", "a0899", "a0999", "b0599", "b0899", "b0999"]);
    assert_eq!(all(&mut index, typed("old")).len(), 2000);
    drop(index);
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn someone_is_found_by_the_name_they_have_and_the_address_they_wrote_from() {
    for mut index in both() {
        let library = Library::default();
        let slack = || About { network: "slack".into(), account: Some("me".into()), ..About::default() };
        index.chat(Friends, "a", slack(), Here::default());
        let from = |key, who, name| Message { who, name, ..said(key, "hi") };
        index.put(
            Friends,
            "a",
            &[from("1", "u1", "Maya"), from("2", "u2", "Maya"), from("3", "self", "You"), from("4", "", "Bot"), from("5", "u5", "U5")],
            &library,
        );
        assert_eq!(all(&mut index, typed("maya")), ["1", "2"]);
        // Whoever has the chat may know another name for them, and which of them is the person.
        let names = [("u1", "Zoë"), ("self", "Me")].map(|(who, name)| (who.into(), name.into())).into();
        index.chat(Friends, "a", slack(), Here { names, me: "u5".into(), ..Here::default() });
        assert_eq!((all(&mut index, typed("maya")), all(&mut index, typed("zoë hi"))), (vec!["2".into()], vec!["1".into()]));
        let by = |id: &str| [Filter::new(Field::From, id, "")];
        let of = id(crate::json!(["slack", "me", "u1"]));
        assert_eq!(all(&mut index, Wanted { filters: &by(&of), ..typed("") }), ["1"]);
        assert_eq!(all(&mut index, Wanted { filters: &by("self"), ..typed("") }), ["3", "5"]);
        let found = find(&mut index, typed("zoë"), &library, &Today::default(), 9).1;
        assert_eq!((&*found[0].who, found[0].source, &*found[0].chat), ("u1", Friends, "a"));
        // Nobody is asked for whose address is not known, and everybody else is there.
        let mut look = index.count(Wanted { filters: &by("self"), ..typed("zzz") }, Field::From, &library, &Today::default());
        assert!(index.go_on(&mut look, 99));
        assert_eq!(look.counts().iter().map(|it| (&*it.label, it.count)).collect::<Vec<_>>(), [("Maya", 0), ("Me", 0), ("Zoë", 0)]);
    }
}

#[test]
fn a_message_the_library_has_is_found_by_that() {
    for mut index in both() {
        index.chat(Friends, "a", About { place: "here".into(), by_words: true, ..About::default() }, Here::default());
        let name = |text: &str| id(crate::json!(["here", "message", text, 5]));
        let target = |text: &str| Target { id: name(text), at: 5, place: None };
        let mut library = Library::default();
        library.apply(Effect::Digest, &[target("Plan A")], &Today::default());
        index.put(Friends, "a", &[said("1", "Plan A"), said("2", "Plan B"), said("3", "Plan C")], &library);
        library.tag(&name("Plan B"), "Later", None);
        let found = find(&mut index, typed("plan b"), &library, &Today::default(), 9).1;
        index.know(&found[0], &name("Plan B"));
        let tagged = [Filter::own_tag("LATER")];
        let find = |index: &mut Index, wanted: Wanted| {
            let found = find(index, wanted, &library, &Today::default(), 9).1;
            found.into_iter().map(|it| (it.key, it.known)).collect::<Vec<_>>()
        };
        assert_eq!(find(&mut index, Wanted { filters: &tagged, ..typed("plan") }), [("2".into(), Some(name("Plan B")))]);
        let digest = library.all(Effect::Digest);
        assert_eq!(find(&mut index, Wanted { among: Some(&digest), ..typed("") }), [("1".into(), Some(name("Plan A")))]);
        assert_eq!(find(&mut index, typed("plan c")), [("3".into(), None)]);
        // Once it says something else it is another.
        index.put(Friends, "a", &[said("2", "Plan D")], &library);
        assert_eq!(find(&mut index, Wanted { filters: &tagged, ..typed("plan") }), []);
    }
}

#[test]
fn a_saved_search_is_told_what_is_not_for_it_and_looks_only_where_and_since_when_it_is_to() {
    for mut index in both() {
        let library = Library::default();
        index.chat(Friends, "a", About { place: "here".into(), ..About::default() }, Here::default());
        index.chat(Friends, "b", About { place: "there".into(), ..About::default() }, Here::default());
        let at = |key, at| Message { at, ..said(key, "hi") };
        index.put(Friends, "a", &[at("1", 10), Message { is_apart: true, ..at("2", 11) }, said("3", "Your code is 482913")], &library);
        index.put(Friends, "b", &[at("4", 12)], &library);
        let found = find(&mut index, Wanted { scope: Some("here"), ..typed("") }, &library, &Today::default(), 9).1;
        assert_eq!(found.iter().map(|it| (&*it.key, it.can_keep)).collect::<Vec<_>>(), [("2", false), ("1", true), ("3", false)]);
        assert_eq!(all(&mut index, Wanted { after: Some(10), ..typed("") }), ["4", "2"]);
    }
}

#[test]
fn a_message_is_unread_until_its_chat_was_read_that_far() {
    for mut index in both() {
        index.chat(Friends, "a", About { read_to: 10, ..About::default() }, Here::default());
        let at = |key, at| Message { at, ..said(key, "hi") };
        let messages = [at("1", 10), at("2", 11), Message { who: "self", ..at("3", 12) }, Message { is_draft: true, ..at("4", 13) }];
        index.put(Friends, "a", &messages, &Library::default());
        let mut with = |status| all(&mut index, Wanted { filters: &[Filter::new(Field::Status, status, "")], ..typed("") });
        assert_eq!([with("read"), with("unread"), with("draft")], [vec!["3", "1"], vec!["2"], vec!["4"]]);
        index.chat(Friends, "a", About { read_to: 11, ..About::default() }, Here::default());
        assert_eq!(all(&mut index, Wanted { filters: &[Filter::new(Field::Status, "unread", "")], ..typed("") }), [""; 0]);
    }
}

#[test]
fn a_link_is_one_that_goes_somewhere() {
    for mut index in both() {
        index.chat(Friends, "a", About::default(), Here::default());
        let texts = ["see HTTPS://a.example", "http:// nothing", "www.", "www. x www.b.example", "http://\u{85}", "awww.c"];
        let keys: Vec<_> = (0..texts.len()).map(|at| at.to_string()).collect();
        let messages: Vec<_> = texts.iter().zip(&keys).map(|(text, key)| said(key, text)).collect();
        index.put(Friends, "a", &messages, &Library::default());
        let mut found = all(&mut index, Wanted { filters: &[Filter::new(Field::Has, "link", "")], ..typed("") });
        found.sort();
        assert_eq!(found, ["0", "3", "4", "5"]);
    }
}

#[test]
fn both_shelves_answer_alike_whatever_comes() {
    let (mut chance, library) = (Chance(4), Library::default());
    let mut both = both();
    let words = ["harbor", " ", "會", "議", "a", "İ", "ß", "\0", "'", "🚀", "%", "_", "\n", "http://x"];
    for _ in 0..600 {
        let (chat, key) = (chance.below(4).to_string(), chance.below(30).to_string());
        let (what, text, name, query) = (chance.below(12), chance.text(&words, 5), chance.text(&words, 2), chance.text(&words, 2));
        let (at, title) = (chance.below(9) as i64 - 1, chance.text(&words, 2));
        let has = Filter::new(
            chance.one::<Field>(&[&Field::Has, &Field::Status, &Field::When]).to_owned(),
            chance.one(&["link", "read", "unread", "x", "today"]),
            "",
        );
        let filters = if chance.below(3) == 0 { vec![has] } else { vec![] };
        let found = both.each_mut().map(|index| {
            match what {
                0 => index.forget(Friends, &chat),
                1 | 2 => index.chat(Friends, &chat, About { title: title.clone(), read_to: at, ..About::default() }, Here::default()),
                3 => index.take_out(Friends, &chat, &key),
                4 => index.leave(Friends, &chat),
                _ => index.put(Friends, &chat, &[Message { who: "x", name: &name, at, ..said(&key, &text) }], &library),
            }
            find(index, Wanted { filters: &filters, ..typed(&query) }, &library, &TODAY, 4)
        });
        assert_eq!(found[0], found[1], "{what} {query}");
    }
}

const TODAY: Today = Today { weekday: 1, tomorrow: 5, today: 3, yesterday: 0, monday: 3, seven: 0, thirty: 0, nines: [0; 4] };

#[test]
#[ignore = "takes a while, and tells times and sizes rather than right from wrong"]
fn how_long_a_hundred_thousand_messages_take() {
    const COUNT: usize = 100_000;
    // Words of nine languages, those near the beginning the most often.
    let words = [
        "the to and of in is you that it for on are with be this have not we can will up tomorrow meeting invoice lunch harbor train contract weekend",
        "the a I at so from what when there your out about who get me go no do see time photos document payment holiday airport dinner birthday",
        "der die und in den zu das mit sich auf für ist nicht ein eine auch es werden Hauptbahnhof Rechnung Besprechung Vertrag Urlaub",
        "и в не на я быть он с что а по это она этот к но они мы весь который встреча договор счет завтра",
        "في من على أن إلى هذا كان التي الذي لا هو مع عن هذه كل بعد الاجتماع العقد الفاتورة الغداء غدا",
        "है में की के और का को से यह पर नहीं हैं एक भी बैठक अनुबंध चालान आज कल",
        "的 是 不 了 在 人 有 我 他 这 个 们 中 来 上 大 为 和 国 地 到 以 说 时 要 会议 合同 明天 发票",
        "の に は を た が で て と し れ さ い る 私 今日 明日 会議 東京 電話 時間 写真",
        "ที่ เป็น ใน มี การ ของ และ ได้ จะ ไม่ ประชุม พรุ่งนี้ สัญญา",
    ];
    let words = words.map(|of| of.split(' ').collect::<Vec<_>>());
    let mut chance = Chance(5);
    let messages: Vec<_> = (0..COUNT)
        .map(|n| {
            let of = &words[chance.below(9)];
            let gap = if of.contains(&"的") || of.contains(&"の") || of.contains(&"ที่") { "" } else { " " };
            let long = [2, 3, 5, 6, 8, 10, 12, 16, 24, 40][chance.below(10)];
            let said: Vec<_> = (0..long).map(|_| of[chance.below(of.len()).min(chance.below(of.len()))]).collect();
            // An id as a space's messages have, and one of sixteen people.
            let key: String = (0..22).map(|_| char::from(b'a' + chance.below(26) as u8)).collect();
            (key, format!("{}{}", said.join(gap), if chance.below(8) == 0 { n.to_string() } else { String::new() }), n % 16)
        })
        .collect();
    let names: Vec<_> = (0..16).map(|n| format!("Person {n}")).collect();
    let texts: usize = messages.iter().map(|it| it.1.len()).sum();
    let path = std::env::temp_dir().join(format!("uplink-core-{}-search-many.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let library = Library::default();
    let open = || Index::in_database(Database::open(Some(&path), 0, false).unwrap());
    let message = |n: usize| {
        let (key, text, who) = &messages[n];
        Message { at: n as i64 * 60_000, who: &names[*who], name: &names[*who], ..said(key, text) }
    };
    let mut index = open();
    let began = Instant::now();
    for chat in 0..500 {
        let name = format!("chat {chat}");
        index.chat(Friends, &name, About { title: format!("Harbor {chat}"), place: name.clone(), ..About::default() }, Here::default());
        let here: Vec<_> = (chat..COUNT).step_by(500).map(message).collect();
        index.read(Friends, &name, &here, None, &library);
        index.commit();
    }
    println!("{:?} each, those from before", began.elapsed() / COUNT as u32);
    drop(index);
    println!("{} bytes each on disk, for a text of {}", std::fs::metadata(&path).unwrap().len() / COUNT as u64, texts / COUNT);
    let mut index = open();
    let mut took: Vec<_> = (0..2000)
        .map(|n| {
            let began = Instant::now();
            index.put(Friends, &format!("chat {}", n % 500), &[Message { key: format!("new {n}").into(), ..message(n * 7) }], &library);
            index.commit();
            began.elapsed()
        })
        .collect();
    took.sort();
    println!("{:?} for one as it comes, {:?} for the slowest of a hundred", took[1000], took[1980]);
    let unread = [Filter::new(Field::Status, "unread", "")];
    for (text, filters) in [
        ("the", &[][..]),
        ("t", &[]),
        ("tomorrow lunch", &[]),
        ("person 7 the", &[]),
        ("會", &[]),
        ("会议", &[]),
        ("bahnhof", &[]),
        ("nothing", &[]),
        ("", &unread),
    ] {
        let wanted = || Wanted { filters, ..typed(text) };
        let times = (0..10).map(|_| {
            let began = Instant::now();
            let found = find(&mut index, wanted(), &library, &TODAY, 60);
            (began.elapsed(), found.0)
        });
        let (took, count) = times.min().unwrap();
        println!("{took:?} to find {text:?}, of which there are {count}");
    }
    let began = Instant::now();
    let mut look = index.count(typed("the"), Field::From, &library, &TODAY);
    index.go_on(&mut look, usize::MAX);
    println!("{:?} to count who said \"the\"", began.elapsed());
    let began = Instant::now();
    index.forget(Friends, "chat 7");
    index.commit();
    println!("{:?} to let go of a chat of 200", began.elapsed());
    std::fs::remove_file(&path).unwrap();
}
