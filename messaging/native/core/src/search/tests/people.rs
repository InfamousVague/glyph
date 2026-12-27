use super::*;
use crate::search::people::*;

fn phoned(it: &Json) -> SearchPhoned {
    let it = list(it);
    SearchPhoned { address: text(&it[0]).into(), name: maybe(&it[1]), photo: maybe(&it[2]), label: maybe(&it[3]), is_friend: is(&it[4]) }
}

fn contact(it: &Json) -> SearchContact {
    let it = list(it);
    let (network, id, name) = (text(&it[0]).into(), text(&it[1]).into(), text(&it[2]).into());
    SearchContact { network, id, name, number: maybe(&it[3]), handle: maybe(&it[4]), photo: maybe(&it[5]) }
}

#[test]
fn contacts_are_put_together_and_found_as_before() {
    for set in of(recorded("people"), "sets") {
        let phone: Vec<_> = of(set, "phone").iter().map(phoned).collect();
        let contacts: Vec<_> = of(set, "contacts").iter().map(contact).collect();
        let all = gather(&phone, &contacts);
        let is_text = |it: &Someone| it.texted_at().map(Json::from);
        let reached = |it: &SearchContact| Json::from(contacts.iter().position(|one| one.id == it.id).unwrap() as i64);
        let written = all.iter().map(|it| {
            let reaches: Vec<_> = is_text(it).into_iter().chain(it.contacts.iter().map(|on| reached(on))).collect();
            let label = it.phoned.and_then(|it| it.label.clone());
            crate::json!([it.name, it.photo, it.number, label, it.is_friend, it.phoned.is_some(), reaches])
        });
        assert_eq!(written.collect::<Vec<_>>(), of(set, "all"));
        for it in of(set, "narrowed") {
            let narrowed: Vec<_> = (0..all.len()).filter(|at| is_among(&all[*at], text(&list(it)[0]))).collect();
            assert_eq!(narrowed, places(&list(it)[1]), "{it}");
        }
        for it in of(set, "answers") {
            let sought = Sought::new(text(&list(it)[0]));
            let is_all = text(&list(it)[0]).trim().is_empty();
            for (which, on_networks) in [(1, true), (2, false)] {
                let found: Vec<_> = (0..all.len()).filter(|at| is_all || sought.finds(&all[*at], on_networks)).collect();
                assert_eq!(found, places(&list(it)[which]), "{it}");
            }
            let found: Vec<_> = (0..contacts.len()).filter(|at| sought.finds_contact(&contacts[*at])).collect();
            assert_eq!(found, places(&list(it)[3]), "{it}");
        }
        let mut first = all.clone();
        friends_first(&mut first);
        let expected: Vec<_> = places(set.get("friendsFirst").unwrap()).into_iter().map(|at| all[at].clone()).collect();
        assert_eq!(first, expected);
    }
}

#[test]
fn numbers_are_read_as_before() {
    for it in of(recorded("people"), "keys") {
        assert_eq!(last_ten(list(it)[0].str().unwrap_or_default()), text(&list(it)[1]), "{it}");
    }
}

#[test]
fn those_who_can_be_mentioned_are_found_as_before() {
    for it in of(recorded("mentions"), "found") {
        let all: Vec<_> = of(it, "people").iter().map(list).collect();
        let member = |it: &&'static [Json]| SearchMember {
            id: text(&it[0]),
            name: text(&it[1]),
            username: it[2].str().unwrap_or_default(),
            is_here: is(&it[3]),
            last: int(&it[4]),
        };
        let all: Vec<_> = all.iter().map(member).collect();
        let found = members(it.get_str("q").unwrap(), &all, int(it.get("most").unwrap()) as usize);
        assert_eq!(found, places(it.get("found").unwrap()), "{it}");
    }
}

fn on(network: &str, id: &str, name: &str, number: &str) -> SearchContact {
    let number = (!number.is_empty()).then(|| number.into());
    SearchContact { network: network.into(), id: id.into(), name: name.into(), number, handle: Some(format!("@{id}")), photo: None }
}

fn at(address: &str, name: &str, is_friend: bool) -> SearchPhoned {
    SearchPhoned { address: address.into(), name: Some(name.into()), photo: None, label: None, is_friend }
}

#[test]
fn two_are_one_person_by_a_number_or_a_whole_name_that_is_nobody_elses() {
    let phone = [at("+1 555 123 0001", "Maya Chen", false), at("+1 555 123 0002", "Jo", false)];
    let contacts = [
        on("signal", "a", "M.", "5551230001"),
        on("telegram", "b", "maya  CHEN", ""),
        // One word is no whole name, and a second on one network is another person.
        on("signal", "c", "Jo", ""),
        on("telegram", "d", "Maya Chen", ""),
        // The number says it is someone else.
        on("slack", "e", "Maya Chen", "+447700900123"),
    ];
    let ids = |it: &Someone| it.contacts.iter().map(|on| on.id.clone()).collect::<Vec<_>>();
    let people = gather(&phone, &contacts[..3]);
    assert_eq!(people.iter().map(ids).collect::<Vec<_>>(), [vec!["b", "a"], vec![], vec!["c"]]);
    // With two of the name on Telegram neither is known to be her.
    let people = gather(&phone, &contacts);
    assert_eq!(people.iter().map(ids).collect::<Vec<_>>(), [vec!["a"], vec![], vec!["c"], vec!["b"], vec!["d"], vec!["e"]]);
}

#[test]
fn a_page_of_contacts_lists_friends_first_and_each_person_once() {
    let phone = [at("+15551230001", "Zoë Friend", true), at("+15551230002", "Al", false), at("@maya", "Maya", true)];
    let contacts = [on("slack", "al", "Alfred", "+15551230002"), on("slack", "bo", "Bo", "")];
    let friends = [at("@Maya", "Maya", true), at("@abe", "Abe’s", true)];
    let page = |whom, typed, on_phone: &[&str]| {
        super::super::people::page(&phone, &contacts, &friends, whom, typed, on_phone).iter().map(|it| it.name.to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(page("all", "", &[]), ["Abe’s", "Maya", "Zoë Friend", "Al", "Bo"]);
    assert_eq!(page("friends", "", &[]), ["Abe’s", "Maya", "Zoë Friend"]);
    // A friend by username is not in the phone, nor in what it finds.
    assert_eq!(page("phone", "", &[]), ["Zoë Friend", "Al"]);
    assert_eq!(page("slack", "", &[]), ["Al", "Bo"]);
    // The phone knows him by more than is shown here, and Slack by another name.
    assert_eq!(page("all", "alfred", &[]), ["Al"]);
    assert_eq!(page("phone", "alfred", &[]), [""; 0]);
    assert_eq!(page("phone", "al work", &["+15551230002"]), ["Al"]);
    assert_eq!(page("slack", "al work", &["+15551230002"]), [""; 0]);
    assert_eq!(page("slack", "@bo", &[]), ["Bo"]);
    assert_eq!(page("all", "abe's", &[]), ["Abe’s"]);
}

#[test]
fn no_contacts_are_too_odd_or_too_many() {
    let mut chance = Chance(2);
    let parts = ["Maya", " ", "Chen", "+1555123", "0001", "@", "٣", "İ", "🚀", ""];
    for _ in 0..300 {
        let phone: Vec<_> = (0..chance.below(8)).map(|_| at(&chance.text(&parts, 4), &chance.text(&parts, 4), chance.below(2) == 0)).collect();
        let network = |chance: &mut Chance| chance.one(&["signal", "slack", ""]).to_owned();
        let contacts: Vec<_> =
            (0..chance.below(12)).map(|_| on(&network(&mut chance), "x", &chance.text(&parts, 4), &chance.text(&parts, 4))).collect();
        let all = gather(&phone, &contacts);
        // Everyone is there, and nobody twice.
        assert_eq!(all.iter().map(|it| it.contacts.len()).sum::<usize>(), contacts.len());
        assert_eq!(all.iter().filter(|it| it.phoned.is_some()).count(), phone.len());
        let _ = page(&phone, &contacts, &phone, "all", &chance.text(&ODD, 3), &[]);
    }
    let many: Vec<_> = (0..20_000).map(|at| on("slack", &at.to_string(), "Maya Chen", "")).collect();
    assert_eq!(gather(&[], &many).len(), 20_000);
}

#[test]
fn sources_and_aliases_match_the_device_directory() {
    let plan = contact_request("   Jo ", "slack", true, true, vec!["telegram", "slack"], true);
    assert_eq!((plan.query.as_str(), plan.networks, plan.delay, plan.timeout, plan.phone), ("Jo", vec![1], 180, 8000, false));
    let reset = contact_request("", "slack", true, false, vec!["telegram"], false);
    assert_eq!((reset.filter.as_str(), reset.networks, reset.phone, reset.remember), ("all", vec![], true, true));
    let row = |address: &str, name: &str, label: &str| DirectoryPhone {
        address: Some(address.into()),
        name: Some(name.into()),
        photo: None,
        label: Some(label.into()),
    };
    let book = vec![row("+15551112222", "Jo", "Home"), row("@jo", "Alias", ""), row("+15551112222", "Jo", "Mobile")];
    let phone = contact_phone(book, vec![FriendReading { address: "+1 555 111 2222".into(), person: None }]);
    assert_eq!(phone.len(), 1);
    assert_eq!((phone[0].name.as_deref(), phone[0].label.as_deref(), phone[0].is_friend), (Some("Jo"), Some("Mobile"), true));
    let key = |network, workspace, id| ContactDirectoryKey { network, workspace: Some(workspace), id };
    let source = DirectorySource {
        source: "slack",
        hidden: vec!["gone"],
        local: 2,
        contacts: vec![key("slack", "a", "1"), key("slack", "b", "1"), key("slack", "a", "1"), key("slack", "a", "gone"), key("x", "a", "2")],
    };
    assert_eq!(contact_order(vec![source]), [2, 1]);
}
