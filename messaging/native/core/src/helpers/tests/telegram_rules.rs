//! What must hold of Telegram, a rule at a time.
use super::content;
use super::telegram::{LinkedClient, LinkedCodeWay, LinkedRough, LinkedSeen, LinkedStep, Telegram, group, permissions};
use super::*;

fn waits(state: &str) -> Json {
    json!({"@type": "updateAuthorizationState", "authorization_state": json!({"@type": format!("authorizationState{state}")})})
}
fn waits_with(state: &str, key: &str, one: Json) -> Json {
    json!({"@type": "updateAuthorizationState", "authorization_state": with(json!({"@type": format!("authorizationState{state}")}), key, one)})
}
fn ok() -> Json {
    json!({"@type": "ok"})
}
fn client() -> Play<Telegram> {
    let made = |it: &str| it.to_owned();
    let client = LinkedClient {
        folder: made("/kept"),
        api_id: 1,
        api_hash: made("made-up"),
        device: String::new(),
        system: String::new(),
        app: String::new(),
    };
    Play::new(Telegram::new(Some(client)), LinkedService::Telegram, "")
}
/// One that waits for a number.
fn signing() -> Play<Telegram> {
    let mut on = client();
    begins(&mut on);
    on
}
fn begins(on: &mut Play<Telegram>) {
    on.it.started(on.now, None);
    on.does("getAuthorizationState", waits("WaitTdlibParameters").get("authorization_state").cloned().unwrap());
    on.says(waits("WaitTdlibParameters"));
    on.does("setTdlibParameters", ok());
    on.says(waits("WaitPhoneNumber"));
}
/// One that is signed in, with a chat with Jo, a group and a channel.
fn telegram() -> Play<Telegram> {
    let mut on = signing();
    on.says(waits("Ready"));
    on.does("getMe", json!({"@type": "user", "id": 1, "first_name": "Mara"}));
    let user = json!({"@type": "user", "id": 11, "first_name": "Jo", "type": json!({"@type": "userTypeRegular"}), "is_contact": true});
    on.says(json!({"@type": "updateUser", "user": user}));
    let positions = || json!([json!({"list": json!({"@type": "chatListMain"}), "order": "9"})]);
    for (id, title, kind) in [
        (11, "Jo", json!({"@type": "chatTypePrivate", "user_id": 11})),
        (-5, "The group", json!({"@type": "chatTypeSupergroup", "supergroup_id": 5})),
        (-6, "The channel", json!({"@type": "chatTypeSupergroup", "supergroup_id": 6, "is_channel": true})),
    ] {
        on.says(json!({"@type": "updateNewChat", "chat": json!({"id": id, "title": title, "type": kind, "positions": positions()})}));
    }
    on.hear().clear();
    on
}
fn text(id: i64, chat: i64, from: i64, text: &str) -> Json {
    let words = json!({"@type": "messageText", "text": json!({"@type": "formattedText", "text": text})});
    json!({
        "@type": "message", "id": id, "chat_id": chat, "is_outgoing": from == 1, "date": NOW / 1000 + id, "content": words,
        "sender_id": json!({"@type": "messageSenderUser", "user_id": from}),
    })
}
fn new(message: Json) -> Json {
    json!({"@type": "updateNewMessage", "message": message})
}

/// The private directory row from v0.16.6 Telegram.directContact. A secret
/// chat carrying the very same user id must not become another direct contact.
#[test]
fn only_a_private_chat_names_a_directory_contact() {
    let mut on = telegram();
    for (id, kind) in [(60, "chatTypePrivate"), (61, "chatTypeSecret"), (63, "chatTypeBasicGroup")] {
        let chat = json!({"id": id, "title": "Chat", "type": json!({"@type": kind, "user_id": 42})});
        on.says(json!({"@type": "updateNewChat", "chat": chat}));
    }
    assert_eq!(on.it.network.direct_user("60").as_deref(), Some("42"));
    for id in ["61", "63", "64"] {
        assert!(on.it.network.direct_user(id).is_none());
    }
}

// --- signing in and out

#[test]
fn a_sign_in_goes_a_step_at_a_time_and_says_what_is_wrong_with_each() {
    let mut on = signing();
    assert_eq!((on.it.network.step, on.it.signing.is_some()), (Some(LinkedStep::Phone), true));
    on.it.send_phone(NOW, " +15550100 ");
    assert_eq!(on.refuses("setAuthenticationPhoneNumber", "PHONE_NUMBER_INVALID"), json!({"phone_number": "+15550100"}));
    assert_eq!(on.it.trouble, Some(LinkedTrouble::NoNumber));
    let info = json!({"phone_number": "15550100", "type": json!({"@type": "authenticationCodeTypeSmsWord"})});
    on.says(waits_with("WaitCode", "code_info", info));
    assert_eq!((on.it.network.step, on.it.network.code_by), (Some(LinkedStep::Code), Some(LinkedCodeWay::Text)));
    on.it.send_code(NOW, " 11111 ");
    assert_eq!(on.refuses("checkAuthenticationCode", "PHONE_CODE_INVALID"), json!({"code": "11111"}));
    assert_eq!(on.it.trouble, Some(LinkedTrouble::WrongCode));
    on.says(waits_with("WaitPassword", "password_hint", " a hint ".into()));
    assert_eq!((on.it.network.step, on.it.network.hint.as_str()), (Some(LinkedStep::Password), "a hint"));
    // A password is taken as it was typed, with the gaps around it.
    on.it.send_password(NOW, " made up ");
    assert_eq!(on.refuses("checkAuthenticationPassword", "PASSWORD_HASH_INVALID"), json!({"password": " made up "}));
    assert_eq!((on.it.trouble, on.it.account.trouble.as_deref()), (Some(LinkedTrouble::WrongPassword), Some("PASSWORD_HASH_INVALID")));
    on.it.send_password(NOW, "made up");
    assert_eq!(on.it.trouble, None);
    on.does("checkAuthenticationPassword", ok());
    on.says(waits("Ready"));
    assert!(on.it.account.is_ready() && on.it.signing.is_none() && on.it.network.step.is_none());
}

#[test]
fn each_word_of_telegram_s_for_a_failure_is_known() {
    let of = |words: &str| LinkedTrouble::of_telegram(words);
    assert_eq!(
        ["PHONE_CODE_EXPIRED", "PHONE_NUMBER_BANNED", "API_ID_INVALID"].map(of),
        [Some(LinkedTrouble::RanOut), Some(LinkedTrouble::Barred), Some(LinkedTrouble::WrongApp)]
    );
    assert_eq!(["Too Many Requests: retry after 5", "FLOOD_WAIT_5"].map(of), [Some(LinkedTrouble::Wait); 2]);
    assert_eq!(of("anything else"), None);
}

#[test]
fn after_a_login_link_a_number_waits_for_another_client() {
    let mut on = signing();
    on.it.ask_link(NOW);
    on.does("requestQrCodeAuthentication", ok());
    on.says(waits_with("WaitOtherDeviceConfirmation", "link", "tg://login?token=made-up".into()));
    assert_eq!(on.it.signing.as_ref().unwrap().link, "tg://login?token=made-up");
    on.it.ask_link(NOW);
    on.it.send_phone(NOW, "+15550100");
    assert_eq!(on.ops(), ["destroy"]);
    on.does("destroy", ok());
    on.says(waits("LoggingOut"));
    assert!(!on.it.network.is_closed);
    on.says(waits("Closed"));
    // What the library says of the client that is no more is for nothing, and so is what is asked of it.
    on.it.send_code(NOW, "11111");
    assert!(on.it.network.is_closed && on.it.signing.is_some() && on.ops().is_empty());
    begins(&mut on);
    assert_eq!(on.does("setAuthenticationPhoneNumber", ok()), json!({"phone_number": "+15550100"}));
    // The number is said once.
    on.says(waits("WaitPhoneNumber"));
    assert!(on.ops().is_empty() && !on.it.network.is_closed);
}

#[test]
fn a_sign_out_waits_for_the_library_to_run() {
    let mut on = client();
    on.it.sign_out(NOW);
    assert_eq!((on.it.program.sign_out(), on.ops().len()), ("waits", 0));
    on.it.started(NOW, None);
    assert_eq!(on.ops(), ["logOut"]);
    on.says(new(text(1, 11, 11, "hi")));
    on.does("logOut", ok());
    assert_eq!((on.it.program.sign_out(), on.it.account.chat_ids().len()), ("", 0));
    // Where nobody is signed in there is nobody to sign out.
    let mut on = signing();
    on.it.sign_out(NOW);
    assert_eq!((on.it.program.sign_out(), on.ops().len()), ("", 0));
}

#[test]
fn an_account_taken_off_elsewhere_leaves_nothing() {
    let mut on = telegram();
    on.says(new(text(1, 11, 11, "hi")));
    on.says(waits("LoggingOut"));
    assert_eq!((on.it.trouble, on.it.account.is_ready()), (Some(LinkedTrouble::Removed), false));
    on.says(waits("Closed"));
    assert!(on.it.account.chat_ids().is_empty() && on.it.account.contacts().is_empty() && on.it.network.is_closed);
}

#[test]
fn only_a_login_link_lets_another_device_in() {
    let mut on = telegram();
    for link in ["", "tg://login?token=", "https://made.example/login?token=a", "tg://login?token=a b", "tg://login?token=a&x=1"] {
        assert_eq!(on.it.approve(NOW, link), Err(LinkedRefusal::Unfit), "{link}");
    }
    let ticket = on.it.approve(NOW, " tg://login?token=made_up-1= ").unwrap();
    assert_eq!(on.does("confirmQrCodeAuthentication", json!({"@type": "session"})), json!({"link": "tg://login?token=made_up-1="}));
    assert_eq!(on.end(ticket).refusal, None);
}

// --- messages

#[test]
fn whom_a_message_names_is_counted_in_utf_16_units() {
    let mut on = telegram();
    let mention = |offset: i64, length: i64| json!({"offset": offset, "length": length, "type": json!({"@type": "textEntityTypeMention"})});
    let one = |all: Json| json!({"@type": "messageText", "text": json!({"text": " 🚀 @jo hi", "entities": all})});
    let entities = json!([mention(4, 3), mention(-1, 3), mention(4, 0), mention(9, 99), mention(i64::MAX, i64::MAX), mention(4, -3)]);
    on.says(new(with(text(1, 11, 11, ""), "content", one(entities))));
    let it = on.last("11");
    let named: Vec<_> = it.mentions.iter().map(|it| (it.start, it.length, it.user.as_str())).collect();
    assert_eq!((it.text.as_str(), named), (" 🚀 @jo hi", vec![(4, 3, "@jo")]));
    // The words below a file stand without the gaps around them.
    let caption = json!({"text": "  @jo hi", "entities": json!([mention(0, 3), mention(2, 3)])});
    let file = json!({"document": json!({"@type": "file", "id": 5}), "file_name": "a.zip"});
    let content = json!({"@type": "messageDocument", "document": file, "caption": caption});
    on.says(new(with(text(2, 11, 11, ""), "content", content)));
    let it = on.last("11");
    assert_eq!((it.text.as_str(), it.mentions.iter().map(|it| it.start).collect::<Vec<_>>()), ("@jo hi", vec![0]));
}

#[test]
fn a_channel_s_posts_are_held_only_while_one_looks() {
    let mut on = telegram();
    on.says(new(text(1, -6, 11, "a post")));
    assert!(on.shows("-6").is_empty() && on.it.account.list(NOW).iter().all(|it| it.id != "-6"));
    on.it.watch(NOW, Some("-6"));
    assert_eq!(on.does("openChat", ok()), json!({"chat_id": -6}));
    on.says(new(text(2, -6, 11, "a post")));
    assert_eq!(on.shows("-6").len(), 1);
    on.it.watch(NOW, None);
    assert_eq!(on.ops(), ["closeChat"]);
}

#[test]
fn a_message_on_its_way_takes_the_id_it_gets_or_stays_as_one_that_failed() {
    let mut on = telegram();
    let going = |id: i64, words: &str| with(text(id, 11, 1, words), "sending_state", json!({"@type": "messageSendingStatePending"}));
    for (id, words) in [(100, "one"), (200, "two")] {
        on.send("11", words);
        on.does("sendMessage", going(id, words));
        on.says(new(going(id, words)));
        assert_eq!((on.last("11").sending, on.stays("11", &id.to_string())), (true, false));
    }
    on.says(json!({"@type": "updateMessageSendSucceeded", "old_message_id": 100, "message": text(101, 11, 1, "one")}));
    on.says(
        json!({"@type": "updateMessageSendFailed", "old_message_id": 200, "message": going(201, "two"), "error": json!({"message": "too much"})}),
    );
    let all = on.it.account.messages("11");
    let is: Vec<_> = all.iter().map(|it| (it.id.as_str(), it.text.as_str(), it.sending, it.failed)).collect();
    assert_eq!(is, [("101", "one", false, false), ("200", "two", false, true)]);
    assert!(on.stays("11", "101"));
    on.says(json!({"@type": "updateChatMessageAutoDeleteTime", "chat_id": 11, "message_auto_delete_time": 60}));
    assert!(!on.stays("11", "101"), "what is said there goes by itself");
}

#[test]
fn only_what_was_deleted_for_good_goes() {
    let mut on = telegram();
    on.says(new(text(1, 11, 11, "one")));
    let deletes = |for_good: bool| json!({"@type": "updateDeleteMessages", "chat_id": 11, "message_ids": json!([1]), "is_permanent": for_good});
    on.says(deletes(false));
    assert_eq!(on.shows("11").len(), 1);
    on.says(deletes(true));
    assert!(on.shows("11").is_empty());
}

#[test]
fn a_changed_message_says_what_it_was() {
    let mut on = telegram();
    on.says(new(text(1, 11, 11, "one")));
    let content = text(1, 11, 11, "two").get("content").cloned();
    on.says(json!({"@type": "updateMessageContent", "chat_id": 11, "message_id": 1, "new_content": content}));
    on.says(json!({"@type": "updateMessageEdited", "chat_id": 11, "message_id": 1, "edit_date": 5}));
    let it = on.last("11");
    assert_eq!((it.text.as_str(), it.edited, it.versions), ("two", true, vec!["one".into()]));
}

#[test]
fn a_picture_that_was_replaced_does_not_come_back() {
    let mut on = telegram();
    let photo = |id: i64| json!({"@type": "updateChatPhoto", "chat_id": 11, "photo": json!({"small": json!({"id": id})})});
    let is_here = |id: i64| {
        let local = json!({"path": format!("/kept/{id}.jpg"), "is_downloading_completed": true});
        json!({"@type": "updateFile", "file": json!({"id": id, "local": local})})
    };
    on.says(photo(5));
    on.says(photo(6));
    on.says(photo(5));
    on.says(photo(6));
    assert_eq!(on.ops(), ["downloadFile", "downloadFile"], "each is asked for once");
    on.says(is_here(6));
    on.says(is_here(5));
    assert_eq!(on.it.account.row(NOW, "11").unwrap().picture.as_deref(), Some("/kept/6.jpg"));
}

#[test]
fn a_file_is_sent_as_what_its_name_says_it_is() {
    let kind =
        |path: &str, is_voice: bool, is_sticker: bool| content::kind_of(Some(&content::file_to_send(path, "", is_voice, is_sticker))).to_owned();
    let sent = [
        ("/a.JPG", false, false),
        ("/a.gif", false, false),
        ("/a.mov", false, false),
        ("/a.b/c", false, false),
        ("/a.webp", false, true),
        ("/a.m4a", true, false),
    ];
    let kinds = sent.map(|it| kind(it.0, it.1, it.2).replace("inputMessage", ""));
    assert_eq!(kinds, ["Photo", "Animation", "Video", "Document", "Sticker", "Audio"]);
}

// --- people and groups

#[test]
fn who_comes_and_goes_is_told_with_how_long_it_holds() {
    let mut on = telegram();
    let status = |status: Json| json!({"@type": "updateUserStatus", "user_id": 11, "status": status});
    assert!(on.it.network.seen().is_empty());
    let seen = |online, at, rough| LinkedSeen { who: "11".into(), online, at, rough };
    let here = json!({"@type": "userStatusOnline", "expires": NOW / 1000 + 60});
    on.says(status(here.clone()));
    assert_eq!(on.it.network.came_or_went(), [seen(true, Some(NOW + 60 * SECOND), None)]);
    on.says(status(here));
    assert!(on.it.network.came_or_went().is_empty());
    on.says(status(json!({"@type": "userStatusLastWeek"})));
    assert_eq!((on.it.network.came_or_went(), on.it.network.seen().len()), (vec![seen(false, None, Some(LinkedRough::Week))], 1));
}

#[test]
fn whoever_is_blocked_on_any_device_is_told_of() {
    let mut on = telegram();
    for list in [json!({"@type": "blockListMain"}), Json::Null] {
        on.says(json!({"@type": "updateChatBlockList", "chat_id": 11, "block_list": list}));
    }
    assert_eq!(on.it.network.blocks, [("11".into(), "Jo".into(), true), ("11".into(), "Jo".into(), false)]);
    on.it.block(NOW, "11", true).unwrap();
    let asked = on.does("setMessageSenderBlockList", ok());
    assert_eq!(asked.get("sender_id"), Some(&json!({"@type": "messageSenderUser", "user_id": 11})));
    assert_eq!(on.it.block(NOW, "-5", true), Err(LinkedRefusal::Unfit), "a group is no person");
}

#[test]
fn what_everyone_may_do_changes_only_in_what_was_asked() {
    let now = json!({"can_send_basic_messages": true, "can_send_photos": true, "can_pin_messages": true, "can_change_info": true});
    let change = |admins_write: Option<bool>, admins_edit: Option<bool>| LinkedGroupChange { admins_write, admins_edit, ..nothing() };
    let is = permissions(&now, &change(Some(true), None));
    let shut = |key: &str| is.get(key) == Some(&Json::Bool(false));
    assert!(shut("can_send_basic_messages") && shut("can_send_photos"));
    assert_eq!((is.get("can_pin_messages"), is.get("can_change_info")), (Some(&true.into()), Some(&true.into())));
    let is = permissions(&now, &change(None, Some(true)));
    assert_eq!((is.get("can_send_photos"), is.get("can_change_info")), (Some(&true.into()), Some(&false.into())));
}

#[test]
fn an_admin_may_do_only_what_the_owner_lets_them() {
    let chat =
        json!({"title": "The group", "permissions": json!({"can_change_info": false, "can_invite_users": true, "can_send_basic_messages": true})});
    let may = |mine: Json| {
        let it = group(&chat, &mine, &Json::Null);
        [it.can_edit, it.can_add, it.can_remove, it.can_set_admins, it.can_set_rules]
    };
    assert_eq!(may(json!({"@type": "chatMemberStatusCreator"})), [true; 5]);
    let rights = json!({"can_change_info": true, "can_restrict_members": true});
    assert_eq!(may(json!({"@type": "chatMemberStatusAdministrator", "rights": rights.clone()})), [true, true, true, false, true]);
    assert_eq!(may(json!({"@type": "chatMemberStatusMember", "rights": rights})), [false, true, false, false, false]);
}

#[test]
fn a_change_to_a_group_stops_at_the_first_that_is_refused() {
    let mut on = telegram();
    let change = LinkedGroupChange { title: Some(" New ".into()), add: vec!["11".into(), "x".into()], timer: Some(60), ..nothing() };
    let ticket = on.it.change_group(NOW, "-5", &change).unwrap();
    assert_eq!(on.does("setChatTitle", ok()), json!({"chat_id": -5, "title": "New"}));
    on.refuses("setChatMessageAutoDeleteTime", "not yours");
    assert_eq!((on.ops().len(), on.end(ticket).words.as_str()), (0, "not yours"));
}
