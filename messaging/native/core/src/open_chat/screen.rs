//! Which banners, buttons and message actions a chat offers. None of these grant permission to send.
use super::rows::{ChatKind, Stage};
use crate::{calls, names, wire};

pub(crate) const LINKED_ATTACHMENT_LIMIT: u32 = 10;

names! {
    /// Facts of the chat, the device and its composer. An absent capability is off.
    pub enum ChatFact {
        Group, Google, GoogleFiles, Earlier, Left, Paired, Remote, Friend, Texts, OwnNetwork,
        Encrypted, Invited, OfferedFriend, RequestSent, CanEncrypt, OfferEncryption, PlainWarning,
        WaitingKey, NewKey, IncomingKey, Obstacle,
        Editing, Replying, Sending, Checking, HasMentions, Command,
        ReadOnly, Blocked, Comments, Waiting, InThread, Workspace, Assistant, AgentOnly, OutsideBlend, AccountHelper,
        Files, ThreadFiles, Voice, Stickers, Schedule, Vault, Call,
        Standalone, Ios, CreateImages, PickFiles, StoreBuild, Spends, Tips, Wallet, Transfer,
    }
    pub enum ChatClosed { Earlier, Left, OnPhone, Blocked, OutsideBlend, AgentOnly, Comments, ReadOnly }
    pub enum ChatBanner { Invited, Add, Requested, Encrypt, Plain, NewKey, IncomingKey, WaitingKey, Obstacle, PlainPictures }
    pub enum ChatHint { Message, Text, Encrypted, Picture }
    pub enum ChatButton { Attach, FriendMenu, Voice, Sticker, Later, Loud, Vault, Poll }
    /// The ordered tools in a friend's composer. The Wallet plugin draws its own group of actions.
    pub enum FriendTool { Photos, Create, Files, Stardust, Wallet, Drop, Vault }
    /// Facts of a single message, including what its network supports and which tools are installed.
    pub enum MessageFact {
        Mine, Pending, Notice, Download, Visible, HasBody, Original, People, Group, Notes, Effect, InThread,
        ReadOnly, ReplyIsThread, Reply, Thread, Edit, Retry, React, Tip, Pin, Snooze, Delete, DeleteEveryone,
    }
    pub enum MessageAction {
        React, Reply, Thread, Edit, EditAndRetry, Copy, Tip, Original, Retry, Play, Tools, Snooze, Follow, Pin,
        Translate, Report, Delete, DeleteEveryone, DeleteMine,
    }
}

wire! {
    pub struct ChatView {
        pub kind: ChatKind,
        pub closed: Option<ChatClosed>,
        pub banners: Vec<ChatBanner>,
        pub hint: ChatHint,
        pub buttons: Vec<ChatButton>,
        pub friend_tools: Vec<FriendTool>,
        pub paste: bool,
        pub tips: bool,
        pub group: bool,
        pub notes: bool,
        pub by_name: bool,
        pub flat: bool,
        pub callable: bool,
        pub picture: bool,
        pub encrypted: bool,
        pub most_files: u32,
        pub waiting: bool,
    }
    pub struct ChatFacts {
        /// Texts and friends are told apart by their addresses.
        pub kind: ChatKind,
        pub to: Vec<String>,
        pub facts: Vec<ChatFact>,
        pub files: u32,
    }
    pub struct ChatRetry {
        /// Whether this device can offer to try again.
        pub available: bool,
        /// Send the entire picture message again from the phone's store.
        pub resend: bool,
        /// A Google Messages conversation with attachments cannot safely be retried.
        pub unverified: bool,
    }
    pub struct MessageFacts {
        pub stage: Stage,
        pub facts: Vec<MessageFact>,
    }
}

calls! {
    now {
        /// What a chat offers, also for a composer shown without an open page.
        pub fn chat_view(chat: ChatFacts) -> ChatView {
            view(&chat)
        }
        /// The capability to offer a retry differs from what the transport can do when it is pressed.
        pub fn chat_retry(kind: &str, google: bool, files: bool, resend_mms: bool, delete_message: bool) -> ChatRetry {
            let resend = kind == "mms";
            ChatRetry { available: if resend { resend_mms } else { delete_message }, resend, unverified: google && files }
        }
        /// Actions for one press. Use message_menus for the hover bars of a batch of changed rows.
        pub fn message_menu(kind: ChatKind, message: MessageFacts) -> Vec<MessageAction> {
            menu(kind, &message)
        }
        pub fn message_menus(kind: ChatKind, messages: Vec<MessageFacts>) -> Vec<Vec<MessageAction>> {
            messages.iter().map(|message| menu(kind, message)).collect()
        }
        /// How many texts the composer will use. For a sealed text, count the prefix and the
        /// unpadded base64 of the trimmed bytes and the 28 bytes added to them.
        pub fn text_parts(text: &str, encrypted: bool) -> u32 {
            let length = if encrypted {
                9 + ((crate::text::units::trim(text).len() + 28) * 4).div_ceil(3)
            } else {
                crate::text::units::length(text)
            };
            let (one, per) = if encrypted || text.is_ascii() { (160, 153) } else { (70, 67) };
            if length <= one { 1 } else { length.div_ceil(per) as u32 }
        }
        /// Where a linked chat opens its unread section, newest first. The oldest
        /// held message stands in when the network has more unread than it handed over.
        pub fn unread_line(mine: Vec<bool>, unread: u32) -> Option<u32> {
            let mut left = unread;
            if left == 0 {
                return None;
            }
            let mut last = None;
            for (i, own) in mine.into_iter().enumerate() {
                if !own {
                    last = Some(i as u32);
                    left -= 1;
                    if left == 0 { break; }
                }
            }
            last
        }
        /// Slow mode goes by the last message of the person's in the room, including threads.
        pub fn space_slow_left(seconds: u32, last: i64, now: i64) -> i64 {
            if seconds == 0 {
                return 0;
            }
            last.saturating_add(i64::from(seconds) * 1000).saturating_sub(now).max(0)
        }
    }
}

pub(super) fn view(chat: &ChatFacts) -> ChatView {
    use ChatFact::*;
    let has = |f| chat.facts.contains(&f);
    let phone = matches!(chat.kind, ChatKind::Friend | ChatKind::Texts);
    let space = chat.kind == ChatKind::Space;
    let people = !chat.to.is_empty();
    let google = has(Google);
    let group = phone && (chat.to.len() > 1 || has(Group) || google);
    let one = !group && people;
    let by_name = phone && !google && people && chat.to.iter().all(|id| id.starts_with('@'));
    let notes = phone && one && chat.to[0] == "@:notes";
    let kind = if !phone {
        chat.kind
    } else if by_name {
        ChatKind::Friend
    } else {
        ChatKind::Texts
    };
    let thread = has(InThread) || kind == ChatKind::Thread;
    let closed = if has(Earlier) {
        Some(ChatClosed::Earlier)
    } else if has(Group) && has(Left) {
        Some(ChatClosed::Left)
    } else if has(Group) && has(Remote) {
        Some(ChatClosed::OnPhone)
    } else if has(Blocked) {
        Some(ChatClosed::Blocked)
    } else if has(OutsideBlend) {
        Some(ChatClosed::OutsideBlend)
    } else if has(ReadOnly) && has(AgentOnly) {
        Some(ChatClosed::AgentOnly)
    } else if has(ReadOnly) && has(Comments) && !thread {
        Some(ChatClosed::Comments)
    } else if has(ReadOnly) {
        Some(ChatClosed::ReadOnly)
    } else {
        None
    };
    let empty = chat.files == 0;
    let picture = phone && !has(Group) && !google && (group || !empty);
    let encrypted = phone && has(Encrypted) && !picture;
    let hint = if !phone || google || has(Group) || (!has(Texts) && !encrypted) {
        ChatHint::Message
    } else if picture {
        ChatHint::Picture
    } else if encrypted {
        ChatHint::Encrypted
    } else {
        ChatHint::Text
    };
    let mut banners = Vec::new();
    if phone {
        let mut show = |when, b| {
            if when {
                banners.push(b)
            }
        };
        let add = one && !has(Paired) && has(OfferedFriend);
        show(one && !has(Paired) && has(Encrypted) && has(Invited), ChatBanner::Invited);
        show(add, ChatBanner::Add);
        show(has(RequestSent), ChatBanner::Requested);
        show(one && !add && has(CanEncrypt) && has(OfferEncryption), ChatBanner::Encrypt);
        show(one && has(PlainWarning), ChatBanner::Plain);
        if one && has(CanEncrypt) {
            if has(IncomingKey) {
                show(true, if has(NewKey) { ChatBanner::NewKey } else { ChatBanner::IncomingKey });
            } else {
                show(has(WaitingKey), ChatBanner::WaitingKey);
            }
        }
        show(picture && !has(Editing) && has(Obstacle), ChatBanner::Obstacle);
        show(has(Encrypted) && !by_name && !empty, ChatBanner::PlainPictures);
    }
    let mut buttons = Vec::new();
    let most_files = if phone { 5 } else { LINKED_ATTACHMENT_LIMIT };
    let mut friend_tools = vec![];
    let spends = !has(StoreBuild) && has(Spends);
    if closed.is_none() && !has(Editing) {
        let mut show = |when, b| {
            if when {
                buttons.push(b)
            }
        };
        let top = !thread && !has(Replying);
        let free = empty && !has(Sending);
        let later = top && empty && !has(Checking);
        if phone {
            let reach = !google && !has(Group) && !by_name && people;
            let target = people && !google && !has(Checking);
            show(
                has(Files) && (!google || (!has(Remote) && has(GoogleFiles))) && !has(Group) && !by_name && chat.files < most_files,
                ChatButton::Attach,
            );
            // A button drawn before a friend went away may still be pressed.
            // Keep the generic tools for that press, never a friend-bound action.
            if has(Friend) || one && by_name && has(OwnNetwork) {
                use FriendTool as Tool;
                let mut offer = |when, tool| {
                    if when {
                        friend_tools.push(tool);
                    }
                };
                let room = chat.files < most_files;
                // A standalone iPhone or iPad picks its own photos, even without phone messaging.
                offer(room && (has(Files) || has(Standalone) && has(Ios)), Tool::Photos);
                offer(room && has(CreateImages), Tool::Create);
                offer(room && has(PickFiles), Tool::Files);
                if !notes {
                    offer(spends, Tool::Stardust);
                    offer(has(Friend) && has(Wallet), Tool::Wallet);
                    offer(has(Friend) && has(Transfer), Tool::Drop);
                    offer(has(Friend) && has(Vault), Tool::Vault);
                }
            }
            show((has(Friend) || notes) && !friend_tools.is_empty(), ChatButton::FriendMenu);
            show(free && reach && has(Voice), ChatButton::Voice);
            show(free && reach && has(Stickers), ChatButton::Sticker);
            show(later && target && has(Schedule), ChatButton::Later);
            show((by_name || has(Group)) && !notes && empty, ChatButton::Loud);
            show(has(Vault) && !notes && !has(Sending) && target && (has(Group) || !by_name || has(Friend)), ChatButton::Vault);
        } else if space {
            show(has(Files) && chat.files < most_files, ChatButton::Attach);
            show(empty && !has(Waiting) && has(Files) && has(Voice), ChatButton::Voice);
            show(empty && !has(Waiting), ChatButton::Sticker);
            show(later && !has(Command), ChatButton::Later);
            show(has(Vault) && !has(Waiting), ChatButton::Vault);
            show(empty && !thread && !has(Waiting), ChatButton::Poll);
        } else {
            let files = has(Files) && (!thread || has(ThreadFiles)) && (!has(Replying) || has(Workspace));
            show(files && chat.files < most_files, ChatButton::Attach);
            show(files && top && empty && has(Voice), ChatButton::Voice);
            show(files && top && free && has(Stickers), ChatButton::Sticker);
            show(later && !has(HasMentions), ChatButton::Later);
            show(top && !has(Sending) && !has(Assistant) && has(Vault), ChatButton::Vault);
        }
    }
    let paste = phone
        && has(Remote)
        && chat.files < most_files
        && (buttons.contains(&ChatButton::Attach) || buttons.contains(&ChatButton::FriendMenu) && has(PickFiles));
    let callable = if phone { one && by_name && has(Friend) } else { has(Call) };
    ChatView {
        kind,
        closed,
        banners,
        hint,
        buttons,
        friend_tools,
        paste,
        tips: phone && has(Friend) && spends && has(Tips),
        group,
        notes,
        by_name,
        flat: by_name || has(Group),
        callable,
        picture,
        encrypted,
        most_files,
        waiting: has(Waiting),
    }
}

fn menu(kind: ChatKind, message: &MessageFacts) -> Vec<MessageAction> {
    use MessageAction as A;
    use MessageFact::*;
    let has = |f| message.facts.contains(&f);
    let mut actions = Vec::new();
    let mut show = |when, a| {
        if when {
            actions.push(a)
        }
    };
    let sent = !matches!(message.stage, Stage::Sending | Stage::Failed);
    match kind {
        ChatKind::Texts | ChatKind::Friend => {
            if has(Pending) {
                show(has(Visible), A::Copy);
                return actions;
            }
            let interact = sent && message.stage != Stage::Waiting && !has(Notice) && !has(Download);
            let edit = has(Edit) && has(Mine) && has(HasBody) && message.stage != Stage::Sending && !has(Download);
            show(interact, A::React);
            show(interact && has(People), A::Reply);
            show(interact && !has(Mine) && !has(Notes) && has(Tip), A::Tip);
            show(has(Visible), A::Copy);
            show(edit, if message.stage == Stage::Failed { A::EditAndRetry } else { A::Edit });
            show(has(Original), A::Original);
            show(message.stage == Stage::Failed && has(Retry), A::Retry);
            show(has(Effect), A::Play);
            show(!has(Notice), A::Tools);
            show(!has(Notice) && has(Snooze), A::Snooze);
            show(true, A::Follow);
            show((kind == ChatKind::Friend || has(Group)) && !has(Mine) && !has(Notice), A::Report);
            show(has(Delete), A::Delete);
        }
        ChatKind::Network | ChatKind::Thread => {
            let writable = sent && !has(ReadOnly);
            show(sent && has(React), A::React);
            show(writable && has(Reply) && !(has(Thread) && has(ReplyIsThread)), A::Reply);
            show(writable && has(Thread), A::Thread);
            show(has(Visible), A::Copy);
            show(sent, A::Follow);
            show(writable && has(Mine) && has(Edit), A::Edit);
            show(writable && has(Pin), A::Pin);
            show(sent, A::Tools);
            show(has(Original), A::Original);
            show(true, A::Translate);
            show(sent && has(DeleteEveryone), A::DeleteEveryone);
            show(true, if sent && has(Mine) && has(DeleteEveryone) { A::DeleteMine } else { A::Delete });
        }
        ChatKind::Space => {
            show(has(React), A::React);
            show(!has(ReadOnly) && has(Reply), A::Reply);
            show(!has(InThread) && has(Thread), A::Thread);
            show(has(Edit), A::Edit);
            show(has(Visible), A::Copy);
            show(has(Tip), A::Tip);
            show(!has(InThread) && has(Pin), A::Pin);
            show(true, A::Snooze);
            show(true, A::Follow);
            show(true, A::Translate);
            show(!has(Mine), A::Report);
            show(has(DeleteEveryone), A::DeleteEveryone);
        }
    }
    actions
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;

    #[test]
    fn tools_for_one_friend_or_notes_and_retries() {
        use ChatFact::*;
        let rows = Json::read(include_str!("../../vectors/chat_tools_v1.json")).unwrap();
        let cases = |key| rows.get(key).unwrap().list().unwrap();
        for each in cases("menus").iter().chain(cases("stale")) {
            let flags = each.get("flags").unwrap().list().unwrap();
            let mut facts = flags
                .iter()
                .map(|f| match f.str().unwrap() {
                    "pictures" => Files,
                    "own" => OwnNetwork,
                    "create" => CreateImages,
                    "pick" => PickFiles,
                    "store" => StoreBuild,
                    name => ChatFact::named(name).unwrap(),
                })
                .collect::<Vec<_>>();
            let stale = each.get("friend").is_none();
            if each.get("friend").and_then(Json::bool) == Some(true) {
                facts.push(Friend);
            }
            let to = vec![each.get_str("to").unwrap().into()];
            let files = each.get("files").unwrap().int().unwrap() as u32;
            let answers = chat_view(ChatFacts { kind: ChatKind::Texts, to, facts, files });
            let mut menu = vec![];
            let button = answers.buttons.contains(&ChatButton::FriendMenu);
            for tool in answers.friend_tools.into_iter().filter(|_| button || stale) {
                match tool {
                    FriendTool::Photos => menu.push("Photos"),
                    FriendTool::Create => menu.push("Create"),
                    FriendTool::Files => menu.push("Files"),
                    FriendTool::Stardust => menu.push("Send stardust"),
                    FriendTool::Wallet => menu.extend(["Send coins", "Request coins", "Share my wallet address"]),
                    FriendTool::Drop => menu.push("Drop"),
                    FriendTool::Vault => menu.push("Share secret"),
                }
            }
            assert_eq!(button, !stale && !menu.is_empty());
            assert_eq!(Json::from(menu), *each.get("menu").unwrap(), "{each:?}");
            if !stale {
                assert_eq!(Some(answers.paste), each.get("paste").unwrap().bool());
                assert_eq!(Some(answers.tips), each.get("tips").unwrap().bool());
            }
        }
        for it in rows.get("retry").unwrap().list().unwrap() {
            let caps = it.get("caps").unwrap().list().unwrap();
            let has = |name: &str| caps.iter().any(|cap| cap.str() == Some(name));
            let flag = |key: &str| it.get(key).unwrap().bool().unwrap();
            let plan = chat_retry(it.get_str("kind").unwrap(), flag("google"), flag("files"), has("resendMms"), has("deleteMessage"));
            assert_eq!(plan.available, flag("retry"));
            let next = if plan.unverified {
                "unverified"
            } else if plan.resend {
                "resend"
            } else {
                "send"
            };
            assert_eq!(Some(next), it.get_str("plan"));
        }
    }

    #[test]
    fn the_counter_and_the_first_unread_message() {
        assert_eq!(text_parts(&"x".repeat(160), false), 1);
        assert_eq!(text_parts(&"x".repeat(161), false), 2);
        assert_eq!(text_parts(&"💬".repeat(35), false), 1);
        assert_eq!(text_parts(&"💬".repeat(36), false), 2);
        assert_eq!(text_parts(&" x".repeat(50), true), 2);
        assert_eq!(unread_line(vec![true, false, false], 1), Some(1));
        assert_eq!(unread_line(vec![true, false, false], 7), Some(2));
        assert_eq!(unread_line(vec![true], 1), None);
    }

    #[test]
    fn menus_as_offered_on_the_three_pages() {
        use MessageFact::*;
        let data = Json::read(include_str!("../../vectors/open_menu_v1.json")).unwrap();
        for case in data.list().unwrap() {
            let [kind, stage, mine, blocked, reply, thread, edit] = case.list().unwrap() else { unreachable!() };
            let kind = ChatKind::named(kind.str().unwrap()).unwrap();
            let stage = Stage::named(stage.str().unwrap()).unwrap();
            let mut facts = vec![HasBody, People, Reply, ReplyIsThread];
            if !blocked.bool().unwrap() || kind != ChatKind::Space {
                facts.push(Thread);
            }
            if blocked.bool().unwrap() {
                facts.push(ReadOnly);
            }
            if mine.bool().unwrap() {
                facts.extend([Mine, Edit]);
            }
            let offered = message_menu(kind, MessageFacts { stage, facts });
            let has = |a| offered.contains(&a);
            assert_eq!(has(MessageAction::Reply), reply.bool().unwrap());
            assert_eq!(has(MessageAction::Thread), thread.bool().unwrap());
            assert_eq!(has(MessageAction::Edit) || has(MessageAction::EditAndRetry), edit.bool().unwrap());
        }
    }

    #[test]
    fn composer_controls_at_the_limits_of_a_batch() {
        use ChatFact::*;
        let data = Json::read(include_str!("../../vectors/open_state_v1.json")).unwrap();
        for row in data.list().unwrap() {
            let [kind, count, editing, reply, picture, picker, poll] = row.list().unwrap() else { unreachable!() };
            let kind = ChatKind::named(kind.str().unwrap()).unwrap();
            let to = vec![if kind == ChatKind::Friend { "@friend".into() } else { "123".into() }];
            let mut facts = vec![Files, Workspace];
            if editing.bool().unwrap() {
                facts.push(Editing);
            }
            if reply.bool().unwrap() {
                facts.push(Replying);
            }
            let view = chat_view(ChatFacts { kind, to, facts, files: count.int().unwrap() as u32 });
            assert_eq!(view.picture, picture.bool().unwrap());
            assert_eq!(view.buttons.contains(&ChatButton::Attach), picker.bool().unwrap());
            assert_eq!(view.buttons.contains(&ChatButton::Poll), poll.bool().unwrap());
        }
    }

    #[test]
    fn each_kind_of_chat_offers_its_own_controls() {
        use ChatFact::*;
        let mut chat = ChatFacts { kind: ChatKind::Texts, to: vec!["@a".into()], facts: vec![Friend, Encrypted, Invited, Files, Voice], files: 0 };
        let first = view(&chat);
        assert_eq!(first.kind, ChatKind::Friend);
        assert_eq!(first.banners, [ChatBanner::Invited]);
        assert!(first.callable);
        chat.to[0] = "123".into();
        chat.facts = vec![Encrypted, OfferedFriend, OfferEncryption, CanEncrypt, PlainWarning, Obstacle];
        chat.files = 1;
        assert_eq!(view(&chat).banners, [ChatBanner::Add, ChatBanner::Plain, ChatBanner::Obstacle, ChatBanner::PlainPictures]);
        chat.facts = vec![Group, Left, Remote];
        assert_eq!(view(&chat).closed, Some(ChatClosed::Left));
        chat.kind = ChatKind::Thread;
        chat.facts = vec![Files, Voice, Stickers];
        assert!(view(&chat).buttons.is_empty());
        chat.facts.push(ThreadFiles);
        assert_eq!(view(&chat).buttons, [ChatButton::Attach]);
        chat.kind = ChatKind::Space;
        chat.facts = vec![ReadOnly, Comments];
        assert_eq!(view(&chat).closed, Some(ChatClosed::Comments));
        assert_eq!(space_slow_left(3, 1500, 2000), 2500);
        assert_eq!(space_slow_left(3, 1500, 4500), 0);
    }
}
