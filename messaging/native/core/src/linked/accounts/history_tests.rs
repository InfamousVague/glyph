//! Only synthetic messages, in private temporary folders. No running helpers.
use super::*;
use crate::database::Database;
use crate::json;
use crate::linked::database::Shelved;
use std::fs;
use std::path::PathBuf;

mod left_behind;

const BEFORE: &str = r#"{"chats":{"t":{},"gone":{}},"messages":{"t":[{"id":"1","ts":1,"from":"a","text":"one"}],"gone":[{"id":"2","ts":2,"text":"two"}]},"names":{},"numbers":{},"groups":[]}"#;

struct Home(PathBuf);
impl Home {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("linked-history-{:x}", u128::from_le_bytes(crate::crypto::random())));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn file(&self) -> String {
        self.0.join("chats.json").to_str().unwrap().into()
    }
    fn using(&self, service: LinkedService, db: Option<&Database>, now: i64) -> Running {
        let shelf: Box<dyn Shelf> = match db {
            Some(it) => Box::new(Shelved(it.clone(), service.id())),
            None => Box::<Memory>::default(),
        };
        let helper = Spoken::of(Account::on(service, shelf), None, false);
        let mut it = Running::on(helper, Some(&self.file()));
        it.read_old(now);
        it
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn database() -> Database {
    Database::open(None, 0, false).unwrap()
}
fn new_message(it: &mut Running, id: &str, at: i64) {
    it.account_mut().heard(at, &json!({"ev":"message","chat":"t","id":id,"ts":at,"from":"a","text":id}));
    it.account_mut().commit();
}
fn words(it: &Running, chat: &str) -> Vec<String> {
    it.account().messages(chat).into_iter().map(|it| it.text).collect()
}

#[test]
fn pairing_then_unpairing_keeps_changes_in_both_directions() {
    for service in [LinkedService::Signal, LinkedService::WhatsApp, LinkedService::Messenger] {
        let (home, own, paired) = (Home::new(), database(), database());
        fs::write(home.file(), BEFORE).unwrap();
        home.using(service, Some(&own), 10).account_mut().commit();
        let mut other = home.using(service, Some(&paired), 20);
        new_message(&mut other, "three", 30);
        other.keep_old(40);
        other.account_mut().commit();
        let mut back = home.using(service, Some(&own), 50);
        assert_eq!(words(&back, "t"), ["one", "three"], "{service:?}");
        new_message(&mut back, "four", 60);
        back.keep_old(70);
        back.account_mut().commit();
        assert_eq!(words(&home.using(service, Some(&paired), 80), "t"), ["one", "three", "four"]);
    }
}

#[test]
fn deleting_and_signing_out_follow_a_change_of_database() {
    let service = LinkedService::Signal;
    let (home, own, paired) = (Home::new(), database(), database());
    fs::write(home.file(), BEFORE).unwrap();
    home.using(service, Some(&own), 10).account_mut().commit();
    let mut other = home.using(service, Some(&paired), 20);
    other.account_mut().heard(30, &json!({"ev":"gone","chat":"gone"}));
    other.keep_old(40);
    other.account_mut().commit();
    let mut back = home.using(service, Some(&own), 50);
    assert!(words(&back, "gone").is_empty());
    assert_eq!(words(&back, "t"), ["one"]);
    back.helper.sign_out(60);
    back.keep_old(60);
    back.account_mut().commit();
    assert!(home.using(service, Some(&paired), 70).account().chats.is_empty());
}

#[test]
fn rewriting_in_the_old_app_keeps_unexported_rows_and_honours_deletions() {
    for service in [LinkedService::Signal, LinkedService::WhatsApp] {
        let (home, db) = (Home::new(), database());
        fs::write(home.file(), BEFORE).unwrap();
        let mut it = home.using(service, Some(&db), 10);
        new_message(&mut it, "three", 30);
        // The old writer saw only the first two rows. It updated one, deleted one chat and added a row.
        fs::write(home.file(),r#"{"chats":{"t":{}},"messages":{"t":[{"id":"1","ts":1,"from":"a","text":"changed"},{"id":"4","ts":40,"text":"four"}]},"names":{},"numbers":{},"groups":[]}"#).unwrap();
        let mut back = home.using(service, Some(&db), 50);
        assert_eq!(words(&back, "t"), ["changed", "three", "four"], "{service:?}");
        assert!(words(&back, "gone").is_empty());
        back.account_mut().commit();
        assert_eq!(words(&home.using(service, Some(&db), 60), "t"), ["changed", "three", "four"]);
    }
}

#[test]
fn a_run_without_the_database_preserves_new_messages_on_both_sides() {
    let service = LinkedService::WhatsApp;
    let (home, db) = (Home::new(), database());
    fs::write(home.file(), BEFORE).unwrap();
    new_message(&mut home.using(service, Some(&db), 10), "three", 30);
    let mut fallback = home.using(service, None, 40);
    new_message(&mut fallback, "four", 50);
    fallback.keep_old(60);
    assert_eq!(words(&home.using(service, Some(&db), 70), "t"), ["one", "three", "four"]);
}

#[test]
fn a_failed_read_prevents_writes_until_reopened() {
    let (home, db) = (Home::new(), database());
    // Opening a directory as a file gives an I/O error even as an administrator.
    fs::create_dir(home.file()).unwrap();
    let mut it = home.using(LinkedService::Signal, Some(&db), 10);
    fs::remove_dir(home.file()).unwrap();
    fs::write(home.file(), BEFORE).unwrap();
    new_message(&mut it, "three", 30);
    it.keep_old(40);
    assert_eq!(fs::read_to_string(home.file()).unwrap(), BEFORE);
    assert_eq!(words(&home.using(LinkedService::Signal, Some(&db), 50), "t"), ["one", "three"]);
}

#[test]
fn damaged_bytes_are_put_aside_before_writing_anything() {
    for damaged in [b"{".as_slice(), &[255], b"[]", b"", br#"{"messages":true}"#] {
        let (home, db) = (Home::new(), database());
        fs::write(home.file(), damaged).unwrap();
        let mut it = home.using(LinkedService::Signal, Some(&db), 10);
        new_message(&mut it, "three", 30);
        it.keep_old(40);
        assert_eq!(fs::read(home.0.join("chats.json.unreadable-10")).unwrap(), damaged);
        assert!(fs::read_to_string(home.file()).unwrap().contains("three"));
    }
}

#[test]
fn matrix_rows_are_durable_when_the_old_file_goes() {
    let home = Home::new();
    let path = home.0.join("chats.db");
    let db = || Database::open(Some(&path), 0, false).unwrap();
    fs::write(
        home.file(),
        r#"{"me":"@me:x","rooms":{"!a":{"id":"!a","title":"Den"}},"messages":{"!a":[{"id":"$1","from":"@jo:x","text":"one","ts":1}]}}"#,
    )
    .unwrap();
    {
        let it = home.using(LinkedService::Matrix, Some(&db()), 10);
        assert_eq!(words(&it, "!a"), ["one"]);
        assert!(!home.0.join("chats.json").exists());
        // Stop here, before the normal end-of-turn commit.
    }
    assert_eq!(words(&home.using(LinkedService::Matrix, Some(&db()), 20), "!a"), ["one"]);
}

#[test]
fn a_delayed_message_is_new_even_if_the_senders_clock_is_behind() {
    let (home, db) = (Home::new(), database());
    let service = LinkedService::Signal;
    fs::write(home.file(), BEFORE).unwrap();
    new_message(&mut home.using(service, Some(&db), 10), "late", 5);
    fs::write(home.file(), BEFORE).unwrap();
    assert_eq!(words(&home.using(service, Some(&db), 20), "t"), ["one", "late"]);
}

#[test]
fn signing_out_and_linking_another_account_discards_even_unexported_rows() {
    let (home, own, paired) = (Home::new(), database(), database());
    let service = LinkedService::WhatsApp;
    fs::write(home.file(), BEFORE).unwrap();
    new_message(&mut home.using(service, Some(&own), 10), "private", 20);
    let mut other = home.using(service, Some(&paired), 30);
    other.helper.sign_out(40);
    other.keep_old(40);
    new_message(&mut other, "new", 50);
    other.keep_old(60);
    other.account_mut().commit();
    assert_eq!(words(&home.using(service, Some(&own), 70), "t"), ["new"]);
}

#[test]
fn an_old_rewrite_then_a_fallback_run_does_not_mean_a_different_account() {
    for temporary in [true, false] {
        let (home, own, other) = (Home::new(), database(), database());
        let service = LinkedService::WhatsApp;
        let mut first = home.using(service, Some(&own), 10);
        new_message(&mut first, "one", 11);
        first.keep_old(20);
        new_message(&mut first, "pending", 30);
        // The old version does not preserve the mark when it saves. Another run then takes the
        // file in without the original database, either in memory or in a new database.
        fs::write(home.file(), r#"{"chats":{"t":{}},"messages":{"t":[{"id":"one","ts":11,"text":"one"},{"id":"old","ts":40,"text":"old"}]}}"#)
            .unwrap();
        let mut second = home.using(service, (!temporary).then_some(&other), 50);
        new_message(&mut second, "other", 60);
        second.keep_old(70);
        second.account_mut().commit();
        assert_eq!(words(&home.using(service, Some(&own), 80), "t"), ["one", "pending", "old", "other"]);
    }
}

#[test]
fn a_damaged_file_with_our_mark_is_still_put_aside() {
    let (home, db) = (Home::new(), database());
    let service = LinkedService::Signal;
    fs::write(home.file(), BEFORE).unwrap();
    home.using(service, Some(&db), 10).account_mut().commit();
    let mut damaged = fs::read_to_string(home.file()).unwrap();
    damaged.truncate(damaged.find("\"chats\"").unwrap());
    damaged.push_str("\"chats\":{},\"messages\":false}");
    fs::write(home.file(), &damaged).unwrap();
    let it = home.using(service, Some(&db), 20);
    assert_eq!(words(&it, "t"), ["one"]);
    assert_eq!(fs::read_to_string(home.0.join("chats.json.unreadable-20")).unwrap(), damaged);
}

#[test]
fn durable_copy_a_database_id_alone_does_not_mean_the_account_was_imported() {
    let (home, db) = (Home::new(), database());
    let service = LinkedService::WhatsApp;
    let shelf = Shelved(db.clone(), service.id());
    let id = shelf.database_id().unwrap();
    db.commit();
    assert!(shelf.note(crate::linked::carry::READ).is_none());
    fs::write(home.file(), format!(r#"{{"core":1,"db":"{id}",{}"#, &BEFORE[1..])).unwrap();
    let it = home.using(service, Some(&db), 10);
    assert_eq!(words(&it, "t"), ["one"]);
    assert!(shelf.note(crate::linked::carry::READ).is_some());
}

#[test]
fn durable_copy_the_main_database_has_the_rows_before_the_old_form_is_retired() {
    let matrix = r#"{"me":"@me:x","rooms":{"!a":{"id":"!a","title":"Den"}},"messages":{"!a":[{"id":"$1","from":"@jo:x","text":"one","ts":1}]}}"#;
    for (service, input, chat) in
        [(LinkedService::Signal, BEFORE, "t"), (LinkedService::WhatsApp, BEFORE, "t"), (LinkedService::Matrix, matrix, "!a")]
    {
        let home = Home::new();
        let path = home.0.join("chats.db");
        let db = Database::open(Some(&path), 0, false).unwrap();
        // The same database already holds another account and a database-wide id.
        Shelved(db.clone(), "other").database_id();
        db.empty_log();
        db.commit();
        fs::write(home.file(), input).unwrap();
        let imported = home.using(service, Some(&db), 10);
        assert_eq!(words(&imported, chat), ["one"]);
        if service == LinkedService::Matrix {
            assert!(!home.0.join("chats.json").exists());
        } else {
            assert!(fs::read_to_string(home.file()).unwrap().starts_with(r#"{"core":1,"#));
        }
        // Keep the original connection open. Closing it would checkpoint the log for us.
        let snapshot = home.0.join("main-only.db");
        fs::copy(&path, &snapshot).unwrap();
        let persisted = Database::open(Some(&snapshot), 0, false).unwrap();
        let rows = Shelved(persisted, service.id()).messages(chat);
        assert_eq!(rows.len(), 1, "{service:?}");
    }
}

#[test]
fn durable_copy_a_blocked_checkpoint_leaves_the_import_source_intact_until_retry() {
    use crate::database::tests::ROOM;
    let home = Home::new();
    let db = Database::open(Some(&home.0.join("chats.db")), 0, false).unwrap();
    fs::write(home.file(), BEFORE).unwrap();
    ROOM.set(Some(0));
    let mut it = home.using(LinkedService::Signal, Some(&db), 10);
    ROOM.set(None);
    assert_eq!(fs::read_to_string(home.file()).unwrap(), BEFORE);
    assert!(it.copy.dirty);
    it.keep_old(20);
    assert!(!it.copy.dirty);
    assert!(fs::read_to_string(home.file()).unwrap().starts_with(r#"{"core":1,"#));
    assert_eq!(words(&it, "t"), ["one"]);
}

#[test]
fn linked_owner_replay_after_quarantine_preserves_both_databases() {
    for service in [LinkedService::Signal, LinkedService::WhatsApp] {
        for temporary in [false, true] {
            let home = Home::new();
            let database = |name: &str| Database::open(Some(&home.0.join(name)), 0, false).unwrap();
            fs::write(home.file(), BEFORE).unwrap();
            {
                let mut first = home.using(service, Some(&database("first")), 10);
                first.account_mut().is_of("one");
                new_message(&mut first, "pending", 20);
            }
            fs::write(home.file(), b"{").unwrap();
            {
                let other = (!temporary).then(|| database("other"));
                let mut fallback = home.using(service, other.as_ref(), 30);
                assert_eq!(fs::read(home.0.join("chats.json.unreadable-30")).unwrap(), b"{");
                fallback.account_mut().heard(31, &json!({"ev":"linked","me":"one"}));
                new_message(&mut fallback, "other", 40);
                fallback.keep_old(50);
                fallback.account_mut().commit();
                let copy = fs::read_to_string(home.file()).unwrap();
                let record = Json::read(&copy).unwrap();
                assert!(record.get("history").is_none());
                assert_eq!(record.get("recovery"), Some(&Json::Bool(true)));
            }
            {
                let mut back = home.using(service, Some(&database("first")), 60);
                back.account_mut().heard(61, &json!({"ev":"linked","me":"one"}));
                assert_eq!(words(&back, "t"), ["one", "pending", "other"]);
                assert_eq!(words(&back, "gone"), ["two"]);
                back.keep_old(70);
                back.account_mut().commit();
                let copy = fs::read_to_string(home.file()).unwrap();
                assert!(Json::read(&copy).unwrap().get("recovery").is_none());
            }
            let mut again = home.using(service, Some(&database("other")), 80);
            again.account_mut().heard(81, &json!({"ev":"linked","me":"one"}));
            assert_eq!(words(&again, "t"), ["one", "pending", "other"]);
            assert_eq!(words(&again, "gone"), ["two"]);
        }
    }
}

#[test]
fn linked_owner_replay_after_a_released_rewrite_waits_for_confirmation() {
    for service in [LinkedService::Signal, LinkedService::WhatsApp] {
        for same in [false, true] {
            let home = Home::new();
            let database = || Database::open(Some(&home.0.join("chat.db")), 0, false).unwrap();
            fs::write(home.file(), BEFORE).unwrap();
            {
                let mut first = home.using(service, Some(&database()), 10);
                first.account_mut().is_of("one");
                first.account_mut().heard(11, &json!({"ev":"name","id":"p","name":"previous","contact":true}));
                new_message(&mut first, "pending", 20);
            }
            // The released writer saved no login or account data in its file.
            let old = r#"{"chats":{"t":{}},"messages":{"t":[{"id":"42","ts":42,"text":"released"}]},"names":{},"groups":[]}"#;
            fs::write(home.file(), old).unwrap();
            {
                let mut back = home.using(service, Some(&database()), 50);
                back.account_mut().commit();
                let copy = fs::read_to_string(home.file()).unwrap();
                assert!(!copy.contains("pending") && !copy.contains("previous"));
                assert_eq!(words(&back, "t"), ["released"]);
                assert!(back.account().me.is_none());
                assert!(back.account().shelf.note("me").is_none());
            }
            // Stop after import. The helper identifies this account only at the next start.
            let user = if same { "one" } else { "two" };
            let expected = if same { vec!["pending", "released"] } else { vec!["released"] };
            {
                let mut it = home.using(service, Some(&database()), 60);
                assert_eq!(words(&it, "t"), ["released"]);
                it.account_mut().heard(61, &json!({"ev":"linked","me":user}));
                assert_eq!(words(&it, "t"), expected);
                assert!(words(&it, "gone").is_empty());
                assert_eq!(it.account().me.as_deref(), Some(user));
                it.keep_old(70);
                it.account_mut().commit();
                let copy = fs::read_to_string(home.file()).unwrap();
                assert_eq!(copy.contains("pending"), same);
                assert_eq!(copy.contains("previous"), same);
            }
            let mut after = home.using(service, Some(&database()), 80);
            after.account_mut().heard(81, &json!({"ev":"linked","me":user}));
            assert_eq!(words(&after, "t"), expected);
            assert!(after.account().shelf.note("waiting for owner").is_none());
            assert_eq!(after.account().contacts.contains("p"), same);
        }
    }
}

#[test]
fn linked_owner_replay_is_cancelled_by_sign_out_or_a_confirmed_change() {
    for sign_out in [false, true] {
        let (home, db) = (Home::new(), database());
        let service = LinkedService::Signal;
        fs::write(home.file(), b"{").unwrap();
        let mut it = home.using(service, Some(&db), 10);
        it.account_mut().is_of("one");
        new_message(&mut it, "earlier", 20);
        it.keep_old(30);
        let copy = fs::read_to_string(home.file()).unwrap();
        assert_eq!(Json::read(&copy).unwrap().get("recovery"), Some(&Json::Bool(true)));
        if sign_out {
            it.helper.sign_out(40);
        } else {
            it.account_mut().heard(40, &json!({"ev":"linked","me":"two"}));
            new_message(&mut it, "next", 50);
        }
        it.keep_old(60);
        it.account_mut().commit();
        let copy = fs::read_to_string(home.file()).unwrap();
        assert!(!copy.contains("earlier"));
        assert!(Json::read(&copy).unwrap().get("recovery").is_none());
    }
}

#[test]
fn linked_owner_replay_after_a_stop_before_the_first_recovery_copy() {
    let (home, db) = (Home::new(), database());
    let service = LinkedService::WhatsApp;
    fs::write(home.file(), BEFORE).unwrap();
    home.using(service, Some(&db), 10).account_mut().commit();
    fs::write(home.file(), b"{").unwrap();
    drop(home.using(service, None, 20));
    assert!(!home.0.join("chats.json").exists());
    let mut next = home.using(service, None, 30);
    new_message(&mut next, "other", 40);
    next.keep_old(50);
    let back = home.using(service, Some(&db), 60);
    assert_eq!(words(&back, "t"), ["one", "other"]);
    assert_eq!(words(&back, "gone"), ["two"]);
}

#[test]
fn linked_owner_replay_treats_a_false_recovery_flag_as_a_regular_rewrite() {
    let (home, db) = (Home::new(), database());
    let service = LinkedService::Signal;
    fs::write(home.file(), BEFORE).unwrap();
    new_message(&mut home.using(service, Some(&db), 10), "pending", 20);
    fs::write(home.file(), r#"{"chats":{"t":{}},"messages":{},"recovery":false}"#).unwrap();
    let it = home.using(service, Some(&db), 30);
    assert_eq!(words(&it, "t"), ["pending"]);
    assert!(words(&it, "gone").is_empty());
}

#[test]
fn linked_owner_replay_signing_out_before_confirmation_drops_the_waiting_rows() {
    let (home, db) = (Home::new(), database());
    let service = LinkedService::Signal;
    fs::write(home.file(), BEFORE).unwrap();
    let mut it = home.using(service, Some(&db), 10);
    it.account_mut().is_of("one");
    new_message(&mut it, "pending", 20);
    fs::write(home.file(), BEFORE).unwrap();
    let mut back = home.using(service, Some(&db), 30);
    assert_eq!(words(&back, "t"), ["one"]);
    back.helper.sign_out(40);
    back.keep_old(50);
    back.account_mut().commit();
    let mut again = home.using(service, Some(&db), 60);
    again.account_mut().heard(61, &json!({"ev":"linked","me":"one"}));
    assert!(words(&again, "t").is_empty());
    assert!(again.account().shelf.note("waiting for owner").is_none());
}
