//! The reactions a person gives most are offered first. They are kept as a text of an emoji, how often it was given, and when
//! last, in the form the app always had.
use crate::calls;
use crate::text::units;
use std::cmp::Reverse;

/// How many are remembered: those given least are forgotten first.
const REMEMBERED: usize = 40;
/// What parts them where they are kept, and the parts of one.
const NEXT: char = '\u{1f}';
const PART: char = '\u{1e}';

calls! {
    now {
        /// What is kept once a reaction was given. Taking one off counts for nothing.
        pub fn reaction_given(kept: &str, emoji: &str, now: i64) -> String {
            let mut all = read(kept);
            if units::trim(emoji).is_empty() || emoji.contains([NEXT, PART]) {
                return kept.into();
            }
            match all.iter_mut().find(|it| it.0 == emoji) {
                Some(it) => *it = (emoji, it.1.saturating_add(1), now),
                None => all.push((emoji, 1, now)),
            }
            let kept: Vec<String> = sorted(all).iter().map(|(emoji, count, at)| format!("{emoji}{PART}{count}{PART}{at}")).collect();
            kept.join(&NEXT.to_string())
        }
        /// The reactions to offer, as many as `base`: those given most before the others of `base`. Where not `any` can be given,
        /// only those of `base`.
        pub fn reactions_offered(kept: &str, base: Vec<&str>, any: bool) -> Vec<String> {
            let given = sorted(read(kept)).into_iter().map(|it| it.0).filter(|it| any || base.contains(it));
            let mut all: Vec<&str> = Vec::new();
            for it in given.take(base.len()).chain(base.iter().copied()) {
                if all.len() < base.len() && !all.contains(&it) {
                    all.push(it);
                }
            }
            all.into_iter().map(String::from).collect()
        }
    }
}

type Given<'a> = (&'a str, i64, i64);

fn read(kept: &str) -> Vec<Given<'_>> {
    kept.split(NEXT)
        .filter_map(|it| {
            let [emoji, count, at] = it.split(PART).collect::<Vec<_>>()[..] else { return None };
            Some((emoji, count.parse().ok()?, at.parse().ok()?)).filter(|it| !emoji.is_empty() && it.1 > 0)
        })
        .collect()
}

/// Those given most first, and of two given as often the one that was given last.
fn sorted(mut all: Vec<Given<'_>>) -> Vec<Given<'_>> {
    all.sort_by_key(|it| Reverse((it.1, it.2)));
    all.truncate(REMEMBERED);
    all
}
