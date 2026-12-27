//! Temporary, synthetic accounts only. No live helper is started.
use super::*;

fn open_history(home: &Home, db: Option<&Database>, service: LinkedService, now: i64) -> Core {
    let mut core = Core::default();
    core.database = db.cloned();
    core.now = now;
    linked_begin(&mut core, service, Some(&home.file()), vec![], vec![], false, None).unwrap();
    core
}

#[test]
fn sign_out_replaces_a_copy_that_failed_to_open_without_exporting_over_it_first() {
    for durable in [true, false] {
        for service in [LinkedService::Signal, LinkedService::WhatsApp, LinkedService::Matrix] {
            let (home, db) = (Home::new(), database());
            fs::create_dir(home.file()).unwrap();
            let mut core = open_history(&home, durable.then_some(&db), service, 10);
            fs::remove_dir(home.file()).unwrap();
            fs::write(home.file(), BEFORE).unwrap();
            linked_keep_old_form(&mut core, 0);
            assert_eq!(fs::read_to_string(home.file()).unwrap(), BEFORE);
            linked_sign_out(&mut core, service, 1);
            core.linked.commit();
            if service == LinkedService::Matrix {
                assert!(!home.0.join("chats.json").exists());
            } else {
                let body = Json::read(&fs::read_to_string(home.file()).unwrap()).unwrap();
                for key in ["chats", "messages"] {
                    assert_eq!(body.get(key), Some(&json!({})), "{service:?}");
                }
                assert!(home.using(service, Some(&database()), 30).account().chats.is_empty());
            }
        }
    }
}

#[test]
fn recover_a_missing_or_damaged_export_without_a_new_message() {
    for missing in [true, false] {
        let (home, db) = (Home::new(), database());
        let service = LinkedService::Signal;
        fs::write(home.file(), BEFORE).unwrap();
        home.using(service, Some(&db), 10).account_mut().commit();
        if missing {
            fs::remove_file(home.file()).unwrap();
        } else {
            fs::write(home.file(), b"{").unwrap();
        }
        let mut core = open_history(&home, Some(&db), service, 20);
        linked_keep_old_form(&mut core, crate::time::HOUR);
        core.linked.commit();
        assert!(fs::read_to_string(home.file()).unwrap().contains("one"));
        assert_eq!(words(&home.using(service, Some(&database()), 30), "t"), ["one"]);
        if !missing {
            assert_eq!(fs::read(home.0.join("chats.json.unreadable-20")).unwrap(), b"{");
        }
    }
}

#[test]
fn edits_wait_until_the_next_open_if_the_original_cannot_be_read() {
    let (home, db) = (Home::new(), database());
    let service = LinkedService::WhatsApp;
    fs::write(home.file(), BEFORE).unwrap();
    home.using(service, Some(&db), 10).account_mut().commit();
    let saved = fs::read_to_string(home.file()).unwrap();
    fs::remove_file(home.file()).unwrap();
    fs::create_dir(home.file()).unwrap();
    {
        let mut core = open_history(&home, Some(&db), service, 20);
        fs::remove_dir(home.file()).unwrap();
        fs::write(home.file(), &saved).unwrap();
        let it = core.linked.of(service).unwrap();
        new_message(it, "third", 25);
        it.edited();
        it.account_mut().commit();
        linked_keep_old_form(&mut core, 0);
        assert_eq!(fs::read_to_string(home.file()).unwrap(), saved);
    }
    let mut core = open_history(&home, Some(&db), service, 30);
    linked_keep_old_form(&mut core, 0);
    assert_eq!(words(&home.using(service, Some(&database()), 40), "t"), ["one", "third"]);
}

#[test]
fn a_local_sign_out_removes_interrupted_and_set_aside_copies_too() {
    let home = Home::new();
    let service = LinkedService::Signal;
    fs::write(home.file(), b"{").unwrap();
    let copies = ["chats.json.unreadable-5", "chats.json.new", "chats.json.tmp", "chats.json.912345.tmp"];
    for name in copies {
        fs::write(home.0.join(name), BEFORE).unwrap();
    }
    let unrelated = home.0.join("chats.json.unreadable-notes");
    fs::write(&unrelated, "keep").unwrap();
    let mut core = open_history(&home, None, service, 10);
    let aside = home.0.join("chats.json.unreadable-10");
    assert!(aside.exists());
    linked_sign_out(&mut core, service, 1);
    assert!(!aside.exists());
    for name in copies {
        assert!(!home.0.join(name).exists(), "{name}");
    }
    assert_eq!(fs::read_to_string(unrelated).unwrap(), "keep");
}
