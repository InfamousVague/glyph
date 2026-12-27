//! What a person made theirs on a device, their pictures, words and notes, where one account signs out and another signs in:
//! the last one's are put aside under its name, and the next one's brought back.
use super::kept::NOT_FOR;

/// Under which name the choices keep the account whose things are here, once it is signed out of.
pub const OF: &str = "acct_things_of";
/// And the account signed in to after another one was: what is here from before is that other one's, or may be.
pub const AFTER: &str = "acct_after";

const THINGS: [&str; 22] = [
    "me_picture",
    "me_picture_sharp",
    "me_picture_full",
    "me_picture_past",
    "me_banner",
    "me_status",
    "me_share_links",
    "me_own_links",
    "me_cosmetics",
    "me_showcase",
    "me_at_words",
    "me_at_picture",
    "me_at_banner",
    "me_untold",
    "me_presence",
    "me_listed",
    "me_listed_chosen",
    "notes_doc",
    "claude_dm",
    "codex_dm",
    "claude_dm_read",
    "codex_dm_read",
];

/// `address` is signed in to on a device that was in the account `was`, or in the one it was last signed out of; `me` is the
/// identity of who signs in, or empty. Says whether another account was here, and what the choices are to be then. What a
/// person set up before they had an account goes into theirs. `pieces` are the profile's pieces that keep a choice.
pub fn turn_to(choice: impl Fn(&str) -> String, pieces: &[&str], address: &str, was: Option<&str>, me: &str) -> (bool, Vec<(String, String)>) {
    let owner = was.map_or_else(|| choice(OF), str::to_owned);
    let left = choice(NOT_FOR);
    // An Uplink that kept no word of the account it left kept the identity it had there.
    let other = if owner.is_empty() { !left.is_empty() && !me.is_empty() && left != me } else { owner.to_lowercase() != address.to_lowercase() };
    let mut to: Vec<(String, String)> = vec![];
    if other {
        to.push((AFTER.into(), address.into()));
    }
    if other && !owner.is_empty() {
        let aside = |of: &str, key: &str| format!("of_{}:{key}", of.to_lowercase());
        for key in THINGS.iter().map(|key| key.to_string()).chain(pieces.iter().map(|piece| format!("me_choice_{piece}"))) {
            let next = aside(address, &key);
            to.extend([(aside(&owner, &key), choice(&key)), (key, choice(&next)), (next, String::new())]);
        }
    }
    to.push((OF.into(), String::new()));
    to.retain(|(key, value)| choice(key) != *value);
    (other, to)
}

/// The account at `from` is at `to` now, the same person's: nothing changes hands. What the choices are to be then.
pub fn moved(choice: impl Fn(&str) -> String, from: &str, to: &str) -> Vec<(String, String)> {
    let after = (choice(AFTER) == from).then(|| (AFTER.into(), to.into()));
    after.into_iter().chain([(OF.into(), String::new())]).filter(|(key, value): &(String, String)| choice(key) != *value).collect()
}
