//! A space's log as a device keeps it, in two files: `<room>.json` has all of it, and where that is long `<room>.tail` has a
//! line for each write since. A line counts only with the whole that has its mark. Wherever a write was cut short, what is
//! read is the log up to some entry with none missing before it, and the relay hands over the rest. An old version reads and
//! writes the whole alone, with no mark, and what tail there is then counts for nothing.
use super::client::Info;
use super::list::Entry;
use crate::json;
use crate::json::{Json, Map};
use crate::spaces::put;
use std::collections::HashSet;

/// From how long on a log has a tail, and how long a tail may always get before it goes into the whole. Past that it may be
/// half as long as the whole, so what is written in all stays within a few times what came.
pub(super) const LONG: usize = 64 << 10;

/// All that is kept.
#[derive(Clone, Debug, Default)]
pub struct Kept {
    /// With none missing: entry `n` stands at `n - 1`.
    pub log: Vec<Entry>,
    /// The last entry read as the relay first said that it puts each where its author says.
    pub strict_after: Option<i64>,
    /// What the relay last said of the space.
    pub info: Option<Info>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Write {
    /// In place of the whole, and the tail goes.
    Whole(String),
    /// At the end of the tail.
    Line(String),
}

/// What the two files hold, once what was given to be written is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Files {
    mark: i64,
    strict_after: Option<i64>,
    whole: usize,
    tail: usize,
    /// How many entries, in both. With 0 the next write is the whole.
    entries: usize,
}

/// What was kept of `room`; none where there is nothing to read.
pub fn read(whole_file: &str, tail: Option<&str>, room: &str) -> Option<(Kept, Files)> {
    let kept = Json::read(whole_file)?;
    let mark = kept.get("n").and_then(Json::int);
    let mut lines: Vec<_> = kept.get("log")?.list()?.iter().collect();
    let mut info = kept.get("info");
    let more: Vec<_> = tail.unwrap_or_default().lines().filter_map(Json::read).collect();
    // Lines may stand in another order than they were given in, or twice. Each entry counts once.
    let mut came = Vec::new();
    for line in more.iter().filter(|it| mark.is_some() && it.get("n").and_then(Json::int) == mark) {
        if let Some(entries) = line.get("log").and_then(Json::list) {
            came.extend(entries);
            info = line.get("info");
        }
    }
    let number = |it: &Json| it.get("s").and_then(Json::int);
    came.sort_by_key(|it| number(it));
    let mut has: HashSet<_> = lines.iter().filter_map(|it| number(it)).collect();
    lines.extend(came.into_iter().filter(|it| number(it).is_some_and(|it| has.insert(it))));
    let mut log: Vec<_> = lines.iter().filter_map(|it| Entry::read(it, room)).collect();
    let is_whole = (1..).zip(&log).take_while(|(n, it)| it.seq == *n).count();
    log.truncate(is_whole);
    let kept = Kept { strict_after: kept.get("sa").and_then(Json::whole), info: info.filter(|it| it.map().is_some()).map(Info::read), log };
    let has_all = tail.is_some() && kept.log.len() == lines.len() && whole_file.len() >= LONG;
    let files = mark.filter(|_| has_all).map(|mark| Files {
        mark,
        strict_after: kept.strict_after,
        whole: whole_file.len(),
        tail: tail.map_or(0, str::len),
        entries: kept.log.len(),
    });
    Some((kept, files.unwrap_or_default()))
}

impl Files {
    pub(super) fn stamp(&self) -> Option<super::book::FileStamp> {
        (self.entries > 0).then_some(super::book::FileStamp { mark: self.mark, whole: self.whole as i64, tail: self.tail as i64 })
    }

    pub(super) fn resume(stamp: super::book::FileStamp, kept: &Kept) -> Self {
        Self {
            mark: stamp.mark,
            whole: stamp.whole.max(0) as usize,
            tail: stamp.tail.max(0) as usize,
            entries: kept.log.len(),
            strict_after: kept.strict_after,
        }
    }

    pub(super) fn mark(&self) -> i64 {
        self.mark
    }

    /// What to write for the files to hold `kept`: what came since the last write, or the whole, under a `mark` no whole
    /// before it had. Whoever begins the log again, or fails to write, goes on from no files at all.
    pub fn next(&mut self, kept: &Kept, mark: i64) -> Write {
        let entries = |from: usize| kept.log[from..].iter().map(Entry::write).collect::<Vec<_>>();
        let info = kept.info.as_ref().map(Info::write);
        let is_short = self.tail <= LONG.max(self.whole / 2);
        if self.entries > 0 && self.entries <= kept.log.len() && self.strict_after == kept.strict_after && is_short {
            // It begins with a line's end too: of a write cut short, that line alone is lost.
            let line = format!("\n{}\n", json!({"n": self.mark, "log": entries(self.entries), "info": info.unwrap_or(Json::Null)}));
            (self.entries, self.tail) = (kept.log.len(), self.tail + line.len());
            return Write::Line(line);
        }
        let mut text = Self::start(kept.log.len());
        for (i, entry) in kept.log.iter().enumerate() {
            if i > 0 {
                text.push(',');
            }
            text.push_str(&entry.write().to_string());
        }
        self.whole(kept, mark, text)
    }

    pub(super) fn start(count: usize) -> String {
        format!(r#"{{"seq":{count},"log":["#)
    }

    /// Finish the same file whether its entries were written together or over several turns.
    pub(super) fn whole(&mut self, kept: &Kept, mark: i64, mut text: String) -> Write {
        let mut out = Map::default();
        put(&mut out, "sa", kept.strict_after);
        put(&mut out, "info", kept.info.as_ref().map(Info::write));
        out.set("n", mark);
        text.push_str("],");
        text.push_str(&Json::from(out).to_string()[1..]);
        let entries = if text.len() < LONG { 0 } else { kept.log.len() };
        *self = Self { mark, strict_after: kept.strict_after, whole: text.len(), tail: 0, entries };
        Write::Whole(text)
    }
}
