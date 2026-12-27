//! Each open list has its own tab, search and holds. Its screen keeps the objects it draws, by key. Only a changed
//! row goes back through the door, with its new place. A chat made of several gets its line here too.
use super::pages::{Pages, PhoneLine, PhonePage, PhoneReading};
use super::{List, Row, Section, Tab, people};
use crate::linked::merged::merged_private;
use crate::linked::{Linked, LinkedService};
use crate::running::{Core, Engine};
use crate::texts::channel::{SmsDisplay, sms_caption, sms_label};
use crate::{calls, names, wire};
use std::collections::{BTreeMap, HashMap, HashSet};

names! {
    pub enum PhoneEvent {
        Begin,
        Slow,
        Changed,
        Refresh,
        CatchUp,
        Finished,
        Page,
        Failed,
        Updated,
    }
    pub enum PhoneFetch {
        Wait,
        Load,
        Recent,
        Singles,
    }
}

wire! {
    pub struct ListUpdate<'a> {
        pub view: u32,
        pub chosen: &'a str,
        pub typed: &'a str,
        pub watching: bool,
        pub open: Option<&'a str>,
        pub floor: Option<i64>,
        pub kinds: Option<Vec<ListKind>>,
        pub others: bool,
        pub links: Option<&'a str>,
        pub put: Vec<ListItem>,
        pub gone: Vec<String>,
    }
    /// What the phone may supply for this row. A username chat in this same
    /// core already has its words and draft, so they need not cross again.
    pub struct ListTextLine {
        pub title: String,
        pub names: Vec<String>,
        pub numbers: Vec<String>,
        pub address: Option<String>,
        pub own: bool,
        pub mine: bool,
    }
    pub struct ListReadRow {
        pub key: String,
        pub person: Option<String>,
    }
    pub struct PhoneLot {
        pub archived: bool,
        pub limit: u32,
        pub offset: i64,
        pub pinned: bool,
        pub start: bool,
    }
    pub struct PhoneRecent {
        pub whole: bool,
        pub wanted: Vec<i64>,
    }
    /// The handset adapter holds this between page callbacks. A whole reading
    /// supersedes the previous one and drains a pending refresh on completion.
    pub struct PhoneProgress {
        pub reading: bool,
        pub slow: bool,
        pub more: bool,
        pub whole: u32,
        pub newest: bool,
        pub wanted: Vec<i64>,
    }
    pub struct PhoneAsk {
        pub state: PhoneProgress,
        pub fetch: PhoneFetch,
        pub wanted: Vec<i64>,
        pub wait: Option<u32>,
        pub latest: Option<u32>,
        pub quiet: bool,
        pub tell: bool,
    }

    /// A chat or space supplied by the device, with the sections the plugins allow it to appear in.
    /// For a linked account only its key and the device's own choices and labels need be supplied.
    pub struct ListItem {
        pub key: String,
        pub service: Option<LinkedService>,
        pub address: String,
        pub title: String,
        pub names: Vec<String>,
        pub numbers: Vec<String>,
        pub said: String,
        pub mine: bool,
        pub draft: String,
        pub at: i64,
        pub active: i64,
        pub live: bool,
        pub unread: u32,
        pub picture: Option<String>,
        pub pinned: bool,
        pub muted: bool,
        pub archived: bool,
        pub local_archive: bool,
        pub snoozed: Option<i64>,
        pub held: bool,
        pub workspace: bool,
        pub tags: Vec<String>,
    }
    pub struct ListKind {
        pub id: String,
        pub filter: bool,
        pub shown: bool,
        pub foreign: bool,
    }
    /// What the first page gives in full, then only for a row that came, changed, or moved.
    pub struct ListPlace {
        pub key: String,
        pub index: u32,
        pub section: Option<String>,
        pub person: Option<PersonLine>,
    }
    pub struct PersonLine {
        pub id: String,
        pub title: String,
        pub said: String,
        pub mine: bool,
        pub at: i64,
        pub unread: u32,
        pub picture: Option<String>,
        pub pinned: bool,
        pub muted: bool,
    }
    pub struct ListNews {
        pub whole: bool,
        pub total: u32,
        pub pinned_start: u32,
        pub pinned_end: u32,
        pub put: Vec<ListPlace>,
        pub gone: Vec<String>,
    }
    pub struct ListBadge {
        pub tab: String,
        pub chats: u32,
        pub unread: u32,
    }
    /// Result of one batch of writes to the phone, including what an Undo would do.
    pub struct ListMoves {
        pub moved: Vec<i64>,
        pub failed: u32,
        pub undo: Option<bool>,
    }
    /// One reading of the archive while its page is closed.
    pub struct ListMark {
        pub key: String,
        pub unread: bool,
    }
    /// Row positions on the live handles, even when two linked accounts use the same chat id.
    pub struct ArchiveBatch {
        pub parallel: Vec<u32>,
        pub sequential: Vec<u32>,
    }
    pub struct ListTotal {
        pub read: u32,
        pub failed: u32,
    }
}

names! {
    /// Gestures that affect how long read chats stay among the unread ones.
    pub enum ListMotion { Touch, Down, Up, Settle }
}

impl ListItem {
    fn into_row(self, linked: &Linked) -> Option<Row> {
        let mut row = Row {
            phone: self.key.starts_with("t:"),
            key: self.key,
            address: self.address,
            title: self.title,
            names: self.names,
            numbers: self.numbers,
            said: self.said,
            mine: self.mine,
            draft: self.draft,
            at: self.at.max(self.active),
            live: self.live,
            unread: self.unread,
            picture: self.picture,
            pinned: self.pinned,
            muted: self.muted,
            archived: self.archived,
            local_archive: self.local_archive,
            snoozed: self.snoozed,
            held: self.held,
            workspace: self.workspace,
            packs: self.tags.len() > 1,
            tags: self.tags,
            ..Row::default()
        };
        if let Some(service) = self.service {
            let (_, id) = row.key.strip_prefix("n:")?.split_once(':')?;
            let chat = linked.listed(service, id)?;
            if row.title.is_empty() {
                row.title.clone_from(&chat.title);
            }
            if row.said.is_empty() {
                row.said.clone_from(&chat.said);
            }
            row.picture.clone_from(&chat.picture);
            row.mine = chat.from_me;
            row.at = chat.at;
            row.unread = chat.unread;
            row.muted = chat.muted;
        }
        Some(row)
    }
}

fn person_line(row: &Row) -> Option<PersonLine> {
    let id = row.key.strip_prefix("n:linked:")?;
    Some(PersonLine {
        id: id.into(),
        title: row.title.clone(),
        said: row.said.clone(),
        mine: row.mine,
        at: row.at,
        unread: row.unread,
        picture: row.picture.clone(),
        pinned: row.pinned,
        muted: row.muted,
    })
}

fn sections(kinds: Vec<ListKind>) -> Vec<Section> {
    kinds.into_iter().map(|it| Section { id: it.id, filter: it.filter, shown: it.shown, foreign: it.foreign, ..Section::default() }).collect()
}

fn tab(name: &str) -> Tab {
    match name {
        "" => Tab::Messages,
        "*archive" => Tab::Archive,
        "*hidden" => Tab::Hidden,
        "*other" => Tab::Others,
        _ => name.strip_prefix("*inbox-").map_or_else(|| Tab::Section(name.into()), |it| Tab::Network(it.into())),
    }
}
fn name(tab: &Tab) -> String {
    match tab {
        Tab::Messages => String::new(),
        Tab::Archive => "*archive".into(),
        Tab::Hidden => "*hidden".into(),
        Tab::Others => "*other".into(),
        Tab::Network(id) => format!("*inbox-{id}"),
        Tab::Section(id) => id.clone(),
    }
}

#[derive(Default)]
pub struct Lists {
    views: BTreeMap<u32, View>,
    phones: HashMap<u32, Pages>,
}

#[derive(Default)]
struct View {
    list: List,
    typed: String,
    /// Where the screen has each row and the revision it has.
    sent: HashMap<String, (usize, u32)>,
    news: Option<ListNews>,
    dirty: bool,
    pinned: (usize, usize),
}

impl Engine for Lists {
    fn commit(&mut self) -> Vec<crate::blocks::Block> {
        for view in self.views.values_mut() {
            if std::mem::take(&mut view.dirty) {
                view.changed();
            }
        }
        Vec::new()
    }
    fn settle(&mut self) {
        for view in self.views.values_mut() {
            view.news = None;
        }
    }
}

impl View {
    fn changes(&self, window: &super::Window<'_>, first: bool) -> Option<ListNews> {
        let mut put = vec![];
        let mut gone: HashSet<_> = if first { HashSet::new() } else { self.sent.keys().collect() };
        let mut next = 0;
        for (index, shown) in window.rows.iter().enumerate() {
            let key = &shown.row.key;
            gone.remove(key);
            if !first
                && let Some(&(old, rev)) = self.sent.get(key)
                && old >= next
                && rev == shown.rev
            {
                // Unchanged rows left on the screen are already in this order.
                next = old + 1;
                continue;
            }
            put.push(ListPlace { key: key.clone(), index: index as u32, section: shown.section.map(Into::into), person: person_line(shown.row) });
        }
        let mut gone: Vec<_> = gone.into_iter().cloned().collect();
        gone.sort_unstable();
        let (start, end) = window.pinned;
        (first || !put.is_empty() || !gone.is_empty() || self.pinned != window.pinned).then_some(ListNews {
            whole: first,
            total: window.total as u32,
            pinned_start: start as u32,
            pinned_end: end as u32,
            put,
            gone,
        })
    }

    fn changed(&mut self) {
        // Keep the last places in the same pass. A search and a sort can be costly on a long list.
        let window = self.list.window(&self.list.look.0, &self.typed, 0, usize::MAX);
        self.news = self.changes(&window, false);
        if let Some(news) = &self.news {
            self.pinned = window.pinned;
            for key in &news.gone {
                self.sent.remove(key);
            }
            for (index, shown) in window.rows.into_iter().enumerate() {
                let key = &shown.row.key;
                if let Some(place) = self.sent.get_mut(key) {
                    *place = (index, shown.rev);
                } else {
                    self.sent.insert(key.clone(), (index, shown.rev));
                }
            }
        }
    }
}

/// One timer for every list, including an archive open over Messages.
const TIMER: &str = "chat lists";

fn arm(core: &mut Core) {
    match core.lists.views.values().filter_map(|it| it.list.wake()).min() {
        Some(at) => core.later(TIMER, at.saturating_sub(core.now).max(0), wake),
        None => core.not_later(TIMER),
    }
}

fn wake(core: &mut Core) {
    for view in core.lists.views.values_mut() {
        let before = view.list.rev();
        view.list.tick(core.now);
        if view.list.rev() != before {
            view.dirty = true;
        }
    }
    arm(core);
}

calls! {
    now {
        pub fn list_text_line(people: Vec<SmsDisplay>, title: Option<String>, grouped: bool, friend: Option<&str>, snippet: &str) -> ListTextLine {
            let names = people.iter().map(|p| sms_label(&p.address, p.name.as_deref(), p.business.as_deref())).collect();
            let numbers: Vec<_> = people.iter().map(|p| p.address.clone()).collect();
            let caption = sms_caption(people, title, grouped);
            let peer = numbers.first().filter(|_| merged_private(numbers.len() as u32, caption.group));
            let own = peer.is_some_and(|who| who.starts_with('@') && friend == Some(who.as_str()));
            let address = peer.map(|who| format!("text:{who}"));
            ListTextLine { title: caption.title, names, numbers, address, own, mine: snippet.starts_with("You: ") }
        }
        /// A private text may also contribute to a linked row on the opposite page.
        pub fn list_linked_text(group: bool, people: u32, linked: bool, archived: bool, page: Option<bool>) -> bool {
            merged_private(people, group) && linked && page != Some(archived)
        }
        pub fn list_chosen(archived: bool, section: Option<&str>) -> String {
            if archived { name(&Tab::Archive) } else { section.unwrap_or_default().into() }
        }
        /// How the device reads the phone: lot sizes and delays, in milliseconds.
        pub fn list_reading() -> PhoneReading {
            PhoneReading { first: 40, lot: 250, most_alone: 12, soon: 250, after_read: 60, latest: 1000, slow: 350 }
        }
        /// An archive is one unpaged request. The first regular lot also asks
        /// for all pinned rows. Only a continuation offset can start another lot.
        pub fn list_lot(archived: bool, first: bool, next: Option<i64>) -> Option<PhoneLot> {
            if archived {
                return first.then_some(PhoneLot { archived, limit: 0, offset: 0, pinned: false, start: false });
            }
            let offset = if first { 0 } else { next? };
            let read = list_reading();
            let start = offset == 0;
            Some(PhoneLot { archived, limit: if start { read.first } else { read.lot }, offset, pinned: start, start })
        }
        /// A page short enough to be complete supersedes any individual refresh.
        pub fn list_recent(wanted: Vec<i64>, seen: Vec<i64>, next: Option<i64>) -> PhoneRecent {
            let whole = next.is_none();
            PhoneRecent { whole, wanted: list_remaining(wanted, seen, whole) }
        }
        /// For an immediate edit return the positions to change, for removal those to keep.
        /// An unloaded screen or an empty request needs no notification.
        pub fn list_patch(held: Option<Vec<i64>>, requested: Vec<i64>, remove: bool) -> Option<Vec<u32>> {
            let held = held?;
            if requested.is_empty() { return None; }
            let ids: HashSet<_> = requested.into_iter().collect();
            Some(held.iter().enumerate().filter_map(|(i, id)| (ids.contains(id) != remove).then_some(i as u32)).collect())
        }
        /// Ask the screen about external changes only if these rows would otherwise stay put.
        pub fn list_repaint(error: bool, before: bool, more: bool, shown: u32, today: u32, same: bool) -> bool {
            list_notify(error, before != more, shown != today, same, false)
        }
        /// A burst of events asks for one read, even with a later change of kind.
        pub fn list_request(
            state: Option<PhoneProgress>,
            event: PhoneEvent,
            thread: Option<i64>,
            archived: bool,
            loaded: bool,
            last: bool,
        ) -> PhoneAsk {
            requested(state, event, thread, archived, loaded, last)
        }
        /// Threads already present in a recent page need no individual read.
        pub fn list_remaining(wanted: Vec<i64>, seen: Vec<i64>, whole: bool) -> Vec<i64> {
            if whole {
                return vec![];
            }
            wanted.into_iter().filter(|id| !seen.contains(id)).collect()
        }
        pub fn list_notify(error: bool, more_changed: bool, new_day: bool, same: bool, stale: bool) -> bool {
            error || more_changed || new_day || !same || stale
        }
        /// The line for a person, including outside the list, from their chats in linking order.
        pub fn list_person(id: &str, members: Vec<PersonLine>, archived: Vec<bool>, page: Option<bool>) -> Option<PersonLine> {
            let rows: Vec<_> = members.into_iter().zip(archived).map(|(it, away)| {
                let phone = it.id.starts_with("text:");
                Row {
                    phone, mine: if phone { it.said.starts_with("You: ") } else { it.mine },
                    title: it.title, said: it.said, at: it.at, unread: it.unread, picture: it.picture,
                    pinned: it.pinned, muted: it.muted, archived: page.is_some() && away, ..Row::default()
                }
            }).collect();
            // The network's active-page lookup combines only its live members. An
            // open conversation (no page) can still address every linked member.
            let drawn: Vec<_> = rows.iter().filter(|it| page != Some(false) || !it.archived).collect();
            let line = people::row_of(id, &drawn)?;
            if page.is_some_and(|away| away != line.archived) { return None; }
            person_line(&line)
        }
        /// A menu can ask between a network changing and its next notification.
        /// Use the latest rows with the same folding, sections and counts as the feed.
        pub fn list_unread(chosen: &str, kinds: Vec<ListKind>, others: bool, links: &str, items: Vec<ListItem>, now: i64) -> u32 {
            let mut list = List::default();
            list.set_sections(sections(kinds), others, "", now);
            list.read_links(links, now);
            let linked = Linked::default();
            for mut item in items {
                // These are complete rows, including the network's latest unread field.
                item.service = None;
                if let Some(row) = item.into_row(&linked) { list.put(row, now); }
            }
            list.counts.get(&tab(chosen)).map_or(0, |it| it.unread)
        }
        /// The chats to read in an archive that is not open. It has no spaces to read.
        pub fn list_archive_read(rows: Vec<ListMark>) -> Vec<String> {
            rows.into_iter().filter(|it| it.unread && !it.key.starts_with("s:")).map(|it| it.key).collect()
        }
        /// Start all network reads together, then mark phone threads one at a time.
        pub fn list_archive_batch(phone: Vec<bool>, networks: Vec<i64>) -> ArchiveBatch {
            ArchiveBatch {
                parallel: networks.iter().enumerate().filter_map(|(i, n)| (*n > 0).then_some(i as u32)).collect(),
                sequential: phone.iter().enumerate().filter_map(|(i, unread)| unread.then_some(i as u32)).collect(),
            }
        }
        /// What was read, after the phone and the services have all answered.
        pub fn list_read_result(results: Vec<bool>) -> ListTotal {
            let read = results.iter().filter(|it| **it).count() as u32;
            ListTotal { read, failed: results.len() as u32 - read }
        }
        /// What the phone moved. Only successful writes may be undone, once.
        pub fn list_archive_result(ids: Vec<i64>, results: Vec<bool>, archived: bool, undo: bool) -> ListMoves {
            let moved: Vec<_> = ids.iter().zip(results).filter_map(|(id, ok)| ok.then_some(*id)).collect();
            ListMoves { failed: (ids.len() - moved.len()) as u32, undo: (!undo && !moved.is_empty()).then_some(!archived), moved }
        }
        /// The dock counts the badges actually on the navigation.
        pub fn list_dock(messages: u32, archive: Option<u32>, circles: Vec<u32>, requests: u32) -> u32 {
            circles.into_iter().chain(archive).chain([requests]).fold(messages, u32::saturating_add)
        }
    }
    turn {
        /// Each lot of the phone's list. A single updated row begins a reading that does not remove other rows.
        pub fn list_page(core: &mut Core, view: u32, lot: Vec<PhoneLine>, gone: Vec<i64>, start: bool, last: bool, floor: Option<i64>) -> PhonePage {
            core.lists.phones.entry(view).or_default().take(lot, gone, start, last, floor)
        }
        pub fn list_pages_end(core: &mut Core, view: u32) {
            core.lists.phones.remove(&view);
        }

        /// All the rows on the first turn and then those that changed. None for a choice or links that stayed as they were.
        pub fn list_show(core: &mut Core, update: ListUpdate<'_>) {
            let ListUpdate { view, chosen, typed, watching, open, floor, kinds, others, links, put, gone } = update;
            let now = core.now;
            let v = core.lists.views.entry(view).or_default();
            let list = &mut v.list;
            let before = list.rev();
            let tab = tab(chosen);
            let look = list.look.0 != tab || typed != v.typed;
            if look {
                list.look(tab, !typed.trim().is_empty(), now);
                v.typed = typed.into();
            }
            if list.hold.watched != watching { list.watch(watching, now); }
            if list.open.as_deref() != open { list.open(open, now); }
            if let Some(kinds) = kinds {
                list.set_sections(sections(kinds), others, "", now);
            }
            if let Some(links) = links { list.read_links(links, now); }
            for key in gone { list.remove(&key, now); }
            let own: HashMap<_, _> = if put.iter().any(|it| it.address.starts_with("text:@")) {
                core.chats.list_texts().map(|(id, address, last, draft)| (id, (address, last, draft))).collect()
            } else {
                HashMap::new()
            };
            for mut item in put {
                let key = item.key.clone();
                if let Some(thread) = key.strip_prefix("t:").and_then(|it| it.parse::<i64>().ok())
                    && let Some(&(address, last, draft)) = own.get(&thread)
                    && item.address.strip_prefix("text:") == Some(address)
                {
                    item.draft = draft.unwrap_or_default().into();
                    if let Some(last) = last {
                        item.mine = last.out && address != crate::chats::NOTES;
                        let said = crate::open_chat::words::message_line(&last.body);
                        item.said = if item.mine { format!("You: {said}") } else { said.into() };
                    }
                }
                match item.into_row(&core.linked) {
                    Some(row) => { list.put(row, now); }
                    None => list.remove(&key, now),
                }
            }
            let moved = list.floor != floor;
            list.floor = floor;
            if look || moved || before != list.rev() { v.dirty = true; }
            arm(core);
        }
        /// The list is gone.
        pub fn list_end(core: &mut Core, view: u32) {
            core.lists.views.remove(&view);
            arm(core);
        }
        pub fn list_motion(core: &mut Core, view: u32, motion: ListMotion) {
            let Some(v) = core.lists.views.get_mut(&view) else { return };
            let before = v.list.rev();
            match motion {
                ListMotion::Touch => v.list.touch(core.now),
                ListMotion::Down => v.list.finger(true, core.now),
                ListMotion::Up => v.list.finger(false, core.now),
                ListMotion::Settle => v.list.settle(core.now),
            }
            if v.list.rev() != before { v.dirty = true; }
            arm(core);
        }
        /// A press that will read this row, including where the phone answers a little later.
        pub fn list_press(core: &mut Core, view: u32, key: &str) {
            if let Some(v) = core.lists.views.get_mut(&view) { v.list.press(key, core.now); }
            arm(core);
        }
        /// Every unread row of the tab, including what has not yet been drawn. The same rule as its badge.
        pub fn list_read_all(core: &mut Core, view: u32, chosen: &str) -> Vec<String> {
            let Some(v) = core.lists.views.get_mut(&view) else { return vec![] };
            let tab = tab(chosen);
            let rows: Vec<_> = v.list.lines.values().filter(|it| it.row.unread > 0 && v.list.counts_in(&tab, it)).map(|it| it.row.key.clone()).collect();
            v.list.hold.press_all(&rows, core.now);
            arm(core);
            rows
        }
        /// The screen may not have drawn a given person before marking the whole tab read.
        pub fn list_read_rows(core: &mut Core, view: u32, chosen: &str) -> Vec<ListReadRow> {
            list_read_all(core, view, chosen).into_iter().map(|key| {
                let person = key.strip_prefix("n:linked:").map(String::from);
                ListReadRow { key, person }
            }).collect()
        }
        /// Conversations that can be selected as a group in this tab, regardless of its search.
        pub fn list_select(core: &mut Core, view: u32, chosen: &str) -> Vec<i64> {
            let Some(v) = core.lists.views.get(&view) else { return vec![] };
            v.list.keys(&tab(chosen), "").into_iter().filter_map(|key| key.strip_prefix("t:")?.parse().ok()).collect()
        }
        /// The new value of the pin, or none if the row has gone.
        pub fn list_pin(core: &mut Core, view: u32, key: &str) -> Option<bool> {
            Some(!core.lists.views.get(&view)?.list.line(key)?.row.pinned)
        }
        /// The new value of the mute, or none if the row has gone.
        pub fn list_mute(core: &mut Core, view: u32, key: &str) -> Option<bool> {
            Some(!core.lists.views.get(&view)?.list.line(key)?.row.muted)
        }
        /// The new archive state of the row.
        pub fn list_archive(core: &mut Core, view: u32, key: &str) -> Option<bool> {
            Some(!core.lists.views.get(&view)?.list.line(key)?.row.archived)
        }
    }
    watch {
        /// The sizes of the tabs and what Mark all read would read, in each.
        pub fn badges(core: &Core, view: u32) -> Vec<ListBadge> {
            let Some(v) = core.lists.views.get(&view) else { return vec![] };
            let mut badges: Vec<_> = v.list.counts.iter().filter(|(_, n)| n.chats > 0 || n.unread > 0).map(|(tab, n)| ListBadge {
                tab: name(tab), chats: n.chats, unread: n.unread,
            }).collect();
            badges.sort_unstable_by(|a,b| a.tab.cmp(&b.tab));
            badges
        }
    }
    feed {
        /// The chosen tab and search of one open list, in order. Remove the changed and gone keys, then insert in the places given.
        pub fn chat_list(core: &Core, first: bool, view: u32) -> Option<ListNews> {
            let v = core.lists.views.get(&view)?;
            if first { v.changes(&v.list.window(&v.list.look.0, &v.typed, 0, usize::MAX), true) } else { v.news.clone() }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calls::Outcome;
    use crate::running::tests::Device;
    use crate::wire::{In, Put, Take};

    fn item(key: &str, at: i64, unread: u32) -> ListItem {
        ListItem {
            key: key.into(),
            service: None,
            address: String::new(),
            title: key.into(),
            names: vec![],
            numbers: vec![],
            said: String::new(),
            mine: false,
            draft: String::new(),
            at,
            active: 0,
            live: false,
            unread,
            picture: None,
            pinned: false,
            muted: false,
            archived: false,
            local_archive: false,
            snoozed: None,
            held: false,
            workspace: false,
            tags: vec![],
        }
    }
    fn screen(d: &mut Device) {
        d.feed(9, |core, first, _, out| {
            if let Some(news) = chat_list(core, first, 1) {
                news.put(out);
            }
            Outcome::Done
        });
    }
    fn news(d: &mut Device) -> ListNews {
        assert_eq!(d.seen.len(), 1);
        ListNews::take(&mut In::new(&d.seen.pop().unwrap().what)).unwrap()
    }
    fn update<'a>(view: u32, chosen: &'a str, links: Option<&'a str>, put: Vec<ListItem>) -> ListUpdate<'a> {
        ListUpdate { view, chosen, typed: "", watching: true, open: None, floor: None, kinds: None, others: true, links, put, gone: vec![] }
    }
    fn show(d: &mut Device, put: Vec<ListItem>) {
        d.turn(|core| list_show(core, update(1, "", None, put)));
    }

    #[test]
    fn a_feed_moves_only_the_one_read_here_and_lets_go_in_its_own_time() {
        let mut d = Device::new([]);
        screen(&mut d);
        show(&mut d, vec![item("t:1", 10, 0), item("t:2", 2, 1)]);
        let first = news(&mut d);
        assert!(first.whole);
        assert_eq!(first.put[0].key, "t:2");
        assert_eq!(d.turn(|core| list_read_all(core, 1, "")), ["t:2"]);
        show(&mut d, vec![item("t:2", 2, 0)]);
        let read = news(&mut d);
        assert!(!read.whole);
        assert_eq!(read.put.len(), 1);
        assert_eq!(read.put[0].index, 0);
        assert_eq!(d.wake, Some(120_000));
        d.now = 120_000;
        show(&mut d, vec![item("s:a", 20, 1)]);
        let moved = news(&mut d);
        assert_eq!(moved.put.iter().map(|it| (it.key.as_str(), it.index)).collect::<Vec<_>>(), [("s:a", 0), ("t:2", 2)]);
        d.turn(|core| list_end(core, 1));
        assert!(badges(&d.core, 1).is_empty());
        assert!(d.wake.is_none());
    }

    #[test]
    fn the_badge_and_mark_all_agree_even_during_a_search_and_a_partial_phone_read() {
        let mut d = Device::new([]);
        let mut hidden = item("n:x:hi", 10, 1);
        hidden.tags.push("spam".into());
        let mut pending = item("n:x:pending", 20, 1);
        pending.held = true;
        let mut channel = item("n:x:channel", 15, 1);
        channel.workspace = true;
        let mut old = item("t:8", 1, 1);
        old.tags.push("spam".into());
        let kinds = vec![ListKind { id: "spam".into(), filter: true, shown: false, foreign: false }];
        d.turn(|core| {
            list_show(
                core,
                ListUpdate {
                    typed: "nothing",
                    floor: Some(25),
                    kinds: Some(kinds),
                    ..update(1, "", None, vec![hidden, pending, channel, old, item("s:here", 5, 1)])
                },
            )
        });
        assert_eq!(chat_list(&d.core, true, 1).unwrap().total, 0);
        for (tab, count) in [("", 2), ("*inbox-x", 2), ("*hidden", 2), ("spam", 2)] {
            let badge = badges(&d.core, 1).into_iter().find(|it| it.tab == tab).unwrap();
            let read = d.turn(|core| list_read_all(core, 1, tab));
            assert_eq!((badge.unread, read.len()), (count, count as usize));
            assert!(!read.contains(&"n:x:pending".into()));
        }
    }

    #[test]
    fn a_menu_can_count_a_later_reading_without_changing_the_open_view() {
        let links = "50\u{1e}m:x:a\u{1e}person\u{1f}51\u{1e}m:y:b\u{1e}person";
        let mut a = item("n:x:a", 1, 0);
        a.address = "x:a".into();
        let mut b = item("n:y:b", 2, 2);
        b.address = "y:b".into();
        let mut d = Device::new([]);
        let items = vec![a.clone(), b.clone()];
        d.turn(|core| list_show(core, update(1, "", Some(links), items.clone())));
        assert_eq!(list_unread("", vec![], true, links, items, 0), 1);
        a.unread = 4;
        let items = vec![a, b, item("n:x:c", 3, 1)];
        assert_eq!(list_unread("", vec![], true, links, items.clone(), 0), 2);
        assert_eq!(list_unread("*inbox-y", vec![], true, links, items.clone(), 0), 1);
        assert_eq!(list_unread("", vec![], true, "", items, 0), 3);
        assert_eq!(badges(&d.core, 1).into_iter().find(|it| it.tab.is_empty()).unwrap().unread, 1);
    }

    #[test]
    fn a_network_lookup_needs_two_chats_on_the_active_page() {
        let rows = ["Kevin", "kevo", "Kevin O."].map(|title| PersonLine {
            id: title.into(),
            title: title.into(),
            said: String::new(),
            mine: false,
            at: 1,
            unread: 1,
            picture: None,
            pinned: false,
            muted: false,
        });
        let lookup = |page, archived| list_person("person", rows.to_vec(), archived, page);
        let active = lookup(Some(false), vec![true, false, false]).unwrap();
        assert_eq!((active.title.as_str(), active.unread), ("kevo", 2));
        assert!(lookup(Some(false), vec![true, true, false]).is_none());
        assert!(lookup(Some(true), vec![true, true, false]).is_none());
        assert_eq!(lookup(Some(true), vec![true; 3]).unwrap().unread, 3);
        assert_eq!(lookup(None, vec![true, true, false]).unwrap().unread, 3);
    }

    #[test]
    fn the_home_list_and_archive_share_links_but_keep_their_own_pages() {
        let mut d = Device::new([]);
        let links = "50\u{1e}m:text:12\u{1e}person\u{1f}51\u{1e}m:x:hi\u{1e}person";
        let mut text = item("t:8", 1, 0);
        text.address = "text:12".into();
        let mut chat = item("n:x:hi", 5, 1);
        chat.address = "x:hi".into();
        chat.archived = true;
        for (id, tab) in [(1, ""), (2, "*archive")] {
            d.turn(|core| list_show(core, update(id, tab, Some(links), vec![text.clone(), chat.clone()])));
        }
        let shown = chat_list(&d.core, true, 1).unwrap();
        let person = shown.put[0].person.as_ref().unwrap();
        assert_eq!((person.id.as_str(), person.title.as_str(), person.unread), ("person", "t:8", 0));
        assert_eq!(chat_list(&d.core, true, 2).unwrap().total, 0);
        text.archived = true;
        for (id, tab) in [(2, "*archive"), (1, "")] {
            d.turn(|core| list_show(core, update(id, tab, None, vec![text.clone()])));
        }
        assert_eq!(chat_list(&d.core, true, 1).unwrap().total, 0);
        assert_eq!(chat_list(&d.core, true, 2).unwrap().put[0].person.as_ref().unwrap().unread, 1);
        assert_eq!(d.turn(|core| list_read_all(core, 2, "*archive")), ["n:linked:person"]);
    }

    #[test]
    fn archive_reads_use_each_live_handle_and_count_partial_results() {
        use crate::json::Json;
        let samples = Json::read(include_str!("../../vectors/archive_read_v0166.json")).unwrap();
        for sample in samples.list().unwrap() {
            let [phone, networks, sequential, parallel, read, failed] = sample.list().unwrap() else { panic!() };
            let batch = list_archive_batch(
                phone.list().unwrap().iter().map(|v| v.bool().unwrap()).collect(),
                networks.list().unwrap().iter().map(|v| v.int().unwrap()).collect(),
            );
            assert_eq!(Json::from(batch.sequential.iter().copied().map(i64::from).collect::<Vec<_>>()), *sequential);
            assert_eq!(Json::from(batch.parallel.iter().copied().map(i64::from).collect::<Vec<_>>()), *parallel);
            // The released Dart recording refuses thread 3 and the second chat on each account.
            let phone = batch.sequential.iter().map(|i| *i != 2);
            let total = list_read_result(phone.chain(batch.parallel.iter().map(|i| i % 2 == 0)).collect());
            assert_eq!((i64::from(total.read), i64::from(total.failed)), (read.int().unwrap(), failed.int().unwrap()));
        }
    }

    #[test]
    fn a_declined_write_is_never_undone() {
        let changed = list_archive_result(vec![1, 2, 3], vec![true, false, true], true, false);
        assert_eq!(changed, ListMoves { moved: vec![1, 3], failed: 1, undo: Some(false) });
        assert_eq!(list_archive_result(changed.moved, vec![true, true], false, true).undo, None);
        assert_eq!(list_read_result(vec![false, true]), ListTotal { read: 1, failed: 1 });
        assert_eq!(list_dock(3, None, vec![1, 2], 1), 7);
    }
}

fn requested(state: Option<PhoneProgress>, event: PhoneEvent, thread: Option<i64>, archived: bool, loaded: bool, last: bool) -> PhoneAsk {
    use PhoneEvent::*;
    let read = list_reading();
    let state = state.unwrap_or(PhoneProgress { reading: false, slow: false, more: false, whole: 0, newest: false, wanted: vec![] });
    let mut ask = PhoneAsk { state, fetch: PhoneFetch::Wait, wanted: vec![], wait: None, latest: None, quiet: false, tell: false };
    let s = &mut ask.state;
    match event {
        Begin => {
            s.reading = true;
            s.newest = false;
            s.wanted.clear();
        }
        Slow => {
            ask.tell = s.reading && !s.slow;
            s.slow |= s.reading;
        }
        Changed | Refresh => {
            let refresh = event == Refresh && thread != Some(-1);
            s.newest |= !refresh;
            if let Some(id) = thread.filter(|id| *id != -1)
                && s.wanted.len() <= read.most_alone as usize
                && !s.wanted.contains(&id)
            {
                s.wanted.push(id);
            }
            ask.wait = Some(if refresh { read.after_read } else { read.soon });
        }
        CatchUp => {
            if !s.reading {
                ask.fetch = if archived || !loaded || s.wanted.len() > read.most_alone as usize {
                    PhoneFetch::Load
                } else if s.newest {
                    PhoneFetch::Recent
                } else {
                    PhoneFetch::Singles
                };
                ask.wanted = std::mem::take(&mut s.wanted);
                s.newest = false;
            }
        }
        Page | Updated => {
            if last {
                s.whole = s.whole.saturating_add(1);
            }
            if event == Page {
                ask.tell = true;
                ask.quiet = true;
                s.slow = false;
                s.more = !last;
            } else if last {
                s.more = false;
            }
        }
        Failed => {
            s.more = false;
            ask.tell = true;
        }
        Finished => {
            ask.tell = s.slow;
            ask.quiet = true;
            s.slow = false;
            s.reading = false;
            if s.newest || !s.wanted.is_empty() {
                ask.wait = Some(0);
            }
        }
    }
    ask.latest = ask.wait.map(|_| read.latest);
    ask
}

#[cfg(test)]
mod feed_tests {
    use super::*;
    use crate::json::Json;
    #[test]
    fn text_sources_and_other_pages() {
        let cases = Json::read(include_str!("../../vectors/chat_adapters_v1.json")).unwrap();
        for row in cases.get("rows").unwrap().list().unwrap() {
            let flag = |key| row.get(key).unwrap().bool().unwrap();
            let people: Vec<_> = row
                .get("people")
                .unwrap()
                .list()
                .unwrap()
                .iter()
                .map(|p| SmsDisplay { address: p.str().unwrap().into(), name: None, business: None, group: None })
                .collect();
            let linked = people.first().is_some_and(|p| matches!(p.address.as_str(), "@a" | "123"));
            let include = !flag("other") || list_linked_text(flag("group"), people.len() as u32, linked, flag("archived"), Some(false));
            assert_eq!(include, flag("include"));
            let line = list_text_line(people, None, flag("group"), row.get_str("friend"), row.get_str("snippet").unwrap());
            assert_eq!(line.names, line.numbers);
            assert_eq!(line.address, row.get_str("person").map(|p| format!("text:{p}")));
            assert_eq!((line.own, line.mine), (flag("own"), flag("mine")));
        }
        let group = SmsDisplay { address: "@amy".into(), name: Some("Amy Jo".into()), business: None, group: Some("group".into()) };
        let line = list_text_line(vec![group], None, false, Some("@amy"), "");
        assert_eq!(line.names, ["Amy Jo"]);
        assert_eq!(line.numbers, ["@amy"]);
        assert_eq!(line.address, None);
        assert!(!line.own);
        assert_eq!(list_chosen(true, Some("spam")), "*archive");
        assert_eq!(list_chosen(false, None), "");
        assert!(list_linked_text(false, 1, true, false, None));
        assert!(!list_linked_text(false, 1, true, true, Some(true)));
    }

    #[test]
    fn page_contract_and_optimistic_changes() {
        let cases = Json::read(include_str!("../../vectors/chat_adapters_v1.json")).unwrap();
        for row in cases.get("pages").unwrap().list().unwrap() {
            let flag = |key| row.get(key).unwrap().bool().unwrap();
            let archived = flag("archived");
            let at = row.get("at").unwrap().int().unwrap();
            let lot = list_lot(archived, at == 0, Some(at)).unwrap();
            assert_eq!((lot.archived, lot.offset, lot.start, lot.pinned), (archived, at, flag("start"), flag("pinned")));
            assert_eq!(Some(i64::from(lot.limit)), row.get("limit").unwrap().int());
            let next = row.get("next").unwrap().int();
            assert_eq!(list_lot(archived, false, next).is_none(), flag("last"));
            if !archived {
                let recent = list_recent(vec![1, 2], vec![2], next);
                assert_eq!(recent.whole, flag("last"));
                assert_eq!(recent.wanted, if recent.whole { vec![] } else { vec![1] });
            }
        }
        for row in cases.get("patches").unwrap().list().unwrap() {
            let ids = |key| row.get(key).unwrap().list().map(|items| items.iter().map(|it| it.int().unwrap()).collect::<Vec<_>>());
            let held = ids("held");
            let requested = ids("ids").unwrap();
            let removed = list_patch(held.clone(), requested.clone(), true)
                .map(|keep| keep.into_iter().map(|i| held.as_ref().unwrap()[i as usize]).collect::<Vec<_>>());
            assert_eq!(removed, ids("removed"));
            let changed = list_patch(held.clone(), requested, false).map(|patch| {
                let mut held = held.unwrap();
                for i in patch {
                    held[i as usize] *= -1;
                }
                held
            });
            assert_eq!(changed, ids("changed"));
        }
        assert!(!list_repaint(false, true, true, 1, 1, true));
        assert!(list_repaint(false, true, true, 1, 2, true));
        assert!(list_repaint(false, true, false, 1, 1, true));
    }

    #[test]
    fn requests_match_the_phone_trace() {
        let cases = Json::read(include_str!("../../vectors/chat_feed_v1.json")).unwrap();
        for example in cases.list().unwrap() {
            let mut state = None;
            let event = if example.get("refresh").unwrap().bool() == Some(true) { PhoneEvent::Refresh } else { PhoneEvent::Changed };
            for id in example.get("threads").unwrap().list().unwrap() {
                state = Some(list_request(state, event, id.int(), false, true, false).state);
            }
            let ask = list_request(state, PhoneEvent::CatchUp, None, false, true, false);
            let mut sent = vec![];
            match ask.fetch {
                PhoneFetch::Load => sent.extend(["lot 0".to_owned(), "lot 40".to_owned()]),
                PhoneFetch::Recent => {
                    sent.push("lot 0".into());
                    sent.extend(list_remaining(ask.wanted, (1..=40).collect(), false).iter().map(|id| format!("one {id}")));
                }
                PhoneFetch::Singles => sent.extend(ask.wanted.iter().map(|id| format!("one {id}"))),
                PhoneFetch::Wait => panic!("missing read"),
            }
            assert_eq!(Json::from(sent), *example.get("asked").unwrap());
        }
    }
}
