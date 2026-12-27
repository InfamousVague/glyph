//! The parts of a web address that the work readers use. Keep the written URL for a tap.
use std::borrow::Cow;

pub(super) struct Address<'a> {
    pub host: String,
    pub path: Vec<Cow<'a, str>>,
    query: &'a str,
}

fn decode(value: &str, query: bool) -> Option<Cow<'_, str>> {
    if !(value.contains('%') || query && value.contains('+')) {
        return Some(Cow::Borrowed(value));
    }
    let mut bytes = value.bytes();
    let mut out = Vec::with_capacity(value.len());
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let mut next = bytes.clone();
            let digit = |c: u8| char::from(c).to_digit(16);
            if let (Some(a), Some(b)) = (next.next().and_then(digit), next.next().and_then(digit)) {
                out.push((a * 16 + b) as u8);
                bytes = next;
                continue;
            }
        }
        out.push(if query && b == b'+' { b' ' } else { b });
    }
    String::from_utf8(out).ok().map(Cow::Owned)
}

impl<'a> Address<'a> {
    pub fn read(url: &'a str, allow_http: bool) -> Option<Self> {
        let (scheme, rest) = url.split_once("://")?;
        let port = if scheme.eq_ignore_ascii_case("https") {
            443
        } else if allow_http && scheme.eq_ignore_ascii_case("http") {
            80
        } else {
            return None;
        };
        if url.contains('\\') {
            return None;
        }
        let rest = rest.split('#').next()?;
        let (route, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (authority, raw) = route.split_once('/').unwrap_or((route, ""));
        let authority = authority.strip_prefix('@').unwrap_or(authority);
        let host = match authority.split_once(':') {
            Some((name, digits)) if digits.is_empty() || (digits.bytes().all(|b| b.is_ascii_digit()) && digits.parse::<u16>().ok()? == port) => name,
            Some(_) => return None,
            None => authority,
        };
        let host = decode(host, false)?.to_ascii_lowercase();
        if !host.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b)) {
            return None;
        }
        // Delimit segments before decoding. GitHub distinguishes an empty segment from an absent one.
        let mut path = Vec::new();
        for part in raw.split('/') {
            let part = decode(part, false)?;
            match part.as_ref() {
                "." => continue,
                ".." => {
                    path.pop();
                }
                _ => path.push(part),
            }
        }
        Some(Self { host, path, query })
    }

    pub fn param(&self, name: &str) -> Option<Cow<'a, str>> {
        for pair in self.query.rsplit('&') {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            if decode(key, true)?.as_ref() == name {
                return decode(value, true);
            }
        }
        None
    }
}
