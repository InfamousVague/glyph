//! Words kept by their letters, so that a text is looked through once for all of them.

/// A word as runs of one letter: `niiiger` is n×1, i×3, g×1, e×1, r×1.
pub fn runs(word: &str) -> Vec<(char, usize)> {
    let mut all: Vec<(char, usize)> = Vec::new();
    for c in word.chars() {
        match all.last_mut() {
            Some((last, count)) if *last == c => *count += 1,
            _ => all.push((c, 1)),
        }
    }
    all
}

/// The ends of `text` from each letter that is another than the one before it.
pub fn from_each_run(text: &str) -> impl Iterator<Item = &str> {
    let mut last = None;
    text.char_indices().filter(move |&(_, c)| last.replace(c) != Some(c)).map(|(at, _)| &text[at..])
}

/// Whether `text` is `word` with some of its letters starred out, two at least showing.
pub fn is_starred(text: &[char], word: &str) -> bool {
    let stars = text.iter().filter(|&&c| c == '*').count();
    let same = || text.iter().zip(word.chars()).all(|(&c, letter)| c == '*' || c == letter);
    stars > 0 && text.len() >= stars + 2 && same() && word.chars().count() == text.len()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Words(Vec<Node>);

/// A beginning that some words share: the letters that may follow, and the words that are it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Node {
    next: Vec<(char, u32)>,
    ends: Vec<usize>,
}

impl Default for Words {
    fn default() -> Self {
        Self(vec![Node::default()])
    }
}

impl Words {
    pub fn add(&mut self, word: &str, number: usize) {
        let mut at = 0;
        for c in word.chars() {
            at = self.after(at, c).unwrap_or_else(|| {
                self.0.push(Node::default());
                let new = self.0.len() - 1;
                self.0[at].next.push((c, new as u32));
                new
            });
        }
        self.0[at].ends.push(number);
    }

    fn after(&self, at: usize, c: char) -> Option<usize> {
        self.0[at].next.iter().find(|(letter, _)| *letter == c).map(|(_, node)| *node as usize)
    }

    /// Each word `text` begins with, its letters repeated or not, and what is left of the text after it.
    pub fn at_start<'t>(&self, text: &'t str, met: &mut impl FnMut(usize, &'t str)) {
        self.go_on(0, text, met);
    }

    fn go_on<'t>(&self, at: usize, text: &'t str, met: &mut impl FnMut(usize, &'t str)) {
        let Some(c) = text.chars().next() else { return };
        let mut next = self.after(at, c);
        if next.is_none() {
            return;
        }
        let rest = text.trim_start_matches(c);
        // A word may have fewer of a letter than the text, never more.
        for _ in 0..(text.len() - rest.len()) / c.len_utf8() {
            let Some(at) = next else { return };
            self.0[at].ends.iter().for_each(|&word| met(word, rest));
            self.go_on(at, rest, met);
            next = self.after(at, c);
        }
    }

    /// The same, letter for letter.
    pub fn exactly<'t>(&self, text: &'t str, met: &mut impl FnMut(usize, &'t str)) {
        let mut at = 0;
        for (from, c) in text.char_indices() {
            let Some(next) = self.after(at, c) else { return };
            at = next;
            self.0[at].ends.iter().for_each(|&word| met(word, &text[from + c.len_utf8()..]));
        }
    }
}
