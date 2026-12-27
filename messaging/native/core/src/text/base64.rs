//! Base64 as Dart writes and reads it: written with `+`, `/` and `=`; read in either alphabet, whole and with its `=`.
#![allow(dead_code)] // until the parts it is for are here
const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for three in bytes.chunks(3) {
        let n = three.iter().fold(0, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - three.len()));
        for i in 0..4 {
            out.push(if i > three.len() { '=' } else { LETTERS[(n >> (18 - 6 * i)) as usize & 63] as char });
        }
    }
    out
}

pub fn decode(text: &str) -> Option<Vec<u8>> {
    let (fours, rest) = text.as_bytes().as_chunks::<4>();
    let mut out = Vec::with_capacity(fours.len() * 3);
    for (i, four) in fours.iter().enumerate() {
        let filled = if i + 1 < fours.len() { 4 } else { four.iter().position(|&c| c == b'=').unwrap_or(4) };
        if filled < 2 || four[filled..].iter().any(|&c| c != b'=') {
            return None;
        }
        let n = four[..filled].iter().try_fold(0u32, |n, &c| Some(n << 6 | u32::from(value(c)?)))? << (6 * (4 - filled));
        // Bits that would be lost say it was not written by anyone who writes base64.
        if n.to_be_bytes()[filled..].iter().any(|&b| b != 0) {
            return None;
        }
        out.extend(&n.to_be_bytes()[1..filled]);
    }
    rest.is_empty().then_some(out)
}

/// As links have it: with `-` and `_`, and no `=`.
pub fn for_link(bytes: &[u8]) -> String {
    encode(bytes).trim_end_matches('=').replace('+', "-").replace('/', "_")
}
pub fn from_link(code: &str) -> Option<Vec<u8>> {
    decode(&format!("{code}{}", "=".repeat((4 - code.len() % 4) % 4)))
}

/// The bytes of a text that must be `N` of them.
pub fn exactly<const N: usize>(text: &str) -> Option<[u8; N]> {
    decode(text)?.try_into().ok()
}

fn value(c: u8) -> Option<u8> {
    Some(match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' | b'-' => 62,
        b'/' | b'_' => 63,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_read_back() {
        for n in 0..70u8 {
            let bytes: Vec<u8> = (0..n).map(|i| i.wrapping_mul(91) ^ 0xa5).collect();
            assert_eq!(decode(&encode(&bytes)), Some(bytes));
        }
        assert_eq!((encode(b"f"), encode(b"fo"), encode(b"foo"), encode(b"\xfb\xff")), ("Zg==".into(), "Zm8=".into(), "Zm9v".into(), "+/8=".into()));
        assert_eq!(decode("-_8="), Some(vec![0xfb, 0xff]));
    }

    #[test]
    fn what_is_none_is_refused() {
        for text in ["Zg", "Zg=", "Z===", "====", "Zg==Zg==", "Zh==", "Zm9=", "Z g=", "Zm9v\n", "é==="] {
            assert_eq!(decode(text), None, "{text}");
        }
        assert_eq!(exactly::<3>("Zm8="), None);
    }
}
