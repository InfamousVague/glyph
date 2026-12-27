//! Whole accounts, one after another: what a helper said and what a person did in the app before the core, step by step,
//! and what the helper was asked and the screens were given after each.
use super::account::Account;
use super::database::Shelved;
use super::message::count;
use super::shelf::{Memory, Shelf};
use super::tests::{or_null, recorded, texts};
use super::workspaces::{holds, mentions};
use super::*;
use crate::blocks::Block;
use crate::database::Database;
use crate::json;
use std::collections::{BTreeMap, VecDeque};

const PEOPLE: &str = "u1";

fn kind_word(kind: Option<MediaKind>) -> &'static str {
    match kind {
        Some(MediaKind::Photo) => "Photo",
        Some(MediaKind::Sticker) => "Sticker",
        Some(MediaKind::Video) => "Video",
        Some(MediaKind::Audio) => "Voice message",
        Some(MediaKind::File) => "File",
        Some(MediaKind::Locked) => unreachable!("none of these seals its messages"),
        None => "",
    }
}
fn local(id: &str) -> Json {
    if id.starts_with("local-") { "local".into() } else { id.into() }
}

fn drawn(m: &LinkedMessage) -> Json {
    let media = m.media.iter().map(|a| {
        let kind = if a.kind == MediaKind::Audio { "audio".into() } else { kind_word(Some(a.kind)).to_lowercase() };
        json!([kind, i64::from(a.file), a.mime.clone(), or_null(a.name.clone()), or_null(a.path.clone()), a.size, a.width, a.height])
    });
    let reactions = m.reactions.iter().map(|r| json!([r.emoji.clone(), i64::from(r.count), r.mine]));
    let quote = m.quote.as_ref().map(|q| {
        let said = if q.kind.is_some() { kind_word(q.kind).into() } else { q.said.clone() };
        json!([local(&q.id), said, if q.mine { "You".into() } else { q.name.clone() }])
    });
    let pages = |all: &[LinkedPage]| all.iter().map(|it| json!([it.url.clone(), it.text.clone()])).collect::<Vec<_>>();
    let cards = m.cards.iter().map(|c| {
        json!([
            or_null(c.color.map(|it| 0xff00_0000 | i64::from(it))),
            c.pretext.clone(),
            c.author.clone(),
            c.title.clone(),
            or_null(c.link.clone()),
            or_null(c.source.clone()),
            pages(&c.images),
            c.text.clone(),
            c.fields.iter().map(|f| json!([f.title.clone(), f.value.clone(), f.short])).collect::<Vec<_>>(),
            c.footer.clone(),
            or_null(c.at),
            pages(&c.buttons),
        ])
    });
    let state = if m.sending {
        "sending"
    } else if m.failed {
        "failed"
    } else {
        "sent"
    };
    json!([
        local(&m.id),
        m.at,
        m.mine,
        m.text.clone(),
        m.name.clone(),
        m.from.clone(),
        state,
        media.collect::<Vec<_>>(),
        reactions.collect::<Vec<_>>(),
        or_null(quote),
        m.edited,
        m.pinned,
        m.broadcast,
        m.unread,
        m.names_me,
        m.mentions.iter().map(|x| json!([i64::from(x.start), i64::from(x.length), x.user.clone()])).collect::<Vec<_>>(),
        or_null(m.thread.clone()),
        i64::from(m.replies),
        texts(&m.repliers),
        or_null(m.last_reply),
        cards.collect::<Vec<_>>(),
        m.cards_only,
    ])
}

fn channel(c: &LinkedChannel) -> Json {
    json!([
        c.chat.clone(),
        c.name.clone(),
        c.topic.clone(),
        c.purpose.clone(),
        c.private,
        c.archived,
        c.member,
        i64::from(c.members),
        i64::from(c.unread),
        i64::from(c.mentions),
        or_null(c.at),
        c.category.clone(),
        c.category_id.clone(),
        c.category_position,
        c.position,
        c.can_send,
        c.can_start_thread,
        c.can_start_private_thread,
        c.can_browse_threads,
        i64::from(c.slowmode),
        c.nsfw,
        c.announce,
        c.muted,
        c.thread,
        c.parent.clone(),
        c.parent_name.clone(),
    ])
}

fn chats_of(service: LinkedService) -> &'static [&'static str] {
    match service {
        LinkedService::Slack => &["T1-C1", "T1-C2", "T1-D1", "T1-G1", "T2-C1", "T2-D1"],
        LinkedService::Discord => &["101", "102", "guild:5:50", "guild:5:51", "guild:6:60", "guild:5:70"],
        _ => &["t1", "t2", "g1"],
    }
}

/// The lists as the app has them.
impl Account {
    /// The rows of the list, the newest first, without those of the workspaces that are switched off.
    pub fn list(&self, now: i64) -> Vec<LinkedChat> {
        let mut all: Vec<_> = self.chats.iter().filter(|it| !it.1.flag("unlisted")).filter_map(|it| self.row(now, it.0)).collect();
        all.sort_by_key(|it| std::cmp::Reverse(it.at));
        all
    }

    /// Those that are switched on, or with `all` every one.
    pub fn workspaces(&self, now: i64, all: bool) -> Vec<LinkedWorkspace> {
        let shown = self.workspaces.iter().filter(|it| self.is_ready() && (all || !self.off.contains(&it.id)));
        shown.map(|it| LinkedWorkspace { muted: it.muted && holds(it.muted_until, now), ..it.clone() }).collect()
    }

    /// What waits in each workspace that isn't muted, by the chats the list shows. All that is said in a direct message
    /// is said to the account.
    pub fn waiting_in(&self, now: i64, is_shown: impl Fn(&str) -> bool) -> BTreeMap<&str, [u32; 2]> {
        let mut all = BTreeMap::<&str, [u32; 2]>::new();
        for (id, it) in &self.chats {
            let Some(team) = self.workspace_of(id).map(|it| it.id.as_str()).filter(|_| !self.is_off(id) && is_shown(id)) else { continue };
            let unread = count(it.is.get("unread")).saturating_add(it.tail.unread);
            if unread == 0 || self.is_muted(now, id, it) {
                continue;
            }
            let mentions = match self.kind_of(id) {
                Some(LinkedKind::Direct | LinkedKind::Group) => unread,
                _ => mentions(it),
            };
            let had = all.entry(team).or_default();
            *had = [had[0] + 1, had[1] + mentions];
        }
        all
    }
}

fn look(n: &Account, now: i64, shown: &str, gone: &[&str]) -> Json {
    let mut rows = n.list(now);
    rows.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.id.cmp(&b.id)));
    let rows = rows.iter().map(|c| {
        let said = if c.kind.is_some() { kind_word(c.kind).into() } else { c.said.clone() };
        json!([c.id.clone(), c.title.clone(), c.at, said, i64::from(c.unread), c.group, or_null(c.picture.clone()), c.from_me, c.muted])
    });
    let typing: Vec<Json> = n.typing_in(shown).iter().map(|it| if it.is_empty() { "Someone" } else { it }.into()).collect();
    let standing = if n.is_ready() { "ready" } else { "signedOut" };
    let mut out = vec![
        standing.into(),
        or_null(n.name.clone()),
        rows.collect::<Vec<_>>().into(),
        n.messages(shown).iter().map(drawn).collect::<Vec<_>>().into(),
        or_null(n.latest(shown).map(|it| local(&it.id))),
        typing.into(),
        (n.row(now, shown).is_some() && shown != "guild:5:70" && n.has_older(shown)).into(),
    ];
    if n.service.has_workspaces() {
        let waiting = n.waiting_in(now, |id| !gone.contains(&id));
        let workspaces = n.workspaces(now, false).into_iter().map(|w| {
            let counts = waiting.get(w.id.as_str()).copied().unwrap_or_default();
            json!([w.id, w.name, w.domain, or_null(w.icon), w.me, w.connected, w.muted, i64::from(counts[0]), i64::from(counts[1])])
        });
        let kind = |it| match it {
            LinkedKind::Channel => "channel",
            LinkedKind::Private => "private",
            LinkedKind::Direct => "dm",
            LinkedKind::Group => "group",
        };
        let chats = chats_of(n.service).iter().map(|c| {
            let of = n.workspace_of(c).map(|it| it.id.clone());
            json!([or_null(n.kind_of(c).map(kind)), n.is_personal(c), or_null(n.channel(now, c).map(|it| channel(&it))), or_null(of)])
        });
        out.push(workspaces.collect::<Vec<_>>().into());
        out.push(chats.collect::<Vec<_>>().into());
        let first = n.messages(shown).first().and_then(|it| super::rules::link_to(n, shown, &it.id));
        out.push(or_null(first));
        let is_discord = n.service == LinkedService::Discord;
        let thread = || json!([or_null(n.thread_origin(shown).map(|it| it.1)), n.can_start_thread(shown, false), n.can_start_thread(shown, true)]);
        out.push(if is_discord { thread() } else { Json::Null });
    }
    out.into()
}

/// Something the person asked for, by the number of its step.
enum Act {
    Went,
    /// A message that isn't taken says so by itself.
    Sent,
    Found,
    Channels(String, bool),
}

struct Run {
    n: Account,
    now: i64,
    /// Those that were asked again meanwhile have one ticket.
    acts: Vec<(i64, i64, Act)>,
    ended: Vec<(i64, Json)>,
    /// The helper's numbers in the recording, and ours.
    asked: BTreeMap<i64, i64>,
    /// The chats the person deleted here.
    deleted: Vec<String>,
    /// By the ticket of the one that is on its way.
    files: BTreeMap<i64, Files>,
}

/// Files that go one after another, the words with the last, and none after one that didn't.
pub(crate) struct Files {
    pub chat: String,
    pub files: VecDeque<LinkedFile>,
    pub words: LinkedWords,
    pub is_sticker: bool,
}

impl Files {
    pub fn send(&mut self, n: &mut Account) -> Result<i64, LinkedRefusal> {
        let file = self.files.pop_front().unwrap();
        let text = if self.files.is_empty() { self.words.text.clone() } else { String::new() };
        n.send_file(&self.chat, file, &LinkedWords { text, ..self.words.clone() }, self.is_sticker)
    }
    /// Sends the next of each whose last has gone.
    pub fn go_on(all: &mut BTreeMap<i64, Self>, n: &mut Account) {
        let went = |it: &LinkedEnd| it.refusal.is_none() && all.contains_key(&it.ticket);
        let went: Vec<_> = n.ended.iter().filter(|it| went(it)).map(|it| it.ticket).collect();
        for ticket in went {
            let mut files = all.remove(&ticket).unwrap();
            if !files.files.is_empty() {
                all.insert(files.send(n).unwrap(), files);
            }
        }
    }
}

impl Run {
    fn next_file(&mut self, sent: i64) {
        let Some(mut files) = self.files.remove(&sent) else { return };
        let end = self.n.ended.iter_mut().find(|it| it.ticket == sent).unwrap();
        end.chat = None;
        if files.files.is_empty() {
            return;
        }
        if end.refusal.is_some() {
            return;
        }
        match files.send(&mut self.n) {
            Ok(ticket) => {
                self.n.ended.retain(|it| it.ticket != sent);
                self.acts.iter_mut().filter(|it| it.0 == sent).for_each(|it| it.0 = ticket);
                self.files.insert(ticket, files);
            }
            Err(refusal) => self.n.ended.iter_mut().filter(|it| it.ticket == sent).for_each(|it| it.refusal = Some(refusal)),
        }
    }

    fn act(&mut self, step: i64, act: Act, went: Result<i64, LinkedRefusal>) {
        match went {
            Ok(ticket) => self.acts.push((ticket, step, act)),
            Err(_) => self.ended.push((step, "failed".into())),
        }
    }

    fn does(&mut self, step: i64, it: &Json) {
        let (now, n) = (self.now, &mut self.n);
        let text = |at: usize| it.at(at).str().unwrap_or_default();
        let target = |at: usize| it.at(at).str();
        let chat = text(1);
        let words = |text: &str, target: Option<&str>| LinkedWords {
            text: text.into(),
            target: target.map(Into::into),
            mentions: Vec::new(),
            notify: false,
            broadcast: false,
            thread: None,
        };
        let went = match text(0) {
            "hear" => return n.heard(now, it.at(1)),
            "yes" | "no" => {
                let ticket = self.asked.remove(&it.number(1)).unwrap();
                let answer = if text(0) == "no" { Err("it said no") } else { Ok(it.at(2)) };
                n.answered(now, ticket, answer);
                return self.next_file(ticket);
            }
            "send" => {
                let mentions = it.at(4).list().unwrap().iter().map(|it| LinkedMention {
                    start: whole(it.get("start")).unwrap() as u32,
                    length: whole(it.get("length")).unwrap() as u32,
                    user: word(it.get("user")),
                });
                n.send(now, chat, &LinkedWords { mentions: mentions.collect(), notify: it.is(5), broadcast: it.is(6), ..words(text(2), target(3)) })
            }
            "react" => n.react(chat, text(2), text(3), it.is(4)),
            "delete" if it.is(3) => {
                _ = n.delete(chat, text(2));
                return;
            }
            "delete" => return n.delete_here(chat, text(2)),
            "read" => return n.read(chat),
            "load" => {
                n.load(chat, it.is(2));
                return;
            }
            "watch" => return n.watching = target(1).map(Into::into),
            "files" => {
                let files = it.at(2).list().unwrap().iter().filter_map(Json::str);
                let file =
                    |path: &str| LinkedFile { path: path.into(), kept: path.into(), name: path.rsplit('/').next().unwrap().into(), voice: false };
                let (files, words) = (files.map(file).collect(), words(text(3), target(4)));
                let mut files = Files { chat: chat.into(), files, words, is_sticker: it.is(5) };
                let went = files.send(n);
                went.inspect(|ticket| _ = self.files.insert(*ticket, files))
            }
            "forget" => {
                self.deleted.push(chat.into());
                return n.delete_chat(chat);
            }
            "reword" => n.reword(chat, text(2), text(3), &[]),
            "read_thread" => return n.read_thread(chat, text(2), text(3)),
            "read_whole" => return n.read_whole(&[chat]),
            "read_channel" => return n.read_channel(chat),
            "thread" => n.load_thread(chat, text(2), text(3), text(4)),
            "channels" => match n.channels(now, chat, it.is(2)) {
                Some(all) => return self.ended.push((step, channels(all))),
                None => {
                    let ticket = n.asks.last().filter(|it| it.op == "channels").map(|it| it.ticket);
                    if let Some(ticket) = ticket {
                        self.acts.push((ticket, step, Act::Channels(chat.into(), it.is(2))));
                    } else {
                        self.ended.push((step, Json::List(Vec::new())));
                    }
                    return;
                }
            },
            "choose" => {
                let all = |at: usize| text(at).split(',').filter(|it| !it.is_empty()).collect::<Vec<_>>();
                return n.chosen(&all(1), &all(2));
            }
            "pins" => n.pins(chat),
            "search" => match n.search(chat, text(2)) {
                Err(LinkedRefusal::Unfit) => return self.ended.push((step, Json::List(Vec::new()))),
                went => went,
            },
            "members" => n.members(chat, text(2)),
            "direct" => n.open_direct(Some(chat), PEOPLE, ""),
            "join" => {
                _ = n.join(chat);
                return;
            }
            "leave" => n.leave(chat),
            "make" => n.make_channel(chat, text(2), false),
            "topic" => n.set_topic(chat, text(2)),
            "start" => n.start_thread(chat, text(2), target(3), it.is(4)),
            "reopen" => n.reopen_thread(chat, text(2)),
            other => panic!("{other}"),
        };
        let act = match text(0) {
            "send" => Act::Sent,
            "pins" | "search" => Act::Found,
            _ => Act::Went,
        };
        self.act(step, act, went);
    }

    /// What the person was told since the last step, and what it was of.
    fn told(&mut self) -> Vec<(i64, Json)> {
        for end in std::mem::take(&mut self.n.ended) {
            for (_, step, act) in self.acts.extract_if(.., |it| it.0 == end.ticket).collect::<Vec<_>>() {
                let said = match act {
                    Act::Sent => Json::Null,
                    _ if end.refusal.is_some() => "failed".into(),
                    Act::Channels(team, all) => channels(self.n.channels(self.now, &team, all).unwrap_or_default()),
                    Act::Found => end.found.iter().map(|it| json!([it.chat.clone(), drawn(&it.message)])).collect::<Vec<_>>().into(),
                    Act::Went if !end.people.is_empty() => {
                        let one = |m: &LinkedPerson| {
                            json!([
                                m.id.clone(),
                                m.name.clone(),
                                m.handle.clone(),
                                or_null(m.picture.clone()),
                                m.title.clone(),
                                m.presence.clone(),
                                m.bot
                            ])
                        };
                        end.people.iter().map(one).collect::<Vec<_>>().into()
                    }
                    Act::Went => end.chat.clone().or(Some(end.next.clone()).filter(|it| !it.is_empty())).map_or(Json::Null, Into::into),
                };
                self.ended.push((step, said));
            }
        }
        self.ended.sort_by_key(|it| it.0);
        std::mem::take(&mut self.ended)
    }
}

fn channels(all: Vec<LinkedChannel>) -> Json {
    all.iter().map(channel).collect::<Vec<_>>().into()
}

pub(super) fn hash(text: &str) -> i64 {
    text.encode_utf16().fold(0x811c_9dc5_u32, |h, unit| (h ^ u32::from(unit)).wrapping_mul(0x0100_0193)).into()
}

#[test]
fn whole_accounts_go_as_before() {
    for (number, run) in recorded().all("runs").iter().enumerate() {
        let service = LinkedService::named(run.says(0)).unwrap();
        // Kept in the database, or as a browser keeps it.
        let database = Database::open(None, 0, false).unwrap();
        let shelf = |blocks: &BTreeMap<String, Block>| -> Box<dyn Shelf> {
            let blocks: Vec<_> = blocks.values().filter(|it| it.bytes.is_some()).cloned().collect();
            if number % 2 == 0 { Box::new(Shelved(database.clone(), service.id())) } else { Box::new(Memory::from(service.id(), &blocks).unwrap()) }
        };
        let mut blocks = BTreeMap::new();
        let mut it = Run {
            n: Account::on(service, shelf(&blocks)),
            now: 0,
            acts: Vec::new(),
            ended: Vec::new(),
            asked: BTreeMap::new(),
            deleted: Vec::new(),
            files: BTreeMap::new(),
        };
        it.n.standing = LinkedStanding::SignedOut;
        for (step, said) in run.at(1).list().unwrap().iter().enumerate() {
            let rest = said.list().unwrap().len() - 5;
            let [now, shown, asks, ended, state] = [0, 1, 2, 3, 4].map(|at| said.at(rest + at));
            let at = || format!("{service:?}, run {number}, step {step}: {}", said.at(0));
            it.now = now.int().unwrap();
            it.does(step as i64, said);
            let ours = std::mem::take(&mut it.n.asks);
            if step % 7 == 0 {
                blocks.extend(it.n.commit().into_iter().map(|it| (it.name.clone(), it)));
            }
            it.asked.extend(asks.list().unwrap().iter().zip(&ours).map(|(theirs, ours)| (theirs.number(0), ours.ticket)));
            let theirs: Vec<Json> = asks.list().unwrap().iter().map(|it| json!([it.says(1), it.at(2).clone()])).collect();
            assert_eq!(ours.into_iter().map(|it| json!([it.op, it.args])).collect::<Vec<_>>(), theirs, "{}", at());
            assert_eq!(Json::List(it.told().into_iter().map(|(step, what)| json!([step, what])).collect()), *ended, "{}", at());
            let gone: Vec<_> = it.deleted.iter().map(String::as_str).chain(chats_of(service)[1..2].iter().copied()).collect();
            let shows = look(&it.n, it.now, shown.str().unwrap_or_default(), &gone).to_string();
            assert_eq!(Some(hash(&shows)), state.int(), "{}\n{shows}", at());
        }

        // What the app kept of it reads as it was, and is written as it was.
        let kept = run.says(2);
        let mut old = Account::on(service, Box::new(Memory::default()));
        assert!(old.read_old(kept));
        let mut written = Json::read(&old.old_form(true)).unwrap();
        let Json::Map(map) = &mut written else { unreachable!() };
        assert_eq!(map.remove("core"), Some(Json::Int(1)));
        assert_eq!(sorted(&written), sorted(&Json::read(kept).unwrap()));
        // Whose it is comes with the sign-in.
        old.me.clone_from(&it.n.me);

        // So does what is kept now.
        blocks.extend(it.n.commit().into_iter().map(|it| (it.name.clone(), it)));
        let mut opened = Account::on(service, shelf(&blocks));
        assert_eq!((&opened.me, &opened.workspaces), (&it.n.me, &it.n.workspaces));
        for again in [&mut old, &mut opened] {
            again.files.clone_from(&it.n.files);
            again.off.clone_from(&it.n.off);
            for chat in chats_of(service) {
                assert_eq!(again.row(it.now, chat), it.n.row(it.now, chat));
                let shows = |n: &Account| n.messages(chat).iter().map(drawn).collect::<Vec<_>>();
                assert_eq!(shows(again), shows(&it.n));
            }
        }
    }
}

/// The same with every map in the order of its keys, and without the chats that have no messages.
fn sorted(it: &Json) -> Json {
    match it {
        Json::Map(map) => {
            let mut all: Vec<_> = map.0.iter().map(|(key, one)| (key.clone(), sorted(one))).collect();
            let has_lists = all.iter().all(|it| it.1.list().is_some());
            all.retain(|it| !has_lists || it.1 != Json::List(Vec::new()));
            all.sort_by(|a, b| a.0.cmp(&b.0));
            Json::Map(Map(all))
        }
        Json::List(all) => Json::List(all.iter().map(sorted).collect()),
        it => it.clone(),
    }
}
