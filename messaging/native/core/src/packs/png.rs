//! What a picture that is shown to everyone may be: a PNG with nothing in it but its pixels, told by its parts alone, with
//! nothing unpacked.

const START: &[u8] = b"\x89PNG\r\n\x1a\n";
const PARTS: [&[u8]; 8] = [b"IHDR", b"PLTE", b"tRNS", b"sRGB", b"gAMA", b"pHYs", b"IDAT", b"IEND"];

/// How wide and how high it is; none for what is no PNG of whole parts, from its first to its last, or has a part that is
/// no picture.
pub fn size(bytes: &[u8]) -> Option<(u32, u32)> {
    let number = |at: usize| Some(u32::from_be_bytes(*bytes.get(at..)?.first_chunk()?));
    let mut at = START.len();
    let mut last: &[u8] = &[];
    if !bytes.starts_with(START) || number(at)? != 13 || bytes.get(at + 4..at + 8)? != b"IHDR" {
        return None;
    }
    while last != b"IEND" {
        last = bytes.get(at + 4..at + 8).filter(|part| PARTS.contains(part))?;
        // Its length, its name, what is in it and its check.
        at = at.checked_add(12)?.checked_add(number(at)? as usize).filter(|end| *end <= bytes.len())?;
    }
    (at == bytes.len()).then_some((number(16)?, number(20)?))
}

/// Whether it is one whose sides are both within `sides`.
pub fn is_within(bytes: &[u8], sides: std::ops::RangeInclusive<u32>) -> bool {
    size(bytes).is_some_and(|(wide, high)| sides.contains(&wide) && sides.contains(&high))
}
