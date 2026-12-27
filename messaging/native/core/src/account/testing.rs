//! What the tests of an account have in common: reading a recording, and answers nobody honest gives.
use crate::json::Json;
use crate::locks::tests::Dice;

pub fn read(text: &str) -> Json {
    Json::read(text).unwrap()
}
pub fn list(it: &Json) -> &[Json] {
    it.list().unwrap()
}
pub fn text(it: &Json) -> &str {
    it.str().unwrap()
}
pub fn int(it: &Json) -> i64 {
    it.int().unwrap()
}

/// The same with a few things in it changed, in a text of JSON too.
pub fn bent(j: &Json, dice: &mut Dice) -> Json {
    let mut j = j.clone();
    (0..=dice.below(3)).for_each(|_| bend(&mut j, dice));
    j
}

fn bend(j: &mut Json, dice: &mut Dice) {
    match j {
        Json::List(all) if !all.is_empty() && dice.below(6) > 0 => {
            let at = dice.below(all.len());
            match dice.below(5) {
                0 => drop(all.remove(at)),
                1 => all.push(all[at].clone()),
                _ => bend(&mut all[at], dice),
            }
        }
        Json::Map(all) if !all.0.is_empty() && dice.below(6) > 0 => {
            let at = dice.below(all.0.len());
            if dice.below(6) == 0 { drop(all.0.remove(at)) } else { bend(&mut all.0[at].1, dice) }
        }
        Json::Text(words) if dice.below(4) > 0 => match Json::read(words) {
            Some(mut inner @ Json::Map(_)) => {
                bend(&mut inner, dice);
                *j = inner.to_string().into();
            }
            _ => {
                let mut letters: Vec<char> = words.chars().collect();
                let at = dice.below(letters.len() + 1);
                match dice.below(3) {
                    0 => letters.truncate(at),
                    1 => letters.insert(at, dice.one(&['\0', '€', '%', '.', '#', '🐦', '"', 'A'])),
                    _ => letters = [letters.clone(), letters].concat(),
                }
                *j = letters.into_iter().collect::<String>().into();
            }
        },
        _ => *j = dice.json(&["v", "k", "a"], 1).get("v").cloned().unwrap_or(Json::Null),
    }
}
