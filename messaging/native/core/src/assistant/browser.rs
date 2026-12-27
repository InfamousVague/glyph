//! What a model may do with the browser it is given: a fresh one of its own, run by the app, with nobody signed in to
//! anything.
use crate::text::units;
use std::net::Ipv6Addr;

/// The toolset as Anthropic names it, and what stands in each call of it.
pub const TOOLSET: &str = "browser_toolset_20260801";
pub const NAME: &str = "browser";

/// What it can be told to do. Nothing else is ever done.
pub const MEMBERS: &[&str] = &[
    "navigate",
    "new_tab",
    "list_tabs",
    "switch_tab",
    "close_tab",
    "read_page",
    "find",
    "get_page_text",
    "screenshot",
    "zoom",
    "left_click",
    "double_click",
    "triple_click",
    "right_click",
    "middle_click",
    "hover",
    "mouse_move",
    "left_mouse_down",
    "left_mouse_up",
    "left_click_drag",
    "scroll",
    "scroll_to",
    "type",
    "key",
    "hold_key",
    "wait",
    "form_input",
];

/// The address to open for what a model asks for: a web page's, and no other kind of thing. Where no scheme is said it is
/// `https`, and `http` for something on this computer.
pub fn address(raw: &str) -> Option<String> {
    let raw = units::trim(raw);
    let (scheme, rest) = if has_scheme(raw) {
        let (scheme, rest) = raw.split_once("://")?;
        (scheme.to_ascii_lowercase(), rest)
    } else {
        let host = raw.split([':', '/', '?', '#']).next().unwrap_or_default().to_ascii_lowercase();
        let is_here = ["localhost", "127.0.0.1", "0.0.0.0"].contains(&&*host) || host.ends_with(".localhost") || raw.starts_with("[::1]");
        (if is_here { "http" } else { "https" }.into(), raw)
    };
    host_in(rest).filter(|_| ["http", "https"].contains(&&*scheme) && !rest.contains(char::is_control))?;
    Some(format!("{scheme}://{rest}"))
}

/// The host of an address, for a person to read.
pub fn host(raw: &str) -> Option<String> {
    host_in(raw.split_once("://").map_or(raw, |it| it.1))
}

/// Whether it begins with a scheme, and not with a host and its port.
fn has_scheme(raw: &str) -> bool {
    let Some((start, rest)) = raw.split_once(':') else { return false };
    let is_letter = |c: u8| c.is_ascii_alphanumeric() || b"+.-".contains(&c);
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let is_port = digits > 0 && rest[digits..].chars().next().is_none_or(|it| "/?#".contains(it));
    let is_host = !start.is_empty() && start.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c));
    start.starts_with(|c: char| c.is_ascii_alphabetic()) && start.bytes().all(is_letter) && !(is_port && is_host)
}

/// The host of what stands after a scheme.
fn host_in(rest: &str) -> Option<String> {
    let place = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    if let Some(place) = place.strip_prefix('[') {
        let (host, port) = place.split_once(']')?;
        return (host.parse::<Ipv6Addr>().is_ok() && is_port(port)).then(|| host.to_ascii_lowercase());
    }
    let (host, port) = place.split_at(place.find(':').unwrap_or(place.len()));
    let is_plain = |c: char| !c.is_control() && !c.is_whitespace() && !"\\<>^|%\"`{}[]".contains(c);
    (!host.is_empty() && host.chars().all(is_plain) && is_port(port)).then(|| host.to_lowercase())
}

/// Whether it is nothing, or a colon and a port.
fn is_port(text: &str) -> bool {
    text.is_empty() || text.strip_prefix(':').is_some_and(|it| it.is_empty() || it.parse::<u16>().is_ok())
}

#[cfg(test)]
mod tests {
    use super::super::tests::recorded;
    use super::*;

    #[test]
    fn a_model_opens_web_pages_and_nothing_else() {
        for row in recorded("addresses").rows() {
            let opened = address(row.word_at(0));
            let scheme = opened.as_deref().and_then(|it| it.split_once("://")).map(|it| it.0).filter(|it| !it.is_empty());
            let expected = row.nth(1).str().zip(row.nth(2).str());
            assert_eq!(opened.as_deref().and_then(host).as_deref().zip(scheme), expected, "{row}");
        }
        for raw in [
            "file:///etc/hosts",
            "chrome://settings",
            "javascript:alert(1)",
            "data:text/html,x",
            "https://",
            "a b.com",
            "https://a\u{0}.com",
            "https://a.com/\nb",
            "",
        ] {
            assert_eq!(address(raw), None, "{raw}");
        }
    }

    #[test]
    fn it_can_be_told_to_do_what_it_could() {
        let recorded = recorded("members");
        let (mut now, mut was) = (MEMBERS.to_vec(), recorded.rows().iter().map(|it| it.str().unwrap()).collect::<Vec<_>>());
        now.sort_unstable();
        was.sort_unstable();
        assert_eq!(now, was);
    }
}
