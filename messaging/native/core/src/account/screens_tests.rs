use super::super::transfer::*;
use super::*;
use crate::calls::Outcome;
use crate::json::Json;
use crate::running::tests::Device;
use crate::wire::{In, Put, Take};

#[test]
fn read_names_numbers_and_status_as_recorded() {
    let cases = Json::read(include_str!("../../vectors/account_screens_v1.json")).unwrap();
    for case in cases.list().unwrap() {
        let row = case.list().unwrap();
        let text = row[1].str().unwrap();
        let expected = row[2].str();
        match row[0].str().unwrap() {
            "name" => assert_eq!(Some(profile::bare_name(text)), expected),
            "number" => assert_eq!(entry_number(text).as_deref(), expected),
            "status" => assert_eq!(entry_profile("", "", "", text, "").status, expected.unwrap()),
            _ => panic!(),
        }
    }
}

#[test]
fn a_backup_and_its_reminder() {
    assert_eq!(entry_password("123456789", None).as_deref(), Some("short"));
    assert_eq!(entry_password("12345678🍂", None), None);
    assert_eq!(entry_password("1234567890", Some("1234567891")).as_deref(), Some("different"));
    assert_eq!(entry_ask_words((0..12).rev().collect()), [9, 10, 11]);
    assert!(entry_ask_words(vec![0; 12]).is_empty());
    let words = vec!["news"; 12];
    assert!(entry_words_match(words.clone(), vec![1, 2, 3], vec!["News", "news ", " news"], true));
    assert!(!entry_words_match(words.clone(), vec![1, 1, 3], vec!["news"; 3], true));
    assert!(entry_words_match(words.clone(), (0..12).rev().collect(), words.clone(), false));
    assert!(!entry_words_match(words.clone(), vec![2; 12], words, false));
    let due = entry_remind_at(42);
    assert!(!entry_reminder(due - 1, &due.to_string(), true, false));
    assert!(entry_reminder(due, &due.to_string(), true, false));
    assert!(!entry_reminder(due, "", true, true));
    assert!(entry_may_contest(10 + DAY - 1, 10, true));
    assert!(!entry_may_contest(10 + DAY, 10, true));
}

#[test]
fn desk_setup_waits_for_a_named_account_and_an_unobstructed_window() {
    let due =
        EntrySetupState { kept: "due", computer: true, browser: false, named: true, ended: false, locked: false, in_call: false, current: true };
    assert_eq!(entry_setup(EntrySetupState { kept: "", ..due }), "due");
    assert_eq!(entry_setup(EntrySetupState { kept: "", browser: true, ..due }), "");
    assert_eq!(entry_setup(EntrySetupState { named: false, ..due }), "");
    assert_eq!(entry_setup(EntrySetupState { ended: true, ..due }), "");
    assert_eq!(entry_setup(EntrySetupState { locked: true, ..due }), "");
    assert_eq!(entry_setup(EntrySetupState { in_call: true, ..due }), "");
    assert_eq!(entry_setup(EntrySetupState { current: false, ..due }), "");
    assert_eq!(entry_setup(due), "show");
}

fn begin(d: &mut Device, page: EntryPage) -> EntryPageStep {
    d.turn(|c| entry_begin(c, 1, page, true, false, false))
}

fn advance(d: &mut Device, event: EntryEvent) -> EntryPageStep {
    let old = entry_page(&d.core, 1).unwrap();
    d.turn(|c| entry_advance(c, 1, old.ticket, event)).unwrap()
}

/// Recorded from the standalone welcome adapter at 237e126 using fake profiles and accounts.
#[test]
fn welcome_preserves_names_and_only_greets_the_account_just_made() {
    let cases = Json::read(include_str!("../../vectors/standalone_welcome_v1.json")).unwrap();
    for case in cases.list().unwrap() {
        let row = case.list().unwrap();
        let flag = |i: usize| row[i].bool().unwrap();
        let text = |i: usize| row[i].str().unwrap();
        match text(0) {
            "password" => {
                let browser = !flag(1);
                let attempt = entry_signup(WelcomeInput { typed: "maya", password_units: 10, referral: "", browser, store: false });
                assert_eq!(entry_ask_password(browser), flag(2));
                assert_eq!(attempt.password, text(3) == "password");
            }
            "name" => assert_eq!(entry_claimed_name(text(2), text(1)).as_deref(), row[3].str()),
            "callsign" => {
                let state = WelcomeCallsign { made: flag(1), ended: flag(2), signed_in: flag(3), username: row[4].str(), claimed: text(5) };
                assert_eq!(entry_callsign(state), flag(6));
            }
            "referral" => {
                let reply = entry_referral(row[1].bool(), Some("CODE".into()));
                assert_eq!(reply.accepted.as_deref(), row[2].str());
                assert_eq!(Some(reply.event), EntryEvent::named(text(3)));
            }
            _ => panic!("unknown welcome case"),
        }
    }
}

#[test]
fn welcome_validates_before_claiming_and_does_not_offer_store_referrals() {
    let input = WelcomeInput { typed: " @Maya ", password_units: 9, referral: "  Ab1 ", browser: true, store: false };
    let attempt = entry_signup(input.clone());
    assert_eq!(attempt.username.as_deref(), Some("maya"));
    assert!(attempt.password && attempt.short_password);
    assert_eq!(attempt.code.unwrap().accepted, "AB1");
    let invalid = entry_signup(WelcomeInput { typed: "ab", ..input });
    assert!(invalid.username.is_none() && !invalid.short_password);
    let phone = entry_signup(WelcomeInput { browser: false, store: true, ..input });
    assert!(!phone.password && !phone.short_password && phone.code.is_none());
    let browser = entry_signup(WelcomeInput { password_units: 10, referral: " ", ..input });
    assert!(browser.password && !browser.short_password && browser.code.is_none());

    let mut d = Device::new([]);
    d.turn(|c| entry_begin(c, 1, EntryPage::Welcome, browser.code.is_some(), browser.password, false));
    assert_eq!(advance(&mut d, EntryEvent::Submit).action, EntryAction::Claim);
    assert_eq!(advance(&mut d, EntryEvent::Claimed).action, EntryAction::Make);
    let done = advance(&mut d, EntryEvent::Created);
    assert_eq!((done.page, done.action), (EntryPage::Done, EntryAction::None));
}

#[test]
fn welcome_rejects_an_old_claim_and_finishes_even_if_creation_failed() {
    let mut d = Device::new([]);
    begin(&mut d, EntryPage::Welcome);
    let old = advance(&mut d, EntryEvent::Submit);
    d.turn(|c| entry_begin(c, 2, EntryPage::Credentials, false, false, false));
    assert!(d.turn(|c| entry_advance(c, 1, old.ticket, EntryEvent::Claimed)).is_none());
    assert_eq!(entry_page(&d.core, 2).unwrap().page, EntryPage::Credentials);
    d.turn(|c| entry_begin(c, 1, EntryPage::Welcome, false, false, false));
    advance(&mut d, EntryEvent::Submit);
    assert_eq!(advance(&mut d, EntryEvent::Claimed).action, EntryAction::Make);
    let done = advance(&mut d, EntryEvent::Failed);
    assert_eq!((done.page, done.action), (EntryPage::Done, EntryAction::None));
    assert_eq!(done.problem, "account");
}

#[test]
fn welcome_keeps_the_claim_when_the_referral_does_not_go() {
    use EntryAction as A;
    use EntryEvent as E;
    let mut d = Device::new([]);
    let first = begin(&mut d, EntryPage::Welcome);
    assert_eq!(advance(&mut d, E::Submit).action, A::Claim);
    assert!(d.turn(|c| entry_advance(c, 1, first.ticket, E::Claimed)).is_none());
    assert_eq!(advance(&mut d, E::Claimed).action, A::Refer);
    assert_eq!(advance(&mut d, E::Failed).action, A::Make);
    assert_eq!(advance(&mut d, E::Created).action, A::Remind);
}

#[test]
fn password_and_both_kinds_of_code_then_approval_or_back() {
    use EntryAction as A;
    use EntryEvent as E;
    use EntryPage as P;
    let mut d = Device::new([]);
    for auto in [false, true] {
        begin(&mut d, P::Credentials);
        assert_eq!(advance(&mut d, E::Submit).action, A::SignIn);
        if !auto {
            assert_eq!(advance(&mut d, E::NeedsNumber).page, P::PhoneNumber);
            assert_eq!(advance(&mut d, E::Submit).action, A::SendCode);
        }
        let sent = if auto { E::CodeAutomatic } else { E::CodeSent };
        let code = advance(&mut d, sent);
        assert_eq!((code.page, code.automatic), (P::VerifyCode, auto));
        assert_eq!(advance(&mut d, E::Resend).action, if auto { A::SignIn } else { A::SendCode });
        advance(&mut d, sent);
        assert_eq!(advance(&mut d, E::AskDevice).action, A::Ask);
        let asked = advance(&mut d, E::NeedsApproval);
        assert_eq!(asked.action, A::Wait);
        assert_eq!(advance(&mut d, E::Back).page, P::VerifyCode);
        assert!(d.turn(|c| entry_advance(c, 1, asked.ticket, E::Approved)).is_none());
        assert_eq!(advance(&mut d, E::Submit).action, A::Verify);
        advance(&mut d, E::NeedsApproval);
        assert_eq!(advance(&mut d, E::Approved).action, A::Ask);
        assert_eq!(advance(&mut d, E::Opened).action, A::CheckIdentity);
        assert_eq!(advance(&mut d, E::Different).page, P::DifferentIdentity);
        let last = advance(&mut d, E::Confirmed);
        assert_eq!(last.action, A::Finish);
        d.turn(|c| entry_closed(c, 1));
        assert!(d.turn(|c| entry_advance(c, 1, last.ticket, E::Restart)).is_none());
    }
}

#[test]
fn words_and_starting_over_take_different_routes() {
    use EntryAction as A;
    use EntryEvent as E;
    use EntryPage as P;
    let mut d = Device::new([]);
    begin(&mut d, P::Credentials);
    assert_eq!(advance(&mut d, E::ShowWords).page, P::RecoveryWords);
    assert_eq!(advance(&mut d, E::Submit).action, A::ReadWords);
    assert_eq!(advance(&mut d, E::NeedsPassword).page, P::NewPassword);
    assert_eq!(advance(&mut d, E::Submit).action, A::CheckIdentity);
    assert_eq!(advance(&mut d, E::Confirmed).action, A::Finish);
    assert_eq!(advance(&mut d, E::Restart).page, P::Restart);
    begin(&mut d, P::StartOver);
    assert_eq!(advance(&mut d, E::Submit).action, A::Authenticate);
    assert_eq!(advance(&mut d, E::PinRequired).page, P::CheckPin);
    assert_eq!(advance(&mut d, E::Submit).action, A::CheckPin);
    assert_eq!(advance(&mut d, E::PasswordRequired).page, P::CheckPassword);
    assert_eq!(advance(&mut d, E::Submit).action, A::CheckPassword);
    let words = advance(&mut d, E::Authenticated);
    assert_eq!(words.page, P::WriteWords);
    assert!(d.turn(|c| entry_advance(c, 1, words.ticket, E::Skip)).is_none());
    assert_eq!(advance(&mut d, E::Submit).page, P::CheckWords);
    assert_eq!(advance(&mut d, E::Back).page, P::WriteWords);
    assert_eq!(advance(&mut d, E::Submit).page, P::CheckWords);
    assert_eq!(advance(&mut d, E::Submit).page, P::NewPassword);
    assert_eq!(advance(&mut d, E::Submit).action, A::Replace);
    assert_eq!(advance(&mut d, E::Underway).page, P::Progress);
    d.turn(|c| entry_begin(c, 1, P::WriteWords, false, false, true));
    assert_eq!(advance(&mut d, E::Submit).action, A::BackedUp);
}

fn listen(d: &mut Device) {
    d.feed(1, |core, first, _, out| {
        if let Some(orders) = transfer_orders(core, first, 1) {
            orders.put(out);
        }
        Outcome::Done
    });
}

fn next(d: &mut Device, action: TransferAction) -> Vec<u8> {
    let seen = d.seen.remove(0);
    let orders = Vec::<TransferOrder>::take(&mut In::new(&seen.what)).unwrap();
    let order = &orders[0];
    assert_eq!(order.action, action);
    order.packet.to_vec()
}

fn join(d: &mut Device) {
    next(d, TransferAction::Join);
    d.turn(|c| transfer_joined(c, 1, true));
}

fn pass(from: &mut Device, to: &mut Device) {
    let packet = next(from, TransferAction::Say);
    to.turn(|c| transfer_packet(c, 1, &packet));
}

#[test]
fn compared_on_both_screens_and_received_only_once() {
    let mut new = Device::new([]);
    let mut phone = Device::new([]);
    listen(&mut new);
    listen(&mut phone);
    let words = words::Words::new();
    assert!(new.turn(|c| transfer_start(c, 1, "relay", None)));
    join(&mut new);
    let picture = new.turn(|c| transfer_picture(c, 1)).unwrap();
    assert_eq!(account_scan(&picture), "signin");
    assert!(phone.turn(|c| transfer_start(c, 1, "relay", Some(&picture))));
    join(&mut phone);
    assert!(!phone.turn(|c| transfer_confirm(c, 1, words.text())));
    pass(&mut phone, &mut new);
    pass(&mut new, &mut phone);
    let code = transfer_view(&new.core, 1).unwrap().digits.unwrap();
    assert_eq!(code.len(), 6);
    assert_eq!(transfer_view(&phone.core, 1).unwrap().digits, Some(code));
    assert!(phone.turn(|c| transfer_confirm(c, 1, words.text())));
    assert!(!phone.turn(|c| transfer_confirm(c, 1, words.text())));
    pass(&mut phone, &mut new);
    pass(&mut new, &mut phone);
    assert_eq!(transfer_view(&phone.core, 1).unwrap().phase, TransferPhase::Done);
    assert!(!transfer_view(&phone.core, 1).unwrap().take);
    assert!(transfer_view(&new.core, 1).unwrap().take);
    assert!(new.turn(|c| transfer_take(c, 1)).is_some_and(|got| got == words.text()));
    assert!(new.turn(|c| transfer_take(c, 1)).is_none());
}

#[test]
fn a_late_join_and_expiry() {
    let mut d = Device::new([]);
    listen(&mut d);
    assert!(d.turn(|c| transfer_start(c, 1, "relay", None)));
    assert!(d.turn(|c| transfer_start(c, 2, "relay", None)));
    join(&mut d);
    assert!(transfer_view(&d.core, 1).is_none());
    assert_eq!(transfer_view(&d.core, 2).unwrap().phase, TransferPhase::Starting);
    next(&mut d, TransferAction::Leave);
    assert!(d.seen.is_empty());
    d.turn(|c| transfer_joined(c, 2, true));
    assert_eq!(transfer_view(&d.core, 2).unwrap().phase, TransferPhase::Waiting);
    d.now += 120_000;
    assert!(d.turn(|c| transfer_picture(c, 2)).is_none());
    assert_eq!(transfer_view(&d.core, 2).unwrap().phase, TransferPhase::Expired);
}

#[test]
fn a_browser_and_a_computer_offer_different_ways_out() {
    let browser = account_options("web", false, false, true, true, false, false);
    assert!(browser.erase_on_exit && !browser.offers_erase && browser.update_backup);
    let computer = account_options("macos", false, true, false, true, false, false);
    assert!(computer.offers_erase && !computer.erase_on_exit);
    let paired = account_options("android", true, true, false, false, true, true);
    assert!(!paired.offers_erase && !paired.scan && !paired.show_address && !paired.show_username);
    assert_eq!(account_proof("devices", false, false, false), "check");
    assert_eq!(account_proof("devices", false, false, true), "list");
    assert_eq!(entry_chip(vec![0, 3], 3, true), "ignore");
    let mut d = Device::new([]);
    let first = begin(&mut d, EntryPage::SignOut);
    assert!(d.turn(|c| entry_advance(c, 1, first.ticket, EntryEvent::Submit)).is_none());
    assert_eq!(advance(&mut d, EntryEvent::Confirmed).action, EntryAction::SignOut);
    assert_eq!(advance(&mut d, EntryEvent::Restart).page, EntryPage::Restart);
}

#[test]
fn signup_profile_and_image_replay_the_released_sequence() {
    use SignupImage::*;
    let recorded = Json::read(include_str!("../../vectors/signup_import_v0166.json")).unwrap();
    let [profiles, photos] = recorded.list().unwrap() else { panic!() };
    for row in profiles.list().unwrap() {
        let [replies, chosen, count, waits] = row.list().unwrap() else { panic!() };
        let mut seen = vec![];
        let mut delays = vec![];
        let keep = loop {
            let next = entry_profile_read(seen.clone());
            let Some(delay) = next.wait else { break next.keep };
            if delay > 0 {
                delays.push(i64::from(delay));
            }
            seen.push(replies.list().unwrap()[seen.len()].bool());
        };
        assert_eq!(Json::from(delays), *waits);
        assert_eq!(keep.map(i64::from), chosen.int());
        assert_eq!(seen.len() as i64, count.int().unwrap());
    }
    for row in photos.list().unwrap() {
        let [path, url, local, order, expected] = row.list().unwrap() else { panic!() };
        let mut tried = None;
        let mut size = None;
        let mut steps = vec![];
        let got = loop {
            let next = entry_picture(path.str(), url.str(), tried, size);
            tried = Some(next);
            assert!(steps.len() <= 2);
            match next {
                Local => {
                    steps.push("local");
                    size = local.int();
                }
                Remote => {
                    steps.push("remote");
                    size = Some(2);
                }
                Decode => break size,
                Omit => break None,
            }
        };
        assert_eq!(Json::from(steps), *order);
        assert_eq!(got, expected.int());
    }
}

#[test]
fn reminder_accepts_the_released_preference_format() {
    let recorded = Json::read(include_str!("../../vectors/review_choices.json")).unwrap();
    for case in recorded.get("choices").unwrap().list().unwrap() {
        let [at, due, ..] = case.list().unwrap() else { panic!() };
        assert_eq!(Some(entry_reminder(99, at.str().unwrap(), true, false)), due.bool());
    }
}
