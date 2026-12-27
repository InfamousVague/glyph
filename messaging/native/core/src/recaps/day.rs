//! The last day, a card for each chat that something was said in, or that has something missed however old. Reading a card
//! leaves its chat unread, and nothing is fetched for one.
use super::asked::{self, Kind};
use crate::text::units;
use crate::time::{DAY, MINUTE};
use crate::{calls, wire};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// How far back a card reads.
pub const SPAN: i64 = DAY;
/// The most cards, and the most missed messages a card shows that are older than the day.
pub(super) const MOST: usize = 60;
pub(super) const MISSED: usize = 20;
/// A run of changes is waited out this long, and no longer than that: a busy chat is still read while more comes.
pub(super) const SETTLE: i64 = 600;
const BURST: i64 = 2_000;
/// What is worth a sentence: so many messages, or one of so many letters. Less is shown whole.
pub(super) const FEWEST: usize = 2;
pub(super) const LONG: usize = 180;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Of {
    /// Another person.
    Dm,
    /// Several, or a space.
    Chat,
    Circle,
}

/// A picture or file that came with a message.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub kind: String,
    pub name: String,
    /// There is something of it on this device to draw.
    pub drawn: bool,
}

/// A message on a card, as one line of plain words, or as what its picture or file is called.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    /// None for the line that a chat's row has, where no message of it is here.
    pub id: Option<String>,
    pub at: i64,
    pub mine: bool,
    pub who: String,
    pub text: String,
    /// The text is only what its picture or file is called.
    pub bare: bool,
    /// It mentions the person.
    pub tagged: bool,
    pub reply_to: Option<String>,
    pub thread: Option<String>,
    pub files: Vec<File>,
    /// On a circle's card, the space it was said in and that one's name.
    pub space: Option<(String, String)>,
}

/// A message to make a card of.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Said {
    pub line: Line,
    /// Somebody the person blocked wrote it: it is no one's words, and not missed.
    pub blocked: bool,
    /// It is known to be unread by itself.
    pub unread: bool,
}

/// A chat, as its row in the list says.
#[derive(Clone, Debug, PartialEq)]
pub struct Chat {
    /// `text:7`, `inbox:signal:<id>` or `space:<room>`: the name that choices about it are kept by.
    pub source: String,
    pub network: String,
    pub of: Of,
    pub title: String,
    /// Where it is: its network's name, or its circle's.
    pub place: String,
    /// It is with people the person knows: a stranger's words and pictures are not put up large.
    pub known: bool,
    pub pinned: bool,
    /// The picture of a contact on this device.
    pub photo: Option<String>,
    pub at: i64,
    /// Its last message, as the row has it. None where someone blocked wrote that.
    pub row: Option<Line>,
    pub unread: usize,
    /// How many of the unread mention the person, as far as the network says.
    pub mentions: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub chat: Chat,
    /// The first message of the thread that this card is of, if it is of one.
    pub thread: Option<String>,
    /// Its messages with something to show, the oldest first.
    pub lines: Vec<Line>,
    /// How many came, those with nothing to show too.
    pub count: usize,
    pub unread: usize,
    pub mentioned: bool,
    /// The missed message that mentions the person, where it is here.
    pub mention: Option<Line>,
    pub last: i64,
    /// What opens: the chat itself, or a space of the circle.
    pub opens: String,
    /// The newest message of someone else, which a thread is read up to.
    pub newest: Option<String>,
}

pub(super) fn worth(count: usize, mut lengths: impl Iterator<Item = usize>) -> bool {
    count >= FEWEST || lengths.any(|n| n >= LONG)
}

impl Card {
    /// One for a chat with nothing in the day, which a widget still opens.
    pub fn quiet(chat: Chat) -> Self {
        let (last, opens) = (chat.at, chat.source.clone());
        Self { chat, thread: None, lines: Vec::new(), count: 0, unread: 0, mentioned: false, mention: None, last, opens, newest: None }
    }

    /// What it is known by from one reading to the next.
    pub fn key(&self) -> String {
        self.thread.as_ref().map_or_else(|| self.chat.source.clone(), |thread| format!("{}:thread:{thread}", self.chat.source))
    }

    /// What it is called where there is no room to say more. A model reads it too, so it is in no other language.
    pub fn name(&self) -> String {
        if self.thread.is_some() { format!("Thread · {}", self.chat.title) } else { self.chat.title.clone() }
    }

    pub fn missed(&self) -> bool {
        self.unread > 0
    }

    /// Who else wrote, the last first, each once.
    pub fn writers(&self) -> Vec<&str> {
        let mut seen = HashSet::new();
        self.lines.iter().rev().filter(|it| !it.mine && !it.who.is_empty()).map(|it| it.who.as_str()).filter(|who| seen.insert(*who)).collect()
    }

    /// The messages a reply is suggested by: of the chat that opens, and of no other space of the circle.
    pub fn answered(&self) -> impl DoubleEndedIterator<Item = &Line> {
        let opens = self.opens.strip_prefix("space:").unwrap_or_default();
        self.lines.iter().filter(move |it| it.space.as_ref().is_none_or(|(room, _)| room == opens))
    }

    /// What a model is asked for the card's sentence. None where the messages are few enough to be read.
    pub fn asks(&self) -> Option<String> {
        let worth = worth(self.lines.len(), self.lines.iter().map(|it| units::length(&it.text)));
        worth.then(|| {
            let last = &self.lines[self.lines.len().saturating_sub(asked::MOST)..];
            last.iter().map(|it| asked::line(it.mine, &it.who, &it.text)).collect::<Vec<_>>().join("\n")
        })
    }
}

/// The sentences that cards want, in their order.
pub fn asks(cards: &[Card]) -> Vec<(Kind, String)> {
    cards.iter().filter_map(Card::asks).map(|text| (Kind::Day, text)).collect()
}

fn card<'a>(chat: &Chat, said: impl Iterator<Item = &'a Said>, unread: usize, missed: usize, thread: Option<&str>, from: i64) -> Option<Card> {
    let (mut held, mut blocked) = (Vec::new(), 0);
    for it in said {
        if it.blocked { blocked += 1 } else { held.push(&it.line) }
    }
    let mut day: Vec<&Line> = held.iter().copied().filter(|it| it.at >= from).collect();
    if day.is_empty() {
        day = held.iter().rev().copied().filter(|it| !it.mine).take(missed.min(MISSED)).collect();
        day.reverse();
    }
    let mut lines: Vec<Line> = day.iter().copied().filter(|it| !it.text.is_empty()).cloned().collect();
    if lines.is_empty() && thread.is_none() && blocked == 0 {
        lines.extend(chat.row.clone().filter(|it| !it.text.is_empty()));
    }
    if lines.is_empty() {
        return None;
    }
    let mention = held.iter().rev().filter(|it| !it.mine).take(unread).find(|it| it.tagged);
    Some(Card {
        // The row's words may be older than these, or of someone blocked.
        chat: Chat { row: None, ..chat.clone() },
        thread: thread.map(str::to_owned),
        lines,
        count: if day.is_empty() { unread.max(1) } else { day.len() },
        unread,
        mentioned: mention.is_some(),
        mention: mention.map(|it| (*it).clone()),
        last: day.last().map_or(chat.at, |it| it.at),
        opens: chat.source.clone(),
        newest: day.iter().rfind(|it| !it.mine).or(day.last()).and_then(|it| it.id.clone()),
    })
}

/// The card of a conversation of texts. Its messages are the oldest first, here and below.
pub fn text(chat: &Chat, said: &[Said], from: i64) -> Option<Card> {
    let theirs = || said.iter().filter(|it| !it.line.mine);
    let mut unread = 0;
    if chat.unread > 0 {
        unread = theirs().filter(|it| it.unread && !it.blocked).count();
        // Where none of them is marked, all since the person last wrote are.
        if !theirs().any(|it| it.unread) {
            unread = said.iter().rev().filter(|it| !it.blocked).take_while(|it| !it.line.mine).count().max(1);
        }
    }
    // Old texts use only the uninterrupted incoming run. A message sent since
    // that run leaves the provider preview as the only available line.
    if !said.is_empty() && said.iter().all(|m| m.blocked) {
        return None;
    }
    let mut visible: Vec<_> = said.iter().filter(|m| !m.blocked).collect();
    if unread > 0 && visible.iter().all(|m| m.line.at < from) {
        let first = visible.iter().rposition(|m| m.line.mine).map_or(0, |i| i + 1);
        visible.drain(..first.max(visible.len().saturating_sub(MISSED)));
    }
    let row = chat.row.clone().filter(|_| unread > 0);
    let missed = if unread > 0 { visible.len() } else { 0 };
    card(&Chat { row, ..chat.clone() }, visible.into_iter(), unread, missed, None, from)
}

/// The cards of another network's chat: its own, and where the network keeps threads apart one for each that is alive.
pub fn linked(chat: &Chat, said: &[Said], threads: bool, from: i64) -> Vec<Card> {
    let (mut own, mut apart) = (Vec::new(), Vec::<(&str, Vec<&Said>)>::new());
    for it in said {
        match it.line.thread.as_deref().filter(|_| threads) {
            None => own.push(it),
            Some(root) => match apart.iter_mut().find(|(one, _)| *one == root) {
                Some((_, all)) => all.push(it),
                None => apart.push((root, vec![it])),
            },
        }
    }
    let make = |all: &[&Said], unread: usize, root: Option<&str>| {
        // What someone blocked wrote is counted by the network, and by nobody else.
        let blocked = all.iter().rev().filter(|it| !it.line.mine).take(unread).filter(|it| it.blocked).count();
        card(chat, all.iter().copied(), unread - blocked, unread - blocked, root, from)
    };
    // The chat's own numbers have in them the replies that are known to be unread.
    let replies = said.iter().filter(|it| it.unread).count();
    let pinged = said.iter().filter(|it| it.unread && it.line.tagged).count();
    let mut cards = Vec::new();
    if let Some(mut own) = make(&own, chat.unread.saturating_sub(replies), None) {
        own.last = chat.at;
        own.mentioned = own.unread > 0 && (own.mentioned || chat.mentions > pinged);
        cards.push(own);
    }
    cards.extend(apart.iter().filter_map(|(root, all)| {
        let unread = all.iter().filter(|it| it.unread).count();
        if unread == 0 && all.last().is_none_or(|m| m.line.at < from) {
            return None;
        }
        let mut card = make(all, unread, Some(root))?;
        card.last = all.iter().rev().find(|m| !m.blocked)?.line.at;
        Some(card)
    }));
    cards
}

/// The card of a space. Its unread are counted without those of anyone blocked.
pub fn space(chat: &Chat, said: &[Said], from: i64) -> Option<Card> {
    let mut card = card(chat, said.iter(), chat.unread, chat.unread, None, from)?;
    // Its messages stand as they came, whatever the clocks of those who wrote them say.
    card.last = card.lines.iter().map(|it| it.at).max()?;
    Some(card)
}

/// A card for each circle, given its source, its name and its spaces' cards. A space that two circles share is in the first.
pub fn circles(all: Vec<(String, String, Vec<Card>)>) -> Vec<Card> {
    let mut seen = HashSet::new();
    let of = |(source, title, spaces): (String, String, Vec<Card>)| {
        let spaces: Vec<Card> = spaces.into_iter().filter(|it| seen.insert(it.chat.source.clone())).collect();
        let newest = |missed: bool| spaces.iter().rev().filter(|it| it.missed() || !missed).max_by_key(|it| it.last);
        let pinged = spaces.iter().rev().filter(|it| it.mention.is_some()).max_by_key(|it| it.mention.as_ref().map(|it| it.at));
        let opens = pinged.or(newest(true)).or(newest(false))?;
        let place = spaces.iter().map(|it| format!("#{}", it.chat.title)).collect::<Vec<_>>().join(", ");
        let mut card = Card {
            chat: Chat { source, title, place, of: Of::Circle, ..opens.chat.clone() },
            count: spaces.iter().map(|it| it.count).sum(),
            unread: spaces.iter().map(|it| it.unread).sum(),
            last: spaces.iter().map(|it| it.last).max()?,
            lines: Vec::new(),
            ..opens.clone()
        };
        for it in spaces {
            let space = (it.opens.strip_prefix("space:").unwrap_or(&it.opens).to_owned(), it.chat.title);
            card.lines.extend(it.lines.into_iter().map(|line| Line { space: Some(space.clone()), ..line }));
        }
        card.lines.sort_by_key(|it| it.at);
        Some(card)
    };
    all.into_iter().filter_map(of).collect()
}

/// The missed first, and those that mention the person first among them. The newest first within each.
pub fn order(cards: &mut Vec<Card>) {
    cards.sort_by_key(|it| (!it.missed(), it.missed() && !it.mentioned, Reverse(it.last)));
    cards.truncate(MOST);
}

struct Made {
    cards: Vec<Card>,
    /// The first of its messages that the day will let go.
    until: Option<i64>,
}

/// The cards of all chats, each read again when something in it has changed, or is older than a day.
#[derive(Default)]
pub struct Day {
    chats: BTreeMap<String, Made>,
    touched: BTreeSet<String>,
    /// The first and the last of the changes that are waited out.
    run: Option<(i64, i64)>,
}

impl Day {
    /// Something in a chat has changed: a message, its name, what is unread, whether it may be read at all.
    pub fn touch(&mut self, source: &str, now: i64) {
        self.touched.insert(source.into());
        self.run = Some((self.run.map_or(now, |(first, _)| first), now));
    }

    fn settled(&self) -> Option<i64> {
        self.run.map(|(first, last)| (last + SETTLE).min(first + BURST))
    }

    /// When there are chats to read again.
    pub fn wake(&self) -> Option<i64> {
        // To the minute: a chat of many messages is not read again for each.
        let old = self.chats.values().filter_map(|it| it.until).min().map(|at| (at + SPAN).div_euclid(MINUTE) * MINUTE + MINUTE);
        self.settled().into_iter().chain(old).min()
    }

    /// The chats to be read again now. Each is given back with its cards, or with none.
    pub fn due(&mut self, now: i64) -> Vec<String> {
        let mut due = BTreeSet::new();
        if self.settled().is_some_and(|at| now >= at) {
            self.run = None;
            due = std::mem::take(&mut self.touched);
        }
        let old = self.chats.iter().filter(|(_, it)| it.until.is_some_and(|at| at < now - SPAN));
        due.extend(old.map(|(source, _)| source.clone()));
        due.into_iter().collect()
    }

    /// Whether anything is another than it was.
    pub fn put(&mut self, source: &str, cards: Vec<Card>, now: i64) -> bool {
        let had = self.chats.remove(source);
        let same = had.map_or(cards.is_empty(), |had| had.cards == cards);
        if !cards.is_empty() {
            let until = cards.iter().flat_map(|it| &it.lines).map(|it| it.at.min(now)).filter(|at| *at >= now - SPAN).min();
            self.chats.insert(source.into(), Made { cards, until });
        }
        !same
    }

    pub fn cards(&self) -> Vec<Card> {
        let mut cards: Vec<Card> = self.chats.values().flat_map(|it| &it.cards).cloned().collect();
        order(&mut cards);
        cards
    }
}

/// The key under which a circle or workspace has a page of its own, and the one of the chats that are left out of it.
pub fn page_keys(community: &str) -> (String, String) {
    (format!("tldr_dashboard:{community}"), format!("tldr_hidden_v1:{community}"))
}

/// The chats left out of a page once `chat` is too, or no longer is. Those that are not here for now stay among them.
#[cfg(test)]
pub fn hide(kept: &str, chat: &str, hide: bool) -> String {
    use crate::json::Json;
    let mut all = super::names_in(kept);
    if hide {
        all.insert(chat.into())
    } else {
        all.remove(chat)
    };
    Json::List(all.into_iter().map(Json::from).collect()).to_string()
}

wire! {
    /// Only what the device needs to set the next timer. Transcripts stay in the current page.
    pub struct RecapClock {
        pub first: i64,
        pub last: i64,
        pub wake: Option<i64>,
        pub changed: Vec<String>,
        pub due: Vec<String>,
    }
}

calls! {
    now {
        /// Restore a pending burst and include each new source, or take the chats whose turn it is.
        pub fn recap_clock(previous: Option<RecapClock>, changed: Vec<String>, now: i64) -> RecapClock {
            let mut day=Day::default();
            if let Some(it)=previous.filter(|it|it.wake.is_some()) {
                day.touched.extend(it.changed);
                day.run=Some((it.first,it.last));
            }
            for source in changed { day.touch(&source,now); }
            let due=day.due(now);
            let (first,last)=day.run.unwrap_or_default();
            RecapClock{first,last,wake:day.wake(),changed:day.touched.into_iter().collect(),due}
        }
        /// Refresh all sources that the provider reported, including ones that have gone quiet.
        pub fn recap_day(rows: Vec<super::launcher::RecapCard>, sources: Vec<String>, now: i64) -> Vec<String> {
            let mut day=Day::default();
            let mut groups:BTreeMap<String,Vec<Card>>=BTreeMap::new();
            for source in sources { groups.entry(source).or_default(); }
            for row in rows {
                let mut card=Card::from(row);
                let source=card.chat.source.clone();
                std::mem::swap(&mut card.opens,&mut card.chat.source);
                groups.entry(source).or_default().push(card);
            }
            for (source,cards) in groups { day.put(&source,cards,now); }
            day.cards().into_iter().map(|it|it.chat.source).collect()
        }
    }
}
