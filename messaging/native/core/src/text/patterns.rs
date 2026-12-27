//! Patterns in plain letters, which Dart's `RegExp` and this read alike: `\b`, `\w` and `\d` know those of ASCII alone, and so
//! does `(?i)`. `\s` does too, where Dart's knows every gap, so a text is tidied first where that matters.
use regex_automata::hybrid::regex::{Cache, Regex};
use regex_automata::util::syntax;
use std::ops::Range;
use std::sync::{Mutex, PoisonError};

pub struct Pattern {
    it: Regex,
    /// What has been worked out so far.
    known: Mutex<Cache>,
}

impl Pattern {
    pub fn new(pattern: &str) -> Self {
        let it = Regex::builder().syntax(syntax::Config::new().unicode(false).utf8(false)).build(pattern).expect("it is a pattern");
        Self { known: Mutex::new(it.create_cache()), it }
    }

    /// Everywhere it is in a text, one after another.
    pub fn all(&self, text: &str) -> Vec<Range<usize>> {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        self.it.find_iter(&mut known, text).map(|found| found.range()).collect()
    }

    pub fn first(&self, text: &str) -> Option<Range<usize>> {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        self.it.find(&mut known, text).map(|found| found.range())
    }

    pub fn is_in(&self, text: &str) -> bool {
        self.first(text).is_some()
    }
}

/// Patterns, each made when it is first looked for.
#[macro_export]
macro_rules! patterns {
    ($($(#[$about:meta])* $name:ident = $pattern:expr;)*) => {$(
        $(#[$about])*
        static $name: std::sync::LazyLock<$crate::text::patterns::Pattern> =
            std::sync::LazyLock::new(|| $crate::text::patterns::Pattern::new($pattern));
    )*};
}
