//! Where conversations stand: a few plain ways to put rows and to find them, over a database ([`super::database`]) or
//! over memory, which is what a browser has.
//!
//! A row has a **place** in its conversation, a number between those of the rows beside it. Places leave room, so a
//! message that comes late goes in between two others and nothing else moves.
use crate::blocks::Block;
use crate::names;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Result};
use std::ops::Bound::{Excluded, Included};

names! {
    /// What has become of a message: the first four of the person's own, `Received` of anyone else's.
    pub enum ChatState { Sending, Sent, Delivered, Failed, Received }
}

/// One message, or a line about a call.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: i64,
    pub body: String,
    /// When it was written, by whoever wrote it, in milliseconds.
    pub at: i64,
    /// Whether it is the person's own.
    pub out: bool,
    pub state: ChatState,
    /// What a line that is no message is about: `call`.
    pub notice: Option<String>,
    /// Its own name, the same on every device of the account. None for one kept before messages had names.
    pub mid: Option<String>,
    /// When this device kept it, by its own clock. None for one kept before that was noted.
    pub kept: Option<i64>,
}

/// A time as near to what somebody says as a calendar goes, which is 270,000 years either way.
pub fn on_a_calendar(at: i64) -> i64 {
    at.clamp(-8_640_000_000_000_000, 8_640_000_000_000_000)
}

impl Row {
    /// A message as it is said, before it is kept.
    pub fn said(body: &str, at: i64, out: bool, state: ChatState, mid: Option<&str>) -> Self {
        let mid = mid.filter(|mid| !mid.is_empty()).map(Into::into);
        Self { id: 0, body: body.into(), at: on_a_calendar(at), out, state, notice: None, mid, kept: None }
    }
    pub fn kept_at(&self) -> i64 {
        self.kept.unwrap_or(self.at)
    }
    /// Whether the account's other devices are handed it: no line about a call, and nothing that never went.
    pub fn handed(&self) -> bool {
        self.notice.is_none() && !matches!(self.state, ChatState::Failed | ChatState::Sending) && !self.body.is_empty()
    }
}

/// A row where it stands.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub thread: i64,
    pub place: i64,
    pub row: Row,
}

/// What is kept of a conversation beside its rows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Head {
    pub id: i64,
    /// The friend's `@username`.
    pub address: String,
    pub made: i64,
    pub unread: bool,
    /// All that was written up to then has been read, on this device or another of the account's. It only moves forward.
    pub read_at: i64,
    pub archived: bool,
    pub pinned: bool,
    pub muted: bool,
    pub draft: Option<String>,
    /// Whether its rows stand in another order than they were written in.
    pub jumbled: bool,
}

/// How far apart two rows that follow one another are put.
pub const STEP: i64 = 1 << 20;

pub trait Shelf: Send {
    /// Every conversation, the oldest first.
    fn heads(&mut self) -> Vec<Head>;
    fn set_head(&mut self, head: &Head);
    /// Lets go of a conversation and all its rows.
    fn drop_head(&mut self, thread: i64);

    /// Puts a row where it says, in place of the one with its id.
    fn put(&mut self, at: &Placed);
    fn drop_row(&mut self, id: i64);
    fn row(&mut self, id: i64) -> Option<Placed>;
    /// The first message under this name.
    fn named(&mut self, thread: i64, mid: &str) -> Option<Placed>;
    /// The last `most` before a place, the newest first.
    fn before(&mut self, thread: i64, place: i64, most: usize) -> Vec<Placed>;
    /// Those of one side written from one time to another, the newest first.
    fn written(&mut self, thread: i64, out: bool, from: i64, to: i64, most: usize) -> Vec<Placed>;
    /// The first place of a row written after `at`. `jumbled`: the rows stand in another order than they were written in,
    /// so that all of those are to be looked at.
    fn after(&mut self, thread: i64, at: i64, jumbled: bool) -> Option<i64>;

    /// The last `most` that were kept at or after `from` and before the time and id `before`, the newest kept first.
    fn kept(&mut self, from: i64, before: (i64, i64), most: usize) -> Vec<Placed>;

    /// What of friends' messages is still on its way, each under its name. Memory keeps none: a browser has it with the
    /// app's choices alone.
    fn on_the_way(&mut self) -> Vec<String> {
        Vec::new()
    }
    fn set_on_the_way(&mut self, _name: &str, _what: Option<&str>) {}

    /// Something small kept beside them, by name.
    fn note(&mut self, name: &str) -> Option<i64>;
    fn set_note(&mut self, name: &str, value: i64);

    /// What was done since the last time is kept, all of it or none.
    fn commit(&mut self) -> Vec<Block>;

    /// What is kept beside them in the form of before the core had them. Where it is not to be `whole`, the beginning of it
    /// will do.
    fn old_form(&mut self, whole: bool) -> Result<Option<Vec<u8>>>;
    fn keep_old_form(&mut self, text: Vec<u8>) -> Result<()>;
    fn old_form_missing(&self) -> bool {
        false
    }
    /// The file `record` has them in that form. It gets a second name there, which takes next to no room.
    fn old_form_is(&mut self, _record: &str) -> Result<()> {
        Ok(())
    }
    /// It can't be read.
    fn put_old_form_aside(&mut self, now: i64) -> Result<()>;

    /// How much room there is for more, in bytes, where that can be told.
    fn room(&self) -> Option<u64> {
        None
    }
    /// Leaves no log file behind at the end of the turn.
    fn empty_log(&mut self) {}
}

/// Conversations in memory. Each turn's changes are handed over as blocks: one of the heads, and one for every 256 rows,
/// by their ids, so that a new message writes no more than the newest of them.
#[derive(Default)]
pub struct Memory {
    heads: Vec<Head>,
    rows: BTreeMap<i64, Placed>,
    placed: BTreeSet<(i64, i64, i64)>,
    timed: BTreeSet<(i64, bool, i64, i64, i64)>,
    names: BTreeMap<(i64, String), BTreeSet<(i64, i64)>>,
    notes: BTreeMap<String, i64>,
    changed: BTreeSet<i64>,
    heads_changed: bool,
    old_form: Option<Vec<u8>>,
    old_form_changed: bool,
}

const PER_BLOCK: i64 = 256;
const HEADS: &str = "heads";
const ROWS: &str = "rows-";
const OLD_FORM: &str = "old";

/// Whether a block is one of these.
pub fn is_own(block: &str) -> bool {
    [HEADS, OLD_FORM].contains(&block) || block.starts_with(ROWS)
}

impl Memory {
    /// From the blocks that were kept; none of it where one of them makes no sense.
    pub fn from(blocks: &[Block]) -> Option<Self> {
        let mut it = Self::default();
        for block in blocks {
            if block.name == OLD_FORM {
                it.old_form = Some(block.bytes.clone()?);
            } else if block.name == HEADS {
                let (heads, notes) = block.read::<(Vec<super::carry::Thread>, _)>()?;
                it.heads = heads.into_iter().map(|one| one.head(0)).collect();
                it.notes = notes;
            } else {
                for (thread, place, row) in block.read::<Vec<(i64, i64, super::carry::Row)>>()? {
                    it.put(&Placed { thread, place, row: row.into() });
                }
            }
        }
        // A page can end between two blocks of a turn. No number is given out again for that, and no time.
        let rows = || it.rows.values().map(|at| &at.row);
        for (name, least) in [("next", rows().map(|row| row.id + 1).max()), ("last kept", rows().filter_map(|row| row.kept).max())] {
            if let Some(least) = least {
                let said = it.notes.get(name).copied().unwrap_or(least);
                it.notes.insert(name.into(), said.max(least));
            }
        }
        it.changed.clear();
        Some(it)
    }

    fn at(&self, id: i64) -> Placed {
        self.rows[&id].clone()
    }

    fn lift(&mut self, id: i64) -> bool {
        let Some(Placed { thread, place, row }) = self.rows.remove(&id) else { return false };
        self.placed.remove(&(thread, place, id));
        self.timed.remove(&(thread, row.out, row.at, place, id));
        if let Some(mid) = row.mid
            && let Some(named) = self.names.get_mut(&(thread, mid))
        {
            named.remove(&(place, id));
        }
        self.changed.insert(id.div_euclid(PER_BLOCK));
        true
    }
}

impl Shelf for Memory {
    fn heads(&mut self) -> Vec<Head> {
        self.heads.clone()
    }
    fn set_head(&mut self, head: &Head) {
        self.heads_changed = true;
        match self.heads.iter_mut().find(|it| it.id == head.id) {
            Some(had) => *had = head.clone(),
            None => self.heads.push(head.clone()),
        }
    }
    fn drop_head(&mut self, thread: i64) {
        self.heads_changed = true;
        self.heads.retain(|it| it.id != thread);
        let gone: Vec<_> = self.placed.range((thread, i64::MIN, i64::MIN)..=(thread, i64::MAX, i64::MAX)).map(|it| it.2).collect();
        for id in gone {
            self.lift(id);
        }
    }

    fn put(&mut self, at: &Placed) {
        let Placed { thread, place, row } = at;
        self.lift(row.id);
        self.placed.insert((*thread, *place, row.id));
        self.timed.insert((*thread, row.out, row.at, *place, row.id));
        if let Some(mid) = &row.mid {
            self.names.entry((*thread, mid.clone())).or_default().insert((*place, row.id));
        }
        self.changed.insert(row.id.div_euclid(PER_BLOCK));
        self.rows.insert(row.id, at.clone());
    }
    fn drop_row(&mut self, id: i64) {
        self.lift(id);
    }
    fn row(&mut self, id: i64) -> Option<Placed> {
        self.rows.get(&id).cloned()
    }
    fn named(&mut self, thread: i64, mid: &str) -> Option<Placed> {
        self.names.get(&(thread, mid.to_owned()))?.first().map(|&(_, id)| self.at(id))
    }
    fn before(&mut self, thread: i64, place: i64, most: usize) -> Vec<Placed> {
        let up_to = (Included((thread, i64::MIN, i64::MIN)), Excluded((thread, place, i64::MIN)));
        self.placed.range(up_to).rev().take(most).map(|it| self.at(it.2)).collect()
    }
    fn written(&mut self, thread: i64, out: bool, from: i64, to: i64, most: usize) -> Vec<Placed> {
        if from > to {
            return Vec::new();
        }
        let within = (thread, out, from, i64::MIN, i64::MIN)..=(thread, out, to, i64::MAX, i64::MAX);
        self.timed.range(within).rev().take(most).map(|it| self.at(it.4)).collect()
    }
    fn after(&mut self, thread: i64, at: i64, jumbled: bool) -> Option<i64> {
        let of = |out| {
            let later = (Excluded((thread, out, at, i64::MAX, i64::MAX)), Included((thread, out, i64::MAX, i64::MAX, i64::MAX)));
            self.timed.range(later).map(|it| it.3).take(if jumbled { usize::MAX } else { 1 }).min()
        };
        [of(false), of(true)].into_iter().flatten().min()
    }

    fn kept(&mut self, from: i64, before: (i64, i64), most: usize) -> Vec<Placed> {
        let kept = |at: &Placed| (at.row.kept_at(), at.row.id);
        let mut all: Vec<_> = self.rows.values().filter(|at| at.row.kept_at() >= from && kept(at) < before).collect();
        all.sort_unstable_by_key(|at| std::cmp::Reverse(kept(at)));
        all.into_iter().take(most).cloned().collect()
    }

    fn note(&mut self, name: &str) -> Option<i64> {
        self.notes.get(name).copied()
    }
    fn set_note(&mut self, name: &str, value: i64) {
        self.heads_changed |= self.notes.insert(name.into(), value) != Some(value);
    }

    fn commit(&mut self) -> Vec<Block> {
        let mut blocks = Vec::new();
        for block in std::mem::take(&mut self.changed) {
            let within = self.rows.range(block * PER_BLOCK..(block + 1) * PER_BLOCK);
            let rows: Vec<_> = within.map(|(_, it)| (it.thread, it.place, super::carry::Row::from(&it.row))).collect();
            blocks.push(Block::of_rows(format!("{ROWS}{block}"), &rows));
        }
        if std::mem::take(&mut self.heads_changed) {
            let heads: Vec<_> = self.heads.iter().map(|it| super::carry::Thread::of(it, Vec::new())).collect();
            blocks.push(Block::of(HEADS.into(), &(heads, &self.notes)));
        }
        if std::mem::take(&mut self.old_form_changed) {
            blocks.push(Block { name: OLD_FORM.into(), bytes: self.old_form.take() });
        }
        blocks
    }

    /// Looked at once, as a page starts, and then no longer held.
    fn old_form(&mut self, _whole: bool) -> Result<Option<Vec<u8>>> {
        Ok(self.old_form.take())
    }
    fn keep_old_form(&mut self, text: Vec<u8>) -> Result<()> {
        (self.old_form, self.old_form_changed) = (Some(text), true);
        Ok(())
    }
    /// Every block was sealed whole by the page. One that makes no sense says that none can be trusted.
    fn put_old_form_aside(&mut self, _now: i64) -> Result<()> {
        Err(ErrorKind::InvalidData.into())
    }
}
