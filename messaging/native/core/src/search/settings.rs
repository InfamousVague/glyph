//! Finds a setting by the beginnings of the words said of it.
use super::query::folded;
use crate::text::units;
use crate::{calls, wire};

wire! {
    /// A section of the settings, or a setting on its page.
    pub struct SearchSetting<'a> {
        pub name: &'a str,
        /// All it is found by, its name too.
        pub text: &'a str,
        /// Whether it has the name of the page it is on, which that name finds instead.
        pub is_named_as_page: bool,
    }
}

calls! {
    now {
        /// The places of the `most` settings that answer best.
        pub fn search_settings(all: Vec<SearchSetting>, typed: &str, most: u32) -> Vec<u32> {
            find(&all, typed, most as usize).into_iter().map(|at| at as u32).collect()
        }
        /// The places of the texts in which every word that was typed begins a word.
        pub fn search_words(texts: Vec<&str>, typed: &str) -> Vec<u32> {
            let wanted = words(typed);
            texts.into_iter().zip(0..).filter(|(text, _)| begin(&wanted, &words(text))).map(|it| it.1).collect()
        }
    }
}

/// The one named so, those whose name begins so, those with every word in their name, and the rest.
pub fn find(all: &[SearchSetting], typed: &str, most: usize) -> Vec<usize> {
    let (wanted, query) = (words(typed), folded(units::trim(typed)));
    let mut found = [const { Vec::new() }; 4];
    for (at, it) in all.iter().enumerate() {
        if !begin(&wanted, &words(it.text)) {
            continue;
        }
        let (name, in_name) = (folded(it.name), begin(&wanted, &words(it.name)));
        if it.is_named_as_page && in_name {
            continue;
        }
        let how = if name == query {
            0
        } else if name.starts_with(&query) {
            1
        } else if in_name {
            2
        } else {
            3
        };
        found[how].push(at);
    }
    found.into_iter().flatten().take(most).collect()
}

fn begin(wanted: &[String], words: &[String]) -> bool {
    !wanted.is_empty() && wanted.iter().all(|it| words.iter().any(|word| word.starts_with(it)))
}

/// Letters and numbers make words, and all else is between them.
fn words(text: &str) -> Vec<String> {
    let text = folded(text);
    text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(Into::into).collect()
}
