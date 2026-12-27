//! A browser's sign-in as a person pastes it: a request copied from the browser's developer tools ("Copy as cURL", for a
//! Unix shell or for Windows), a `Cookie:` header, JSON with names and values, or the pairs alone.
use super::{LinkedService, said};
use crate::json::Json;
use crate::text::{is_gap, units};
use crate::{calls, wire};

wire! {
    pub struct Cookie {
        pub name: String,
        pub value: String,
    }
}

calls! {
    now {
        /// The service decides which pairs it takes and whether to look for a separate token.
        pub fn linked_cookies(network: Option<LinkedService>, pasted: &str) -> Vec<Cookie> {
            let (required, optional) = network.map(|n| n.cookies()).unwrap_or_default();
            let mut all = cookies(pasted, &[required, optional].concat());
            if required.contains(&"token")
                && !all.iter().any(|c| c.name == "token")
                && let Some(value) = token(pasted)
            {
                all.push(Cookie { name: "token".into(), value });
            }
            all
        }
        pub fn linked_missing(network: Option<LinkedService>, names: Vec<String>) -> Vec<String> {
            if let Some(network) = network {
                let names = names.into_iter().map(|name| (name, String::new())).collect::<Vec<_>>();
                return crate::helpers::accounts::missing(network, &names).into_iter().map(String::from).collect();
            }
            ["li_at", "JSESSIONID"].into_iter().filter(|name| !names.iter().any(|n| n == name)).map(String::from).collect()
        }
        /// The cookies in what was pasted. Only those `wanted`; all of them where none is named.
        pub fn cookies_in(pasted: &str, wanted: Vec<&str>) -> Vec<Cookie> {
            cookies(pasted, &wanted)
        }
        /// The token in what was pasted, for a service that signs in with one beside its cookies: Slack's wherever it is,
        /// else what a copied request is authorized with, which is Discord's, else a token pasted alone.
        pub fn token_in(pasted: &str) -> Option<String> {
            token(pasted)
        }
    }
}

fn cookies(pasted: &str, wanted: &[&str]) -> Vec<Cookie> {
    let text = units::trim(pasted);
    let mut found = Found { wanted, all: Vec::new() };
    if let Some(Json::Map(all)) = text.starts_with('{').then(|| Json::read(text)).flatten() {
        all.0.iter().for_each(|(name, value)| found.put(name, &said(value)));
        return found.all;
    }
    // Windows' form escapes with ^, and has double quotes alone.
    let text = &text.replace("^\"", "\"").replace("^%", "%").replace("^&", "&").replace("^\\^", "^");
    after(text, &["-H"], |it| header(it, '\'')).into_iter().for_each(|pairs| found.take(pairs));
    if found.all.is_empty() {
        after(text, &["-H"], |it| header(it, '"')).into_iter().for_each(|pairs| found.take(&pairs.replace("\\\"", "\"")));
    }
    after(text, &["-b", "--cookie"], quoted).into_iter().for_each(|pairs| found.take(pairs));
    if found.all.is_empty() {
        let value = lines(text).find_map(|line| named(line, "Cookie:"));
        found.take(value.map_or(text, |it| it.split(ends_line).next().unwrap_or_default()));
    }
    found.all
}

struct Found<'a> {
    wanted: &'a [&'a str],
    all: Vec<Cookie>,
}

impl Found<'_> {
    fn put(&mut self, name: &str, value: &str) {
        if value.is_empty() || (!self.wanted.is_empty() && !self.wanted.contains(&name)) {
            return;
        }
        match self.all.iter_mut().find(|had| had.name == name) {
            Some(had) => had.value = value.into(),
            None => self.all.push(Cookie { name: name.into(), value: value.into() }),
        }
    }
    /// The cookies of `name=value; name=value`.
    fn take(&mut self, pairs: &str) {
        for (name, value) in pairs.split(';').filter_map(|pair| pair.split_once('=')).filter(|it| !it.0.is_empty()) {
            let value = units::trim(value);
            // Some are written in quotes, which are no part of them.
            let bare = value.strip_prefix('"').and_then(|it| it.strip_suffix('"')).unwrap_or(value);
            self.put(units::trim(name), bare);
        }
    }
}

/// What `read` finds behind each of these flags and the gap after it. It gives what is left too, where the next is looked
/// for.
fn after<'a>(text: &'a str, flags: &[&str], read: impl Fn(&'a str) -> Option<(&'a str, &'a str)>) -> Vec<&'a str> {
    let (mut found, mut done) = (Vec::new(), 0);
    for (at, _) in text.match_indices('-') {
        let Some(rest) = (at >= done).then(|| flags.iter().find_map(|flag| text[at..].strip_prefix(flag))).flatten() else { continue };
        let value = rest.trim_start_matches(is_gap);
        if let Some((one, left)) = (value.len() < rest.len()).then(|| read(value)).flatten() {
            found.push(one);
            done = text.len() - left.len();
        }
    }
    found
}

fn quoted(text: &str) -> Option<(&str, &str)> {
    let quote = text.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    text[1..].split_once(quote)
}

/// The value of a `cookie:` header in these quotes. A `\` before a double quote makes it one of the value's own.
fn header(text: &str, quote: char) -> Option<(&str, &str)> {
    let value = named(text.strip_prefix(quote)?, "Cookie:")?;
    let mut escaped = false;
    let end = value.find(|c| {
        let ends = c == quote && !escaped;
        escaped = quote == '"' && c == '\\' && !escaped;
        ends
    })?;
    Some((&value[..end], &value[end + 1..]))
}

/// What stands after a header's name, whose first letter may be a small one.
fn named<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let first = text.get(..1)?.eq_ignore_ascii_case(&name[..1]);
    first.then(|| text[1..].strip_prefix(&name[1..])).flatten().map(|it| it.trim_start_matches(is_gap))
}

fn ends_line(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// The text from the start of each of its lines on.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    [text].into_iter().chain(text.match_indices(ends_line).map(|(at, end)| &text[at + end.len()..]))
}

fn token(pasted: &str) -> Option<String> {
    let text = units::trim(pasted);
    let of_slack = |c: char| c.is_ascii_alphanumeric() || c == '-';
    if let Some((at, _)) = text.match_indices("xoxc-").find(|(at, mark)| text[at + mark.len()..].starts_with(of_slack)) {
        return text[at..].split(|c| !of_slack(c)).next().map(Into::into);
    }
    let text = &text.replace("^\"", "\"");
    let flagged = |it| {
        let value = named(str::strip_prefix(it, ['\'', '"'])?, "Authorization:")?;
        let end = value.find(|c| matches!(c, '\'' | '"') || is_gap(c)).filter(|end| *end > 0)?;
        value[end..].starts_with(['\'', '"']).then(|| value.split_at(end))
    };
    // A header as it is, with nothing after its value on the line.
    let alone = |line| {
        let value = named(line, "Authorization:")?;
        let (word, rest) = value.split_at(value.find(is_gap).unwrap_or(value.len()));
        let gap = &rest[..rest.len() - rest.trim_start_matches(is_gap).len()];
        (!word.is_empty() && (gap.contains(ends_line) || gap == rest)).then_some(word)
    };
    let is_token = text.len() >= 50 && text.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'));
    let header = after(text, &["-H"], flagged).first().copied().or_else(|| lines(text).find_map(alone));
    header.or_else(|| is_token.then_some(text)).map(Into::into)
}
