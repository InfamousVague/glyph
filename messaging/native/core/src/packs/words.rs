//! The letters of what a pack may hold and look for: which are never in one, which make up a word, and what a name
//! reads as once look-alikes are undone.
use crate::text::units;
use std::ops::RangeInclusive;

/// Characters that steer and those that are never seen: a line's end is one.
#[rustfmt::skip]
const UNSEEN: [RangeInclusive<u32>; 23] = [
    0..=0x1f, 0x7f..=0x9f, 0xad..=0xad, 0x600..=0x605, 0x61c..=0x61c, 0x6dd..=0x6dd, 0x70f..=0x70f, 0x890..=0x891, 0x8e2..=0x8e2,
    0x180e..=0x180e, 0x200b..=0x200f, 0x2028..=0x202e, 0x2060..=0x2064, 0x2066..=0x206f, 0xfeff..=0xfeff, 0xfff9..=0xfffb,
    0x110bd..=0x110bd, 0x110cd..=0x110cd, 0x13430..=0x1343f, 0x1bca0..=0x1bca3, 0x1d173..=0x1d17a, 0xe0001..=0xe0001, 0xe0020..=0xe007f,
];
/// Characters that look like a gap or like nothing, and those with no meaning of their own.
#[rustfmt::skip]
const BLANK: [RangeInclusive<u32>; 11] = [
    0x34f..=0x34f, 0x115f..=0x1160, 0x17b4..=0x17b5, 0x180b..=0x180f, 0x2800..=0x2800, 0x3164..=0x3164, 0xe000..=0xf8ff, 0xffa0..=0xffa0,
    0xe0000..=0xe007f, 0xf0000..=0xffffd, 0x100000..=0x10fffd,
];

/// Marks that go with a letter and are none, which the language counts among them.
#[rustfmt::skip]
const MARKS: [RangeInclusive<u32>; 175] = [
    0x345..=0x36f, 0x5b0..=0x5c7, 0x610..=0x61a, 0x64b..=0x65f, 0x670..=0x670, 0x6d6..=0x6e4, 0x6e7..=0x6ed, 0x711..=0x711, 0x730..=0x73f,
    0x7a6..=0x7b0, 0x816..=0x817, 0x81b..=0x823, 0x825..=0x827, 0x829..=0x82c, 0x897..=0x897, 0x8d4..=0x903, 0x93a..=0x93b, 0x93e..=0x94f,
    0x955..=0x957, 0x962..=0x963, 0x981..=0x983, 0x9be..=0x9cc, 0x9d7..=0x9d7, 0x9e2..=0x9e3, 0xa01..=0xa03, 0xa3e..=0xa51, 0xa70..=0xa71,
    0xa75..=0xa83, 0xabe..=0xacc, 0xae2..=0xae3, 0xafa..=0xb03, 0xb3e..=0xb57, 0xb62..=0xb63, 0xb82..=0xb82, 0xbbe..=0xbcc, 0xbd7..=0xbd7,
    0xc00..=0xc04, 0xc3e..=0xc56, 0xc62..=0xc63, 0xc81..=0xc83, 0xcbe..=0xcd6, 0xce2..=0xce3, 0xcf3..=0xd03, 0xd3e..=0xd4c, 0xd57..=0xd57,
    0xd62..=0xd63, 0xd81..=0xd83, 0xdcf..=0xddf, 0xdf2..=0xdf3, 0xe31..=0xe31, 0xe34..=0xe3a, 0xe4d..=0xe4d, 0xeb1..=0xeb1, 0xeb4..=0xebc,
    0xecd..=0xecd, 0xf71..=0xf83, 0xf8d..=0xfbc, 0x102b..=0x103e, 0x1056..=0x1059, 0x105e..=0x1060, 0x1062..=0x1064, 0x1067..=0x106d,
    0x1071..=0x1074, 0x1082..=0x108d, 0x108f..=0x108f, 0x109a..=0x109d, 0x1712..=0x1713, 0x1732..=0x1733, 0x1752..=0x1753, 0x1772..=0x1773,
    0x17b6..=0x17c8, 0x1885..=0x1886, 0x18a9..=0x18a9, 0x1920..=0x1938, 0x1a17..=0x1a1b, 0x1a55..=0x1a74, 0x1abf..=0x1b04, 0x1b35..=0x1b43,
    0x1b80..=0x1b82, 0x1ba1..=0x1bad, 0x1be7..=0x1bf1, 0x1c24..=0x1c36, 0x1dd3..=0x1df4, 0x24b6..=0x24e9, 0x2de0..=0x2dff, 0xa674..=0xa67b,
    0xa69e..=0xa69f, 0xa802..=0xa802, 0xa80b..=0xa80b, 0xa823..=0xa827, 0xa880..=0xa881, 0xa8b4..=0xa8c5, 0xa8ff..=0xa8ff, 0xa926..=0xa92a,
    0xa947..=0xa952, 0xa980..=0xa983, 0xa9b4..=0xa9bf, 0xa9e5..=0xa9e5, 0xaa29..=0xaa36, 0xaa43..=0xaa43, 0xaa4c..=0xaa4d, 0xaa7b..=0xaa7d,
    0xaab0..=0xaab0, 0xaab2..=0xaab4, 0xaab7..=0xaab8, 0xaabe..=0xaabe, 0xaaeb..=0xaaef, 0xaaf5..=0xaaf5, 0xabe3..=0xabea, 0xfb1e..=0xfb1e,
    0x10376..=0x1037a, 0x10a01..=0x10a0f, 0x10d24..=0x10d27, 0x10d69..=0x10d69, 0x10eab..=0x10eac, 0x10efa..=0x10efc, 0x11000..=0x11002,
    0x11038..=0x11045, 0x11073..=0x11074, 0x11080..=0x11082, 0x110b0..=0x110c2, 0x11100..=0x11102, 0x11127..=0x11132, 0x11145..=0x11146,
    0x11180..=0x11182, 0x111b3..=0x111bf, 0x111ce..=0x111cf, 0x1122c..=0x1123e, 0x11241..=0x11241, 0x112df..=0x112e8, 0x11300..=0x11303,
    0x1133e..=0x1134c, 0x11357..=0x11357, 0x11362..=0x11363, 0x113b8..=0x113cd, 0x11435..=0x11445, 0x114b0..=0x114c1, 0x115af..=0x115be,
    0x115dc..=0x115dd, 0x11630..=0x11640, 0x116ab..=0x116b5, 0x1171d..=0x1172a, 0x1182c..=0x11838, 0x11930..=0x1193c, 0x11940..=0x11940,
    0x11942..=0x11942, 0x119d1..=0x119df, 0x119e4..=0x119e4, 0x11a01..=0x11a0a, 0x11a35..=0x11a39, 0x11a3b..=0x11a3e, 0x11a51..=0x11a5b,
    0x11a8a..=0x11a97, 0x11b60..=0x11b67, 0x11c2f..=0x11c3e, 0x11c92..=0x11cb6, 0x11d31..=0x11d43, 0x11d47..=0x11d47, 0x11d8a..=0x11d96,
    0x11ef3..=0x11f01, 0x11f03..=0x11f03, 0x11f34..=0x11f40, 0x1611e..=0x1612e, 0x16f4f..=0x16f4f, 0x16f51..=0x16f92, 0x16ff0..=0x16ff1,
    0x1bc9e..=0x1bc9e, 0x1e000..=0x1e02a, 0x1e08f..=0x1e08f, 0x1e6e3..=0x1e6e3, 0x1e6e6..=0x1e6e6, 0x1e6ee..=0x1e6ef, 0x1e6f5..=0x1e6f5,
    0x1e947..=0x1e947, 0x1f130..=0x1f189,
];

fn within(ranges: &[RangeInclusive<u32>], c: char) -> bool {
    let at = ranges.partition_point(|range| *range.end() < c.into());
    ranges.get(at).is_some_and(|range| range.contains(&c.into()))
}

/// Whether a text may be in a pack: with nothing unseen in it and no gap at either end. `lines` where it may have more
/// than one.
pub fn is_plain(text: &str, lines: bool) -> bool {
    let is_bad = |c| within(&BLANK, c) || within(&UNSEEN, c) && !(c == '\n' && lines);
    units::trim(text) == text && !text.chars().any(is_bad)
}
/// Whether a form may have it: one line of at most `most` units that says something.
pub fn is_line(text: &str, most: usize) -> bool {
    !units::trim(text).is_empty() && units::length(text) <= most && !text.chars().any(|c| within(&UNSEEN, c))
}

/// Whether it is a letter or a number, in any script.
pub fn is_word(c: char) -> bool {
    if c.is_ascii() { c.is_ascii_alphanumeric() } else { c.is_alphanumeric() && !within(&MARKS, c) }
}
pub fn is_letter(c: char) -> bool {
    is_word(c) && c.is_alphabetic() && !c.is_numeric()
}
/// The runs of letters and numbers in a text.
pub fn runs(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c| !is_word(c)).filter(|run| !run.is_empty())
}

/// One letter for all that are the same but for being capitals.
pub fn small(c: char) -> char {
    fn only(c: char, mut all: impl ExactSizeIterator<Item = char>) -> char {
        if all.len() == 1 { all.next().unwrap_or(c) } else { c }
    }
    match c {
        '\0'..='\x7f' => c.to_ascii_lowercase(),
        // It has a capital that is another letter's.
        'ı' => c,
        _ => {
            let capital = only(c, c.to_uppercase());
            only(capital, capital.to_lowercase())
        }
    }
}

/// A name as it is told from others: small letters and numbers, with those that look like Latin ones for them. It is
/// asked of the letters as they are and again of small ones, since a capital may look like another than its small one.
pub fn folded(name: &str) -> String {
    let once: String = name.chars().flat_map(shown).collect();
    let small = once.chars().map(|c| c.to_lowercase().next().unwrap_or(c));
    small.flat_map(shown).filter(|c| is_word(*c)).collect()
}

/// Letters À to ſ as plain ones; a dot for those that are none and those that are two.
const LATIN: &[u8; 192] = b"aaaaaa.ceeeeiiiidnooooo.ouuuuy..aaaaaa.ceeeeiiiidnooooo.ouuuuy.y\
aaaaaaccccccccddddeeeeeeeeeegggggggghhhhiiiiiiiiii..jjkkkllllllllllnnnnnnnnnoooooo..rrrrrrssssssssttttttuuuuuuuuuuuuwwyyyzzzzzzs";

/// Greek and Cyrillic letters, and digits, by the letter they look like.
#[rustfmt::skip]
const ALIKE: [(char, &str); 20] = [
    ('a', "аАαΑ"), ('b', "вВβΒ"), ('c', "сС"), ('d', "ԁԀ"), ('e', "еЕεΕ"), ('h', "нН"), ('i', "іІιΙ"), ('j', "јЈ"), ('k', "кКκΚ"),
    ('l', "ӏӀ1"), ('m', "мМ"), ('n', "Ν"), ('o', "оОοΟ0"), ('p', "рРρΡ"), ('s', "ѕЅ5"), ('t', "тТτΤ"), ('u', "υ"), ('v', "ν"),
    ('x', "хХχΧ"), ('y', "уУΥ"),
];

/// What a letter looks like: one, or two.
fn shown(c: char) -> impl Iterator<Item = char> {
    let (one, two) = match c {
        'Æ' | 'æ' => ('a', Some('e')),
        'Œ' | 'œ' => ('o', Some('e')),
        'Ĳ' | 'ĳ' => ('i', Some('j')),
        'ß' => ('s', Some('s')),
        'À'..='ſ' => match LATIN[c as usize - 'À' as usize] {
            b'.' => (c, None),
            plain => (plain.into(), None),
        },
        // Wide ones.
        '！'..='～' => (char::from_u32(c as u32 - 0xfee0).unwrap_or(c), None),
        '0' | '1' | '5' | 'Ͱ'..='ԯ' => (ALIKE.iter().find(|(_, all)| all.contains(c)).map_or(c, |(one, _)| *one), None),
        _ => (c, None),
    };
    std::iter::once(one).chain(two)
}

/// Whether what was `folded`, or an id, has one of the app's own words in it. I and l are one letter here: in most
/// faces nobody tells them apart.
pub fn has_own_word(folded: &str) -> bool {
    folded.replace('i', "l").contains("upllnk") || folded.contains("ghost") || folded.contains("gogho")
}

/// Words that speak of a sign-in code, wherever they are in a text.
#[rustfmt::skip]
const SPEAKS: [&str; 48] = [
    "code", "codigo", "código", "codice", "код", "пароль", "passwor", "kennwort", "wachtwoord", "senha", "contrasena", "contraseña",
    "clave", "mot de passe", "one-time", "one time", "onetime", "verif", "vérif", "log-in", "log in", "login", "sign-in", "sign in",
    "signin", "security", "confirm", "authent", "authoris", "authoriz", "验证", "驗證", "认证", "認證", "認証", "码", "碼", "コード", "パスワード", "暗証", "인증",
    "비밀번호", "κωδικ", "رمز", "كود", "קוד", "कोड", "รหัส",
];
type Is = fn(char) -> bool;
/// Short ones, which other words have in them: what may not stand before them and after them.
const SPEAKS_ALONE: [(&str, Is, Is); 6] = [
    ("kod", is_letter, |_| false),
    ("kód", is_letter, |_| false),
    ("pin", is_letter, is_letter),
    ("otp", is_letter, is_letter),
    ("2fa", is_word, is_letter),
    ("mã", is_letter, is_letter),
];

/// Whether a text may hold a sign-in code: a word that speaks of one, and four to ten letters and digits, or 123-456, on
/// their own. It says so of many that hold none, since all that comes of it is that a text is left alone.
pub fn may_hold_code(text: &str) -> bool {
    let small: String = text.chars().map(small).collect();
    let is_alone = |(word, before, after): &(&str, Is, Is)| {
        small
            .match_indices(word)
            .any(|(at, _)| !small[..at].chars().next_back().is_some_and(before) && !small[at + word.len()..].chars().next().is_some_and(after))
    };
    let is_run = |run: &str| (4..=10).contains(&run.len()) && run.bytes().any(|c| c.is_ascii_digit());
    let is_pair = |two: &[&str]| two.iter().all(|digits| digits.len() == 3);
    let speaks = SPEAKS.iter().any(|word| small.contains(word)) || SPEAKS_ALONE.iter().any(is_alone);
    speaks
        && (text.split(|c: char| !c.is_ascii_alphanumeric()).any(is_run)
            || text
                .split(|c: char| !(c.is_ascii_digit() || c == '-' || c == ' '))
                .any(|part| part.split(['-', ' ']).collect::<Vec<_>>().windows(2).any(is_pair)))
}
