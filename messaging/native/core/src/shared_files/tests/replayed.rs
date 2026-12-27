use super::super::client::{Answer, Base, Body, Info, Request};
use super::super::drop::{Arrived, Do, Drop, Pin};
use super::super::inside::{Inside, inside};
use super::super::kinds::{self, Kind};
use super::super::list::{Entry, List, Listed, Look, No, Rules, Sort, Trust, check, own_name, signed, to_sign};
use super::super::{Place, chunks, deals, kept, key_of_own, sealed_size, seed_of_own};
use super::{FILE, all, at, bytes, film, list, number, or_null, text, yes};
use crate::crypto::{name_of, public_key, sign};
use crate::files::{hex, unhex};
use crate::json;
use crate::json::{Json, Map};
use crate::spaces::file::{clean_folder, clean_name};
use crate::spaces::roster::Roster;
use crate::text::base64;
use std::sync::Arc;

#[test]
fn names_are_cleaned_as_they_were() {
    for case in all("names") {
        let [name, file, folder] = list(case) else { panic!() };
        // Dart keeps half a letter as it is; here it is the mark for one that can't be read.
        let said = |it: &Json| it.text().map(|it| it.replace('\u{fffd}', ""));
        let name = name.text().unwrap();
        if file.str().is_none() || (folder.str().is_none() && !folder.is_null()) {
            assert_eq!(Some(clean_name(&name).replace('\u{fffd}', "")), said(file));
            continue;
        }
        assert_eq!(clean_name(&name), text(file), "{name:?}");
        assert_eq!(clean_folder(&name).as_deref(), folder.str(), "{name:?}");
    }
}

#[test]
fn a_file_is_read_as_it_was() {
    for case in all("files") {
        let [said, read] = list(case) else { panic!() };
        let entry = json!({"s": 1, "by": "me", "at": 99, "op": json!({"t": "add", "f": said.clone()}), "tr": "u"});
        let entry = Entry::read(&entry, "").unwrap();
        let made = List::read(&[entry], "", &Rules::Own(None), None);
        let file = or_null(made.files().next().map(|it| it.write())).sorted().to_string();
        assert_eq!(file.replace('\u{fffd}', "\\ud83d"), read.sorted().to_string(), "{said}");
    }
}

#[test]
fn kinds_are_told_as_they_were() {
    for case in all("kinds") {
        let [name, mime, kind, with, without, program, kept, _] = list(case) else { panic!() };
        let (name, mime) = (text(name), text(mime));
        assert_eq!(Kind::of(name, mime) as i64, number(kind), "{name} {mime}");
        assert_eq!([true, false].map(|it| kinds::is_drawn(name, mime, it)), [yes(with), yes(without)], "{name} {mime}");
        assert_eq!(kinds::program_ending(name).as_deref(), program.str(), "{name}");
        assert_eq!(kinds::kept_ending(name), text(kept), "{name}");
    }
    for case in all("programs") {
        let [head, one, known] = list(case) else { panic!() };
        assert_eq!([false, true].map(|it| kinds::starts_as_program(&bytes(head), it)), [yes(one), yes(known)], "{head}");
    }
    for case in all("sizes") {
        assert_eq!(kinds::size(number(&list(case)[0])), text(&list(case)[1]));
    }
}

#[test]
fn what_is_inside_is_told_as_it_was() {
    for (i, case) in all("inside").iter().enumerate() {
        let [file, found] = list(case) else { panic!() };
        let found = match text(found) {
            "matroska" => Inside::Matroska,
            "media" => Inside::Media,
            "elsewhere" => Inside::Elsewhere,
            _ => Inside::Unknown,
        };
        assert_eq!(look_inside(&film(file)), found, "{i}");
    }
}

fn look_inside(file: &[u8]) -> Inside {
    let read = |from: i64, length: usize| {
        let rest = usize::try_from(from).ok().and_then(|it| file.get(it..)).unwrap_or_default();
        Some(rest[..rest.len().min(length)].to_vec())
    };
    inside(read).unwrap()
}

#[test]
fn places_and_keys_are_made_as_they_were() {
    for case in all("places") {
        let [seed, room, token, key] = list(case) else { panic!() };
        let place = Place { room: text(room).into(), token: text(token).into(), key: bytes(key) };
        assert_eq!(Place::of(text(seed)), Some(place));
    }
    for case in all("own") {
        let [shared, seed, key, owner] = list(case) else { panic!() };
        assert_eq!(seed_of_own(&bytes(shared)), text(seed));
        let made = key_of_own(text(seed)).unwrap();
        assert_eq!([hex(&made), hex(&public_key(&made).unwrap())], [text(key), text(owner)]);
    }
    for case in all("lengths") {
        let [size, count, sealed] = [0, 1, 2].map(|it| number(&list(case)[it]));
        assert_eq!((chunks(size, 256 * 1024), sealed_size(size, 256 * 1024)), (count, sealed));
    }
}

#[test]
fn an_entry_is_believed_as_it_was() {
    for case in all("checks") {
        let [op, room, seq, by, trust, revision] = list(case) else { panic!() };
        let (now, held) = check(op, text(room), number(seq), text(by));
        let letter = match now {
            Trust::Unsigned => "u",
            Trust::Signed => "s",
            Trust::Moved => "m",
            Trust::Bad => "x",
            Trust::Unchecked => "?",
        };
        assert_eq!((letter, held), (text(trust), revision.int()), "{op} {seq}");
    }
    // What the app signs, it signs over the same words.
    let key = unhex(text(at(at(&FILE, "key"), "own"))).unwrap();
    for op in list(at(at(&FILE, "key"), "signed")) {
        let place = at(op, "g");
        let mut bare = op.clone();
        if let Json::Map(bare) = &mut bare {
            bare.remove("g");
            bare.remove("gs");
        }
        let (whole, words) =
            to_sign(bare, text(at(place, "sp")), number(at(place, "pr")), text(at(place, "ph")), number(at(place, "rv")), &public_key(&key).unwrap());
        let made = signed(whole, &sign(&key, &words).unwrap());
        let mut without = made.clone();
        if let Json::Map(it) = &mut without {
            it.set("gs", text(at(op, "gs")));
        }
        assert_eq!(without.to_string(), op.to_string());
        let theirs = base64::decode(text(at(op, "gs"))).unwrap();
        assert!(crate::crypto::verify(&public_key(&key).unwrap(), &words, &theirs));
    }
}

/// What the recording says short, in full.
fn long(said: &Json) -> String {
    let mut out = text(said).replace("\"@\":0", "\"k\":\"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\",\"p\":\"AAAAAAAAAAA=\"");
    for (i, person) in all("people").iter().enumerate() {
        out = out.replace(&format!("~{i}"), text(person));
    }
    for (i, roster) in all("rosters").iter().enumerate() {
        out = out.replace(&format!("\"@{i}\""), &roster.to_string());
    }
    out
}

#[test]
fn a_log_makes_the_list_it_made() {
    let seed = "ab".repeat(32);
    let room = Place::of(&seed).unwrap().room;
    let folders: Vec<_> = all("folders").iter().map(text).collect();
    let owner = text(at(&FILE, "owner"));
    let owner_id = name_of(&unhex(owner).unwrap()).unwrap();
    for (n, case) in all("logs").iter().enumerate() {
        let (kept, _) = kept::read(&long(at(case, "whole")), case.get("tail").map(long).as_deref(), &room).unwrap();
        let today = at(case, "today").int().map(|it| Roster::read(&all("rosters")[it as usize]).unwrap());
        let owner = if today.as_ref().is_some_and(|it| it.owner.is_empty()) { "" } else { owner };
        let rules = today.map_or_else(|| Rules::Own((!owner.is_empty()).then(|| owner_id.clone())), |it| Rules::Roster(Arc::new(it)));
        let made = List::read(&kept.log, owner, &rules, kept.strict_after);
        assert_eq!(kept.log.last().map_or(0, |it| it.seq), number(at(case, "seq")), "{n}");
        assert_eq!(or_null(kept.info.as_ref().map(Info::write)).to_string(), at(case, "info").to_string(), "{n}");
        let row = |it: &Arc<Listed>| {
            let by = all("people").iter().position(|one| text(one) == it.by).map_or(-1, |it| it as i64);
            json!([&it.file.id[..1], &*it.file.name, or_null(it.file.folder.as_deref()), by, it.at, it.verified])
        };
        let files = Json::from(made.files().map(row).collect::<Vec<_>>());
        assert_eq!(files.to_string(), at(case, "files").to_string(), "{n}");
        let mut held: Vec<_> = made.folders.iter().map(|it| &**it).collect();
        held.sort_by(|a, b| crate::text::units::order(a, b));
        assert_eq!(held, list(at(case, "folders")).iter().map(text).collect::<Vec<_>>(), "{n}");
        assert_eq!(made.bytes(), number(at(case, "bytes")));
        for (folder, count) in folders.iter().zip(list(at(case, "counts"))) {
            assert_eq!(json!([made.count_in(folder).0 as i64, made.count_in(folder).1 as i64]).to_string(), count.to_string(), "{n} {folder}");
        }
        looks_the_same(&made, case, n);
        let me = text(at(case, "me"));
        for one in list(at(case, "moves")) {
            let [from, to, why] = list(one) else { panic!() };
            let now = made.put_folder(&rules, me, text(from), to.str());
            if to.str() == from.str() {
                assert_eq!(now, Err(No::Nothing));
            } else {
                assert_eq!(now.err().map(|it| format!("{it:?}")).as_deref(), why.str(), "{n} {one}");
            }
        }
        assert_eq!(format!("{0}{0}", i64::from(rules.may_add(me))), text(at(case, "may")), "{n}");
    }
}

fn looks_the_same(made: &List, case: &Json, n: usize) {
    for one in list(at(case, "looks")) {
        let [folder, kind, words, grid, sort, files, folders] = list(one) else { panic!() };
        let sort = [Sort::Newest, Sort::Oldest, Sort::Name, Sort::Size, Sort::Type][number(sort) as usize];
        let kind = kind.int().map(|it| Kind::ALL[it as usize]);
        let look = Look { folder: folder.str(), kind, words: text(words), deep: yes(grid), sort };
        let (now, inside) = made.look(&look);
        assert_eq!(now.iter().map(|it| &it.file.id[..1]).collect::<String>(), text(files), "{n} {one}");
        assert_eq!(inside, list(folders).iter().map(text).collect::<Vec<_>>(), "{n} {one}");
        assert!(inside.iter().all(|it| !own_name(it).is_empty()));
    }
}

#[test]
fn a_log_is_kept_in_as_many_writes() {
    let (mut kept, mut files) = (kept::Kept { info: Some(Info { seq: 1, ..Info::default() }), ..Default::default() }, kept::Files::default());
    for (n, step) in all("kept").iter().enumerate() {
        let [more, size, strict, whole, length] = list(step) else { panic!() };
        for _ in 0..number(more) {
            let op = json!({"t": "x", "y": "z".repeat(number(size) as usize)});
            let entry = json!({"s": kept.log.len() as i64 + 1, "by": "x", "at": 1, "op": op, "tr": "?"});
            kept.log.push(Entry::read(&entry, "").unwrap());
        }
        kept.strict_after = strict.int();
        // The recorded marks have sixteen digits.
        let write = files.next(&kept, 1_700_000_000_000_000 + n as i64);
        let (is_whole, now) = match &write {
            kept::Write::Whole(it) => (true, it.len()),
            kept::Write::Line(it) => (false, it.len()),
        };
        assert_eq!((is_whole, now as i64), (yes(whole), number(length)), "{n}");
    }
}

#[test]
fn a_relay_is_asked_as_it_was() {
    let base = Base::of("wss://relay.example:8443/x/hub").unwrap();
    let (room, token, id) = ("c".repeat(32), "d".repeat(64), "a".repeat(32));
    let piece = Body::Piece { number: 1, sha: hex(&crate::crypto::sha256(&[9, 8, 7])), length: 3 };
    let asked = [
        Request::open("02ab", Some(json!({"v": 3, "h": "x"})), Some("ee")),
        Request::open("", None, None),
        Request::info(),
        Request::log(12),
        Request::write(vec![1, 2, 3], 7),
        Request::room_for(300_000),
        Request::state(&id),
        Request::piece(&id, 4096, piece),
        Request::done(&id),
        Request::remove(&id, None),
        Request::remove(&id, Some(json!({"r": "x", "s": "y"}))),
        Request::read(&id, 0, None),
        Request::read(&id, 5, None),
        Request::read(&id, 0, Some(99)),
        Request::read(&id, 262_160, Some(524_319)),
    ];
    let key = [2; 33];
    assert_eq!(asked.len(), all("requests").len());
    for (now, then) in asked.iter().zip(all("requests")) {
        let [method, url, headers, body, words] = list(then) else { panic!() };
        assert_eq!((now.method, format!("{}{}", base.origin, now.full_path(&base, &room))), (text(method), text(url).to_owned()));
        let time = at(headers, "x-ghost-time").str().map(|it| it.parse().unwrap());
        assert_eq!(now.signed, time.is_some(), "{url}");
        let said = time.map(|it| String::from_utf8(now.words_to_sign(&base, &room, it)).unwrap());
        assert_eq!(said.as_deref(), words.str());
        let mut made = Map::default();
        for (name, value) in now.headers(Some(&token), time.map(|it| (&key[..], it, &[7; 64][..]))) {
            made.set(name, value);
        }
        if made.remove("x-ghost-sig").is_some() {
            made.set("x-ghost-key", text(at(headers, "x-ghost-key")));
        }
        assert_eq!(Json::from(made).sorted().to_string(), headers.sorted().to_string());
        match (&now.body, body.text()) {
            (Body::Bytes(it), Some(body)) => assert_eq!(it.iter().map(|it| char::from(*it)).collect::<String>(), body),
            (Body::Nothing, body) => assert!(body.unwrap_or_default().is_empty()),
            (Body::Piece { length, .. }, Some(body)) => assert_eq!(*length, body.chars().count() as i64),
            _ => panic!("{url}"),
        }
    }
    for case in all("patience") {
        let body = Body::Piece { number: 0, sha: String::new(), length: number(&list(case)[0]) };
        assert_eq!(Request::piece("", 0, body).patience(), number(&list(case)[1]));
    }
    for case in all("bases") {
        let [hub, files, links, url] = list(case) else { panic!() };
        let base = Base::of(text(hub)).unwrap();
        let shown = |it: &Base| format!("{}{}", it.origin, it.path);
        assert_eq!([shown(&base), shown(&base.links()), deals::url("id", &[251; 32], &base)], [text(files), text(links), text(url)]);
    }
}

#[test]
fn an_answer_is_read_as_it_was() {
    for case in all("answers") {
        let [status, body, info, error] = list(case) else { panic!() };
        let answer = Answer { status: number(status), body: text(body).into(), pause: None };
        match (answer.read(), error.list()) {
            (Ok(said), None) => assert_eq!(Info::read(&said).write().to_string(), info.to_string()),
            (Err(no), Some([_, have, seq, passes])) => {
                assert_eq!((no.have, no.seq), (have.int(), seq.int()), "{case}");
                let waits = no.passes() || no.why == super::super::client::Why::NoRoom;
                assert!(waits == yes(passes) || no.why == super::super::client::Why::Slow, "{case}");
            }
            _ => panic!("{case}"),
        }
    }
}

#[test]
fn links_say_what_they_said() {
    let case = at(&FILE, "deals");
    let key: [u8; 32] = bytes(at(case, "key")).try_into().unwrap();
    let files: Vec<_> = list(at(case, "files")).iter().map(|it| deals::ShareFile::read(it).unwrap()).collect();
    let deal = deals::Deal { title: "For \"you\"", from: "Sam", files: &files, watermark: true, downloads: true };
    let asked = deal.make(&"c".repeat(32), &key, deals::Life::Never.end(1000));
    let Body::Bytes(body) = &asked.body else { panic!() };
    let body = Json::read(std::str::from_utf8(body).unwrap()).unwrap();
    let clear = crate::crypto::unseal(&key, b"uplink-share v1", &bytes(at(&body, "manifest"))).unwrap();
    assert_eq!(String::from_utf8(clear).unwrap(), at(case, "manifest").to_string());

    let mut keys = Map::default();
    keys.set("one", base64::encode(&key));
    keys.set("two", base64::encode(&key));
    let links = deals::links(at(case, "answer"), &keys);
    let shown = links.iter().map(|it| {
        let files = it.files.iter().map(|(name, size)| json!([&**name, *size])).collect::<Vec<_>>();
        json!([
            &*it.id,
            it.created,
            or_null(it.expires),
            or_null(it.last),
            it.views,
            it.revoked,
            or_null(it.gone.as_deref()),
            &*it.title,
            files,
            it.watermark,
            it.downloads
        ])
    });
    assert_eq!(Json::from(shown.collect::<Vec<_>>()).to_string(), at(case, "links").to_string());
    let seen = deals::views(at(case, "views"), &key).into_iter().map(|it| json!([it.at, it.name, it.email, or_null(it.file), it.browser]));
    assert_eq!(Json::from(seen.collect::<Vec<_>>()).to_string(), at(case, "seen").to_string());

    let base = Base::of("wss://satellite.im/hub").unwrap().links();
    let made = [
        deals::list(),
        deals::looks("one"),
        deals::change("one", Some(false), Some(deals::Life::Week.end(1000))),
        deals::list(),
        asked,
        deals::remove("one"),
    ];
    let mut words = list(at(case, "signed")).iter();
    for (now, then) in made.iter().zip(list(at(case, "asked"))) {
        let [method, path, _] = list(then) else { panic!() };
        assert_eq!((now.method, &*now.full_path(&base, "")), (text(method), text(path)));
        // What is sealed anew isn't signed alike.
        if now.method != "POST" {
            assert_eq!(String::from_utf8(now.words_to_sign(&base, "", 1000)).unwrap(), text(words.next().unwrap()));
        }
    }
}

#[test]
fn what_may_be_handed_over_is_what_might_be() {
    let account = "bb".repeat(16);
    for case in all("parcels") {
        let [body, drop, pin] = list(case) else { panic!() };
        let body = match at(body, "text").str() {
            Some("@fits") => json!({"text": "é".repeat(8192)}),
            Some("@long") => json!({"text": "é".repeat(8193)}),
            _ => body.clone(),
        };
        for (location, fits) in [(false, drop), (true, pin)] {
            let mut wire = Drop::new(&account, &"cc".repeat(16), location);
            assert_eq!(wire.offer(&"aa".repeat(16), Some(body.clone()), 1000).is_some(), yes(fits), "{case}");
        }
    }
    for case in all("pins") {
        let [exact, coarse] = list(case) else { panic!() };
        let pin = Pin::read(exact).unwrap();
        assert_eq!(pin.write().to_string(), exact.to_string());
        assert_eq!(Pin::new(pin.lat, pin.lon, true).unwrap().write().to_string(), coarse.to_string());
    }
}

/// The two ends of the recorded exchange: this one's packets are those that the Dart answered.
#[test]
fn what_was_sealed_for_a_device_opens() {
    let case = at(&FILE, "drop");
    let named = |key| text(at(case, key));
    let (account, sender, taker) = (named("account"), named("sender"), named("taker"));
    // The taker is another person's device, whose key is the recorded one.
    let mut theirs = Drop::new(named("peer"), taker, false);
    theirs.receive(account, at(case, "offer"), 1000);
    assert!(matches!(&theirs.todo()[..], [Do::Send { packet, .. }] if at(packet, "op").str() == Some("ready")));
    theirs.known_key(&unhex(named("scalar")).unwrap());
    theirs.receive(account, at(case, "data"), 1000);
    let done = theirs.todo();
    let [Do::Arrived { body, pulled: false, .. }, Do::Send { packet, .. }] = &done[..] else { panic!("{done:?}") };
    assert_eq!(body.to_string(), "{\"text\":\"hello \u{1F680}\"}");
    assert_eq!(packet.to_string(), at(case, "got").to_string());
    assert!(!sender.is_empty() && Arrived::default().all(false).next().is_none());
}
