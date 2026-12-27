//! Common menu and space actions. All indexes refer to the snapshot the
//! caller supplied, so no widget, pointer or platform object crosses the wire.
use crate::text::{is_gap, units};
use crate::{calls, names, wire};
use std::collections::{HashMap, HashSet};

names! {
    pub enum PageIntro { Next, Stop, Show }
}
wire! {
    pub struct PageDraftPlace<'a> {
        pub room: &'a str,
        pub actor: &'a str,
        pub thread: Option<&'a str>,
    }
    pub struct PageComposerInput<'a> {
        pub text: &'a str,
        pub editing: bool,
        pub files: bool,
        pub picked: bool,
        pub waiting: bool,
        pub command: bool,
        pub later: bool,
        pub polls: bool,
        pub pick: bool,
        pub images: bool,
    }
    pub struct PageIntroInput {
        pub returning: bool,
        pub started: bool,
        pub ended: bool,
        pub phone: bool,
        pub locked: bool,
        pub calling: bool,
        pub current: bool,
        pub resumed: bool,
    }
    pub struct PageThreadInput<'a> {
        pub previous: u32,
        pub going: u32,
        pub replies: u32,
        pub last: Option<&'a str>,
        pub me: &'a str,
        pub editing: Option<&'a str>,
        pub ids: Vec<&'a str>,
        pub foot: bool,
    }
    pub struct MenuButtonState {
        pub selected: bool,
        pub original: bool,
        pub reminder: bool,
    }
    pub struct MenuButtonPlan {
        pub initial: Option<u32>,
        pub history: bool,
        pub reminders: bool,
    }
    pub struct MenuButtonRow {
        pub indexes: Vec<u32>,
        pub reminders: bool,
    }
    pub struct PageModeratorRoom {
        pub seed: String,
        pub text: bool,
        pub voice: bool,
    }
    pub struct PageRoomChange {
        pub release: Vec<String>,
        pub hold: Vec<u32>,
    }
    pub struct PageModeration {
        pub loading: bool,
        pub ask: bool,
    }
    pub struct PageReview {
        pub answered: bool,
        pub asking: bool,
    }
    pub struct PageHistory {
        pub loading: bool,
        pub unavailable: bool,
    }
    pub struct PageThread {
        pub count: u32,
        pub follow: bool,
        pub stop_editing: bool,
    }
    pub struct PageCallMember {
        pub music: bool,
        pub video: bool,
    }
    pub struct PageCallList {
        pub others: Vec<u32>,
        pub videos: Vec<u32>,
        pub count: u32,
    }
    pub struct PageCallExtras {
        pub hand: bool,
        pub manage: bool,
    }
    pub struct PageCallBanners {
        pub music: bool,
        pub pads: bool,
    }
    pub struct PageCallTools {
        pub stage: bool,
        pub mic_by_role: bool,
        pub camera: bool,
    }
    pub struct PageFloorLine {
        pub id: String,
        pub from: String,
    }
    pub struct PageFloorItem {
        pub index: u32,
        pub from: String,
    }
    pub struct PageTimers {
        pub welcome: i64,
        pub hold: i64,
        pub slow: i64,
        pub play: i64,
        pub skip: i64,
        pub stage: i64,
    }
    pub struct PageInput {
        pub command: bool,
        pub escaped: bool,
        pub blank: bool,
    }
    pub struct PageComposer {
        pub send: bool,
        pub later: bool,
        pub something: bool,
        pub menu: bool,
    }
    pub struct PageMessage {
        pub edit: bool,
        pub remove: bool,
        pub thread: bool,
        pub hover_thread: bool,
    }
    pub struct PageUpload {
        pub menu: bool,
        pub retry: bool,
        pub discard: bool,
        pub copy: bool,
    }
    pub struct PageStage {
        pub local: bool,
        pub pinned: bool,
        pub remote: Option<u32>,
    }
    pub struct PageVideo {
        pub id: String,
        pub video: bool,
        pub screen: bool,
    }
    pub struct PageReply {
        pub thread: Option<String>,
        pub edit: bool,
    }
}

calls! {
    now {
        pub fn face_shade(address: &str, count: u32) -> u32 {
            let mut digits: Vec<_> = address.bytes().rev().filter(u8::is_ascii_alphanumeric).take(10).collect();
            digits.reverse();
            digits.into_iter().fold(0u32, |h, c| h.wrapping_mul(31).wrapping_add(c as u32) & 0x7fffffff) % count.max(1)
        }
        pub fn face_letters(label: &str) -> String {
            let mut letters = units::trim(label).split(is_gap).filter_map(|word| word.as_bytes().first().copied()).filter(u8::is_ascii_alphabetic);
            let Some(first) = letters.next() else {
                return String::new();
            };
            [Some(first), letters.next_back()].into_iter().flatten().map(|b| b.to_ascii_uppercase() as char).collect()
        }
        pub fn menu_press(primary: bool, elapsed: i64) -> bool {
            elapsed <= if primary { 850_000 } else { 2_000_000 }
        }
        pub fn menu_next(index: i64, count: u32, down: bool) -> i64 {
            let count = i64::from(count);
            if count == 0 {
                return -1;
            }
            if index < 0 {
                return if down { 0 } else { count - 1 };
            }
            index.saturating_add(if down { 1 } else { -1 }).rem_euclid(count)
        }
        pub fn menu_sections(sizes: Vec<u32>) -> Vec<u32> {
            sizes.into_iter().enumerate().filter_map(|(i, n)| (n > 0).then_some(i as u32)).collect()
        }
        pub fn menu_buttons(buttons: Vec<MenuButtonState>, grouped: bool) -> MenuButtonPlan {
            let initial = buttons.iter().position(|b| b.selected).map(|i| i as u32).or_else(|| (!buttons.is_empty()).then_some(0));
            MenuButtonPlan { initial, history: grouped && buttons.iter().any(|b| b.original), reminders: buttons.iter().any(|b| b.reminder) }
        }
        pub fn menu_rows(reminders: Vec<bool>) -> Vec<MenuButtonRow> {
            let mut rows = Vec::<MenuButtonRow>::new();
            for (i, timed) in reminders.into_iter().enumerate() {
                if timed && let Some(before) = rows.last_mut().filter(|row| row.reminders) {
                    before.indexes.push(i as u32);
                } else {
                    rows.push(MenuButtonRow { indexes: vec![i as u32], reminders: timed });
                }
            }
            rows
        }
        pub fn page_moderation(opening: bool, rooms: Vec<PageHistory>, reviewer: bool, reviews: Vec<PageReview>) -> PageModeration {
            PageModeration {
                loading: opening || rooms.iter().any(|r| r.loading || r.unavailable),
                ask: reviewer && reviews.iter().any(|r| !r.answered && !r.asking),
            }
        }
        /// A repeated seed takes the last channel at the first channel's position.
        pub fn page_moderator_rooms(rooms: Vec<PageModeratorRoom>, held: Vec<String>) -> PageRoomChange {
            let mut by_seed = HashMap::new();
            let mut order = vec![];
            for (i, r) in rooms.into_iter().enumerate() {
                if !r.text && !r.voice {
                    continue;
                }
                if by_seed.insert(r.seed.clone(), i as u32).is_none() {
                    order.push(r.seed);
                }
            }
            let release = held.iter().filter(|id| !by_seed.contains_key(*id)).cloned().collect();
            let held: HashSet<_> = held.into_iter().collect();
            let hold = order.into_iter().filter(|id| !held.contains(id)).map(|id| by_seed[&id]).collect();
            PageRoomChange { release, hold }
        }
        pub fn page_thread_outgoing(threads: Vec<Option<String>>, root: &str) -> Vec<u32> {
            threads.into_iter().enumerate().filter_map(|(i, id)| (id.as_deref() == Some(root)).then_some(i as u32)).collect()
        }
        pub fn page_thread(input: PageThreadInput) -> PageThread {
            let PageThreadInput { previous, going, replies, last, me, editing, ids, foot } = input;
            let count = going.saturating_add(replies);
            PageThread {
                count,
                follow: count > previous && (going > 0 || last == Some(me) || foot),
                stop_editing: editing.is_some_and(|id| !ids.contains(&id)),
            }
        }
        pub fn page_item(ids: Vec<&str>, wanted: Option<&str>) -> Option<u32> {
            let id = wanted?;
            ids.into_iter().position(|s| s == id).map(|i| i as u32)
        }
        pub fn page_note_plugin(id: &str, available: Vec<&str>, shipped: Vec<&str>, custom: bool) -> Option<u32> {
            available.into_iter().chain(shipped.into_iter().filter(|_| !custom)).position(|it| it == id).map(|i| i as u32)
        }
        pub fn page_floor_lines(rows: Vec<PageFloorLine>, seen: Vec<String>, me: &str, own: &str) -> Vec<PageFloorItem> {
            let old: HashSet<_> = seen.into_iter().collect();
            rows.into_iter()
                .enumerate()
                .filter(|(_, r)| !old.contains(&r.id))
                .map(|(i, r)| PageFloorItem { index: i as u32, from: if r.from == me { own.into() } else { r.from } })
                .collect()
        }
        pub fn page_floor_refresh() -> i64 {
            crate::time::MINUTE
        }
        /// Thread roots are local to the conversation and the signed-in person.
        pub fn page_draft_change(before: PageDraftPlace, after: PageDraftPlace) -> bool {
            before != after
        }
        /// A failed asynchronous send may restore only its original untouched
        /// editor. Switching conversations or submitting again supersedes it.
        pub fn page_floor_restore(sent: bool, empty: bool, submitted: i64, current: i64) -> bool {
            !sent && empty && submitted == current
        }
        pub fn page_call_list(people: Vec<PageCallMember>) -> PageCallList {
            let mut view = PageCallList { others: vec![], videos: vec![], count: 0 };
            for (i, p) in people.into_iter().enumerate() {
                if p.video {
                    view.videos.push(i as u32);
                }
                if !p.music {
                    view.count += 1;
                    if i != 0 {
                        view.others.push(i as u32);
                    }
                }
            }
            view
        }
        pub fn page_can_invite(group: bool, invite: Option<bool>) -> bool {
            !group && invite.unwrap_or(true)
        }
        pub fn page_call_stage(voice: bool, stage: bool, locked: bool, manage: bool) -> PageCallExtras {
            PageCallExtras { hand: voice && stage && locked, manage: voice && manage }
        }
        pub fn page_call_banners(music: bool, pads: bool, shown_music: Vec<bool>, shown_pads: Vec<bool>) -> PageCallBanners {
            PageCallBanners { music: music && !shown_music.contains(&true), pads: pads && !shown_pads.contains(&true) }
        }
        pub fn page_call_tools(
            stage: bool,
            voice: bool,
            locked: bool,
            muted: Option<bool>,
            video: bool,
            screen: bool,
            camera: bool,
        ) -> PageCallTools {
            PageCallTools { stage: stage && voice, mic_by_role: locked && muted == Some(false), camera: video && !screen && camera }
        }
        pub fn page_call_muted(muted: bool, heard: Option<bool>, silenced: bool) -> bool {
            muted || heard == Some(false) || silenced
        }
        pub fn page_call_recheck() -> i64 {
            crate::time::SECOND
        }
        pub fn page_call_visible(session: bool, hangout: bool, floor: bool, beside: bool) -> bool {
            session && hangout && !floor && !beside
        }
        pub fn page_timers() -> PageTimers {
            PageTimers { welcome: 600, hold: 450, slow: crate::time::SECOND, play: 3000, skip: 700, stage: 2500 }
        }
        pub fn page_intro(input: PageIntroInput) -> PageIntro {
            let PageIntroInput { returning, started, ended, phone, locked, calling, current, resumed } = input;
            if !returning || !started || ended || phone {
                PageIntro::Next
            } else if locked || calling || !current || !resumed {
                PageIntro::Stop
            } else {
                PageIntro::Show
            }
        }
        pub fn page_returning(signed: bool, seen: bool) -> bool {
            signed || seen
        }
        pub fn page_skip_place(circle: bool, found_circle: bool, workspace: bool, found_workspace: bool) -> bool {
            circle && !found_circle || workspace && !found_workspace
        }
        pub fn page_input(text: &str, editing: bool, circle: bool, blend: bool) -> PageInput {
            let slash = !editing && circle && !blend && text.starts_with('/');
            let escaped = slash && text.starts_with("//");
            PageInput { command: slash && !escaped, escaped, blank: units::trim(text).is_empty() }
        }
        pub fn page_composer(input: PageComposerInput) -> PageComposer {
            let PageComposerInput { text, editing, files, picked, waiting, command, later, polls, pick, images } = input;
            let words = !units::trim(text).is_empty();
            let send = if editing { words || files } else { (words || picked) && (!waiting || command) };
            PageComposer { send, later: later && words, something: !text.is_empty() || picked, menu: polls || pick && images }
        }
        pub fn page_message(edit: bool, editor: bool, remove: bool, remover: bool, in_thread: bool, root: bool, write: bool) -> PageMessage {
            let thread = root && write;
            PageMessage { edit: edit && editor, remove: remove && (!in_thread || remover), thread, hover_thread: thread && !in_thread }
        }
        pub fn page_translate(mine: bool, text: &str) -> bool {
            !mine && !units::trim(text).is_empty()
        }
        pub fn page_tip(assistant: bool, store: bool, spends: bool, on: bool, allowed: bool) -> bool {
            !assistant && !store && spends && on && allowed
        }
        pub fn page_can_role(manage: bool, above: bool) -> bool {
            manage && above
        }
        pub fn page_can_enter(shift: bool, sends: bool, composing: bool) -> bool {
            !shift && sends && !composing
        }
        pub fn page_can_vault(outside: bool, waiting: bool, write: bool, refused: bool) -> bool {
            !outside && !waiting && write && !refused
        }
        pub fn page_last_edit(messages: Vec<PageReply>, thread: Option<&str>) -> Option<u32> {
            messages.iter().rposition(|m| m.thread.as_deref() == thread && m.edit).map(|i| i as u32)
        }
        pub fn page_react(mine: Vec<&str>, emoji: &str) -> bool {
            !mine.contains(&emoji)
        }
        pub fn page_upload(failed: bool, retryable: bool, empty: bool) -> PageUpload {
            PageUpload { menu: failed || !empty, retry: failed && retryable, discard: failed, copy: !empty }
        }
        pub fn page_first(matching: Vec<bool>) -> Option<u32> {
            matching.into_iter().position(|m| m).map(|i| i as u32)
        }
        pub fn page_keep(ids: Vec<&str>, chosen: Vec<&str>) -> Vec<u32> {
            let chosen: HashSet<_> = chosen.into_iter().collect();
            ids.into_iter().enumerate().filter_map(|(i, id)| chosen.contains(id).then_some(i as u32)).collect()
        }
        pub fn page_headset(here: bool, session: bool, every: i64) -> Option<i64> {
            (here && session).then_some(every)
        }
        pub fn page_pinnable(id: &str, video: bool, screen: bool, remote: Option<bool>) -> bool {
            if id == "me" { video || screen } else { remote.unwrap_or(false) }
        }
        pub fn page_stage(items: Vec<PageVideo>, pin: Option<&str>, put_away: Option<&str>, local: bool) -> PageStage {
            if pin == Some("me") && local {
                return PageStage { local: true, pinned: true, remote: None };
            }
            if let Some(index) = items.iter().position(|m| Some(m.id.as_str()) == pin && m.video) {
                return PageStage { local: false, pinned: true, remote: Some(index as u32) };
            }
            let remote = items.iter().position(|m| m.screen).filter(|i| Some(items[*i].id.as_str()) != put_away).map(|i| i as u32);
            PageStage { local: false, pinned: false, remote }
        }
        pub fn page_shared(screen: bool, viewing: bool, other: bool) -> bool {
            screen || !viewing && other
        }
    }
}

#[cfg(test)]
mod tests;
