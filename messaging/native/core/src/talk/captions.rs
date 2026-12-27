//! The four lines a listener sees. A late translation belongs only to the finished line it was requested for.
const VISIBLE_US: i64 = 30 * crate::time::SECOND * 1_000;
use std::collections::VecDeque;

struct Line {
    id: u64,
    from: String,
    words: String,
    at: i64,
    shown: Option<String>,
}

#[derive(Default)]
struct Captions {
    next: u64,
    finished: VecDeque<Line>,
    speaking: Vec<Line>,
}

impl Captions {
    fn leave(&mut self) {
        self.finished.clear();
        self.speaking.clear();
    }

    /// Returns the id of a line that may be translated.
    fn put(&mut self, from: &str, words: &str, done: bool, mine: bool, now: i64) -> Option<u64> {
        self.next = self.next.wrapping_add(1);
        let line = Line { id: self.next, from: from.into(), words: words.into(), at: now, shown: None };
        let old = self.speaking.iter().position(|other| other.from == from);
        if !done {
            match old {
                Some(i) => self.speaking[i] = line,
                None => self.speaking.push(line),
            }
            return None;
        }
        if let Some(i) = old {
            self.speaking.remove(i);
        }
        if self.finished.len() == 20 {
            self.finished.pop_front();
        }
        self.finished.push_back(line);
        (!mine).then_some(self.next)
    }

    fn translated(&mut self, id: u64, words: String) -> bool {
        let Some(line) = self.finished.iter_mut().find(|l| l.id == id) else { return false };
        if words == line.words {
            return false;
        }
        line.shown = Some(words);
        true
    }

    fn shown(&self, now: i64) -> Vec<&Line> {
        let recent = self.finished.iter().filter(|line| now.saturating_sub(line.at) < VISIBLE_US);
        let mut last: Vec<_> = recent.chain(&self.speaking).rev().take(4).collect();
        last.reverse();
        last
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_microsecond_clock_and_mic_gate() {
        let tape: serde_json::Value = serde_json::from_str(include_str!("../../vectors/caption_clock_0166.json")).unwrap();
        let book = CaptionBook { next: 0, lines: vec![], translate: None };
        let book = caption_put(book, "a", "done", true, false, 1_000_999);
        let book = caption_put(book, "b", "ongoing", false, false, 1_000_999);
        for (i, now) in [31_000_000, 31_000_998, 31_000_999].into_iter().enumerate() {
            let visible = caption_shown(book.clone(), Some(now));
            assert_eq!(tape["shown"][i], visible.len() == 2);
        }
        let all = caption_shown(book, None);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].at_us, 1_000_999);
        for i in 0..8 {
            assert_eq!(tape["write"][i], caption_recognize(i & 4 != 0, i & 2 != 0, i & 1 != 0));
        }
        for i in 0..6 {
            assert_eq!(tape["say"][i], caption_audible(i >= 3, [" ", "\u{feff}", " hello "][i % 3]));
        }
    }

    #[test]
    fn updated_speech_keeps_its_position_and_only_finished_lines_expire() {
        let mut lines = Captions::default();
        assert!(lines.put("me", "my line", true, true, 0).is_none());
        let id = lines.put("a", "one", true, false, 5).unwrap();
        assert!(lines.put("a", "two", false, false, 6).is_none());
        lines.put("b", "three", false, false, 7);
        lines.put("a", "two more", false, false, 8);
        assert!(!lines.translated(id, "one".into()));
        assert!(lines.translated(id, "uno".into()));
        let shown = lines.shown(VISIBLE_US);
        assert_eq!(shown.len(), 3);
        assert_eq!(shown[0].shown.as_deref(), Some("uno"));
        assert_eq!(shown[1].words, "two more");
        assert_eq!(shown[2].words, "three");
        assert_eq!(lines.shown(VISIBLE_US + 5).len(), 2);
    }

    #[test]
    fn a_late_answer_does_not_replace_another_line_with_the_same_words() {
        let mut lines = Captions::default();
        let first = lines.put("a", "hello", true, false, 0).unwrap();
        for now in 1..=20 {
            lines.put("a", "hello", true, false, now);
        }
        assert_eq!(lines.finished.len(), 20);
        assert_eq!(lines.shown(21).len(), 4);
        assert!(!lines.translated(first, "hola".into()));
        let last = lines.put("a", "hello", true, false, 30).unwrap();
        lines.leave();
        lines.put("a", "hello", true, false, 30);
        assert!(!lines.translated(last, "hola".into()));
    }
}

use crate::{calls, wire};

wire! {
    pub struct CaptionWords {
        pub id: i64,
        pub who: String,
        pub words: String,
        pub at_us: i64,
        pub shown: Option<String>,
        pub done: bool,
    }
    pub struct CaptionBook {
        pub next: i64,
        pub lines: Vec<CaptionWords>,
        pub translate: Option<i64>,
    }
}

impl Captions {
    fn restore(book: CaptionBook) -> Self {
        let mut state = Self { next: book.next as u64, ..Default::default() };
        for it in book.lines {
            let line = Line { id: it.id as u64, from: it.who, words: it.words, at: it.at_us, shown: it.shown };
            if it.done {
                state.finished.push_back(line);
            } else {
                state.speaking.push(line);
            }
        }
        state
    }

    fn book(self, request: Option<u64>) -> CaptionBook {
        let row = |it: Line, done| CaptionWords { id: it.id as i64, who: it.from, words: it.words, at_us: it.at, shown: it.shown, done };
        let lines = self.finished.into_iter().map(|it| row(it, true)).chain(self.speaking.into_iter().map(|it| row(it, false))).collect();
        CaptionBook { next: self.next as i64, lines, translate: request.map(|it| it as i64) }
    }
}

calls! {
    now {
        pub fn caption_recognize(joined: bool, requested: bool, supported: bool) -> bool {
            joined && requested && supported
        }
        pub fn caption_audible(off: bool, words: &str) -> bool { !off && !crate::text::units::trim(words).is_empty() }
        pub fn caption_put(book: CaptionBook, who: &str, words: &str, done: bool, mine: bool, now_us: i64) -> CaptionBook {
            let mut state=Captions::restore(book);
            let request=state.put(who,words,done,mine,now_us);
            state.book(request)
        }
        pub fn caption_leave(book: CaptionBook) -> CaptionBook {
            let mut state=Captions::restore(book);
            state.leave();
            state.book(None)
        }
        pub fn caption_translate(book: CaptionBook, id: i64, words: String) -> Option<CaptionBook> {
            let mut state=Captions::restore(book);
            state.translated(id as u64,words).then(||state.book(None))
        }
        /// With no overlay clock, return the finished transcript, including expired lines.
        pub fn caption_shown(book: CaptionBook, now_us: Option<i64>) -> Vec<CaptionWords> {
            let Some(now) = now_us else { return book.lines.into_iter().filter(|line| line.done).collect() };
            let state = Captions::restore(book);
            let ids: Vec<_> = state.shown(now).into_iter().map(|it| it.id as i64).collect();
            state.book(None).lines.into_iter().filter(|it| ids.contains(&it.id)).collect()
        }
    }
}
